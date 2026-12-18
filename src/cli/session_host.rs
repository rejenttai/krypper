//! Renderer-independent session host over the existing runtime and task runner.
//! Legacy TUI-named entry points are compatibility shims, not UI policy.

pub use ChatMessageTurn as TuiChatMessageTurn;
pub use FinalMessage as TuiFinalMessage;
pub use MessageTurn as TuiMessageTurn;
pub use SessionTurn as TuiSessionTurn;

use crate::task_lifecycle::TaskSession;
use crate::tools::{capture_workspace_root_at, WorkspaceRoot};
use crate::{prepare_text_input, InputError, InputPart};
use std::io::{self, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A workspace captured before terminal takeover. Reads cannot silently bind
/// to a replacement directory or to a changed symlink target.
#[derive(Clone)]
pub struct LocalReadWorkspace(Arc<WorkspaceRoot>);

impl LocalReadWorkspace {
    pub fn capture(path: &Path) -> io::Result<Self> {
        if !cfg!(any(target_os = "linux", target_os = "macos")) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "local frontend tasks require a supported workspace backend",
            ));
        }
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected an absolute workspace",
            ));
        }
        capture_workspace_root_at(path)
            .map(|root| Self(Arc::new(root)))
            .map_err(|_| io::Error::other("could not capture selected workspace"))
    }

    pub fn validate_path(path: &str) -> io::Result<()> {
        if path.is_empty()
            || path.len() > 4096
            || path.chars().any(char::is_control)
            || !Path::new(path)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a bounded relative file path",
            ));
        }
        Ok(())
    }
}

/// A cancellation request scoped to exactly one local read invocation.
///
/// A request does not mean the task finished, and cannot interrupt an OS read
/// already blocked in the filesystem. Observe the host's terminal event.
#[derive(Clone, Default)]
pub struct LocalReadCancellation(Arc<Mutex<CancellationRequest>>);

#[derive(Default)]
struct CancellationRequest {
    requested: bool,
    task_flag: Option<Arc<AtomicBool>>,
}

impl LocalReadCancellation {
    pub fn request(&self) {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.requested = true;
        if let Some(flag) = &state.task_flag {
            flag.store(true, Ordering::SeqCst);
        }
    }

    pub fn requested(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .requested
    }

    /// Whether the host bound a prepared task to this invocation. Check after
    /// the host returns to distinguish rejected admission from lost UI events.
    pub fn task_was_bound(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .task_flag
            .is_some()
    }

    fn bind(&self, flag: Arc<AtomicBool>) -> io::Result<()> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.task_flag.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "local read control has already been bound",
            ));
        }
        if state.requested {
            flag.store(true, Ordering::SeqCst);
        }
        state.task_flag = Some(flag);
        Ok(())
    }
}

/// Run one caller-directed workspace read through the regular task host.
///
/// The frontend supplies only a UTF-8 relative path and a captured workspace.
/// Output is the existing metadata-only JSONL history and terminal outcome,
/// never the file text or the human CLI report. A nonzero return is not a
/// success, and setup errors may return without a terminal event. No provider,
/// saved configuration, checkpoint, or extra action is selected by this API.
pub fn run_tui_local_read(
    workspace: &LocalReadWorkspace,
    relative_path: &str,
    events: &mut dyn Write,
) -> io::Result<i32> {
    run_tui_local_read_cancellable(
        workspace,
        relative_path,
        events,
        &LocalReadCancellation::default(),
    )
}

/// Run the bounded read with a fresh control; never reuse a control for a later
/// invocation. The existing task host decides whether cancellation was observed.
pub fn run_tui_local_read_cancellable(
    workspace: &LocalReadWorkspace,
    relative_path: &str,
    events: &mut dyn Write,
    cancellation: &LocalReadCancellation,
) -> io::Result<i32> {
    LocalReadWorkspace::validate_path(relative_path)?;
    // Encode the single path as data in the existing CLI action grammar.
    // Never interpret a frontend-supplied line as an action or a shell command.
    let path = serde_json::to_string(relative_path).map_err(io::Error::other)?;
    let input = format!("read {path}\ncomplete\n");
    let args = [
        "--goal".into(),
        "Read a workspace file".into(),
        "--max-actions".into(),
        "2".into(),
        "--no-config".into(),
        "--permission-mode".into(),
        "ask".into(),
        "--json".into(),
        "--task-outcome-events".into(),
        "--task-history-events".into(),
    ];
    let session = TaskSession::with_workspace_root(Arc::clone(&workspace.0));
    super::task::run_pinned_local_task(
        &args,
        &mut input.as_bytes(),
        events,
        session,
        &|flag| cancellation.bind(flag),
        false,
    )
}

