//! Shared transcript dimensions, independent of message role and stream state.

use opentui::prelude::*;

const OUTER_CELLS: u16 = 2;
const INNER_CELLS: u16 = 3;

fn dimensions(cols: u16) -> (u16, u16, u16) {
    let outer = OUTER_CELLS.min(cols.saturating_sub(1) / 2);
    let width = cols.saturating_sub(2 * outer);
    let inner = INNER_CELLS.min(width.saturating_sub(1) / 2);
    (outer, width, inner)
}

pub(super) fn resize(transcript: &ScrollBox, cols: u16, shell_inset: u16) {
    let (outer, width, inner) = dimensions(cols);
    let scrollbar_slot = u16::from(outer > 0);
    transcript
        .align_self(Align::Start)
        .margin_edge(Edge::Left, outer.saturating_sub(shell_inset))
        .width(width + scrollbar_slot)
        .scrollbars(scrollbar_slot != 0);
    // Reserve a native scrollbar cell in the outer right gutter when it
    // appears; do not let overflow change a wrapping message's width.
    transcript
        .content_view()
        .width(width)
        .min_width(width)
        .max_width(width);
    for row in transcript.children() {
        row.padding_x(inner);
    }
}

pub(super) fn align_message(app: &App, message: &impl Widget) {
    message.padding_x(dimensions(app.size().0).2);
}
