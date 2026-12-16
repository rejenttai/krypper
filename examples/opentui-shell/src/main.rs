//! Native renderer qualification shell. No provider calls or simulated agent output.

use opentui::prelude::*;
use std::io::{self, IsTerminal};
use std::path::Path;

const COMPACT_MAX_ROWS: u16 = 20;
const OUTER_HORIZONTAL: u16 = 2;
const OUTER_VERTICAL: u16 = 1;
const MAX_DRAFT_ROWS: u16 = 6;

struct Shell {
    root: View,
    workspace: Text,
    transcript: ScrollBox,
    prompt: Text,
    draft: Textarea,
    composer: View,
    footer: Text,
}

impl Shell {
    fn mount(app: &App, workspace: &Path) -> Self {
        let workspace = Text::new(app, workspace_label(workspace))
            .fg(app.theme().muted)
            .truncate(true)
            .height(1)
            .shrink(0.0);
        let transcript = ScrollBox::new(app)
            .axes(false, true)
            .sticky(true)
            .min_height(0)
            .grow(1.0);
        let (composer, prompt, draft) = mount_composer(app);
        let footer = Text::new(app, "Draft only (not connected) · Ctrl+C exit")
            .fg(app.theme().muted)
            .truncate(true)
            .height(1)
            .shrink(0.0);

        let root = app.root();
        root.column()
            .child(&workspace)
            .child(&transcript)
            .child(&composer)
            .child(&footer);

        let shell = Self {
            root,
            workspace,
            transcript,
            prompt,
            draft,
            composer,
            footer,
        };
        let (cols, rows) = app.size();
        shell.resize(cols, rows);
        shell.draft.focus();
        shell
    }

    fn resize(&self, cols: u16, rows: u16) {
        let compact = rows <= COMPACT_MAX_ROWS;
        // Preserve room for the bordered editor on exceptionally narrow
        // terminals; normal and compact screens use their standard insets.
        let horizontal = (if compact { 1 } else { OUTER_HORIZONTAL })
            .min(cols.saturating_sub(5) / 2);
        let vertical = if compact { 0 } else { OUTER_VERTICAL };
        self.root.padding_x(horizontal).padding_y(vertical);
        let cols = cols.saturating_sub(horizontal * 2);
        let rows = rows.saturating_sub(vertical * 2);
        let chrome = rows >= 6;
        let gap = if chrome { vertical } else { 0 };
        self.workspace.margin_edge(Edge::Bottom, gap);
        self.footer.margin_edge(Edge::Top, gap);
        let border = cols >= 5 && rows >= 3;
        self.workspace.visible(chrome);
        self.footer.visible(chrome);
        // Keep the prompt outside the editable buffer. Drop the inner
        // inset first on narrow screens, then the prompt if necessary.
        let inset = u16::from(border && cols >= 9);
        self.composer
            .border_sides(if border { Sides::ALL } else { Sides::NONE })
            .padding_x(inset);
        let content_cols = cols.saturating_sub(u16::from(border) * 2 + inset * 2);
        self.prompt.visible(content_cols >= 3);

        let reserved = u16::from(chrome) * 2 + u16::from(border) * 2 + gap * 2;
        let available = rows.saturating_sub(reserved);
        // A long draft must not consume the last visible conversation row.
        let history_rows = u16::from(available >= 2);
        self.draft
            .max_height(available.saturating_sub(history_rows).clamp(1, MAX_DRAFT_ROWS));
        self.transcript.visible(history_rows != 0);
    }
}

// Native editor state is owned by one widget for its entire lifetime.
// Resize adjusts constraints rather than replacing text, cursor or undo history.
fn mount_composer(app: &App) -> (View, Text, Textarea) {
    let theme = app.theme();
    let prompt = Text::new(app, "❯ ")
        .fg(theme.foreground)
        .width(2)
        .height(1)
        .shrink(0.0);
    let draft = Textarea::new(app)
        .grow(1.0)
        .min_height(1)
        .max_height(MAX_DRAFT_ROWS)
        .max_length(4096)
        .wrap(WrapMode::Word)
        .colors(theme.foreground, theme.background)
        .focused_colors(theme.foreground, theme.background)
        .bind("shift+enter", EditorAction::Newline)
        // Until there is a real submission route, neither Enter nor
        // Alt+Enter sends a turn. Never clear the buffer on a fake submit.
        .unbind("alt+enter");
    let composer = View::new(app)
        .row()
        .bg(theme.background)
        .border(BorderStyle::Single)
        .border_color(theme.muted)
        .shrink(0.0)
        .child(&prompt)
        .child(&draft);
    (composer, prompt, draft)
}

