//! Runtime-owned, ephemeral reasoning choices for a native chat session.
use crate::brain::{probe_ollama_thinking, validate_model_name};
use crate::frontend::session_model::SessionModelRoute;
use std::io;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TuiReasoning {
    #[default]
    Default,
    Off,
    Thinking,
}

impl TuiReasoning {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Off => "Off",
            Self::Thinking => "Thinking",
        }
    }

    fn value(self) -> Option<bool> {
        match self {
            Self::Default => None,
            Self::Off => Some(false),
            Self::Thinking => Some(true),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct TuiReasoningState(Option<(SessionModelRoute, TuiReasoning)>);

#[derive(Clone, Debug, Default)]
pub struct TuiReasoningTurn(Option<(SessionModelRoute, TuiReasoning)>);

pub fn tui_reasoning_options(route: &SessionModelRoute) -> io::Result<Vec<TuiReasoning>> {
    let mut options = vec![TuiReasoning::Default];
    if route.provider == "ollama" {
        validate_model_name(&route.model)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        let supported = probe_ollama_thinking(&route.model)?;
        if supported.disable {
            options.push(TuiReasoning::Off);
        }
        if supported.enable {
            options.push(TuiReasoning::Thinking);
        }
    }
    Ok(options)
}

impl TuiReasoningState {
    pub fn clear(&mut self) {
        self.0 = None;
    }

    pub fn selected(&self, route: &SessionModelRoute) -> TuiReasoning {
        self.0
            .as_ref()
            .filter(|(selected, _)| selected == route)
            .map_or(TuiReasoning::Default, |(_, choice)| *choice)
    }

    pub fn select(
        &mut self,
        route: &SessionModelRoute,
        choice: TuiReasoning,
    ) -> io::Result<TuiReasoning> {
        if choice == TuiReasoning::Default {
            self.clear();
        } else if tui_reasoning_options(route)?.contains(&choice) {
            self.0 = Some((route.clone(), choice));
        } else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "reasoning option unsupported for this provider and model",
            ));
        }
        Ok(choice)
    }

    pub fn snapshot(&self, route: &SessionModelRoute) -> TuiReasoningTurn {
        TuiReasoningTurn(self.0.clone().filter(|(selected, _)| selected == route))
    }
}

impl TuiReasoningTurn {
    pub(super) fn value_for(&self, route: &SessionModelRoute) -> io::Result<Option<bool>> {
        match &self.0 {
            None => Ok(None),
            Some((selected, choice)) if selected == route => Ok(choice.value()),
            Some(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reasoning selection belongs to a different provider or model",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(provider: &str) -> SessionModelRoute {
        SessionModelRoute {
            provider: provider.into(),
            model: "fixture".into(),
            connection_binding: None,
        }
    }

    #[test]
    fn no_override_on_unrecognized_routes_and_stale_snapshots_reject() {
        let local = route("ollama");
        let other = route("anthropic");
        let mut state = TuiReasoningState(Some((local.clone(), TuiReasoning::Off)));
        assert_eq!(state.selected(&other), TuiReasoning::Default);
        assert_eq!(
            state.snapshot(&local).value_for(&local).unwrap(),
            Some(false)
        );
        assert!(state.snapshot(&local).value_for(&other).is_err());
        assert_eq!(state.snapshot(&other).value_for(&other).unwrap(), None);
        assert_eq!(
            tui_reasoning_options(&other).unwrap(),
            vec![TuiReasoning::Default]
        );
        assert!(state.select(&other, TuiReasoning::Thinking).is_err());
        assert_eq!(
            state.select(&other, TuiReasoning::Default).unwrap(),
            TuiReasoning::Default
        );
        assert_eq!(state.selected(&local), TuiReasoning::Default);
    }
}