/// Run one explicitly selected local Ollama task through the pinned host.
/// This supports registered workspace reads only. It cannot request a new
/// grant, select another endpoint, load saved settings or read terminal input.
/// Automatic project guidance is disabled; file content requires an explicit read.
/// This adapter does not authenticate the process serving the local endpoint.
/// Callers must independently trust that endpoint and use a disposable workspace:
/// a permitted read can send its contents to the service. The event sink receives metadata,
/// not raw provider replies or workspace contents.
pub fn run_tui_local_model_read_only(
    workspace: &LocalReadWorkspace,
    model: &str,
    goal: &str,
    events: &mut dyn Write,
    cancellation: &LocalReadCancellation,
) -> io::Result<i32> {
    validate_tui_local_model_name(model)?;
    validate_model_goal(goal).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a bounded local model goal",
        )
    })?;
    let args = [
        "--no-config",
        "--permission-mode",
        "ask",
        "--provider",
        "ollama",
        "--model",
        model,
        "--goal",
        goal,
        "--max-actions",
        "2",
        "--json",
        "--task-start-event",
        "--task-history-events",
        "--task-outcome-events",
    ]
    .map(std::ffi::OsString::from);
    let session = TaskSession::with_workspace_root(Arc::clone(&workspace.0));
    super::task::run_pinned_local_task(
        &args,
        &mut io::empty(),
        events,
        session,
        &|flag| cancellation.bind(flag),
        true,
    )
}

/// An actual task outcome and optional final reply, separate from JSONL history.
pub struct SessionTurn {
    pub exit_code: i32,
    pub final_answer: Option<String>,
}

/// The single final assistant reply of this host invocation, correlated to
/// the actual TaskSession and turn. This is not a provider decision preview.
/// The tuple (session_id, task_id, turn_id) identifies this final reply only;
/// multiple assistant items within a turn require a separate item identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinalMessage {
    pub session_id: uuid::Uuid,
    pub task_id: uuid::Uuid,
    pub turn_id: uuid::Uuid,
    pub text: String,
    /// True when the cleaned reply exceeded the legacy 4096-character limit.
    pub truncated: bool,
}

pub struct MessageTurn {
    pub exit_code: i32,
    pub final_message: Option<FinalMessage>,
    /// An incomplete presentation stream does not invalidate this host result.
    /// Never replay task effects to recover an undelivered notification.
    pub event_delivery_error: Option<io::Error>,
}

/// Run one normal composer submission with an explicit session route and
/// the existing task host. The caller must have explicitly submitted `goal`.
/// Existing user authentication is available only to the task host; this API
/// does not write model defaults or enable permission prompts or shell tools.
pub fn run_tui_session_turn(
    workspace: &LocalReadWorkspace,
    route: &crate::frontend::session_model::SessionModelRoute,
    goal: &str,
    events: &mut dyn Write,
    cancellation: &LocalReadCancellation,
) -> io::Result<SessionTurn> {
    let turn = run_session_message_turn(
        workspace,
        route,
        &[InputPart::Text(goal)],
        events,
        cancellation,
        false,
        true,
    )?;
    Ok(SessionTurn {
        exit_code: turn.exit_code,
        final_answer: turn.final_message.map(|message| message.text),
    })
}

/// Same authorized host path as the legacy session turn, but preserves the
/// final answer identity for a renderer to reconcile with the actual turn.
/// The JSONL sink stays metadata-only, with final usage when supported.
/// No raw provider deltas are forwarded. Unsupported usage remains unknown.
/// This explicitly opted-in stream includes phase events: consumers must use
/// the matching frontend contract, not forward it to older version-1 readers.
/// The legacy session API retains its original event vocabulary.
pub fn run_tui_session_message_turn(
    workspace: &LocalReadWorkspace,
    route: &crate::frontend::session_model::SessionModelRoute,
    goal: &str,
    events: &mut dyn Write,
    cancellation: &LocalReadCancellation,
) -> io::Result<MessageTurn> {
    run_session_message_turn(
        workspace,
        route,
        &[InputPart::Text(goal)],
        events,
        cancellation,
        true,
        true,
    )
}