// The path is actual process state. Prevent control characters and directional
// overrides from becoming terminal instructions or misleading visible labels.
fn workspace_label(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|ch| {
            if ch.is_control()
                || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                '�'
            } else {
                ch
            }
        })
        .collect()
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "OpenTUI shell requires an interactive terminal",
        )
        .into());
    }
    let workspace = std::env::current_dir()?;
    let app = App::new(AppOptions::default())?;
    let shell = Shell::mount(&app, &workspace);
    app.on_resize(move |_cx, cols, rows| shell.resize(cols, rows));
    app.run()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentui::testing::TestApp;

    #[test]
    fn native_editor_preserves_draft_across_resize() {
        let app = TestApp::new(80, 24);
        let shell = Shell::mount(&app, Path::new("/workspace"));
        app.render();
        app.paste("hello\nภาษาไทย");
        assert_eq!(shell.draft.text(), "hello\nภาษาไทย");
        app.resize(36, 12);
        shell.resize(36, 12);
        app.render();
        assert_eq!(shell.draft.text(), "hello\nภาษาไทย");
        assert!(shell.draft.rect().height >= 1.0);
    }

    #[test]
    fn native_shell_has_real_border_and_no_model_or_usage_claim() {
        let app = TestApp::new(80, 24);
        let shell = Shell::mount(&app, Path::new("/workspace"));
        let frame = app.render();
        assert!(frame.row(1).contains("/workspace"));
        assert!(frame.row(22).contains("Draft only (not connected)"));
        let area = shell.composer.rect();
        assert!(frame.row(area.screen_y as u32).contains('┌'));
        assert!(area.screen_y + f64::from(area.height) <= 21.0);
        assert!(shell.draft.text().is_empty());
    }

    #[test]
    fn short_terminal_keeps_editor_and_draft() {
        let app = TestApp::new(36, 12);
        let shell = Shell::mount(&app, Path::new("/workspace"));
        app.paste("draft");
        app.resize(12, 2);
        shell.resize(12, 2);
        app.render();
        assert!(shell.draft.rect().height >= 1.0);
        assert_eq!(shell.draft.text(), "draft");
        assert!(!shell.workspace.is_visible());
        assert!(!shell.footer.is_visible());
    }

    #[test]
    fn main_layout_aligns_regions_and_anchors_composer() {
        let app = TestApp::new(80, 24);
        let shell = Shell::mount(&app, Path::new("/workspace"));
        app.render();
        let header = shell.workspace.rect();
        let history = shell.transcript.rect();
        let composer = shell.composer.rect();
        let footer = shell.footer.rect();

        assert_eq!(header.screen_x, 2.0);
        assert_eq!(header.screen_y, 1.0);
        assert_eq!(history.screen_x, header.screen_x);
        assert_eq!(composer.screen_x, header.screen_x);
        assert_eq!(footer.screen_x, header.screen_x);
        assert_eq!(header.width, 76.0);
        assert_eq!(composer.width, header.width);
        assert!(history.height > 0.0);
        assert_eq!(history.screen_y, header.screen_y + 2.0);
        assert_eq!(history.screen_y + f64::from(history.height), composer.screen_y);
        assert_eq!(composer.screen_y + f64::from(composer.height) + 1.0, footer.screen_y);
        assert_eq!(footer.screen_y, 22.0);

        app.resize(36, 12);
        shell.resize(36, 12);
        app.render();
        assert_eq!(shell.workspace.rect().screen_x, 1.0);
        assert_eq!(shell.workspace.rect().screen_y, 0.0);
        assert_eq!(shell.composer.rect().width, 34.0);
        assert_eq!(shell.footer.rect().screen_y, 11.0);
    }

    #[test]
    fn compact_threshold_preserves_draft_and_restores_spacing() {
        let app = TestApp::new(80, 21);
        let shell = Shell::mount(&app, Path::new("/workspace"));
        app.render();
        app.paste("retained draft");
        for (rows, inset, top, footer) in [(20, 1.0, 0.0, 19.0), (21, 2.0, 1.0, 19.0)] {
            app.resize(80, rows);
            shell.resize(80, rows);
            app.render();
            assert_eq!(shell.workspace.rect().screen_x, inset);
            assert_eq!(shell.workspace.rect().screen_y, top);
            assert_eq!(shell.footer.rect().screen_y, footer);
            assert_eq!(shell.draft.text(), "retained draft");
        }
    }

    #[test]
    fn native_transcript_scrolls_without_moving_composer() {
        let app = TestApp::new(80, 24);
        let shell = Shell::mount(&app, Path::new("/workspace"));
        app.render();
        let composer_y = shell.composer.rect().screen_y;
        // Fixture data exists only in this test. The production shell has
        // no conversation until a real runtime is connected.
        for index in 0..80 {
            shell.transcript.add(&Text::new(&app, format!("test row {index}")).height(1));
        }
        app.render();
        let bottom = shell.transcript.scroll_position().1;
        assert!(bottom > 0.0);
        assert_eq!(shell.composer.rect().screen_y, composer_y);
        shell.transcript.scroll_to(0.0, 0.0);
        app.render();
        assert_eq!(shell.transcript.scroll_position().1, 0.0);
        shell.transcript.add(&Text::new(&app, "test appended row").height(1));
        app.render();
        assert_eq!(shell.transcript.scroll_position().1, 0.0);
        assert_eq!(shell.composer.rect().screen_y, composer_y);
        shell.transcript.scroll_to_bottom();
        app.render();
        assert!(shell.transcript.scroll_position().1 >= bottom);
    }

    #[test]
    fn composer_grows_and_caps_native_editor_without_losing_text() {
        let app = TestApp::new(80, 24);
        let shell = Shell::mount(&app, Path::new("/workspace"));
        app.render();
        let initial_height = shell.draft.rect().height;
        let text = (0..12).map(|_| "draft line").collect::<Vec<_>>().join("\n");
        app.paste(&text);
        app.render();
        assert!(shell.draft.rect().height > initial_height);
        assert!(shell.draft.rect().height <= f32::from(MAX_DRAFT_ROWS));
        assert!(shell.transcript.rect().height >= 1.0);
        assert_eq!(shell.draft.text(), text);
        assert_eq!(shell.prompt.rect().screen_y, shell.draft.rect().screen_y);
        assert_eq!(shell.draft.rect().screen_x, shell.prompt.rect().screen_x + 2.0);
        shell.draft.perform(EditorAction::SelectAll);
        shell.draft.perform(EditorAction::Backspace);
        app.render();
        assert!(shell.draft.text().is_empty());
        assert_eq!(shell.draft.rect().height, initial_height);
    }

    #[test]
    fn composer_keyboard_and_resize_preserve_real_edit_state() {
        let app = TestApp::new(80, 24);
        let shell = Shell::mount(&app, Path::new("/workspace"));
        app.render();
        app.type_text("first");
        app.press("shift+enter");
        app.type_text("second");
        assert_eq!(shell.draft.text(), "first\nsecond");
        app.press("alt+enter");
        assert_eq!(shell.draft.text(), "first\nsecond");
        shell.draft.perform(EditorAction::MoveLeft);
        let offset = shell.draft.cursor_offset();
        app.resize(12, 6);
        shell.resize(12, 6);
        app.render();
        assert_eq!(shell.draft.cursor_offset(), offset);
        assert!(shell.draft.is_focused());
        assert_eq!(shell.draft.text(), "first\nsecond");
        assert!(shell.draft.rect().height >= 1.0);
        shell.draft.perform(EditorAction::Backspace);
        assert_ne!(shell.draft.text(), "first\nsecond");
        shell.draft.perform(EditorAction::Undo);
        assert_eq!(shell.draft.text(), "first\nsecond");
    }

    #[test]
    fn path_controls_are_not_rendered() {
        assert_eq!(workspace_label(Path::new("a\x1bb\u{202e}c")), "a�b�c");
    }
}
