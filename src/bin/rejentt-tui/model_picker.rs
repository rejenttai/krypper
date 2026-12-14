//! Standalone picker: a selection is a route descriptor, not a task or a write.

use super::{run_terminal_session, terminal_output, Shutdown, TerminalGuard};
use crate::editor::{visible_line_for_caret, Editor};
use crossterm::event::{self, EnableBracketedPaste, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::{execute, terminal::EnterAlternateScreen};
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::CellWidth;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::{Frame, Terminal};
use rejentt::frontend::configured_models::ConfiguredModelGroup;
use std::fs::File;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

type Groups = Vec<ConfiguredModelGroup<'static>>;

enum Outcome {
    Exit(ExitCode),
    Selected(&'static str, &'static str),
}

struct Entry {
    provider: &'static str,
    model: &'static str,
}

impl Entry {
    fn label(&self) -> String {
        format!("{} / {}", self.provider, self.model)
    }

    fn matches(&self, needle: &str) -> bool {
        self.provider.contains(needle) || self.model.to_ascii_lowercase().contains(needle)
    }
}

pub(super) fn run(result_pipe: Option<File>) -> io::Result<ExitCode> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "rejentt-tui requires an interactive terminal",
        ));
    }
    let shutdown = Shutdown::install()?;
    let (mut display, cleanup) = terminal_output::open()?;
    if let Some(code) = shutdown.exit_code() {
        return Ok(code);
    }
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("configured-models".into())
        .spawn(move || {
            // Vault access is off the render/input path. The worker can only
            // supply a snapshot; it cannot change the terminal or a setting.
            let groups = rejentt::cli::configured_model_groups_for_current_user();
            let _ = sender.send(groups);
        })?;
    let mut guard = TerminalGuard::enable_raw_mode(cleanup)?;
    let started = execute!(display, EnterAlternateScreen).and_then(|()| {
        guard.paste_mode = true;
        execute!(display, EnableBracketedPaste)
    });
    let result = run_terminal_session(
        || started,
        || {
            let mut terminal = Terminal::new(CrosstermBackend::new(display))?;
            interact(&mut terminal, &shutdown, receiver)
        },
        || guard.finish(),
    )?;
    if let Some(code) = shutdown.exit_code() {
        return Ok(code);
    }
    match result {
        Outcome::Exit(code) => Ok(code),
        Outcome::Selected(provider, model) => {
            let identity = serde_json::json!({"provider": provider, "model": model});
            if let Some(mut pipe) = result_pipe {
                write_result(&mut pipe, identity)?;
            } else {
                let (mut display, _) = terminal_output::open()?;
                writeln!(display, "{identity}")?;
                display.flush()?;
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

// POSIX guarantees at least 512 atomic bytes for a pipe write.
fn write_result(mut pipe: impl Write, identity: serde_json::Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(&identity).map_err(io::Error::other)?;
    line.push(b'\n');
    if line.len() > 512 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "model result exceeds 512 bytes",
        ));
    }
    pipe.write_all(&line)
}

type PickerTerminal = Terminal<CrosstermBackend<terminal_output::TerminalOutput>>;