/// Typed delivery of the same bounded metadata envelopes as the JSONL host.
/// The callback executes synchronously on the task worker. Consumers should
/// use bounded backpressure and return an error when disconnected.
/// Final assistant content is still returned separately, not fabricated deltas.
pub fn run_tui_session_message_events(
    workspace: &LocalReadWorkspace,
    route: &crate::frontend::session_model::SessionModelRoute,
    goal: &str,
    cancellation: &LocalReadCancellation,
    deliver: &mut dyn FnMut(crate::streaming::StreamEnvelope) -> io::Result<()>,
) -> io::Result<MessageTurn> {
    let mut sink = FrontendFrameSink::new(deliver);
    run_tui_session_message_turn(workspace, route, goal, &mut sink, cancellation)
}

/// Work mode selected by the user, independent of Permissions. The selection
/// is copied once when a turn is admitted and cannot change mid-dispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TuiWorkMode {
    Build,
    Plan,
}

impl TuiWorkMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Plan => "Plan",
        }
    }
}

/// Runtime-owned mode selection for a single native chat session. This does
/// not save preferences or affect other CLI/frontend invocations.
pub struct TuiWorkModeState(TuiWorkMode);

impl TuiWorkModeState {
    pub fn new() -> Self {
        Self(TuiWorkMode::Plan)
    }

    pub fn selected(&self) -> TuiWorkMode {
        self.0
    }

    /// Only the embedding that actually supplies per-action approvals may
    /// make Build available.
    pub fn select(
        &mut self,
        mode: TuiWorkMode,
        supports_build_approvals: bool,
    ) -> io::Result<TuiWorkMode> {
        if mode == TuiWorkMode::Build && !supports_build_approvals {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Build requires workspace approval support",
            ));
        }
        self.0 = mode;
        Ok(self.0)
    }
}

impl Default for TuiWorkModeState {
    fn default() -> Self {
        Self::new()
    }
}

/// Decision for one exact registered workspace mutation. Errors deny the
/// action and surface an unavailable frontend. No process requests are routed.
pub type TuiBuildApproval<'a> = crate::harness::execution::PermissionPrompt<'a>;

pub fn run_tui_work_mode_message_events(
    workspace: &LocalReadWorkspace,
    route: &crate::frontend::session_model::SessionModelRoute,
    goal: &str,
    mode: TuiWorkMode,
    cancellation: &LocalReadCancellation,
    approval: Option<&mut TuiBuildApproval<'_>>,
    deliver: &mut dyn FnMut(crate::streaming::StreamEnvelope) -> io::Result<()>,
) -> io::Result<TuiMessageTurn> {
    run_tui_work_mode_message_events_internal(
        workspace,
        route,
        goal,
        mode,
        None,
        cancellation,
        approval,
        deliver,
    )
}

#[cfg(feature = "tui")]
#[allow(clippy::too_many_arguments)]
pub fn run_tui_work_mode_message_events_with_reasoning(
    workspace: &LocalReadWorkspace,
    route: &crate::frontend::session_model::SessionModelRoute,
    goal: &str,
    mode: TuiWorkMode,
    reasoning: super::TuiReasoningTurn,
    cancellation: &LocalReadCancellation,
    approval: Option<&mut TuiBuildApproval<'_>>,
    deliver: &mut dyn FnMut(crate::streaming::StreamEnvelope) -> io::Result<()>,
) -> io::Result<TuiMessageTurn> {
    run_tui_work_mode_message_events_internal(
        workspace,
        route,
        goal,
        mode,
        reasoning.value_for(route)?,
        cancellation,
        approval,
        deliver,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_tui_work_mode_message_events_internal(
    workspace: &LocalReadWorkspace,
    route: &crate::frontend::session_model::SessionModelRoute,
    goal: &str,
    mode: TuiWorkMode,
    reasoning: Option<bool>,
    cancellation: &LocalReadCancellation,
    approval: Option<&mut TuiBuildApproval<'_>>,
    deliver: &mut dyn FnMut(crate::streaming::StreamEnvelope) -> io::Result<()>,
) -> io::Result<TuiMessageTurn> {
    let mut sink = FrontendFrameSink::new(deliver);
    let input = [InputPart::Text(goal)];
    let approval = match (mode, approval) {
        (TuiWorkMode::Build, Some(approval)) => Some(approval),
        (TuiWorkMode::Plan, _) => None,
        (TuiWorkMode::Build, None) => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Build requires workspace approval support",
            ))
        }
    };
    run_session_message_turn_with_mode(
        workspace,
        route,
        &input,
        &mut sink,
        cancellation,
        true,
        true,
        Some(mode),
        reasoning,
        approval,
    )
}

