//! Palette-aware status-heading sweep.

use super::{palette::blend, transition};
use opentui::prelude::*;
use std::time::Duration;

const HEADING_DELAY: Duration = Duration::from_millis(600);

pub(crate) fn light_band(distance: f64) -> f64 {
    let x = distance.clamp(0.0, 1.0);
    (1.0 + (std::f64::consts::PI * x).cos()) / 2.0
}

pub(crate) fn heading_spans(
    heading: &'static str,
    elapsed: Duration,
    motion: bool,
    colors: Option<(Color, Color)>,
    outgoing: Option<&'static str>,
) -> Vec<Span<'static>> {
    if !motion {
        return vec![Span::raw(heading)];
    }
    let Some((fg, bg)) = colors.filter(|_| heading.is_ascii()) else {
        return vec![Span::styled(heading, Style::new().dim())];
    };
    let mut spans = Vec::new();
    let (sweep_elapsed, reveal) = if let Some(previous) = outgoing {
        match transition::sample(elapsed) {
            transition::HeadingFrame::Fade(alpha) => {
                return vec![Span::styled(
                    previous,
                    Style::new().fg(blend(fg, bg, alpha)),
                )];
            }
            transition::HeadingFrame::Reveal(opacity) => (elapsed, opacity),
        }
    } else {
        (elapsed.saturating_sub(HEADING_DELAY), 1.0)
    };
    let edge = reveal * (heading.len() as f64 + 2.0);
    // Fixed ASCII host labels are one terminal cell per character.
    // One-second sweep every four seconds after the initial delay.
    let width = heading.len() as f64;
    let band = (width / 4.0).max(3.0);
    let travel = (width * 1.75).max(width + 2.0 * band);
    let seconds = sweep_elapsed.as_secs_f64();
    let center = (seconds % 4.0).min(1.0) * travel - band;
    for (column, ch) in heading.chars().enumerate() {
        let distance = (column as f64 + 0.5 - center).abs() / band;
        let opacity = ((edge - column as f64 - 0.5) / 2.0).clamp(0.0, 1.0);
        let shade = (0.5 + 0.5 * light_band(distance)) * opacity;
        spans.push(Span::styled(
            if opacity == 0.0 {
                " ".into()
            } else {
                ch.to_string()
            },
            Style::new().fg(blend(fg, bg, shade)),
        ));
    }
    spans
}
