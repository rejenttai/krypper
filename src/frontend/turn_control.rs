//! Bounded in-process follow-up admission for one host-owned active turn.
//!
//! This is an input mailbox, not a second task runner or permission authority.
//! The host must bind the actual session/task/turn, consume steering at its
//! decision boundary, and explicitly admit any queued follow-up. Merely
//! creating a mailbox does not enable a frontend capability.

mod session_queue;
pub use session_queue::{LaunchOutcome, SessionFollowUpQueue};

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const MAX_PENDING: usize = 16;
const MAX_MESSAGE_BYTES: usize = 4096;

/// Correlation identity supplied by the existing task host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TurnAddress {
    pub session_id: Uuid,
    pub task_id: Uuid,
    pub turn_id: Uuid,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FollowUpMode {
    Steering,
    Queue,
}

/// Identity is unique within a mailbox; callers also retain its turn address.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FollowUpId(u64);

#[derive(Clone, Eq, PartialEq)]
pub struct FollowUpMessage {
    pub id: FollowUpId,
    pub mode: FollowUpMode,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum TurnControlError {
    WrongTurn,
    Closed,
    InvalidMessage,
    Full,
    UnknownMessage,
    Unavailable,
}

/// The result of closing the inbox. Unconsumed steering must not silently
/// become a new invocation, and queued messages are never dispatched here.
pub struct PendingFollowUps {
    pub address: TurnAddress,
    pub steering: Vec<FollowUpMessage>,
    pub queued: Vec<FollowUpMessage>,
}

struct State {
    address: TurnAddress,
    open: bool,
    next_id: u64,
    steering: VecDeque<FollowUpMessage>,
    queued: VecDeque<FollowUpMessage>,
}

/// Cloneable input-only handle. This does not authorize a task or a route.
#[derive(Clone)]
pub struct TurnInput(Arc<Mutex<State>>);

/// Host-owned receiver; intentionally not cloneable. Dropping it closes input.
pub struct TurnControl {
    input: TurnInput,
}

impl TurnControl {
    pub fn new(address: TurnAddress) -> Self {
        Self {
            input: TurnInput(Arc::new(Mutex::new(State {
                address,
                open: true,
                next_id: 1,
                steering: VecDeque::new(),
                queued: VecDeque::new(),
            }))),
        }
    }

    pub fn input(&self) -> TurnInput {
        self.input.clone()
    }

    /// Remove the oldest steering instruction at a host decision boundary.
    /// Taking input does not mean a provider received it or an action applied.
    /// The host must check cancellation, budget, and permissions independently.
    pub fn take_steering(
        &mut self,
        address: TurnAddress,
    ) -> Result<Option<FollowUpMessage>, TurnControlError> {
        let mut state = self
            .input
            .0
            .lock()
            .map_err(|_| TurnControlError::Unavailable)?;
        state.check(address)?;
        Ok(state.steering.pop_front())
    }

    /// Atomically close admission and return pending input to the host.
    /// No automatic retry, route change, or invocation occurs on completion,
    /// cancellation, failure or pause.
    pub fn finish(&mut self, address: TurnAddress) -> Result<PendingFollowUps, TurnControlError> {
        let mut state = self
            .input
            .0
            .lock()
            .map_err(|_| TurnControlError::Unavailable)?;
        state.check(address)?;
        state.open = false;
        Ok(PendingFollowUps {
            address,
            steering: state.steering.drain(..).collect(),
            queued: state.queued.drain(..).collect(),
        })
    }
}

impl Drop for TurnControl {
    fn drop(&mut self) {
        if let Ok(mut state) = self.input.0.lock() {
            state.open = false;
            state.steering.clear();
            state.queued.clear();
        }
    }
}

impl TurnInput {
    /// Admit one bounded message. The receipt means pending, not applied.
    pub fn submit(
        &self,
        address: TurnAddress,
        mode: FollowUpMode,
        text: &str,
    ) -> Result<FollowUpId, TurnControlError> {
        validate(text)?;
        let mut state = self.0.lock().map_err(|_| TurnControlError::Unavailable)?;
        state.check(address)?;
        if state.steering.len() + state.queued.len() >= MAX_PENDING {
            return Err(TurnControlError::Full);
        }
        let id = FollowUpId(state.next_id);
        state.next_id = state
            .next_id
            .checked_add(1)
            .ok_or(TurnControlError::Unavailable)?;
        let message = FollowUpMessage {
            id,
            mode,
            text: text.to_owned(),
        };
        match mode {
            FollowUpMode::Steering => state.steering.push_back(message),
            FollowUpMode::Queue => state.queued.push_back(message),
        }
        Ok(id)
    }

    /// Edit only a pending message, preserving its identity and FIFO position.
    pub fn edit(
        &self,
        address: TurnAddress,
        id: FollowUpId,
        text: &str,
    ) -> Result<(), TurnControlError> {
        validate(text)?;
        let mut state = self.0.lock().map_err(|_| TurnControlError::Unavailable)?;
        state.check(address)?;
        if let Some(message) = state.steering.iter_mut().find(|message| message.id == id) {
            message.text = text.to_owned();
            return Ok(());
        }
        let message = state
            .queued
            .iter_mut()
            .find(|message| message.id == id)
            .ok_or(TurnControlError::UnknownMessage)?;
        message.text = text.to_owned();
        Ok(())
    }