/// The authoritative turn result and a separate checkpoint write outcome.
pub struct ChatMessageTurn {
    pub turn: MessageTurn,
    pub save_error: Option<io::Error>,
    pub context: super::ChatContextReport,
    pub title_job: Option<super::ThreadTitleJob>,
    pub title_error: Option<io::Error>,
}

/// Execute a submission through the existing task host while borrowing the
/// chat's TaskSession. No new TaskSession is created here. The read-only
/// permission boundary and existing per-invocation cancellation are retained.
///
/// Previous completed user messages and canonical final replies are projected
/// into the model goal under a conservative catalog-derived history budget.
/// When the estimated budget is exceeded, a tool-free semantic summary is
/// prepared using the authorized connection. This is not provider-native replay.
pub fn run_chat_session_message_events(
    chat: &mut super::ChatSession,
    route: &crate::frontend::session_model::SessionModelRoute,
    goal: &str,
    cancellation: &LocalReadCancellation,
    deliver: &mut dyn FnMut(crate::streaming::StreamEnvelope) -> io::Result<()>,
) -> io::Result<ChatMessageTurn> {
    use crate::brain::ModelProvider;

    let provider = ModelProvider::parse(&route.provider).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a built-in session provider",
        )
    })?;
    crate::brain::validate_model_name_for_provider(&route.model, provider)
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
    if !crate::catalog_data::builtin_text_tool_session_supported(&route.provider, &route.model)
        .map_err(io::Error::other)?
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            InputError::IncompatibleTextToolModel,
        ));
    }
    validate_model_goal(goal)?;
    let first_submission = !chat.has_first_submission();
    let previous_count = chat.session().list_tasks().len();
    let context_report = std::cell::RefCell::new(None);
    let args = session_turn_arguments(route, goal);
    let admitted = std::cell::Cell::new(false);
    let prepared = std::cell::RefCell::new(None);
    let title = std::cell::RefCell::new(None);
    let mut deliver_admission = |frame: crate::streaming::StreamEnvelope| {
        let starting = matches!(
            frame.event,
            crate::streaming::StreamEvent::TurnStarted { .. }
        );
        if starting && !admitted.get() && cancellation.requested() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "chat admission cancelled",
            ));
        }
        deliver(frame)?;
        if starting && !admitted.replace(true) && !cancellation.requested() {
            *title.borrow_mut() = prepared.borrow_mut().take().map(
                |request: io::Result<super::thread_title::PreparedTitle>| {
                    request.and_then(super::thread_title::PreparedTitle::start)
                },
            );
        }
        Ok(())
    };
    let mut sink = FrontendFrameSink::new(&mut deliver_admission);
    let answer = std::cell::RefCell::new(None);
    let execution = super::task::run_pinned_frontend_task_in_chat(
        &args,
        &mut sink,
        super::task::RetainedChat {
            chat,
            route,
            cancelled: &|| cancellation.requested(),
            report: &context_report,
            on_admission: &|admitted, source| {
                if first_submission && !cancellation.requested() {
                    *prepared.borrow_mut() = Some(super::thread_title::PreparedTitle::prepare(
                        admitted, source,
                    ));
                }
            },
        },
        &|flag| cancellation.bind(flag),
        &|session_id, task_id, turn_id, result| {
            *answer.borrow_mut() = Some(final_message(session_id, task_id, turn_id, result));
        },
    );
    if !admitted.get() {
        // No decision or title request can run before the initial delivery
        // succeeds. Roll back only the new, unexecuted task.
        chat.restore_unadmitted(previous_count, first_submission)?;
    }
    let turn = match complete_frontend_result(execution, answer.into_inner()) {
        Ok(turn) => turn,
        Err(cause) => {
            if let Err(recovery) = chat.finalize_failed_submission(previous_count, first_submission)
            {
                return Err(io::Error::new(
                    cause.kind(),
                    format!("{cause}; chat recovery failed: {}", recovery.kind()),
                ));
            }
            return Err(cause);
        }
    };
    let save_error = if turn.exit_code != 0 {
        chat.finalize_failed_submission(previous_count, first_submission)
            .err()
    } else {
        chat.save().err()
    };
    let (title_job, title_error) = if save_error.is_none() && !cancellation.requested() {
        match title.into_inner() {
            Some(Ok(job)) => (Some(job), None),
            Some(Err(error)) => (None, Some(error)),
            None => (None, None),
        }
    } else {
        (None, None)
    };
    Ok(ChatMessageTurn {
        turn,
        save_error,
        context: context_report
            .into_inner()
            .ok_or_else(|| io::Error::other("runtime did not prepare chat context"))?,
        title_job,
        title_error,
    })
}

