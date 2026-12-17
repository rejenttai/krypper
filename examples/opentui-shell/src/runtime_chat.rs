//! Opt-in local chat pilot. All task effects stay in the existing authorized
//! host; the UI receives its typed metadata and correlated canonical answer.
//! This is not multi-turn model memory, raw provider preview or a second loop.

use crate::motion::title::{TitleMode, TitleStatus};
use crate::queued_input::QueuedInput;
use crate::{streaming_presentation::AssistantMessage, Shell};
use opentui::prelude::*;
use rejentt::cli::{
    run_tui_session_streaming_message_events, session_model_default, LocalReadCancellation,
    LocalReadWorkspace, TuiMessageTurn,
};
use rejentt::frontend::session_model::{SessionModelDefault, SessionModelRoute};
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
const TICK: Duration = crate::motion::scheduler::FRAME_INTERVAL;
const MAX_INVOCATIONS: usize = 32;
const MAX_REPLY_BYTES: usize = 16 * 1024;
const SHUTDOWN_GRACE: Duration = Duration::from_millis(250);

pub(crate) struct Host {
    workspace: LocalReadWorkspace,
    route: Option<SessionModelRoute>,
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
        })
    }
}

enum Update {
    Event(StreamEnvelope),
    Finished(io::Result<TuiMessageTurn>),
}