    /// Remove only a pending message; already taken steering cannot be undone.
    pub fn remove(&self, address: TurnAddress, id: FollowUpId) -> Result<(), TurnControlError> {
        let mut state = self.0.lock().map_err(|_| TurnControlError::Unavailable)?;
        state.check(address)?;
        if let Some(index) = state.steering.iter().position(|message| message.id == id) {
            state.steering.remove(index);
            return Ok(());
        }
        let index = state
            .queued
            .iter()
            .position(|message| message.id == id)
            .ok_or(TurnControlError::UnknownMessage)?;
        state.queued.remove(index);
        Ok(())
    }
}

impl State {
    fn check(&self, address: TurnAddress) -> Result<(), TurnControlError> {
        if self.address != address {
            return Err(TurnControlError::WrongTurn);
        }
        if !self.open {
            return Err(TurnControlError::Closed);
        }
        Ok(())
    }
}

fn validate(text: &str) -> Result<(), TurnControlError> {
    if text.trim().is_empty()
        || text.len() > MAX_MESSAGE_BYTES
        || text.chars().any(|ch| {
            (ch.is_control() && !matches!(ch, '\n' | '\t'))
                || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(TurnControlError::InvalidMessage);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address() -> TurnAddress {
        TurnAddress {
            session_id: Uuid::new_v4(),
            task_id: Uuid::new_v4(),
            turn_id: Uuid::new_v4(),
        }
    }

    #[test]
    fn steering_and_queue_have_independent_fifo_order() {
        let address = address();
        let mut control = TurnControl::new(address);
        let input = control.input();
        let first = input.submit(address, FollowUpMode::Queue, "first").unwrap();
        let steer = input
            .submit(address, FollowUpMode::Steering, "change direction")
            .unwrap();
        let second = input
            .submit(address, FollowUpMode::Queue, "second")
            .unwrap();
        input.edit(address, first, "updated first").unwrap();
        let accepted = control.take_steering(address).unwrap().unwrap();
        assert_eq!(accepted.id, steer);
        assert_eq!(
            input.remove(address, steer),
            Err(TurnControlError::UnknownMessage)
        );
        assert!(control.take_steering(address).unwrap().is_none());
        let pending = control.finish(address).unwrap();
        assert!(pending.steering.is_empty());
        assert_eq!(pending.queued[0].text, "updated first");
        assert_eq!(pending.queued[1].id, second);
        assert_eq!(
            input.submit(address, FollowUpMode::Queue, "late"),
            Err(TurnControlError::Closed)
        );
    }

    #[test]
    fn stale_turn_and_invalid_input_are_rejected() {
        let current = address();
        let stale = TurnAddress {
            turn_id: Uuid::new_v4(),
            ..current
        };
        let mut control = TurnControl::new(current);
        let input = control.input();
        assert_eq!(
            input.submit(stale, FollowUpMode::Steering, "stale"),
            Err(TurnControlError::WrongTurn)
        );
        assert!(matches!(
            control.take_steering(stale),
            Err(TurnControlError::WrongTurn)
        ));
        for message in ["", " ", "bad\0text", "bad\u{202e}text"] {
            assert_eq!(
                input.submit(current, FollowUpMode::Queue, message),
                Err(TurnControlError::InvalidMessage)
            );
        }
        assert_eq!(
            input.submit(
                current,
                FollowUpMode::Queue,
                &"x".repeat(MAX_MESSAGE_BYTES + 1)
            ),
            Err(TurnControlError::InvalidMessage)
        );
    }

    #[test]
    fn admission_is_bounded_across_modes_and_remove_releases_capacity() {
        let address = address();
        let mut control = TurnControl::new(address);
        let input = control.input();
        let first = input.submit(address, FollowUpMode::Queue, "first").unwrap();
        for _ in 1..MAX_PENDING {
            input
                .submit(address, FollowUpMode::Steering, "next")
                .unwrap();
        }
        assert_eq!(
            input.submit(address, FollowUpMode::Queue, "overflow"),
            Err(TurnControlError::Full)
        );
        input.remove(address, first).unwrap();
        input
            .submit(address, FollowUpMode::Queue, "replacement")
            .unwrap();
        let pending = control.finish(address).unwrap();
        assert_eq!(pending.steering.len(), MAX_PENDING - 1);
        assert_eq!(pending.queued.len(), 1);
    }

    #[test]
    fn wrong_finish_does_not_discard_pending_input() {
        let address = address();
        let mut control = TurnControl::new(address);
        let input = control.input();
        let id = input.submit(address, FollowUpMode::Queue, "keep").unwrap();
        let stale = TurnAddress {
            turn_id: Uuid::new_v4(),
            ..address
        };
        assert!(matches!(
            control.finish(stale),
            Err(TurnControlError::WrongTurn)
        ));
        input.edit(address, id, "retained").unwrap();
        let pending = control.finish(address).unwrap();
        assert_eq!(pending.queued[0].text, "retained");
    }

    #[test]
    fn receiver_drop_fences_late_senders() {
        let address = address();
        let control = TurnControl::new(address);
        let input = control.input();
        drop(control);
        assert_eq!(
            input.submit(address, FollowUpMode::Steering, "late"),
            Err(TurnControlError::Closed)
        );
    }
}