/// Submit ordered input against the existing explicit session route. Text is
/// the only executable input today; asset references never cause I/O. The
/// caller still owns the surrounding thread/UI, and receives typed metadata.
#[cfg(feature = "tui")]
pub fn run_session_input_events(
    workspace: &LocalReadWorkspace,
    route: &crate::frontend::session_model::SessionModelRoute,
    input: &[InputPart<'_>],
    cancellation: &LocalReadCancellation,
    deliver: &mut dyn FnMut(crate::streaming::StreamEnvelope) -> io::Result<()>,
) -> io::Result<MessageTurn> {
    let mut sink = FrontendFrameSink::new(deliver);
    run_session_message_turn(
        workspace,
        route,
        input,
        &mut sink,
        cancellation,
        true,
        false,
    )
}

// JsonlSink writes one encoded envelope and flushes it. Adapt that existing
// transport here, not in each renderer. No unbounded capture or second bus.
const FRONTEND_FRAME_LIMIT: usize = 16 * 1024;

struct FrontendFrameSink<'a> {
    deliver: &'a mut dyn FnMut(crate::streaming::StreamEnvelope) -> io::Result<()>,
    pending: Vec<u8>,
    next_sequence: u64,
    failed: bool,
}

impl<'a> FrontendFrameSink<'a> {
    fn new(deliver: &'a mut dyn FnMut(crate::streaming::StreamEnvelope) -> io::Result<()>) -> Self {
        Self {
            deliver,
            pending: Vec::new(),
            next_sequence: 1,
            failed: false,
        }
    }
}

impl Write for FrontendFrameSink<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.failed || bytes.len() > FRONTEND_FRAME_LIMIT.saturating_sub(self.pending.len()) {
            self.failed = true;
            return Err(io::Error::other("frontend event transport unavailable"));
        }
        self.pending.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.failed {
            return Err(io::Error::other("frontend event transport unavailable"));
        }
        if self.pending.is_empty() {
            return Ok(());
        }
        let result = (|| {
            if self.pending.last() != Some(&b'\n') {
                return Err(io::Error::other("incomplete frontend event"));
            }
            let event: crate::streaming::StreamEnvelope = serde_json::from_slice(&self.pending)
                .map_err(|_| io::Error::other("invalid frontend event"))?;
            if event.version != crate::streaming::STREAM_ENVELOPE_VERSION
                || event.sequence != self.next_sequence
            {
                return Err(io::Error::other("unexpected frontend event sequence"));
            }
            let next = self
                .next_sequence
                .checked_add(1)
                .ok_or_else(|| io::Error::other("frontend event sequence exhausted"))?;
            (self.deliver)(event)?;
            self.next_sequence = next;
            Ok(())
        })();
        self.failed = result.is_err();
        self.pending.clear();
        result
    }
}

