//! Opt-in local chat pilot. All task effects stay in the existing authorized
//! host; the UI receives its typed metadata and correlated canonical answer.
//! This is not multi-turn model memory, raw provider preview or a second loop.

use crate::{streaming_presentation::AssistantMessage, Shell};
use opentui::prelude::*;
use rejentt::cli::{
    run_tui_session_message_events, session_model_default, LocalReadCancellation,
    LocalReadWorkspace, TuiMessageTurn,
};
use rejentt::frontend::session_model::{SessionModelDefault, SessionModelRoute};
use rejentt::frontend::turn_control::{LaunchOutcome, SessionFollowUpQueue};
use rejentt::streaming::{
    StreamEnvelope, StreamEvent, TaskActivityKind, TaskInvocationOutcome, TaskPhase,
};
use std::cell::RefCell;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const CHANNEL_CAPACITY: usize = 16;
const EVENTS_PER_TICK: usize = 8;
const TICK: Duration = Duration::from_millis(32);
const MAX_INVOCATIONS: usize = 32;
const MAX_REPLY_BYTES: usize = 16 * 1024;
const SHUTDOWN_GRACE: Duration = Duration::from_millis(250);

pub(crate) struct Host {
    workspace: LocalReadWorkspace,
    route: Option<SessionModelRoute>,
    follow_ups: SessionFollowUpQueue,
}

impl Host {
    pub(crate) fn capture(workspace: &Path) -> io::Result<Self> {
        let route = match session_model_default()? {
            SessionModelDefault::Manual(route) => Some(route),
            SessionModelDefault::Unconfigured | SessionModelDefault::Automatic => None,
        };
        Ok(Self {
            workspace: LocalReadWorkspace::capture(workspace)?,
            route,
            follow_ups: SessionFollowUpQueue::default(),
        })
    }
}

enum Update {
    Event(StreamEnvelope),
    Finished(io::Result<TuiMessageTurn>),
}

struct Running {
    route: SessionModelRoute,
    rx: Receiver<Update>,
    cancellation: LocalReadCancellation,
    worker: JoinHandle<()>,
    activity: Text,
    submitted: Option<String>,
    projection: Projection,
}

#[derive(Default)]
struct Projection {
    task: Option<String>,
    turn: Option<String>,
    terminal: Option<(String, TaskInvocationOutcome)>,
    last_decision: Option<u64>,
    progress: Option<(u64, u8)>,
    usage: Option<String>,
    activity_count: u64,
    last_activity: &'static str,
}

impl Projection {
    fn accept(&mut self, event: &StreamEvent) -> bool {
        if self.terminal.is_some() {
            return false;
        }
        match event {
            StreamEvent::TurnStarted { task_id, turn_id } => {
                if self.task.as_ref().is_some_and(|task| task != task_id) {
                    return false;
                }
                if self.turn.as_ref() == Some(turn_id) {
                    return false;
                }
                self.task = Some(task_id.clone());
                self.turn = Some(turn_id.clone());
                self.last_decision = None;
                self.progress = None;
                self.usage = None;
                true
            }
            StreamEvent::TaskPhaseChanged {
                task_id,
                turn_id,
                decision,
                phase,
            } if self.task.as_ref() == Some(task_id) && self.turn.as_ref() == Some(turn_id) => {
                let stage = match phase {
                    TaskPhase::SelectingAction => 0,
                    TaskPhase::ContextCompacted => 1,
                    TaskPhase::ActionSelected { .. } => 2,
                };
                let next = (*decision, stage);
                if *decision == 0 || self.progress.is_some_and(|previous| next <= previous) {
                    return false;
                }
                self.progress = Some(next);
                true
            }
            StreamEvent::TaskActivityRecorded { task_id, kind, .. }
                if self.task.as_ref() == Some(task_id) =>
            {
                self.activity_count = self.activity_count.saturating_add(1);
                self.last_activity = activity_label(kind.clone());
                true
            }
            StreamEvent::TaskOutcome {
                task_id,
                turn_id,
                outcome,
            } if self.task.as_ref() == Some(task_id) => {
                self.terminal = Some((turn_id.clone(), *outcome));
                true
            }
            _ => {
                let Some(usage) = event.final_model_usage() else {
                    // Never render raw provider decision text as an answer.
                    return false;
                };
                if self.task.as_deref() != Some(usage.task_id)
                    || self.turn.as_deref() != Some(usage.turn_id)
                    || usage.attempt != 1
                    || self
                        .last_decision
                        .is_some_and(|last| usage.decision <= last)
                {
                    return false;
                }
                self.last_decision = Some(usage.decision);
                self.usage = usage.has_aggregate_counts().then(|| {
                    let count = |n: Option<u64>| n.map_or_else(|| "?".into(), |v| v.to_string());
                    format!(
                        "Reported decision {}: in {} · out {} · total {}",
                        usage.decision,
                        count(usage.prompt_tokens),
                        count(usage.completion_tokens),
                        count(usage.total_tokens),
                    )
                });
                true
            }
        }
    }
}

