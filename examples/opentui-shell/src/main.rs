//! Native renderer qualification shell. No provider calls or simulated agent output.

use opentui::prelude::*;
use std::io::{self, IsTerminal};
use std::path::Path;

struct Shell {
    workspace: Text,
    prompt: Text,
    draft: Textarea,
    composer: View,
    footer: Text,
}

impl Shell {
    fn mount(app: &App, workspace: &Path) -> Self {
        let workspace = Text::new(app, workspace_label(workspace))
            .fg(app.theme().muted)
            .height(1)
            .shrink(0.0);
        let transcript = View::new(app).grow(1.0);
        let prompt = Text::new(app, "❯ ").width(2).shrink(0.0);
        let draft = Textarea::new(app)
            .grow(1.0)
            .min_height(1)
            .max_height(6)
            .max_length(4096)
            .unbind("alt+enter");
        let composer = View::new(app)
            .row()
            .border(BorderStyle::Single)
            .border_color(app.theme().muted)
            .shrink(0.0)
            .child(&prompt)
            .child(&draft);
        let footer = Text::new(app, "Draft only (not connected) · Ctrl+C exit")
            .fg(app.theme().muted)
            .height(1)
            .shrink(0.0);

        app.root()
            .column()
            .child(&workspace)
            .child(&transcript)
            .child(&composer)
            .child(&footer);

        let shell = Self {
            workspace,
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
        let chrome = rows >= 6;
        let border = cols >= 5 && rows >= 3;
        self.workspace.visible(chrome);
        self.footer.visible(chrome);
        self.prompt.visible(cols >= if border { 5 } else { 3 });
        self.composer
            .border_sides(if border { Sides::ALL } else { Sides::NONE });

        let reserved = u16::from(chrome) * 2 + u16::from(border) * 2;
        let editor_rows = rows.saturating_sub(reserved).clamp(1, 6);
        self.draft.max_height(editor_rows);
    }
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
        assert!(frame.row(0).contains("/workspace"));
        assert!(frame.row(23).contains("Draft only (not connected)"));
        let area = shell.composer.rect();
        assert!(frame.row(area.screen_y as u32).contains('┌'));
        assert!(area.screen_y + f64::from(area.height) <= 23.0);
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
    fn path_controls_are_not_rendered() {
        assert_eq!(workspace_label(Path::new("a\x1bb\u{202e}c")), "a�b�c");
    }
}
