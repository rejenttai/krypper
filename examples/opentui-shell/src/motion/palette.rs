//! Terminal-palette color interpolation.

use opentui::prelude::*;

pub(super) fn blend(foreground: Color, background: Color, weight: f64) -> Color {
    let channel = |fg: u8, bg: u8| {
        (f64::from(bg) + (f64::from(fg) - f64::from(bg)) * weight.clamp(0.0, 1.0)) as u8
    };
    Color::rgb(
        channel(foreground.r, background.r),
        channel(foreground.g, background.g),
        channel(foreground.b, background.b),
    )
}