struct Running {
    rx: Receiver<Update>,
    cancellation: LocalReadCancellation,
    worker: JoinHandle<()>,
    activity: Option<Text>,
    pending_finish: Option<io::Result<TuiMessageTurn>>,
    submitted: Option<String>,
    projection: Projection,
    assistant: Option<AssistantMessage>,
    assistant_visible: bool,
    assistant_blocked: bool,
    assistant_decision: Option<u64>,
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
    last_activity_position: Option<u64>,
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
            StreamEvent::AssistantTextDelta {
                task_id,
                turn_id,
                decision,
                text,
            } => {
                self.task.as_ref() == Some(task_id)
                    && self.turn.as_ref() == Some(turn_id)
                    && self
                        .progress
                        .is_some_and(|(active, stage)| active == *decision && stage < 2)
                    && !text.is_empty()
            }
            StreamEvent::TaskActivityRecorded {
                task_id,
                turn_id,
                activity_position,
                kind,
                ..
            } if self.task.as_ref() == Some(task_id)
                && self.turn.as_ref() == Some(turn_id)
                && self
                    .last_activity_position
                    .is_none_or(|prior| *activity_position > prior) =>
            {
                self.last_activity_position = Some(*activity_position);
                self.activity_count = self.activity_count.saturating_add(1);
                self.last_activity = activity_label(kind.clone());
                true
            }
            StreamEvent::TaskOutcome {
                task_id,
                turn_id,
                outcome,
            } if self.task.as_ref() == Some(task_id) && self.turn.as_ref() == Some(turn_id) => {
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
    title: TitleStatus,
    queued: Option<QueuedInput>,
    queue_ready: bool,
    queue_armed: bool,
    invocations: usize,
}

impl Chat {
    pub(crate) fn install(app: &App, shell: Shell, host: Host) -> Rc<RefCell<Self>> {
        let state = Rc::new(RefCell::new(Self {
            shell,
            host,
            running: None,
            timer: None,
            title: TitleStatus::new(app),
            queued: None,
            queue_ready: false,
            queue_armed: false,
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
            } else if key.matches("alt+up") && keys.borrow().queued.is_some() {
                cx.prevent_default();
                cx.stop_propagation();
                keys.borrow_mut().restore_queued(cx.app());
            } else if key.matches("ctrl+c") {
                cx.prevent_default();
                cx.stop_propagation();
                let mut chat = keys.borrow_mut();
                chat.cancel(cx.app());
                chat.title.set(cx.app(), TitleMode::Idle);
                cx.app().quit();
            } else if key.matches("esc")
                && (keys.borrow().running.is_some() || keys.borrow().queue_ready)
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

    fn show_queue(&self, app: &App) {
        self.shell
            .queued
            .set_text(self.queued.as_ref().map_or_else(String::new, |queued| {
                let preview: String = queued.goal.chars().take(80).collect();
                let preview = preview.replace(['\n', '\t'], " ");
                let status = if self.queue_armed || self.queue_ready {
                    "Queued next request"
                } else {
                    "Held request"
                };
                format!("↳ {status}: {preview} · Alt+Up to edit")
            }));
        self.shell.resize(app.size().0, app.size().1);
    }

    fn queue_draft(&mut self, app: &App) {
        if self.queued.is_some() || self.invocations >= MAX_INVOCATIONS {
            self.shell.footer.set_text("Queue full · draft retained");
            return;
        }
        let Some(route) = self.host.route.clone() else {
            return;
        };
        let goal = self.shell.draft.text();
        if goal.trim_start().starts_with('/') {
            self.shell
                .footer
                .set_text("Command retained · finish current task first");
            return;
        }
        if goal.trim().is_empty() || goal.len() > 4096 || safe_text(&goal) != goal {
            self.shell
                .footer
                .set_text("Enter a nonempty, bounded message");
            return;
        }
        self.queued = Some(QueuedInput { goal, route });
        self.queue_ready = false;
        self.queue_armed = true;
        self.shell.draft.set_text("");
        self.show_queue(app);
    }

    fn restore_queued(&mut self, app: &App) {
        if !self.shell.draft.text().is_empty() {
            self.shell
                .footer
                .set_text("Clear or submit current draft before editing queue");
            return;
        }
        if let Some(queued) = self.queued.take() {
            self.queue_ready = false;
            self.queue_armed = false;
            self.shell.draft.set_text(&queued.goal);
            self.shell.draft.focus();
            self.show_queue(app);
            self.shell
                .footer
                .set_text("Queued request restored to draft");
        }
    }

    fn dispatch_queued(state: &Rc<RefCell<Self>>, app: &App) {
        let goal = {
            let mut chat = state.borrow_mut();
            if chat.running.is_some() || !chat.queue_ready {
                return;
            }
            chat.queue_ready = false;
            let Some(queued) = chat.queued.as_ref() else {
                return;
            };
            if !queued.matches_route(chat.host.route.as_ref()) {
                chat.shell
                    .footer
                    .set_text("Model changed · Alt+Up to review queued request");
                return;
            }
            queued.goal.clone()
        };
        if Self::start(state, app, goal, false) {
            let mut chat = state.borrow_mut();
            chat.queued.take();
            chat.show_queue(app);
        }
    }

    fn submit(state: &Rc<RefCell<Self>>, app: &App) {
        let goal = state.borrow().shell.draft.text();
        if state.borrow().running.is_some() {
            // Queue is the supported default until the host provides an
            // authoritative in-flight steering contract.
            state.borrow_mut().queue_draft(app);
            return;
        }
        Self::start(state, app, goal, true);
    }

    fn start(state: &Rc<RefCell<Self>>, app: &App, goal: String, clear_draft: bool) -> bool {
        let mut chat = state.borrow_mut();
        if chat.running.is_some() {
            // Only explicit Tab queues a separate invocation. The native
            // read-only host does not offer in-flight steering.
            chat.shell
                .footer
                .set_text("Task active · Enter or Tab to queue · Esc to interrupt");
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
        let worker = thread::Builder::new()
            .name("opentui-host".into())
            .spawn(move || {
                let result = run_tui_session_streaming_message_events(
                    &workspace,
                    &route,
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
        if clear_draft {
            chat.shell.draft.set_text("");
        }
        chat.title.set(app, TitleMode::Working);
        chat.shell.footer.set_text("Starting task…");
        chat.shell.status.start_loading(app);
        chat.shell.resize(app.size().0, app.size().1);
        chat.running = Some(Running {
            rx,
            cancellation,
            worker,
            activity: None,
            pending_finish: None,
            submitted: Some(goal),
            projection: Projection::default(),
            assistant: None,
            assistant_visible: false,
            assistant_blocked: false,
            assistant_decision: None,
        });
        let tick = state.clone();
        chat.timer = Some(app.set_interval(TICK, move |cx| {
            tick.borrow_mut().drain(cx.app());
            Self::dispatch_queued(&tick, cx.app());
        }));
        true
    }

    fn cancel(&mut self, app: &App) {
        // Withdrawal of a pending request is independent of whether the
        // preceding invocation is still cancellable.
        let held = self.queue_ready || self.queue_armed;
        self.queue_ready = false;
        self.queue_armed = false;
        if held {
            self.show_queue(app);
            self.shell.footer.set_text("Queue held · Alt+Up to edit");
        }
        if let Some(running) = &self.running {
            if running.projection.terminal.is_some() || running.pending_finish.is_some() {
                return;
            }
            running.cancellation.request();
            self.shell.status.start(app);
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
            if running.pending_finish.is_some() {
                break;
            }
            match running.rx.try_recv() {
                Ok(Update::Event(envelope)) => {
                    if !running.projection.accept(&envelope.event) {
                        continue;
                    }
                    match envelope.event {
                        StreamEvent::TurnStarted { .. } => {
                            if let Some(mut prior) = running.assistant.take() {
                                let _ = prior.interrupt();
                            }
                            running.activity = None;
                            running.projection.activity_count = 0;
                            running.assistant_visible = false;
                            running.assistant_blocked = false;
                            running.assistant_decision = None;
                            running.submitted.take();
                            self.shell.status.start(app);
                            if running.cancellation.requested() {
                                self.shell.status.update(app, "Cancelling", false);
                            } else {
                                self.shell.footer.set_text("Usage unavailable");
                            }
                            self.shell.resize(app.size().0, app.size().1);
                        }
                        StreamEvent::TaskPhaseChanged {
                            phase, decision, ..
                        } => {
                            if running.cancellation.requested() {
                                continue;
                            }
                            // A subsequent decision is not a continuation of an
                            // earlier completion preview. Preserve its prefix as
                            // interrupted history, not as the canonical reply.
                            if matches!(&phase, TaskPhase::SelectingAction)
                                && running
                                    .assistant_decision
                                    .is_some_and(|prior| prior < decision)
                            {
                                if let Some(mut prior) = running.assistant.take() {
                                    let _ = prior.interrupt();
                                }
                                running.activity = None;
                                running.projection.activity_count = 0;
                                running.assistant_decision = None;
                                running.assistant_visible = false;
                                running.assistant_blocked = false;
                                self.shell.status.start(app);
                                self.shell.resize(app.size().0, app.size().1);
                            }
                            if !running.assistant_visible {
                                self.shell.status.update(app, phase_label(&phase), true);
                            }
                        }
                        StreamEvent::AssistantTextDelta { text, decision, .. } => {
                            if running.cancellation.requested() || running.assistant_blocked {
                                continue;
                            }
                            if text.len() > MAX_REPLY_BYTES
                                || safe_text(&text) != text
                                || running
                                    .assistant_decision
                                    .is_some_and(|prior| prior != decision)
                            {
                                // Preserve only the contiguous accepted prefix; an
                                // authoritative final reply may still replace it.
                                running.assistant_blocked = true;
                                continue;
                            }
                            running.assistant_decision = Some(decision);
                            if running.assistant.is_none() {
                                // Freeze the preceding activity group before
                                // mounting the next chronological answer.
                                running.activity = None;
                                running.projection.activity_count = 0;
                            }
                            let message = running.assistant.get_or_insert_with(|| {
                                AssistantMessage::mount(
                                    app,
                                    &self.shell.transcript,
                                    MAX_REPLY_BYTES,
                                )
                            });
                            // The 16-KiB total limit is below the 32-KiB paint queue.
                            // The sync_channel provides bounded host backpressure.
                            running.assistant_blocked = message.append(&text).is_err();
                        }
                        StreamEvent::TaskActivityRecorded { .. } => {
                            let activity = running.activity.get_or_insert_with(|| {
                                let row = Text::new(app, "")
                                    .fg(app.theme().muted)
                                    .wrap(WrapMode::Word)
                                    .shrink(0.0);
                                self.shell.transcript.add(&row);
                                row
                            });
                            activity.set_text(format!(
                                "• {} activities · {}",
                                running.projection.activity_count, running.projection.last_activity
                            ));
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
                    // Keep an already accepted burst on the same native
                    // pacing path instead of jumping immediately to the final
                    // response when the transport finishes in one UI tick.
                    running.pending_finish = Some(result);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.finish(app, None);
                    return;
                }
            }
        }
        if let Some(running) = self.running.as_mut() {
            if let Some(message) = running.assistant.as_mut() {
                if message.has_pending()
                    && message.paint_tick() == Ok(true)
                    && !running.assistant_visible
                {
                    running.assistant_visible = true;
                    if !running.cancellation.requested() {
                        // Keep the indicator until transcript output actually paints.
                        self.shell.status.stop(app);
                        self.shell.resize(app.size().0, app.size().1);
                    }
                }
            }
        }
        let finished = self.running.as_mut().and_then(|running| {
            if running.assistant_blocked
                || running
                    .assistant
                    .as_ref()
                    .is_none_or(|message| !message.has_pending())
            {
                running.pending_finish.take()
            } else {
                None
            }
        });
        if let Some(result) = finished {
            self.finish(app, Some(result));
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
        let mut assistant = running.assistant;
        let projection = running.projection;
        let submitted = running.submitted;
        drop(running.rx);
        let joined = running.worker.join().is_ok();
        let mut label = "Task result unavailable";
        let mut delivery_incomplete = false;
        let mut confirmed_reply = false;
        let mut paused = false;
        if let (true, Some(Ok(result))) = (joined, result) {
            delivery_incomplete = result.event_delivery_error.is_some();
            let outcome = terminal_outcome(&projection, &result);
            match (outcome, result.exit_code) {
                (Some(TaskInvocationOutcome::Succeeded), 0) => {
                    if let Some(reply) = result.final_message.filter(|reply| {
                        reply_matches(&projection, reply, delivery_incomplete)
                            && !reply.text.trim().is_empty()
                    }) {
                        if projection.turn.as_deref() != Some(reply.turn_id.to_string().as_str()) {
                            if let Some(mut prior) = assistant.take() {
                                let _ = prior.interrupt();
                            }
                        }
                        let message = assistant.get_or_insert_with(|| {
                            AssistantMessage::mount(app, &self.shell.transcript, MAX_REPLY_BYTES)
                        });
                        label = if message.complete(&reply.text).is_ok() {
                            assistant.take();
                            confirmed_reply = true;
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
                (Some(TaskInvocationOutcome::Paused), 0) => {
                    paused = true;
                    label = "Paused";
                }
                (Some(TaskInvocationOutcome::Failed), _) => label = "Failed",
                _ => {}
            }
        }
        if let Some(mut partial) = assistant {
            let _ = partial.interrupt();
        }
        // A missing start is not proof of setup failure if event delivery
        // itself failed. Do not suggest replaying an already executed goal.
        if joined && !delivery_incomplete && projection.task.is_none() {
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
        self.queue_ready =
            self.queue_armed && confirmed_reply && !cancelled && !delivery_incomplete;
        self.queue_armed = false;
        self.show_queue(app);
        if self.queued.is_some() && !self.queue_ready {
            summary.push_str(" · Queue held · Alt+Up to edit");
        }
        self.title.set(
            app,
            if paused {
                TitleMode::Paused
            } else {
                TitleMode::Idle
            },
        );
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
    fn assistant_deltas_require_active_turn_and_decision() {
        let mut p = Projection::default();
        let delta = |turn: &str, decision, text: &str| StreamEvent::AssistantTextDelta {
            task_id: "task".into(),
            turn_id: turn.into(),
            decision,
            text: text.into(),
        };
        assert!(!p.accept(&delta("turn", 1, "before")));
        assert!(p.accept(&StreamEvent::TurnStarted {
            task_id: "task".into(),
            turn_id: "turn".into(),
        }));
        assert!(!p.accept(&delta("turn", 1, "before decision")));
        assert!(p.accept(&StreamEvent::TaskPhaseChanged {
            task_id: "task".into(),
            turn_id: "turn".into(),
            decision: 1,
            phase: TaskPhase::SelectingAction,
        }));
        assert!(!p.accept(&delta("other", 1, "wrong turn")));
        assert!(!p.accept(&delta("turn", 2, "wrong decision")));
        assert!(p.accept(&delta("turn", 1, "one")));
        assert!(p.accept(&delta("turn", 1, "two")));
        assert!(p.accept(&StreamEvent::TaskOutcome {
            task_id: "task".into(),
            turn_id: "turn".into(),
            outcome: TaskInvocationOutcome::Cancelled,
        }));
        assert!(!p.accept(&delta("turn", 1, "late")));
    }

    #[test]
    fn stale_turn_outcome_cannot_end_current_answer_stream() {
        let mut projection = Projection::default();
        for turn_id in ["prior", "current"] {
            assert!(projection.accept(&StreamEvent::TurnStarted {
                task_id: "task".into(),
                turn_id: turn_id.into(),
            }));
        }
        let outcome = |turn_id: &str| StreamEvent::TaskOutcome {
            task_id: "task".into(),
            turn_id: turn_id.into(),
            outcome: TaskInvocationOutcome::Succeeded,
        };
        assert!(!projection.accept(&outcome("prior")));
        assert!(projection.terminal.is_none());
        assert!(projection.accept(&StreamEvent::TaskPhaseChanged {
            task_id: "task".into(),
            turn_id: "current".into(),
            decision: 1,
            phase: TaskPhase::SelectingAction,
        }));
        assert!(projection.accept(&StreamEvent::AssistantTextDelta {
            task_id: "task".into(),
            turn_id: "current".into(),
            decision: 1,
            text: "answer".into(),
        }));
        assert!(projection.accept(&outcome("current")));
    }

    #[test]
    fn activity_projection_rejects_replayed_and_foreign_turn_results() {
        let mut projection = Projection::default();
        let activity = |turn: &str, position| StreamEvent::TaskActivityRecorded {
            task_id: "task".into(),
            turn_id: turn.into(),
            activity_position: position,
            kind: TaskActivityKind::FileRead,
            tool_call_id: None,
        };
        assert!(projection.accept(&StreamEvent::TurnStarted {
            task_id: "task".into(),
            turn_id: "first".into(),
        }));
        assert!(projection.accept(&activity("first", 1)));
        assert!(!projection.accept(&activity("first", 1)));
        assert!(!projection.accept(&activity("foreign", 2)));
        assert_eq!(projection.activity_count, 1);
        assert!(projection.accept(&StreamEvent::TurnStarted {
            task_id: "task".into(),
            turn_id: "next".into(),
        }));
        assert!(!projection.accept(&activity("first", 2)));
        assert!(projection.accept(&activity("next", 2)));
    }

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
            turn_id: "next".into(),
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
