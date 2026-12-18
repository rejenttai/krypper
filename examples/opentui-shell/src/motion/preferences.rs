//! Presentation preferences; no task or provider authority.

pub(crate) fn terminal_has_truecolor() -> bool {
    std::env::var("COLORTERM")
        .ok()
        .is_some_and(|value| matches!(value.to_ascii_lowercase().as_str(), "truecolor" | "24bit"))
        || std::env::var("TERM")
            .ok()
            .is_some_and(|value| value.ends_with("-direct") || value.ends_with("-truecolor"))
}

pub(crate) fn animations_enabled() -> bool {
    !std::env::var("REJENTT_TUI_REDUCED_MOTION")
        .ok()
        .is_some_and(|value| matches!(value.as_str(), "1" | "true"))
}
