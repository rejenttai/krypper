//! Shared offline picker. Only explicit first-connection confirmation may save a default.

mod connect;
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
use rejentt::frontend::configured_models::SessionModelGroup;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

type Groups = Vec<SessionModelGroup<'static>>;

enum Outcome {
    Exit(ExitCode),
    Selected(String, &'static str),
}

enum Entry {
    Model {
        provider: String,
        model: &'static str,
    },
    Provider {
        source: Box<rejentt::frontend::provider_directory::ProviderDirectoryEntry>,
        choice: Option<(&'static str, &'static str)>,
    },
}

impl Entry {
    fn label(&self) -> String {
        match self {
            Self::Model { provider, model } => format!("{provider} / {model}"),
            Self::Provider { source, choice } => {
                format!("{} / {}", source.id, Self::method_label(source, *choice))
            }
        }
    }

    fn method_label(
        source: &rejentt::frontend::provider_directory::ProviderDirectoryEntry,
        choice: Option<(&'static str, &'static str)>,
    ) -> &'static str {
        match choice {
            Some((_, field)) => field,
            None if source.connection_methods.is_empty() => "listed only",
            None => "CLI setup",
        }
    }

    fn label_width(&self) -> u16 {
        let (provider, model_or_method) = match self {
            Self::Model { provider, model } => (provider.as_str(), *model),
            Self::Provider { source, choice } => {
                (source.id.as_str(), Self::method_label(source, *choice))
            }
        };
        provider
            .cell_width()
            .saturating_add(3)
            .saturating_add(model_or_method.cell_width())
    }

    fn matches(&self, needle: &str) -> bool {
        match self {
            Self::Model { provider, model } => {
                provider.contains(needle) || model.to_ascii_lowercase().contains(needle)
            }
            Self::Provider { source, .. } => needle.is_empty() || source.matches_search(needle),
        }
    }