fn run_session_message_turn(
    workspace: &LocalReadWorkspace,
    route: &crate::frontend::session_model::SessionModelRoute,
    input: &[InputPart<'_>],
    events: &mut dyn Write,
    cancellation: &LocalReadCancellation,
    report_usage: bool,
    allow_catalog_profile: bool,
) -> io::Result<MessageTurn> {
    run_session_message_turn_with_mode(
        workspace,
        route,
        input,
        events,
        cancellation,
        report_usage,
        allow_catalog_profile,
        None,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_session_message_turn_with_mode(
    workspace: &LocalReadWorkspace,
    route: &crate::frontend::session_model::SessionModelRoute,
    input: &[InputPart<'_>],
    events: &mut dyn Write,
    cancellation: &LocalReadCancellation,
    report_usage: bool,
    allow_catalog_profile: bool,
    mode: Option<TuiWorkMode>,
    reasoning: Option<bool>,
    approval: Option<&mut TuiBuildApproval<'_>>,
) -> io::Result<MessageTurn> {
    #[cfg(not(feature = "tui"))]
    let _ = reasoning;
    use crate::brain::ModelProvider;

    let goal = prepare_text_input(input)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let profile_source = if let Some(provider) = ModelProvider::parse(&route.provider) {
        crate::brain::validate_model_name_for_provider(&route.model, provider)
            .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
        if !crate::catalog_data::builtin_text_tool_session_supported(&route.provider, &route.model)
            .map_err(io::Error::other)?
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                InputError::IncompatibleTextToolModel,
            ));
        }
        None
    } else {
        if !allow_catalog_profile {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a built-in session provider",
            ));
        }
        #[cfg(feature = "tui")]
        {
            Some(super::model_selection::prepare_session_profile_source(
                &route.provider,
                &route.model,
                SESSION_MAX_ACTIONS,
                route.connection_binding,
            )?)
        }
        #[cfg(not(feature = "tui"))]
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "catalog session providers require the TUI feature",
        ));
    };
    let plan_goal;
    let goal = if mode == Some(TuiWorkMode::Plan) {
        plan_goal = format!("Plan this request. Inspect only as needed and return an actionable plan; do not implement it.\n\nUser request:\n{goal}");
        plan_goal.as_str()
    } else {
        goal
    };
    let args = session_turn_arguments(route, goal);
    let session = TaskSession::with_workspace_root(Arc::clone(&workspace.0));
    let answer = std::cell::RefCell::new(None);
    let mut approval = approval;
    let has_approval = approval.is_some();
    let mut relay = |task_id, turn_id, action: &crate::agent_loop::WorkspaceAction| {
        approval.as_deref_mut().ok_or(())?(task_id, turn_id, action)
    };
    let execution = super::task::run_pinned_frontend_task_with_build_prompt(
        &args,
        events,
        session,
        &|flag| cancellation.bind(flag),
        &|session_id, task_id, turn_id, result| {
            *answer.borrow_mut() = Some(final_message(session_id, task_id, turn_id, result));
        },
        super::task::PinnedFrontendOptions {
            frontend_usage: report_usage,
            profile_source,
            #[cfg(feature = "tui")]
            reasoning,
            workspace_build_prompt: has_approval.then_some(&mut relay),
        },
    );
    complete_frontend_result(execution, answer.into_inner())
}

fn complete_frontend_result(
    execution: io::Result<i32>,
    final_message: Option<FinalMessage>,
) -> io::Result<MessageTurn> {
    let (exit_code, event_delivery_error) = match execution {
        Ok(code) => (code, None),
        Err(cause) => {
            let Some(failure) = cause
                .get_ref()
                .and_then(|error| error.downcast_ref::<super::task::FrontendDeliveryFailure>())
            else {
                return Err(cause);
            };
            (failure.exit_code, Some(cause))
        }
    };
    Ok(MessageTurn {
        exit_code,
        final_message,
        event_delivery_error,
    })
}

const SESSION_MAX_ACTIONS: usize = 4;

fn session_turn_arguments(
    route: &crate::frontend::session_model::SessionModelRoute,
    goal: &str,
) -> [std::ffi::OsString; 14] {
    // This sink carries bounded metadata. The host delivers the final reply
    // separately, so raw provider deltas must never compete with the outcome.
    [
        "--permission-mode",
        "ask",
        "--provider",
        &route.provider,
        "--model",
        &route.model,
        "--goal",
        goal,
        "--max-actions",
        &SESSION_MAX_ACTIONS.to_string(),
        "--json",
        "--task-start-event",
        "--task-history-events",
        "--task-outcome-events",
    ]
    .map(std::ffi::OsString::from)
}

