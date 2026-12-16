//! Native presentation of one authorized assistant message.
//!
//! The caller owns identity, event order, batching/scheduling, and transport.
//! A message ending is not a turn ending. Nothing here submits a task or
//! interprets raw provider deltas as assistant-visible output.

use opentui::prelude::*;
use opentui::widget::Markdown;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresentationError {
    Closed,
    LimitExceeded,
    UnsafeText,
}

pub(crate) struct AssistantMessage {
    document: Markdown,
    max_bytes: usize,
    closed: bool,
}

impl AssistantMessage {
    /// Mount only after an authoritative assistant item has started.
    /// The caller supplies the existing message/presentation byte budget.
    pub(crate) fn mount(app: &App, transcript: &ScrollBox, max_bytes: usize) -> Self {
        let document = Markdown::new(app).streaming(true).shrink(0.0);
        transcript.add(&document);
        Self {
            document,
            max_bytes,
            closed: false,
        }
    }

    /// Append an already ordered, assistant-visible batch. The native
    /// Markdown engine retains finalized blocks and updates its mutable tail.
    /// The caller may coalesce deltas at a bounded paint tick; no timer or
    /// artificial typing delay is introduced by this component.
    pub(crate) fn append(&mut self, text: &str) -> Result<(), PresentationError> {
        self.require_open()?;
        let remaining = self
            .document
            .with_markdown(|source| self.max_bytes.saturating_sub(source.len()));
        validate(text, remaining)?;
        if !text.is_empty() {
            self.document.append(text);
        }
        Ok(())
    }

    /// Final canonical text replaces a divergent preview instead of being
    /// appended to it. An equal final message only closes the native stream.
    /// Invalid final input leaves the received prefix and open state intact.
    pub(crate) fn complete(&mut self, canonical: &str) -> Result<(), PresentationError> {
        self.require_open()?;
        validate(canonical, self.max_bytes)?;
        if !self.document.with_markdown(|source| source == canonical) {
            self.document.set_markdown(canonical);
        }
        self.close();
        Ok(())
    }

    /// An authoritative cancel/error ends the presentation while preserving
    /// received text. This does not issue a cancellation request or claim success.
    pub(crate) fn interrupt(&mut self) -> Result<(), PresentationError> {
        self.require_open()?;
        self.close();
        Ok(())
    }

    /// Native stable-block boundary. Do not irreversibly commit these rows
    /// to terminal scrollback until the selected terminal mode is qualified:
    /// resize, late link definitions and final reconciliation can affect them.
    pub(crate) fn committed_blocks(&self) -> u32 {
        self.document.committed_block_count()
    }

    fn require_open(&self) -> Result<(), PresentationError> {
        if self.closed {
            Err(PresentationError::Closed)
        } else {
            Ok(())
        }
    }

    fn close(&mut self) {
        self.document.streaming(false);
        self.closed = true;
    }
}

fn validate(text: &str, available_bytes: usize) -> Result<(), PresentationError> {
    if text.len() > available_bytes {
        return Err(PresentationError::LimitExceeded);
    }
    if text.chars().any(|ch| {
        (ch.is_control() && !matches!(ch, '\n' | '\t'))
            || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }) {
        return Err(PresentationError::UnsafeText);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentui::testing::TestApp;
    use crate::Shell;
    use std::path::Path;

    #[test]
    fn native_stream_reconciles_canonical_markdown_without_duplicate_text() {
        let app = TestApp::new(80, 24);
        let shell = Shell::mount(&app, Path::new("/workspace"), None);
        let mut message = AssistantMessage::mount(&app, &shell.transcript, 4096);
        message.append("# Analysis\n\n").unwrap();
        let stable = message.committed_blocks();
        message.append("ภาษาไทย **bo").unwrap();
        message.append("ld**\n\n").unwrap();
        message.append("| Name | Value |\n").unwrap();
        message.append("| --- | --- |\n| A | 1 |\n").unwrap();
        assert!(message.committed_blocks() >= stable);
        app.render();
        let canonical = "# Analysis\n\nภาษาไทย **bold**\n\n| Name | Value |\n| --- | --- |\n| A | 1 |\n\nDone.";
        message.complete(canonical).unwrap();
        app.render();
        assert_eq!(message.document.markdown(), canonical);
        assert_eq!(message.append("late"), Err(PresentationError::Closed));
        assert_eq!(message.complete(canonical), Err(PresentationError::Closed));
    }

    #[test]
    fn interruption_preserves_partial_content_and_composer_on_resize() {
        let app = TestApp::new(80, 24);
        let shell = Shell::mount(&app, Path::new("/workspace"), None);
        app.paste("unsent draft");
        let mut message = AssistantMessage::mount(&app, &shell.transcript, 4096);
        message.append("Partial answer\n\n`").unwrap();
        message.append("``rust\nfn main() {}").unwrap();
        app.resize(36, 12);
        shell.resize(36, 12);
        app.render();
        message.interrupt().unwrap();
        app.render();
        assert_eq!(message.document.markdown(), "Partial answer\n\n```rust\nfn main() {}");
        assert_eq!(shell.draft.text(), "unsent draft");
        assert!(shell.draft.is_focused());
        assert_eq!(message.append("late"), Err(PresentationError::Closed));
    }

    #[test]
    fn rejected_input_is_atomic_and_does_not_close_the_message() {
        let app = TestApp::new(80, 24);
        let shell = Shell::mount(&app, Path::new("/workspace"), None);
        let mut message = AssistantMessage::mount(&app, &shell.transcript, 8);
        message.append("safe").unwrap();
        assert_eq!(message.append("12345"), Err(PresentationError::LimitExceeded));
        assert_eq!(message.append("\x1b[0m"), Err(PresentationError::UnsafeText));
        assert_eq!(message.complete("oversized"), Err(PresentationError::LimitExceeded));
        assert_eq!(message.document.markdown(), "safe");
        message.append("!").unwrap();
        message.complete("final").unwrap();
        assert_eq!(message.document.markdown(), "final");
    }
}