    fn target(&self) -> Option<(&str, &'static str)> {
        match self {
            Self::Model { provider, model } => Some((provider.as_str(), *model)),
            Self::Provider { choice, .. } => *choice,
        }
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
    Notice(&'static str),
    Redraw,
    Close,
    Select(String, &'static str),
}

pub(super) struct ModelMenu {
    receiver: mpsc::Receiver<io::Result<Snapshot>>,
    connection: Option<connect::Step>,
    groups: Option<Groups>,
    entries: Vec<Entry>,
    search: Editor,
    selected: usize,
    failed: bool,
    rendered_size: (u16, u16),
    rendered_viewport: (u16, u16),
}

enum Snapshot {
    Configured(Groups),
    Providers(Vec<rejentt::cli::FirstConnectionChoice>, Vec<Entry>),
}

impl ModelMenu {
    fn open() -> io::Result<Self> {
        Self::open_for_chat(false)
    }

    pub(super) fn open_for_chat(connect: bool) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("configured-models".into())
            .spawn(move || {
                // The worker supplies a snapshot only, never owning the UI.
                let groups = if connect {
                    connect::directory()
                } else {
                    rejentt::cli::configured_session_model_groups_for_current_user()
                        .map(Snapshot::Configured)
                };
                let _ = sender.send(groups);
            })?;
        Ok(Self {
            receiver,
            connection: None,
            groups: None,
            entries: Vec::new(),
            search: Editor::default(),
            selected: 0,
            failed: false,
            rendered_size: (0, 0),
            rendered_viewport: (0, 0),
        })
    }

    pub(super) fn groups(&self) -> &[SessionModelGroup<'static>] {
        self.groups.as_deref().unwrap_or(&[])
    }

    pub(super) fn poll(&mut self) -> bool {
        if self.groups.is_some() || self.failed {
            return false;
        }
        match self.receiver.try_recv() {
            Ok(Ok(Snapshot::Providers(choices, entries))) => {
                self.entries = entries;
                self.connection = Some(connect::Step::Provider(choices));
                self.groups = Some(Vec::new());
                true
            }
            Ok(Ok(Snapshot::Configured(groups))) => {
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

    fn chat_width(&self) -> u16 {
        // Grow for longer real choices rather than making a choice unusable
        // on a terminal that can display it in full.
        let widest_entry = self.entries.iter().map(Entry::label_width).max();
        let review_width = match &self.connection {
            Some(connect::Step::Confirm(review)) => Some(review.label_width()),
            _ => None,
        };
        widest_entry
            .into_iter()
            .chain(review_width)
            .max()
            .unwrap_or(0)
            .saturating_add(4)
            .max(62)
    }

    pub(super) fn draw_in_chat(&mut self, frame: &mut Frame<'_>) {
        let viewport = frame.area();
        self.rendered_viewport = (viewport.width, viewport.height);
        let height = viewport.height.saturating_sub(4).clamp(5, 12);
        let area = super::modal::open(frame, self.chat_width(), height);
        self.draw_content(frame, area);
    }

    pub(super) fn handle_in_chat(&mut self, event: Event, viewport: (u16, u16)) -> MenuEffect {
        // A re-centered dialog may have the same dimensions after a terminal
        // resize. Activation still needs a frame drawn in the current viewport.
        if self.rendered_viewport != viewport {
            self.rendered_size = (0, 0);
        }
        self.handle(event, self.rendered_size)
    }

    fn draw(&mut self, frame: &mut Frame<'_>) {
        let area = frame.area();
        frame.render_widget(Clear, area);
        self.draw_content(frame, area);
    }

    fn draw_content(&mut self, frame: &mut Frame<'_>, area: Rect) {
        self.rendered_size = (area.width, area.height);
        if area.is_empty() {
            return;
        }
        let title = match self.connection.as_ref() {
            None => " Configured models | access unverified ",
            Some(connect::Step::Provider(_)) => " Connect: required key or local model ",
            Some(connect::Step::Ollama) => {
                self.draw_local_model(frame, area);
                return;
            }
            Some(connect::Step::Recovery(field)) => {
                let reason = match field {
                    Some(name) => format!("Set {name} before starting chat."),
                    None => "First setup unavailable. Check rejentt setup --status.".to_owned(),
                };
                let actions = "Enter: providers | Esc: cancel";
                let hint = "Do not paste keys here. Use rejentt setup.";
                let text = if area.height >= 3
                    && [reason.as_str(), hint, actions]
                        .iter()
                        .all(|line| line.len() <= usize::from(area.width))
                {
                    format!("{reason}\n{hint}\n{actions}")
                } else {
                    "Widen for help. Esc: cancel".into()
                };
                frame.render_widget(Paragraph::new(text), area);
                return;
            }
            Some(connect::Step::Model(_)) => " First default: choose a model ",
            Some(connect::Step::Confirm(review)) => {
                review.draw(frame, area);
                return;
            }
        };
        self.draw_list(frame, area, title);
    }

    fn draw_list(&self, frame: &mut Frame<'_>, area: Rect, title: &str) {
        if area.width < 8 || area.height < 5 {
            frame.render_widget(Paragraph::new("Esc: close"), area);
            return;
        }
        let matches = self.matches();
        let block = Block::default().title(title).borders(Borders::ALL);
        let bounds = block.inner(area);
        frame.render_widget(block, area);
        let row = |offset| Rect::new(bounds.x, bounds.y + offset, bounds.width, 1);
        let (query, col) =
            visible_line_for_caret(self.search.text(), self.search.cursor(), bounds.width - 2);
        frame.render_widget(Paragraph::new(format!("> {query}")), row(0));
        frame.set_cursor_position((bounds.x + (col + 2).min(bounds.width - 1), bounds.y));
        let available = usize::from(bounds.height - 2);
        let first = self.selected.saturating_sub(available - 1);
        for (i, entry) in matches.iter().enumerate().skip(first).take(available) {
            let current = i == self.selected;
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
        let hint = if self.failed {
            "Settings unavailable. Esc: close"
        } else if self.groups.is_none() {
            "Loading settings. Esc: close"
        } else if matches.is_empty() && self.search.text().is_empty() {
            "No models. Chat: /connect or rejentt setup."
        } else if matches.is_empty() {
            "No matches. Esc: close"
        } else if matches[self.selected].target().is_none() {
            "Not available here. Esc: close"
        } else if !fits(area.width, area.height, matches[self.selected]) {
            "Widen to select. Esc: close"
        } else {
            "Enter: choose | Esc: close"
        };
        frame.render_widget(Paragraph::new(hint), row(bounds.height - 1));
    }

    pub(super) fn handle(&mut self, event: Event, current_size: (u16, u16)) -> MenuEffect {
        if matches!(self.connection, Some(connect::Step::Recovery(_))) {
            return match event {
                Event::Resize(..) => MenuEffect::Redraw,
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    match (key.code, key.modifiers) {
                        (KeyCode::Esc, KeyModifiers::NONE)
                        | (KeyCode::Char('c'), KeyModifiers::CONTROL) => MenuEffect::Close,
                        (KeyCode::Enter, KeyModifiers::NONE)
                            if self.rendered_size == current_size && current_size != (0, 0) =>
                        {
                            let Ok(menu) = Self::open_for_chat(true) else {
                                return MenuEffect::Notice("Could not load providers.");
                            };
                            *self = menu;
                            MenuEffect::Redraw
                        }
                        _ => MenuEffect::Unchanged,
                    }
                }
                _ => MenuEffect::Unchanged,
            };
        }
        if matches!(self.connection, Some(connect::Step::Confirm(_))) {
            return self.confirm_event(event, current_size);
        }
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
                        if matches!(self.connection, Some(connect::Step::Ollama)) {
                            return self.prepare_local_model(current_size);
                        }
                        if let Some(entry) = self.matches().get(self.selected) {
                            if can_activate(self.rendered_size, current_size, entry) {
                                let Some((provider, model)) = entry.target() else {
                                    return MenuEffect::Unchanged;
                                };
                                let provider = provider.to_owned();
                                if self.connection.is_some() {
                                    return self.connect_select(&provider, model);
                                }
                                return MenuEffect::Select(provider, model);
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
            MenuEffect::Close | MenuEffect::Notice(_) => {
                return Ok(Outcome::Exit(ExitCode::from(1)))
            }
            MenuEffect::Select(provider, model) => return Ok(Outcome::Selected(provider, model)),
        }
    }
}

fn rows(groups: &[SessionModelGroup<'static>]) -> Vec<Entry> {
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
                .then_some(Entry::Model {
                    provider: group.provider_id.clone(),
                    model: model.id.as_str(),
                })
            })
        })
        .collect()
}

fn fits(width: u16, height: u16, entry: &Entry) -> bool {
    width >= 8 && height >= 5 && usize::from(entry.label_width()) + 4 <= usize::from(width)
}

// A resize can be observed here before its input event is dispatched.
fn can_activate(rendered: (u16, u16), current: (u16, u16), entry: &Entry) -> bool {
    rendered == current && fits(rendered.0, rendered.1, entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_requires_a_complete_frame_at_the_current_size() {
        let entry = Entry::Model {
            provider: "openai".into(),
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
    fn overlay_does_not_activate_an_old_frame_after_recentering() {
        use crossterm::event::KeyEvent;
        use ratatui::backend::TestBackend;

        let (_sender, receiver) = mpsc::sync_channel(1);
        let mut menu = ModelMenu {
            receiver,
            connection: None,
            groups: Some(Vec::new()),
            entries: vec![Entry::Model {
                provider: "ollama".into(),
                model: "fixture",
            }],
            search: Editor::default(),
            selected: 0,
            failed: false,
            rendered_size: (0, 0),
            rendered_viewport: (0, 0),
        };
        let enter = || Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| menu.draw_in_chat(frame)).unwrap();
        let initial_size = menu.rendered_size;
        assert!(matches!(
            menu.handle_in_chat(enter(), (82, 24)),
            MenuEffect::Unchanged | MenuEffect::Redraw
        ));

        terminal.backend_mut().resize(82, 24);
        terminal.draw(|frame| menu.draw_in_chat(frame)).unwrap();
        assert_eq!(initial_size, menu.rendered_size);
        assert!(matches!(
            menu.handle_in_chat(enter(), (82, 24)),
            MenuEffect::Select(provider, "fixture") if provider == "ollama"
        ));
    }

    #[test]
    fn picker_search_preserves_distinct_connection_identity_and_stops_at_tiny_width() {
        let direct = Entry::Model {
            provider: "cloudflare".into(),
            model: "@cf/fixture",
        };
        let gateway = Entry::Model {
            provider: "cloudflare-ai-gateway".into(),
            model: "@cf/fixture",
        };
        assert!(direct.matches("fixture") && gateway.matches("fixture"));
        assert!(!direct.matches("gateway") && gateway.matches("gateway"));
        assert!(fits(80, 6, &gateway));
        assert!(!fits(14, 6, &gateway));
        assert!(!fits(80, 4, &gateway));
    }
}
