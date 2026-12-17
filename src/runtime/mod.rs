//! Frontend-independent access to the existing task/session runtime.
//! This module does not create a second executor or grant tool authority.

pub(crate) mod context_management;

pub use crate::cli::{
    run_chat_session_message_events as submit_message, ChatContextReport, ChatSession,
    ChatSessionList, ChatSessionSummary, GeneratedThreadTitle, LocalReadCancellation as TurnCancellation,
    ThreadTitleJob, TuiChatMessageTurn as ChatMessageTurn, TuiFinalMessage as FinalMessage,
    TuiMessageTurn as MessageTurn,
};