// Only fixed labels; an operation proposal is not a dispatched action.
fn phase_label(phase: &TaskPhase) -> &'static str {
    match phase {
        TaskPhase::SelectingAction => "Working",
        TaskPhase::ContextCompacted => "Observation context compacted",
        TaskPhase::ActionSelected { operation } => match operation.as_str() {
            "read_file" | "read_range" => "Preparing file read",
            "list_directory" => "Preparing directory listing",
            "search_text" | "search_tree_text" => "Preparing search",
            "complete_task" => "Finalizing response",
            "continue" => "Preparing next step",
            "cancel" => "Cancellation selected",
            _ => "Checking action",
        },
    }
}

fn activity_label(kind: TaskActivityKind) -> &'static str {
    match kind {
        TaskActivityKind::FileRead | TaskActivityKind::FileRangeRead => "File read",
        TaskActivityKind::DirectoryListed => "Directory listed",
        TaskActivityKind::TextSearched | TaskActivityKind::TreeTextSearched => "Text search",
        TaskActivityKind::ActionFailed => "Action failed",
        TaskActivityKind::BudgetExhausted => "Action budget exhausted",
        _ => "Activity recorded",
    }
}

pub(crate) struct Chat {
    shell: Shell,
    host: Host,
    running: Option<Running>,
    timer: Option<TimerId>,
    invocations: usize,
}

impl Chat {
    pub(crate) fn install(app: &App, shell: Shell, host: Host) -> Rc<RefCell<Self>> {
        let state = Rc::new(RefCell::new(Self {
            shell,
            host,
            running: None,
            timer: None,
            invocations: 0,
        }));
        state.borrow().idle_footer();
        let keys = state.clone();
        app.on_key_capture(move |cx, key| {
            if key.matches("enter") && keys.borrow().shell.draft.is_focused() {
                cx.prevent_default();
                cx.stop_propagation();
                Self::submit(&keys, cx.app());
            } else if key.matches("tab")
                && keys.borrow().running.is_some()
                && keys.borrow().shell.draft.is_focused()
            {
                cx.prevent_default();
                cx.stop_propagation();
                keys.borrow_mut().queue_draft(cx.app());
            } else if key.matches("alt+up") && keys.borrow().host.follow_ups.can_recover() {
                cx.prevent_default();
                cx.stop_propagation();
                keys.borrow_mut().recover_follow_up(cx.app());
            } else if key.matches("ctrl+c") {
                cx.prevent_default();
                cx.stop_propagation();
                keys.borrow_mut().cancel(cx.app());
                cx.app().quit();
            } else if key.matches("esc")
                && (keys.borrow().running.is_some() || keys.borrow().host.follow_ups.can_recover())
            {
                cx.prevent_default();
                cx.stop_propagation();
                keys.borrow_mut().cancel(cx.app());
            }
        });
        state
    }

    fn idle_footer(&self) {
        let label = self.host.route.as_ref().map_or_else(
            || "Manual model required · Ctrl+C exit".to_owned(),
            |route| {
                format!(
                    "{} · {} · Ask / read-only · Enter to submit",
                    safe_text(&route.provider),
                    safe_text(&route.model),
                )
            },
        );
        self.shell.footer.set_text(label);
    }

