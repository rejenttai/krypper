//! One-slot dispatch handoff for the explicit single-invocation session host.
//! This is not the active-turn steering mailbox or a source of task authority.
//! A host must independently check the normal route, budget and permissions.

use super::{validate, TurnControlError};
use crate::frontend::session_model::SessionModelRoute;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Armed,
    Ready,
    Launching,
    Held,
    Uncertain,
}

struct Pending {
    text: String,
    route: SessionModelRoute,
    phase: Phase,
}

/// Why a launched follow-up ended without an observed admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaunchOutcome {
    RejectedBeforeAdmission,
    AdmissionUnknown,
}

/// One ephemeral follow-up for a host issuing separate, explicit invocations.
/// The renderer may show or recover drafts but cannot dispatch from this type.
#[derive(Default)]
pub struct SessionFollowUpQueue {
    pending: Option<Pending>,
}

impl SessionFollowUpQueue {
    pub fn enqueue(
        &mut self,
        route: &SessionModelRoute,
        text: &str,
    ) -> Result<(), TurnControlError> {
        validate(text)?;
        if text.trim_start().starts_with('/') {
            return Err(TurnControlError::InvalidMessage);
        }
        if self.pending.is_some() {
            return Err(TurnControlError::Full);
        }
        self.pending = Some(Pending {
            text: text.to_owned(),
            route: route.clone(),
            phase: Phase::Armed,
        });
        Ok(())
    }

    /// Disarm pending dispatch without dropping the user's draft.
    pub fn hold(&mut self) {
        if let Some(pending) = &mut self.pending {
            if matches!(pending.phase, Phase::Armed | Phase::Ready) {
                pending.phase = Phase::Held;
            }
        }
    }

    /// Called only when the preceding host invocation has ended. The caller
    /// must require correlated completion, complete delivery and no cancel.
    pub fn finish_parent(&mut self, completed: bool) {
        if let Some(pending) = &mut self.pending {
            if pending.phase == Phase::Armed {
                pending.phase = if completed { Phase::Ready } else { Phase::Held };
            }
        }
    }

    /// Move a ready draft to a single dispatch attempt on the original route.
    /// Keep the text until admission is observed, including across spawn.
    pub fn begin_dispatch(&mut self, route: Option<&SessionModelRoute>) -> Option<String> {
        let pending = self.pending.as_mut()?;
        if pending.phase != Phase::Ready {
            return None;
        }
        if route != Some(&pending.route) {
            pending.phase = Phase::Held;
            return None;
        }
        pending.phase = Phase::Launching;
        Some(pending.text.clone())
    }

    /// Clear only a dispatch that the host has acknowledged as started.
    pub fn acknowledge_start(&mut self) {
        if self.is_launching() {
            self.pending = None;
        }
    }

    pub fn end_unacknowledged(&mut self, outcome: LaunchOutcome) {
        if let Some(pending) = &mut self.pending {
            if pending.phase == Phase::Launching {
                pending.phase = match outcome {
                    LaunchOutcome::RejectedBeforeAdmission => Phase::Held,
                    LaunchOutcome::AdmissionUnknown => Phase::Uncertain,
                };
            }
        }
    }

    pub fn is_ready(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.phase == Phase::Ready)
    }

    pub fn is_launching(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.phase == Phase::Launching)
    }

    pub fn can_recover(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.phase != Phase::Launching)
    }

    /// Take a draft only for an explicit edit request. A live dispatch is not
    /// editable. An uncertain draft must be clearly labeled by the caller.
    pub fn recover_for_edit(&mut self) -> Option<(String, bool)> {
        if !self.can_recover() {
            return None;
        }
        let pending = self.pending.take()?;
        Some((pending.text, pending.phase == Phase::Uncertain))
    }

    pub fn preview(&self) -> Option<(&str, &'static str)> {
        self.pending.as_ref().map(|pending| {
            let label = match pending.phase {
                Phase::Armed | Phase::Ready => "Queued next request",
                Phase::Launching => "Waiting for task start",
                Phase::Held => "Held request",
                Phase::Uncertain => "Start unconfirmed; check before resending",
            };
            (pending.text.as_str(), label)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(model: &str) -> SessionModelRoute {
        SessionModelRoute {
            provider: "ollama".into(),
            model: model.into(),
            connection_binding: None,
        }
    }

    #[test]
    fn dispatch_once_on_confirmed_completion_and_clear_on_start() {
        let mut queue = SessionFollowUpQueue::default();
        let selected = route("fixture");
        queue.enqueue(&selected, "คำถามถัดไป").unwrap();
        assert_eq!(
            queue.enqueue(&selected, "other"),
            Err(TurnControlError::Full)
        );
        assert_eq!(queue.begin_dispatch(Some(&selected)), None);
        queue.finish_parent(true);
        assert_eq!(
            queue.begin_dispatch(Some(&selected)).as_deref(),
            Some("คำถามถัดไป")
        );
        assert!(queue.is_launching());
        assert_eq!(queue.begin_dispatch(Some(&selected)), None);
        assert_eq!(queue.recover_for_edit(), None);
        queue.acknowledge_start();
        assert!(queue.preview().is_none());
    }

    #[test]
    fn cancellation_failure_or_route_change_never_dispatch() {
        let selected = route("fixture");
        let mut changed_binding = selected.clone();
        changed_binding.connection_binding = Some(
            crate::frontend::session_model::SessionConnectionBinding([0; 32], None),
        );
        for (withdraw, succeeded, current) in [
            (true, true, selected.clone()),
            (false, false, selected.clone()),
            (false, true, route("changed")),
            (false, true, changed_binding),
        ] {
            let mut queue = SessionFollowUpQueue::default();
            queue.enqueue(&selected, "retain this").unwrap();
            if withdraw {
                queue.hold();
            }
            queue.finish_parent(succeeded);
            assert_eq!(queue.begin_dispatch(Some(&current)), None);
            assert_eq!(
                queue.recover_for_edit(),
                Some(("retain this".into(), false))
            );
        }
    }

    #[test]
    fn rejection_and_uncertain_start_keep_editable_text_without_automatic_retry() {
        let selected = route("fixture");
        for (outcome, uncertain) in [
            (LaunchOutcome::RejectedBeforeAdmission, false),
            (LaunchOutcome::AdmissionUnknown, true),
        ] {
            let mut queue = SessionFollowUpQueue::default();
            queue.enqueue(&selected, "preserved").unwrap();
            queue.finish_parent(true);
            assert!(queue.begin_dispatch(Some(&selected)).is_some());
            queue.end_unacknowledged(outcome);
            queue.finish_parent(true);
            assert!(queue.begin_dispatch(Some(&selected)).is_none());
            assert_eq!(
                queue.recover_for_edit(),
                Some(("preserved".into(), uncertain))
            );
        }
    }

    #[test]
    fn commands_invalid_unicode_and_oversized_input_are_not_queued() {
        let mut queue = SessionFollowUpQueue::default();
        let selected = route("fixture");
        for text in [
            "  /model".to_owned(),
            "\u{202e}hidden".to_owned(),
            "x".repeat(4097),
        ] {
            assert_eq!(
                queue.enqueue(&selected, &text),
                Err(TurnControlError::InvalidMessage)
            );
        }
        assert!(queue.preview().is_none());
    }
}
