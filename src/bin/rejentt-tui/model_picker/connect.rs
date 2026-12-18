//! First-time setup shares the picker, never the active session selection.
use super::*;
use rejentt::cli::{FirstConnection, FirstConnectionChoice, FirstConnectionSave};

pub(super) fn directory() -> io::Result<Snapshot> {
    let choices = FirstConnection::choices()?;
    let mut entries: Vec<_> = rejentt::frontend::provider_directory::browse()?
        .into_iter()
        .map(|source| {
            // Only an exact built-in identity is actionable. A catalog ID
            // or alias may match a search, but cannot grant a new route.
            let choice = if source.id == "ollama"
                && source.connection_methods.contains(
                    &rejentt::frontend::provider_directory::ProviderConnectionMethod::LocalRuntime,
                ) {
                Some(("ollama", "manual local model"))
            } else {
                choices
                    .iter()
                    .find(|c| c.provider_id == source.id)
                    .map(|c| (c.provider_id, c.env_name))
            };
            Entry::Provider {
                source: Box::new(source),
                choice,
            }
        })
        .collect();
    entries.sort_by_key(|entry| entry.target().is_none());
    Ok(Snapshot::Providers(choices, entries))
}

pub(super) enum Step {
    Provider(Vec<FirstConnectionChoice>),
    Model(&'static str),
    Recovery(Option<&'static str>),
    Ollama,
    Confirm(Review),
}

pub(super) struct Review {
    pending: Box<FirstConnection>,
    label: String,
    busy: bool,
}

const SAVE: &str = "Y: save default | Esc: cancel";
const BUSY: &str = "Busy. Y: retry | Esc: cancel";
const SCOPE: &str = "Default for chat & CLI tasks.";

impl Review {
    fn fits(label: &str, (width, height): (u16, u16)) -> bool {
        height >= 5
            && [label, SAVE, BUSY, SCOPE]
                .iter()
                .all(|s| usize::from(s.cell_width()) + 2 <= usize::from(width))
    }

    pub(super) fn label_width(&self) -> u16 {
        self.label.cell_width()
    }

    pub(super) fn draw(&self, frame: &mut Frame<'_>, area: Rect) {
        if !Self::fits(&self.label, (area.width, area.height)) {
            frame.render_widget(Paragraph::new("Widen to save. Esc: cancel"), area);
            return;
        }
        let block = Block::default()
            .title(" Save first model? ")
            .borders(Borders::ALL);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let hint = if self.busy { BUSY } else { SAVE };
        frame.render_widget(
            Paragraph::new(format!("{}\n{SCOPE}\n{hint}", self.label)),
            inner,
        );
    }
}

impl ModelMenu {
    pub(super) fn connect_select(&mut self, provider: &str, model: &'static str) -> MenuEffect {
        match self.connection.as_ref() {
            Some(Step::Provider(_)) if provider == "ollama" => {
                self.entries.clear();
                self.search = Editor::default();
                self.selected = 0;
                self.connection = Some(Step::Ollama);
            }
            Some(Step::Provider(choices)) => {
                let Some(choice) = choices.iter().find(|c| c.provider_id == provider) else {
                    return MenuEffect::Close;
                };
                self.entries = rows(&[SessionModelGroup {
                    provider_id: provider.into(),
                    label: choice.label.into(),
                    catalog_provider_id: None,
                    connection_binding: None,
                    models: choice.models.clone(),
                }]);
                self.search = Editor::default();
                self.selected = 0;
                self.connection = Some(Step::Model(choice.env_name));
            }
            Some(Step::Model(field)) => {
                let pending = match FirstConnection::prepare(provider, model) {
                    Ok(pending) => pending,
                    Err(error) => {
                        // The field comes from the trusted choice, not a catalog row or error.
                        let missing = (error.kind() == io::ErrorKind::NotFound).then_some(*field);
                        self.connection = Some(Step::Recovery(missing));
                        self.rendered_size = (0, 0);
                        return MenuEffect::Redraw;
                    }
                };
                self.connection = Some(Step::Confirm(Review {
                    pending: Box::new(pending),
                    label: format!("{provider} / {model}"),
                    busy: false,
                }));
            }
            _ => return MenuEffect::Close,
        }
        self.rendered_size = (0, 0);
        MenuEffect::Redraw
    }

    pub(super) fn draw_local_model(&self, frame: &mut Frame<'_>, area: Rect) {
        if area.width < 30 || area.height < 5 {
            frame.render_widget(Paragraph::new("Widen to edit. Esc: cancel"), area);
            return;
        }
        let block = Block::default()
            .title(" Ollama: local model ID ")
            .borders(Borders::ALL);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let (query, col) =
            visible_line_for_caret(self.search.text(), self.search.cursor(), inner.width - 2);
        frame.render_widget(
            Paragraph::new(format!(
                "> {query}\nNo probe or download.\nEnter: review | Esc: cancel"
            )),
            inner,
        );
        frame.set_cursor_position((inner.x + (col + 2).min(inner.width - 1), inner.y));
    }

    pub(super) fn prepare_local_model(&mut self, size: (u16, u16)) -> MenuEffect {
        if self.rendered_size != size || size.0 < 30 || size.1 < 5 {
            return MenuEffect::Unchanged;
        }
        let model = self.search.text();
        let Ok(pending) = FirstConnection::prepare_ollama(model) else {
            return MenuEffect::Notice("Check the local model ID or use rejentt setup.");
        };
        self.connection = Some(Step::Confirm(Review {
            pending: Box::new(pending),
            label: format!("ollama / {model}"),
            busy: false,
        }));
        self.rendered_size = (0, 0);
        MenuEffect::Redraw
    }

    pub(super) fn confirm_event(&mut self, event: Event, size: (u16, u16)) -> MenuEffect {
        let Event::Key(key) = event else {
            return if matches!(event, Event::Resize(..)) {
                MenuEffect::Redraw
            } else {
                MenuEffect::Unchanged
            };
        };
        if key.kind != KeyEventKind::Press {
            return MenuEffect::Unchanged;
        }
        if (key.code == KeyCode::Esc && key.modifiers.is_empty())
            || (key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL)
        {
            return MenuEffect::Close;
        }
        if !matches!(key.code, KeyCode::Char('y' | 'Y'))
            || !(key.modifiers - KeyModifiers::SHIFT).is_empty()
            || self.rendered_size != size
            || !matches!(&self.connection, Some(Step::Confirm(review)) if Review::fits(&review.label, size))
        {
            return MenuEffect::Unchanged;
        }
        let Some(Step::Confirm(review)) = self.connection.as_mut() else {
            return MenuEffect::Close;
        };
        let outcome = review.pending.confirm();
        if matches!(outcome, Ok(FirstConnectionSave::Busy)) {
            review.busy = true;
            return MenuEffect::Redraw;
        }
        self.connection = None;
        MenuEffect::Notice(match outcome {
            Ok(FirstConnectionSave::Saved) => {
                "Chat and CLI default saved. Not verified. Start a new chat to use it."
            }
            Ok(FirstConnectionSave::CommittedWithoutSync) => {
                "Default written; sync failed. Check rejentt setup --status. Start a new chat."
            }
            Ok(FirstConnectionSave::Busy) => unreachable!("busy keeps confirmation open"),
            Err(_) => "Could not save. Check rejentt setup --status.",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_never_promotes_aliases_or_catalog_only_providers() {
        let Snapshot::Providers(choices, entries) = directory().unwrap() else {
            panic!("not a directory")
        };
        assert_eq!(
            entries.len(),
            rejentt::frontend::provider_directory::browse()
                .unwrap()
                .len()
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.target().is_some())
                .count(),
            choices.len() + 1
        );
        assert!(entries
            .iter()
            .any(|entry| entry.label().ends_with("/ listed only")));
        for entry in entries {
            let Entry::Provider { source, choice } = &entry else {
                panic!("not a provider")
            };
            for alias in source.aliases {
                assert!(entry.matches(alias));
            }
            if let Some((id, _)) = choice {
                assert_eq!(*id, source.id);
            }
            if source.connection_methods.is_empty() {
                assert!(entry.target().is_none());
            }
        }
    }

    #[test]
    fn directory_offers_only_declared_fields_without_account_or_entitlement_claims() {
        let Snapshot::Providers(choices, entries) = directory().unwrap() else {
            panic!("not a directory")
        };
        for entry in &entries {
            let Entry::Provider { source, .. } = entry else {
                panic!("not a provider")
            };
            assert_eq!((source.configured, source.live_verified), (None, None));
            if let Some((id, field)) = entry.target() {
                if id == "ollama" {
                    assert!(source.connection_fields.is_empty());
                    continue;
                }
                let [declared] = source.connection_fields.as_slice() else {
                    panic!("expected one key for {id}")
                };
                assert!(declared.required && declared.secret);
                assert_eq!(field, declared.name);
                let choice = choices.iter().find(|c| c.provider_id == id).unwrap();
                assert!(!choice.models.is_empty());
                assert!(choice
                    .models
                    .iter()
                    .all(|model| source.catalog_ids.contains(&model.provider)));
            }
        }
        let cloudflare = entries
            .iter()
            .find(|row| row.label().starts_with("cloudflare / "))
            .unwrap();
        assert_eq!(cloudflare.label(), "cloudflare / CLI setup");
        assert!(cloudflare.target().is_none());
    }

    #[test]
    fn require_visible_model_and_confirmation_before_saving() {
        assert!(Review::fits("openai / gpt-4.1", (32, 5)));
        assert!(!Review::fits("openai / gpt-4.1", (32, 4)));
        assert!(!Review::fits("openai / gpt-4.1", (24, 6)));
        assert!(!Review::fits(&"A".repeat(31), (32, 6)));
    }
    #[cfg(unix)]
    #[test]
    fn confirmation_requires_a_review_rendered_at_the_current_size() {
        use crossterm::event::KeyEvent;
        use ratatui::backend::TestBackend;
        use std::{fs, process::Command};

        const CHILD: &str = "REJENTT_TEST_CONNECTION_RESIZE_CONFIG";
        let Some(config) = std::env::var_os(CHILD) else {
            // Isolate HOME and settings without changing the other tests' environment.
            let dir = tempfile::tempdir().unwrap();
            let result = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "model_picker::connect::tests::confirmation_requires_a_review_rendered_at_the_current_size",
                    "--nocapture",
                ])
                .env(CHILD, dir.path())
                .env("HOME", dir.path())
                .env("XDG_CONFIG_HOME", dir.path())
                .env_remove("REJENTT_CONFIG")
                .output()
                .unwrap();
            assert!(
                result.status.success()
                    && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                "stdout: {}\nstderr: {}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        };
        let path = std::path::PathBuf::from(config).join("rejentt/config.toml");
        let mut menu = ModelMenu::open_for_chat(true).unwrap();
        let label = "ollama / fixture-model";
        menu.connection = Some(Step::Confirm(Review {
            pending: Box::new(FirstConnection::prepare_ollama("fixture-model").unwrap()),
            label: label.into(),
            busy: false,
        }));
        let original = (56, 9);
        let resized = (60, 9);
        assert!(Review::fits(label, original) && Review::fits(label, resized));
        let mut terminal = Terminal::new(TestBackend::new(original.0, original.1)).unwrap();
        terminal.draw(|frame| menu.draw(frame)).unwrap();
        let yes = || Event::Key(KeyEvent::new(KeyCode::Char('Y'), KeyModifiers::SHIFT));
        assert!(matches!(
            menu.confirm_event(yes(), resized),
            MenuEffect::Unchanged
        ));
        assert!(matches!(menu.connection, Some(Step::Confirm(_))));
        assert!(!path.exists());

        let mut terminal = Terminal::new(TestBackend::new(resized.0, resized.1)).unwrap();
        terminal.draw(|frame| menu.draw(frame)).unwrap();
        assert!(matches!(
            menu.confirm_event(yes(), resized),
            MenuEffect::Notice(
                "Chat and CLI default saved. Not verified. Start a new chat to use it."
            )
        ));
        let saved = fs::read_to_string(path).unwrap();
        assert!(saved.contains("provider = \"ollama\"") || saved.contains("provider = 'ollama'"));
        assert!(saved.contains("fixture-model"));
        assert!(menu.connection.is_none());
    }
}