    fn refresh_follow_up(&self, app: &App) {
        let recoverable = self.host.follow_ups.can_recover();
        let label = self
            .host
            .follow_ups
            .preview()
            .map_or_else(String::new, |(text, status)| {
                let preview: String = text.chars().take(80).collect();
                let preview = preview.replace(['\n', '\t'], " ");
                let hint = if recoverable {
                    " · Alt+Up to edit"
                } else {
                    ""
                };
                format!("↳ {status}: {preview}{hint}")
            });
        self.shell.follow_up.set_text(label);
        self.shell.resize(app.size().0, app.size().1);
    }

    fn queue_draft(&mut self, app: &App) {
        let Some(owner) = self.running.as_ref() else {
            return;
        };
        if owner.cancellation.requested() || self.invocations >= MAX_INVOCATIONS {
            self.shell
                .footer
                .set_text("Follow-up unavailable · draft retained");
            return;
        }
        let text = self.shell.draft.text();
        if self.host.follow_ups.enqueue(&owner.route, &text).is_err() {
            self.shell
                .footer
                .set_text("Could not queue request · draft retained");
            return;
        }
        self.shell.draft.set_text("");
        self.refresh_follow_up(app);
    }

    fn recover_follow_up(&mut self, app: &App) {
        if !self.shell.draft.text().is_empty() {
            self.shell
                .footer
                .set_text("Clear or submit current draft before editing queue");
            return;
        }
        if let Some((text, uncertain)) = self.host.follow_ups.recover_for_edit() {
            self.shell.draft.set_text(&text);
            self.shell.draft.focus();
            self.refresh_follow_up(app);
            self.shell.footer.set_text(if uncertain {
                "Draft restored · check prior task before resending"
            } else {
                "Queued request restored to draft"
            });
        }
    }

    fn dispatch_follow_up(state: &Rc<RefCell<Self>>, app: &App) {
        let text = {
            let mut chat = state.borrow_mut();
            if chat.running.is_some() || !chat.host.follow_ups.is_ready() {
                return;
            }
            let route = chat.host.route.clone();
            let text = chat.host.follow_ups.begin_dispatch(route.as_ref());
            chat.refresh_follow_up(app);
            text
        };
        let Some(text) = text else {
            return;
        };
        if !Self::start(state, app, text, false) {
            let mut chat = state.borrow_mut();
            chat.host
                .follow_ups
                .end_unacknowledged(LaunchOutcome::RejectedBeforeAdmission);
            chat.refresh_follow_up(app);
        }
    }

    fn submit(state: &Rc<RefCell<Self>>, app: &App) {
        if state.borrow().running.is_some() {
            state.borrow_mut().queue_draft(app);
            return;
        }
        let goal = state.borrow().shell.draft.text();
        Self::start(state, app, goal, true);
    }

    fn start(state: &Rc<RefCell<Self>>, app: &App, goal: String, clear_draft: bool) -> bool {
        let mut chat = state.borrow_mut();
        if chat.running.is_some() {
            return false;
        }
        if chat.invocations >= MAX_INVOCATIONS {
            chat.shell
                .footer
                .set_text("Pilot history limit · restart to continue");
            return false;
        }
        let Some(route) = chat.host.route.clone() else {
            chat.idle_footer();
            return false;
        };
        if goal.trim().is_empty() || goal.len() > 4096 || safe_text(&goal) != goal {
            chat.shell
                .footer
                .set_text("Enter a nonempty, bounded message");
            return false;
        }
        let workspace = chat.host.workspace.clone();
        let (tx, rx) = mpsc::sync_channel(CHANNEL_CAPACITY);
        let cancellation = LocalReadCancellation::default();
        let worker_control = cancellation.clone();
        let worker_goal = goal.clone();
        let worker_route = route.clone();
        let worker = thread::Builder::new()
            .name("opentui-host".into())
            .spawn(move || {
                let result = run_tui_session_message_events(
                    &workspace,
                    &worker_route,
                    &worker_goal,
                    &worker_control,
                    &mut |event| {
                        tx.send(Update::Event(event))
                            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
                    },
                );
                let _ = tx.send(Update::Finished(result));
            });
        let Ok(worker) = worker else {
            chat.shell.footer.set_text("Could not start task worker");
            return false;
        };
        chat.invocations += 1;
        let prompt = Text::new(app, format!("❯ {goal}"))
            .wrap(WrapMode::Word)
            .shrink(0.0);
        // Keep the submitted text visible in history even if setup fails.
        chat.shell.transcript.add(&prompt);
        let activity = Text::new(app, "")
            .fg(app.theme().muted)
            .height(1)
            .truncate(true)
            .shrink(0.0)
            .visible(false);
        chat.shell.transcript.add(&activity);
        if clear_draft {
            chat.shell.draft.set_text("");
        }
        chat.shell.footer.set_text("Starting task…");
        chat.running = Some(Running {
            route,
            rx,
            cancellation,
            worker,
            activity,
            submitted: Some(goal),
            projection: Projection::default(),
        });
        let tick = state.clone();
        chat.timer = Some(app.set_interval(TICK, move |cx| {
            tick.borrow_mut().drain(cx.app());
            Self::dispatch_follow_up(&tick, cx.app());
        }));
        true
    }

