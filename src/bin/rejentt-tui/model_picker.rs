//! Standalone picker: a selection is a route descriptor, not a task or a write.

use super::{run_terminal_session, terminal_output, Shutdown, TerminalGuard};
use crate::editor::{visible_line_for_caret, Editor};
use crossterm::event::{self, EnableBracketedPaste, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::{execute, terminal::EnterAlternateScreen};
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::CellWidth;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::{Frame, Terminal};
use rejentt::frontend::configured_models::ConfiguredModelGroup;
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

pub(super) fn run() -> io::Result<ExitCode> {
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
    let menu = ModelMenu::open()?;
    let mut guard = TerminalGuard::enable_raw_mode(cleanup)?;
    let started = execute!(display, EnterAlternateScreen).and_then(|()| {
        guard.paste_mode = true;
        execute!(display, EnableBracketedPaste)
    });
    let result = run_terminal_session(
        || started,
        || {
            let mut terminal = Terminal::new(CrosstermBackend::new(display))?;
            interact(&mut terminal, &shutdown, menu)
        },
        || guard.finish(),
    )?;
    if let Some(code) = shutdown.exit_code() {
        return Ok(code);
    }
    match result {
        Outcome::Exit(code) => Ok(code),
        Outcome::Selected(provider, model) => {
            let (mut display, _) = terminal_output::open()?;
            writeln!(
                display,
                "{}",
                serde_json::json!({"provider": provider, "model": model})
            )?;
            display.flush()?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

type PickerTerminal = Terminal<CrosstermBackend<terminal_output::TerminalOutput>>;

/// Input consumed by either the standalone screen or the chat modal.
pub(super) enum MenuEffect {
    Unchanged,
    Redraw,
    Close,
    Select(&'static str, &'static str),
}

pub(super) struct ModelMenu {
    receiver: mpsc::Receiver<io::Result<Groups>>,
    groups: Option<Groups>,
    entries: Vec<Entry>,
    search: Editor,
    selected: usize,
    failed: bool,
    rendered_size: (u16, u16),
}

impl ModelMenu {
    pub(super) fn open() -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("configured-models".into())
            .spawn(move || {
                // The worker supplies a snapshot only, never owning the UI.
                let groups = rejentt::cli::configured_model_groups_for_current_user();
                let _ = sender.send(groups);
            })?;
        Ok(Self {
            receiver,
            groups: None,
            entries: Vec::new(),
            search: Editor::default(),
            selected: 0,
            failed: false,
            rendered_size: (0, 0),
        })
    }

    pub(super) fn groups(&self) -> &[ConfiguredModelGroup<'static>] {
        self.groups.as_deref().unwrap_or(&[])
    }

    pub(super) fn poll(&mut self) -> bool {
        if self.groups.is_some() || self.failed {
            return false;
        }
        match self.receiver.try_recv() {
            Ok(Ok(groups)) => {
                self.entries = rows(&groups);
                self.groups = Some(groups);
                true
            }
            Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                self.failed = true;
                true
            }
            Err(TryRecvError::Empty) => false,
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        (self.groups.is_none() && !self.failed).then(|| Instant::now() + Duration::from_millis(50))
    }

    fn matches(&self) -> Vec<&Entry> {
        let query = self.search.text().trim().to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|entry| entry.matches(&query))
            .collect()
    }

    pub(super) fn draw(&mut self, frame: &mut Frame<'_>) {
        let area = frame.area();
        self.rendered_size = (area.width, area.height);
        frame.render_widget(Clear, area);
        draw(
            frame,
            &self.matches(),
            &self.search,
            self.selected,
            self.groups.is_none() && !self.failed,
            self.failed,
        );
    }

    pub(super) fn handle(&mut self, event: Event, current_size: (u16, u16)) -> MenuEffect {
        match event {
            Event::Resize(..) => MenuEffect::Redraw,
            Event::Paste(value) => {
                if !value.chars().any(char::is_control) && self.search.paste(&value) {
                    self.selected = 0;
                    MenuEffect::Redraw
                } else {
                    MenuEffect::Unchanged
                }
            }
            Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                if key.kind == KeyEventKind::Press
                    && ((key.code == KeyCode::Esc && key.modifiers.is_empty())
                        || (key.code == KeyCode::Char('c')
                            && key.modifiers == KeyModifiers::CONTROL))
                {
                    return MenuEffect::Close;
                }
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                {
                    return MenuEffect::Unchanged;
                }
                let changed = match key.code {
                    KeyCode::Enter
                        if key.kind == KeyEventKind::Press && key.modifiers.is_empty() =>
                    {
                        if let Some(entry) = self.matches().get(self.selected) {
                            if can_activate(self.rendered_size, current_size, entry) {
                                return MenuEffect::Select(entry.provider, entry.model);
                            }
                        }
                        false
                    }
                    KeyCode::Up => {
                        self.selected = self.selected.saturating_sub(1);
                        false
                    }
                    KeyCode::Down => {
                        self.selected =
                            (self.selected + 1).min(self.matches().len().saturating_sub(1));
                        false
                    }
                    KeyCode::Left => {
                        self.search.left();
                        false
                    }
                    KeyCode::Right => {
                        self.search.right();
                        false
                    }
                    KeyCode::Home => {
                        self.search.home();
                        false
                    }
                    KeyCode::End => {
                        self.search.end();
                        false
                    }
                    KeyCode::Backspace => self.search.backspace(),
                    KeyCode::Delete => self.search.delete(),
                    KeyCode::Char(ch) if !ch.is_control() => self.search.insert(ch),
                    _ => false,
                };
                if changed {
                    self.selected = 0;
                }
                MenuEffect::Redraw
            }
            _ => MenuEffect::Unchanged,
        }
    }
}

fn interact(
    terminal: &mut PickerTerminal,
    shutdown: &Shutdown,
    mut menu: ModelMenu,
) -> io::Result<Outcome> {
    let mut redraw = true;
    loop {
        if let Some(code) = shutdown.exit_code() {
            return Ok(Outcome::Exit(code));
        }
        redraw |= menu.poll();
        if redraw {
            terminal.draw(|frame| menu.draw(frame))?;
            redraw = false;
        }
        if !shutdown.wait_for_event(menu.deadline())? || shutdown.requested() {
            continue;
        }
        let event = match event::read() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted && shutdown.requested() => {
                continue;
            }
            result => result?,
        };
        let size = terminal.size()?;
        match menu.handle(event, (size.width, size.height)) {
            MenuEffect::Unchanged => {}
            MenuEffect::Redraw => redraw = true,
            MenuEffect::Close => return Ok(Outcome::Exit(ExitCode::from(1))),
            MenuEffect::Select(provider, model) => return Ok(Outcome::Selected(provider, model)),
        }
    }
}

fn rows(groups: &Groups) -> Vec<Entry> {
    groups
        .iter()
        .flat_map(|group| {
            group.models.iter().copied().filter_map(move |model| {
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