fn interact(
    terminal: &mut PickerTerminal,
    shutdown: &Shutdown,
    receiver: mpsc::Receiver<io::Result<Groups>>,
) -> io::Result<Outcome> {
    let mut entries = None;
    let mut search = Editor::default();
    let mut selected = 0usize;
    let mut failed = false;
    let mut redraw = true;
    let mut rendered_size = (0, 0);
    loop {
        if let Some(code) = shutdown.exit_code() {
            return Ok(Outcome::Exit(code));
        }
        if entries.is_none() {
            match receiver.try_recv() {
                Ok(Ok(groups)) => {
                    entries = Some(rows(groups));
                    redraw = true;
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                    failed = true;
                    entries = Some(Vec::new());
                    redraw = true;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let query = search.text().trim().to_ascii_lowercase();
        let matches: Vec<_> = entries
            .iter()
            .flatten()
            .filter(|entry| entry.matches(&query))
            .collect();
        if redraw {
            terminal.draw(|frame| {
                let area = frame.area();
                rendered_size = (area.width, area.height);
                draw(
                    frame,
                    &matches,
                    &search,
                    selected,
                    entries.is_none(),
                    failed,
                )
            })?;
            redraw = false;
        }
        // The bounded wait also works on Windows while the key store is busy.
        let deadline = entries
            .is_none()
            .then(|| Instant::now() + Duration::from_millis(50));
        if !shutdown.wait_for_event(deadline)? || shutdown.requested() {
            continue;
        }
        let event = match event::read() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted && shutdown.requested() => {
                continue;
            }
            result => result?,
        };
        match event {
            Event::Resize(..) => redraw = true,
            Event::Paste(value) => {
                if !value.chars().any(char::is_control) && search.paste(&value) {
                    selected = 0;
                    redraw = true;
                }
            }
            Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                if key.kind == KeyEventKind::Press
                    && ((key.code == KeyCode::Esc && key.modifiers.is_empty())
                        || (key.code == KeyCode::Char('c')
                            && key.modifiers == KeyModifiers::CONTROL))
                {
                    return Ok(Outcome::Exit(ExitCode::from(1)));
                }
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                {
                    continue;
                }
                let changed = match key.code {
                    KeyCode::Enter
                        if key.kind == KeyEventKind::Press && key.modifiers.is_empty() =>
                    {
                        if let Some(entry) = matches.get(selected) {
                            let area = terminal.size()?;
                            if can_activate(rendered_size, (area.width, area.height), entry) {
                                return Ok(Outcome::Selected(entry.provider, entry.model));
                            }
                        }
                        false
                    }
                    KeyCode::Up => {
                        selected = selected.saturating_sub(1);
                        false
                    }
                    KeyCode::Down => {
                        selected = (selected + 1).min(matches.len().saturating_sub(1));
                        false
                    }
                    KeyCode::Left => {
                        search.left();
                        false
                    }
                    KeyCode::Right => {
                        search.right();
                        false
                    }
                    KeyCode::Home => {
                        search.home();
                        false
                    }
                    KeyCode::End => {
                        search.end();
                        false
                    }
                    KeyCode::Backspace => search.backspace(),
                    KeyCode::Delete => search.delete(),
                    KeyCode::Char(ch) if !ch.is_control() => search.insert(ch),
                    _ => false,
                };
                if changed {
                    selected = 0;
                }
                redraw = true;
            }
            _ => {}
        }
    }
}

fn rows(groups: Groups) -> Vec<Entry> {
    groups
        .into_iter()
        .flat_map(|group| {
            group.models.into_iter().filter_map(move |model| {
                // Never offer an ambiguous or terminal-control model identifier.
                (!model.id.is_empty()
                    && !model.id.chars().any(|ch| {
                        ch.is_control()
                            || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                    }))
                .then_some(Entry {
                    provider: group.provider_id,
                    model: model.id.as_str(),
                })
            })
        })
        .collect()
}

fn fits(width: u16, height: u16, entry: &Entry) -> bool {
    width >= 8
        && height >= 5
        && usize::from(entry.label().as_str().cell_width()) + 4 <= usize::from(width)
}

// A resize can be observed here before its input event is dispatched.
fn can_activate(rendered: (u16, u16), current: (u16, u16), entry: &Entry) -> bool {
    rendered == current && fits(rendered.0, rendered.1, entry)
}

fn draw(
    frame: &mut Frame<'_>,
    matches: &[&Entry],
    search: &Editor,
    selected: usize,
    loading: bool,
    failed: bool,
) {
    let area = frame.area();
    if area.width < 8 || area.height < 5 {
        frame.render_widget(Paragraph::new("Esc: close"), area);
        return;
    }
    let block = Block::default()
        .title(" Configured models ")
        .borders(Borders::ALL);
    let bounds = block.inner(area);
    frame.render_widget(block, area);
    let row = |offset| Rect::new(bounds.x, bounds.y + offset, bounds.width, 1);
    let (query, col) = visible_line_for_caret(search.text(), search.cursor(), bounds.width - 2);
    frame.render_widget(Paragraph::new(format!("> {query}")), row(0));
    frame.set_cursor_position((bounds.x + (col + 2).min(bounds.width - 1), bounds.y));
    let available = usize::from(bounds.height - 2);
    let first = selected.saturating_sub(available - 1);
    for (i, entry) in matches.iter().enumerate().skip(first).take(available) {
        let current = i == selected;
        let marker = if current { "> " } else { "  " };
        let style = if current {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default()
        };
        frame.render_widget(
            Paragraph::new(format!("{marker}{}", entry.label())).style(style),
            row(1 + (i - first) as u16),
        );
    }
    let hint = if failed {
        "Settings unavailable. Esc: close"
    } else if loading {
        "Loading settings. Esc: close"
    } else if matches.is_empty() && search.text().is_empty() {
        "No models. Use rejentt setup."
    } else if matches.is_empty() {
        "No matches. Esc: close"
    } else if !fits(area.width, area.height, matches[selected]) {
        "Widen to select. Esc: close"
    } else {
        "Enter: choose | Esc: close"
    };
    frame.render_widget(Paragraph::new(hint), row(bounds.height - 1));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_pipe_emits_one_bounded_identity() {
        let mut output = Vec::new();
        let result = serde_json::json!({"provider": "openai", "model": "gpt-4.1"});
        write_result(&mut output, result.clone()).unwrap();
        assert_eq!(output.iter().filter(|byte| **byte == b'\n').count(), 1);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output).unwrap(),
            result
        );

        output.clear();
        let oversized = serde_json::json!({"provider": "openai", "model": "a".repeat(512)});
        assert_eq!(
            write_result(&mut output, oversized).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(output.is_empty());
    }

    #[test]
    fn selection_requires_a_complete_frame_at_the_current_size() {
        let entry = Entry {
            provider: "openai",
            model: "gpt-4.1",
        };

        assert!(!can_activate((7, 4), (80, 24), &entry));
        assert!(!can_activate((14, 24), (80, 24), &entry));
        assert!(!can_activate((80, 24), (14, 24), &entry));
        assert!(!can_activate((80, 24), (81, 24), &entry));
        assert!(!can_activate((80, 24), (80, 25), &entry));
        assert!(can_activate((80, 24), (80, 24), &entry));
    }

    #[test]
    fn picker_search_preserves_distinct_connection_identity_and_stops_at_tiny_width() {
        let direct = Entry {
            provider: "cloudflare",
            model: "@cf/fixture",
        };
        let gateway = Entry {
            provider: "cloudflare-ai-gateway",
            model: "@cf/fixture",
        };
        assert!(direct.matches("fixture") && gateway.matches("fixture"));
        assert!(!direct.matches("gateway") && gateway.matches("gateway"));
        assert!(fits(80, 6, &gateway));
        assert!(!fits(14, 6, &gateway));
        assert!(!fits(80, 4, &gateway));
    }
}