    fn cancel(&mut self, app: &App) {
        self.host.follow_ups.hold();
        self.refresh_follow_up(app);
        if let Some(running) = &self.running {
            if running.projection.terminal.is_some() {
                return;
            }
            running.cancellation.request();
            self.shell.status.update(app, "Cancelling", false);
            self.shell
                .footer
                .set_text("Cancellation requested… · Ctrl+C to exit");
        }
    }

    fn drain(&mut self, app: &App) {
        for _ in 0..EVENTS_PER_TICK {
            let Some(running) = &mut self.running else {
                return;
            };
            match running.rx.try_recv() {
                Ok(Update::Event(envelope)) => {
                    if !running.projection.accept(&envelope.event) {
                        continue;
                    }
                    match envelope.event {
                        StreamEvent::TurnStarted { .. } => {
                            running.submitted.take();
                            self.host.follow_ups.acknowledge_start();
                            let follow_up = self.host.follow_ups.preview();
                            if follow_up.is_none() {
                                self.shell.follow_up.set_text("");
                            }
                            self.shell.status.start(app);
                            if running.cancellation.requested() {
                                self.shell.status.update(app, "Cancelling", false);
                            } else {
                                self.shell.footer.set_text("Usage unavailable");
                            }
                            self.shell.resize(app.size().0, app.size().1);
                        }
                        StreamEvent::TaskPhaseChanged { phase, .. } => {
                            if !running.cancellation.requested() {
                                self.shell.status.update(app, phase_label(&phase), true);
                            }
                        }
                        StreamEvent::TaskActivityRecorded { .. } => {
                            running
                                .activity
                                .set_text(format!(
                                    "• {} activities · {}",
                                    running.projection.activity_count,
                                    running.projection.last_activity
                                ))
                                .visible(true);
                        }
                        StreamEvent::TaskOutcome { .. } => {
                            self.shell.status.stop(app);
                            self.shell.resize(app.size().0, app.size().1);
                        }
                        _ => {
                            if !running.cancellation.requested() {
                                self.shell.footer.set_text(
                                    running
                                        .projection
                                        .usage
                                        .as_deref()
                                        .unwrap_or("Usage unavailable"),
                                );
                            }
                        }
                    }
                }
                Ok(Update::Finished(result)) => {
                    self.finish(app, Some(result));
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.finish(app, None);
                    return;
                }
            }
        }
    }

