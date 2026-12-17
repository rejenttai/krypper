//! Explicit next-invocation input; not in-flight steering or model memory.

use rejentt::frontend::session_model::SessionModelRoute;

pub(crate) struct QueuedInput {
    pub(crate) goal: String,
    pub(crate) route: SessionModelRoute,
}

impl QueuedInput {
    pub(crate) fn matches_route(&self, current: Option<&SessionModelRoute>) -> bool {
        current == Some(&self.route)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_input_requires_the_selected_route() {
        let route = SessionModelRoute {
            provider: "openai".into(),
            model: "fixture".into(),
        };
        let queued = QueuedInput {
            goal: "follow up".into(),
            route: route.clone(),
        };
        assert!(queued.matches_route(Some(&route)));
        assert!(!queued.matches_route(None));
        let changed = SessionModelRoute {
            model: "other".into(),
            ..route
        };
        assert!(!queued.matches_route(Some(&changed)));
    }
}
