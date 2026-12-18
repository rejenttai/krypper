//! Shared layout and backdrop for chat dialogs.

use ratatui::layout::Rect;
use ratatui::widgets::Clear;
use ratatui::Frame;

/// Center in both axes, clamping before arithmetic so tiny terminals work.
pub(super) fn centered(viewport: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(viewport.width);
    let height = height.min(viewport.height);
    Rect::new(
        viewport.x + (viewport.width - width) / 2,
        viewport.y + (viewport.height - height) / 2,
        width,
        height,
    )
}

pub(super) fn open(frame: &mut Frame<'_>, width: u16, height: u16) -> Rect {
    let area = centered(frame.area(), width, height);
    if !area.is_empty() {
        frame.render_widget(Clear, area);
        // Non-editing views still own focus. Editing views replace this
        // position with their own caret; the background composer never does.
        frame.set_cursor_position((area.x, area.y));
    }
    area
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, widgets::Paragraph, Terminal};

    #[test]
    fn centers_even_odd_nonzero_and_tiny_viewports() {
        for (viewport, expected) in [
            (Rect::new(0, 0, 80, 24), Rect::new(18, 9, 44, 6)),
            (Rect::new(0, 0, 79, 23), Rect::new(17, 8, 44, 6)),
            (Rect::new(2, 3, 80, 24), Rect::new(20, 12, 44, 6)),
            (Rect::new(0, 0, 32, 9), Rect::new(0, 1, 32, 6)),
            (Rect::new(0, 0, 1, 1), Rect::new(0, 0, 1, 1)),
            (Rect::new(0, 0, 0, 0), Rect::new(0, 0, 0, 0)),
        ] {
            assert_eq!(centered(viewport, 44, 6), expected);
        }
    }

    #[test]
    fn clears_dialog_only_and_preserves_surrounding_unicode_backdrop() {
        let mut terminal = Terminal::new(TestBackend::new(20, 5)).unwrap();
        terminal
            .draw(|frame| {
                frame.render_widget(
                    Paragraph::new("ภาษาไทย chat draft\n12345678901234567890"),
                    frame.area(),
                );
                let area = open(frame, 6, 3);
                frame.render_widget(Paragraph::new("menu"), area);
            })
            .unwrap();
        let lines = terminal.backend().buffer();
        assert_eq!(lines[(0, 0)].symbol(), "ภ");
        assert_eq!(lines[(0, 1)].symbol(), "1");
        assert_eq!(lines[(7, 1)].symbol(), "m");
        assert_eq!(lines[(12, 1)].symbol(), " ");
        assert_eq!(lines[(13, 1)].symbol(), "4");
    }
}