    fn finish(&mut self, app: &App, result: Option<io::Result<TuiMessageTurn>>) {
        let Some(running) = self.running.take() else {
            return;
        };
        if let Some(timer) = self.timer.take() {
            app.cancel_timer(timer);
        }
        self.shell.status.stop(app);
        self.shell.resize(app.size().0, app.size().1);
        let cancelled = running.cancellation.requested();
        let was_bound = running.cancellation.task_was_bound();
        let launched_follow_up = self.host.follow_ups.is_launching();
        let projection = running.projection;
        let submitted = running.submitted;
        drop(running.rx);
        let joined = running.worker.join().is_ok();
        let mut label = "Task result unavailable";
        let mut delivery_incomplete = false;
        let mut verified_reply = false;
        let worker_reported = result.is_some();
        let host_reported_answer = result
            .as_ref()
            .and_then(|outcome| outcome.as_ref().ok())
            .is_some_and(|turn| turn.final_message.is_some());
        if let (true, Some(Ok(result))) = (joined, result) {
            delivery_incomplete = result.event_delivery_error.is_some();
            let outcome = terminal_outcome(&projection, &result);
            match (outcome, result.exit_code) {
                (Some(TaskInvocationOutcome::Succeeded), 0) => {
                    if let Some(reply) = result.final_message.filter(|reply| {
                        reply_matches(&projection, reply, delivery_incomplete)
                            && !reply.text.trim().is_empty()
                    }) {
                        let mut message =
                            AssistantMessage::mount(app, &self.shell.transcript, MAX_REPLY_BYTES);
                        label = if message.complete(&reply.text).is_ok() {
                            verified_reply = projection.turn.as_deref()
                                == Some(reply.turn_id.to_string().as_str());
                            if reply.truncated {
                                "Completed · Reply truncated (4096 characters)"
                            } else {
                                "Completed"
                            }
                        } else {
                            "Reply could not be displayed"
                        };
                    } else {
                        label = "Completed without a displayable reply";
                    }
                }
                (Some(TaskInvocationOutcome::Cancelled), 130) => label = "Cancelled",
                (Some(TaskInvocationOutcome::Paused), 0) => label = "Paused",
                (Some(TaskInvocationOutcome::Failed), _) => label = "Failed",
                _ => {}
            }
        }
        // A missing start is not proof of setup failure if event delivery
        // itself failed. Do not suggest replaying an already executed goal.
        let rejected_before_admission = joined
            && worker_reported
            && !delivery_incomplete
            && !was_bound
            && !host_reported_answer
            && projection.task.is_none();
        if launched_follow_up {
            self.host
                .follow_ups
                .end_unacknowledged(if rejected_before_admission {
                    LaunchOutcome::RejectedBeforeAdmission
                } else {
                    LaunchOutcome::AdmissionUnknown
                });
        } else {
            self.host
                .follow_ups
                .finish_parent(verified_reply && !cancelled && !delivery_incomplete);
        }
        self.refresh_follow_up(app);
        if !launched_follow_up && rejected_before_admission {
            if let Some(goal) = submitted {
                if self.shell.draft.text().is_empty() {
                    self.shell.draft.set_text(&goal);
                    label = "Task not started · check model connection · draft restored";
                } else {
                    label = "Task not started · check model connection · submitted text in history";
                }
            }
        }
        let mut summary = match projection.usage {
            Some(usage) => format!("{label} · {usage}"),
            None => label.to_owned(),
        };
        if delivery_incomplete {
            summary.push_str(" · Live updates interrupted");
        }
        self.shell.footer.set_text(summary);
    }

    // App::run consumes the handle and tears down all native widgets,
    // timers and callbacks before returning. Only clean up the host here;
    // never access the closed native scene after terminal restoration.
    pub(crate) fn shutdown(&mut self) {
        self.timer.take();
        if let Some(running) = self.running.take() {
            running.cancellation.request();
            // This executable owns a read-only host worker, not an external
            // process or a persistent agent. Release blocked sends, then
            // bound the wait on exit. A stalled network request may remain
            // in flight until process exit; the task flag prevents dispatch
            // of a late model action. Never claim that it already stopped.
            drop(running.rx);
            finish_worker_on_exit(running.worker);
        }
    }
}

fn finish_worker_on_exit(worker: JoinHandle<()>) {
    let deadline = Instant::now() + SHUTDOWN_GRACE;
    while !worker.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    if worker.is_finished() {
        let _ = worker.join();
    }
    // Dropping the handle detaches the stalled worker only while the
    // executable exits. No further invocation can be started here.
}

// The same in-process invocation returns a canonical reply independently of
// notifications. A known delivery failure can explain a missing terminal
// event, but never overrides a contradictory observed terminal outcome.
fn terminal_outcome(
    projection: &Projection,
    result: &TuiMessageTurn,
) -> Option<TaskInvocationOutcome> {
    if let Some((_, outcome)) = &projection.terminal {
        return Some(*outcome);
    }
    if result.event_delivery_error.is_none() {
        return None;
    }
    match result.exit_code {
        0 if result.final_message.is_some() => Some(TaskInvocationOutcome::Succeeded),
        130 => Some(TaskInvocationOutcome::Cancelled),
        1 => Some(TaskInvocationOutcome::Failed),
        _ => None,
    }
}