fn final_message(
    session_id: uuid::Uuid,
    task_id: uuid::Uuid,
    turn_id: uuid::Uuid,
    result: &str,
) -> FinalMessage {
    let mut clean = result.chars().filter(|ch| {
        !ch.is_control() && !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            || *ch == '\n'
    });
    let text = clean.by_ref().take(4096).collect();
    FinalMessage {
        session_id,
        task_id,
        turn_id,
        text,
        truncated: clean.next().is_some(),
    }
}

fn validate_model_goal(goal: &str) -> io::Result<()> {
    prepare_text_input(&[InputPart::Text(goal)])
        .map(|_| ())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))
}

/// Validate a local pilot model before starting a task.
pub(super) fn validate_tui_local_model_name(model: &str) -> io::Result<()> {
    crate::brain::validate_model_name_for_provider(model, crate::brain::ModelProvider::Ollama)
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
    // The pilot accepts local names/tags, not endpoint-like strings or paths.
    if !model
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        || !model
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"-._/:".contains(&ch))
        || model.contains("://")
        || model.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a local Ollama model name",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(all(feature = "tui", any(target_os = "linux", target_os = "macos")))]
    fn typed_submission_rejects_non_executable_input_before_binding_or_delivery() {
        let root = crate::test_support::TempDir::with_prefix("rejentt-typed-admission-");
        let workspace = super::LocalReadWorkspace::capture(root.path()).unwrap();
        let mut route = crate::frontend::session_model::SessionModelRoute {
            provider: "ollama".into(),
            model: "fixture".into(),
            connection_binding: None,
        };
        let cancellation = super::LocalReadCancellation::default();
        let check = |route: &_, parts: &[_], expected| {
            let error = super::run_session_input_events(
                &workspace,
                route,
                parts,
                &cancellation,
                &mut |_| panic!("rejected input must not emit an event"),
            )
            .err()
            .unwrap();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
            assert_eq!(
                error
                    .get_ref()
                    .and_then(|cause| cause.downcast_ref::<super::InputError>()),
                Some(&expected)
            );
            assert!(cancellation.0.lock().unwrap().task_flag.is_none());
        };
        check(
            &route,
            &[
                super::InputPart::Text("valid"),
                super::InputPart::Image {
                    url: "https://example.invalid/image",
                },
            ],
            super::InputError::MultiplePartsUnsupported,
        );
        check(
            &route,
            &[super::InputPart::LocalImage {
                path: std::path::Path::new("absent.png"),
            }],
            super::InputError::UnsupportedLocalImage,
        );
        route.provider = "gemini".into();
        route.model = "gemini-3.1-flash-tts-preview".into();
        check(
            &route,
            &[super::InputPart::Text("valid")],
            super::InputError::IncompatibleTextToolModel,
        );
    }

    #[test]
    fn typed_sink_delivers_original_envelopes_and_stops_on_disconnect() {
        use crate::streaming::{EventSink, JsonlSink, StreamEnvelope, StreamEvent};
        let mut received = Vec::new();
        let mut deliver = |event: StreamEnvelope| {
            if event.sequence == 2 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            received.push(event);
            Ok(())
        };
        let mut sink = JsonlSink::new(FrontendFrameSink::new(&mut deliver));
        let envelope = |sequence| StreamEnvelope {
            version: crate::streaming::STREAM_ENVELOPE_VERSION,
            sequence,
            event: StreamEvent::TurnStarted {
                task_id: "task".into(),
                turn_id: "turn".into(),
            },
        };
        sink.send(&envelope(1)).unwrap();
        assert!(sink.send(&envelope(2)).is_err());
        assert!(sink.send(&envelope(3)).is_err());
        drop(sink);
        assert_eq!(received, vec![envelope(1)]);
    }

    #[test]
    fn completed_frontend_reply_survives_delivery_error_but_not_execution_error() {
        let reply = final_message(
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
            "canonical answer",
        );
        let result = complete_frontend_result(
            Err(io::Error::other(
                super::super::task::FrontendDeliveryFailure {
                    exit_code: 0,
                    cause: io::ErrorKind::BrokenPipe.into(),
                },
            )),
            Some(reply.clone()),
        )
        .unwrap();
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.final_message, Some(reply.clone()));
        assert!(result.event_delivery_error.is_some());
        assert!(
            complete_frontend_result(Err(io::Error::other("execution failed")), Some(reply),)
                .is_err()
        );
    }

    #[test]
    fn final_message_preserves_authoritative_identity_and_legacy_text_boundary() {
        let session = uuid::Uuid::new_v4();
        let task = uuid::Uuid::new_v4();
        let turn = uuid::Uuid::new_v4();
        let result = "ภาษาไทย\nanswer\x1b[31m";
        let reply = final_message(session, task, turn, result);
        assert_eq!(
            (reply.session_id, reply.task_id, reply.turn_id),
            (session, task, turn)
        );
        assert_eq!(reply.text, "ภาษาไทย\nanswer[31m");
        assert!(!reply.truncated);
        let large = "x".repeat(4097);
        let limited = final_message(session, task, turn, &large);
        assert_eq!(limited.text.len(), 4096);
        assert!(limited.truncated);
        let exact = format!("{}\u{202e}", "ก".repeat(4096));
        assert!(!final_message(session, task, turn, &exact).truncated);
        assert!(final_message(session, task, turn, "\u{202e}")
            .text
            .is_empty());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn native_session_rejects_known_audio_only_model_before_worker_binding() {
        let root = crate::test_support::TempDir::with_prefix("rejentt-tui-audio-only-");
        let workspace = LocalReadWorkspace::capture(root.path()).unwrap();
        let route = crate::frontend::session_model::SessionModelRoute {
            provider: "gemini".to_owned(),
            model: "gemini-3.1-flash-tts-preview".to_owned(),
            connection_binding: None,
        };
        let control = LocalReadCancellation::default();
        let mut output = Vec::new();
        let error = run_tui_session_turn(&workspace, &route, "Fixture goal", &mut output, &control)
            .err()
            .expect("audio-only model cannot start a text-and-tool session");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            error
                .get_ref()
                .and_then(|error| error.downcast_ref::<InputError>()),
            Some(&InputError::IncompatibleTextToolModel),
        );
        assert!(output.is_empty());
        assert!(control.0.lock().unwrap().task_flag.is_none());
    }

    #[test]
    fn session_turns_use_metadata_events_even_for_stream_capable_routes() {
        for provider in ["openai", "xai", "anthropic", "ollama"] {
            let route = crate::frontend::session_model::SessionModelRoute {
                provider: provider.to_owned(),
                model: "fixture-model".to_owned(),
                connection_binding: None,
            };
            let args = session_turn_arguments(&route, "Fixture goal");
            assert!(!args.iter().any(|arg| arg == "--stream-text-jsonl"));
            assert!(args.iter().any(|arg| arg == "--task-outcome-events"));
            assert!(args.iter().any(|arg| arg == "--task-history-events"));
            assert_eq!(args[3], provider);
            assert_eq!(args[7], "Fixture goal");
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn local_model_pilot_rejects_invalid_goal_and_model_before_binding() {
        let root = crate::test_support::TempDir::with_prefix("rejentt-tui-invalid-goal-");
        let workspace = LocalReadWorkspace::capture(root.path()).unwrap();
        let long_goal = "x".repeat(4097);
        for (model, goal) in [
            ("fixture", ""),
            ("fixture", "bad\0goal"),
            ("fixture", long_goal.as_str()),
            ("https://example.invalid", "goal"),
        ] {
            let control = LocalReadCancellation::default();
            let mut output = Vec::new();
            let error =
                run_tui_local_model_read_only(&workspace, model, goal, &mut output, &control)
                    .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(output.is_empty());
            assert!(control.0.lock().unwrap().task_flag.is_none());
        }
    }

    #[test]
    fn cancellation_after_binding_updates_the_active_task_flag() {
        let control = LocalReadCancellation::default();
        let request_handle = control.clone();
        let active = Arc::new(AtomicBool::new(false));
        assert!(!control.task_was_bound());
        control.bind(Arc::clone(&active)).unwrap();
        assert!(!control.requested());
        assert!(control.task_was_bound());
        assert!(!active.load(Ordering::SeqCst));

        request_handle.request();

        assert!(control.requested());
        assert!(active.load(Ordering::SeqCst));

        let subsequent = LocalReadCancellation::default();
        let subsequent_flag = Arc::new(AtomicBool::new(false));
        subsequent.bind(Arc::clone(&subsequent_flag)).unwrap();
        assert!(!subsequent.requested());
        assert!(!subsequent_flag.load(Ordering::SeqCst));
    }
}