fn reply_matches(
    projection: &Projection,
    reply: &rejentt::cli::TuiFinalMessage,
    delivery_incomplete: bool,
) -> bool {
    let task = reply.task_id.to_string();
    let turn = reply.turn_id.to_string();
    if projection
        .task
        .as_ref()
        .is_some_and(|observed| observed != &task)
    {
        return false;
    }
    match &projection.terminal {
        Some((observed, _)) => projection.task.is_some() && observed == &turn,
        // The host may have continued into a turn whose start was not
        // delivered. The invocation result remains the authoritative reply.
        None => delivery_incomplete,
    }
}

fn safe_text(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            (!ch.is_control() || matches!(*ch, '\n' | '\t'))
                && !matches!(*ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_rejects_preview_foreign_and_stale_usage_and_stops_on_outcome() {
        let mut projection = Projection::default();
        assert!(!projection.accept(&StreamEvent::TextDelta {
            item_id: "decision".into(),
            text: "not an assistant reply".into(),
        }));
        assert!(projection.accept(&StreamEvent::TurnStarted {
            task_id: "task".into(),
            turn_id: "turn".into(),
        }));
        let report = |task: &str, decision| StreamEvent::TaskModelUsageFinal {
            task_id: task.into(),
            turn_id: "turn".into(),
            decision,
            attempt: 1,
            provider: "fixture".into(),
            model: "fixture".into(),
            prompt_tokens: Some(0),
            completion_tokens: None,
            total_tokens: None,
            cached_prompt_tokens: None,
            reasoning_completion_tokens: None,
        };
        assert!(!projection.accept(&report("other", 9)));
        assert!(projection.accept(&report("task", 2)));
        assert_eq!(
            projection.usage.as_deref(),
            Some("Reported decision 2: in 0 · out ? · total ?")
        );
        assert!(!projection.accept(&report("task", 1)));
        assert!(!projection.accept(&StreamEvent::TurnStarted {
            task_id: "task".into(),
            turn_id: "turn".into(),
        }));
        assert!(projection.usage.is_some());
        assert!(projection.accept(&StreamEvent::TurnStarted {
            task_id: "task".into(),
            turn_id: "next".into(),
        }));
        assert!(projection.usage.is_none());
        assert!(projection.accept(&StreamEvent::TaskOutcome {
            task_id: "task".into(),
            turn_id: "turn".into(),
            outcome: TaskInvocationOutcome::Cancelled,
        }));
        assert!(!projection.accept(&report("task", 3)));
    }

    #[test]
    fn phases_require_active_identity_and_monotonic_decision_stage() {
        let mut projection = Projection::default();
        let phase = |task: &str, turn: &str, decision, phase| StreamEvent::TaskPhaseChanged {
            task_id: task.into(),
            turn_id: turn.into(),
            decision,
            phase,
        };
        assert!(!projection.accept(&phase("task", "turn", 1, TaskPhase::SelectingAction)));
        assert!(projection.accept(&StreamEvent::TurnStarted {
            task_id: "task".into(),
            turn_id: "turn".into(),
        }));
        assert!(!projection.accept(&phase("other", "turn", 1, TaskPhase::SelectingAction)));
        assert!(!projection.accept(&phase("task", "other", 1, TaskPhase::SelectingAction)));
        assert!(projection.accept(&phase("task", "turn", 1, TaskPhase::SelectingAction)));
        assert!(projection.accept(&phase("task", "turn", 1, TaskPhase::ContextCompacted)));
        let selected = TaskPhase::ActionSelected {
            operation: "search_text".into(),
        };
        assert_eq!(phase_label(&selected), "Preparing search");
        assert!(projection.accept(&phase("task", "turn", 1, selected.clone())));
        assert!(!projection.accept(&phase("task", "turn", 1, selected)));
        assert!(!projection.accept(&phase("task", "turn", 1, TaskPhase::SelectingAction)));
        assert!(projection.accept(&phase("task", "turn", 2, TaskPhase::SelectingAction)));
        assert!(projection.accept(&StreamEvent::TaskOutcome {
            task_id: "task".into(),
            turn_id: "turn".into(),
            outcome: TaskInvocationOutcome::Cancelled,
        }));
        assert!(!projection.accept(&phase("task", "turn", 3, TaskPhase::SelectingAction)));
    }

    #[test]
    fn incomplete_delivery_can_reconcile_only_the_host_result() {
        let reply = rejentt::cli::TuiFinalMessage {
            session_id: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
            task_id: "00000000-0000-4000-8000-000000000002".parse().unwrap(),
            turn_id: "00000000-0000-4000-8000-000000000003".parse().unwrap(),
            text: "canonical answer".into(),
            truncated: false,
        };
        let mut result = TuiMessageTurn {
            exit_code: 0,
            final_message: Some(reply.clone()),
            event_delivery_error: None,
        };
        let mut projection = Projection::default();
        assert_eq!(terminal_outcome(&projection, &result), None);
        assert!(!reply_matches(&projection, &reply, false));
        result.event_delivery_error = Some(io::ErrorKind::BrokenPipe.into());
        assert_eq!(
            terminal_outcome(&projection, &result),
            Some(TaskInvocationOutcome::Succeeded)
        );
        assert!(reply_matches(&projection, &reply, true));
        projection.task = Some("foreign task".into());
        assert!(!reply_matches(&projection, &reply, true));
        projection.task = Some(reply.task_id.to_string());
        projection.terminal = Some(("foreign turn".into(), TaskInvocationOutcome::Cancelled));
        assert!(!reply_matches(&projection, &reply, true));
        assert_eq!(
            terminal_outcome(&projection, &result),
            Some(TaskInvocationOutcome::Cancelled)
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn queued_draft_is_visible_and_recovery_preserves_newer_draft() {
        let app = opentui::testing::TestApp::new(80, 24);
        let path = std::env::current_dir().unwrap();
        let shell = Shell::mount(&app, &path, None);
        let route = SessionModelRoute {
            provider: "ollama".into(),
            model: "fixture".into(),
        };
        let host = Host {
            workspace: LocalReadWorkspace::capture(&path).unwrap(),
            route: Some(route.clone()),
            follow_ups: SessionFollowUpQueue::default(),
        };
        let chat = Chat::install(&app, shell, host);
        let (_send, rx) = mpsc::channel();
        let mut state = chat.borrow_mut();
        state.running = Some(Running {
            route,
            rx,
            cancellation: LocalReadCancellation::default(),
            worker: thread::spawn(|| {}),
            activity: Text::new(&app, ""),
            submitted: None,
            projection: Projection::default(),
        });
        state.shell.draft.set_text("queued draft");
        state.queue_draft(&app);
        assert_eq!(state.shell.draft.text(), "");
        assert!(state
            .shell
            .follow_up
            .text()
            .contains("Queued next request: queued draft"));
        state.shell.draft.set_text("newer draft");
        state.cancel(&app);
        state.recover_follow_up(&app);
        assert_eq!(state.shell.draft.text(), "newer draft");
        assert!(state.shell.follow_up.text().contains("Held request"));
        state.shell.draft.set_text("");
        state.recover_follow_up(&app);
        assert_eq!(state.shell.draft.text(), "queued draft");
        assert_eq!(state.shell.follow_up.text(), "");
    }

    #[test]
    fn stalled_worker_does_not_block_terminal_exit() {
        let (release, blocked) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel::<()>();
        let worker = thread::spawn(move || {
            let _ = blocked.recv();
            let _ = done.send(());
        });
        let start = Instant::now();
        finish_worker_on_exit(worker);
        assert!(start.elapsed() < Duration::from_secs(2));
        release.send(()).unwrap();
        finished.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn terminal_text_is_filtered_without_changing_normal_unicode() {
        assert_eq!(safe_text("ภาษาไทย\nok"), "ภาษาไทย\nok");
        assert_eq!(safe_text("bad\x1b[0m\u{202e}"), "bad[0m");
    }
}
