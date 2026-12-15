use std::ops::Range;

use ratatui::text::Text;
use ratatui::widgets::{Paragraph, Wrap};

/// A local viewport over a bounded fixture reply, not a history store.
#[derive(Default)]
pub(crate) struct ReplyViewport {
    reading_row: Option<u16>,
    last_top: u16,
    height: u16,
    recorded_layout: Option<RecordedLayout>,
    fold_ranges: Vec<Range<usize>>,
}

#[derive(Default)]
struct RecordedLayout {
    width: u16,
    folded_diffs: bool,
    lines: Vec<SourceLine>,
}

struct SourceLine {
    source: Range<usize>,
    wrapped_rows: usize,
    folded: bool,
}

impl ReplyViewport {
    pub(crate) fn start_at_top() -> Self {
        Self {
            reading_row: Some(0),
            recorded_layout: Some(RecordedLayout::default()),
            ..Self::default()
        }
    }

    pub(super) fn measure(&mut self, wrapped_rows: usize, height: u16) -> u16 {
        if height == 0
            && self.height != 0
            && self.recorded_layout.is_some()
            && self.reading_row.is_some()
        {
            self.reading_row = Some(self.top());
        }
        self.height = height;
        // The fixture adapter caps text at 1024 bytes. Saturate defensively to
        // the offset range of Paragraph, and never subtract in the u16 domain.
        self.last_top =
            u16::try_from(wrapped_rows.saturating_sub(usize::from(height))).unwrap_or(u16::MAX);
        self.top()
    }

    pub(crate) fn set_recorded_fold_ranges(&mut self, ranges: Vec<Range<usize>>) {
        if self.recorded_layout.is_some() {
            self.fold_ranges = ranges;
        }
    }

    pub(super) fn reflow_recorded(&mut self, text: &Text<'_>, width: u16, folded_diffs: bool) {
        // A hidden body has no visible row to clamp to; keep its last pin.
        let visible_top = usize::from(if self.height == 0 {
            self.reading_row.unwrap_or(0)
        } else {
            self.top()
        });
        let Some(layout) = self.recorded_layout.as_mut() else {
            return;
        };
        if layout.width == width && layout.folded_diffs == folded_diffs {
            return;
        }
        // A folded line represents its source range, not the literal summary
        // text. Preserve a reader's source position, never a stale screen row.
        let anchor = self.reading_row.and_then(|_| {
            let mut row = visible_top;
            for line in &layout.lines {
                if row < line.wrapped_rows {
                    return Some((line.source.start, if line.folded { 0 } else { row }));
                }
                row -= line.wrapped_rows;
            }
            None
        });
        let mut next_source = 0;
        let mut ranges = self.fold_ranges.iter().peekable();
        layout.lines = text
            .lines
            .iter()
            .map(|line| {
                let folded = ranges
                    .peek()
                    .is_some_and(|range| range.start == next_source);
                let source = if folded {
                    ranges.next().expect("fold range at this line").clone()
                } else {
                    next_source..next_source + 1
                };
                next_source = source.end;
                let wrapped_rows = Paragraph::new(line.clone())
                    .wrap(Wrap { trim: false })
                    .line_count(width);
                SourceLine {
                    source,
                    wrapped_rows,
                    folded,
                }
            })
            .collect();
        layout.width = width;
        layout.folded_diffs = folded_diffs;
        if let Some((source, wrapped_row)) = anchor {
            let mut row = 0usize;
            for line in &layout.lines {
                if line.source.contains(&source) {
                    if !line.folded {
                        row += wrapped_row.min(line.wrapped_rows.saturating_sub(1));
                    }
                    self.reading_row = Some(u16::try_from(row).unwrap_or(u16::MAX));
                    break;
                }
                row += line.wrapped_rows;
            }
        }
    }

    pub(super) fn top(&self) -> u16 {
        self.reading_row
            .map_or(self.last_top, |row| row.min(self.last_top))
    }

    pub(super) fn has_newer_rows_below(&self) -> bool {
        self.top() < self.last_top
    }

    pub(crate) fn jump_to_start(&mut self) -> bool {
        self.reading_row.replace(0) != Some(0)
    }

    pub(crate) fn follow_tail(&mut self) -> bool {
        self.reading_row.take().is_some()
    }

    pub(crate) fn line_up(&mut self) -> bool {
        self.scroll_up(1)
    }

    pub(crate) fn line_down(&mut self) -> bool {
        self.scroll_down(1)
    }

    pub(crate) fn page_up(&mut self) -> bool {
        self.scroll_up(self.height)
    }

    pub(crate) fn page_down(&mut self) -> bool {
        self.scroll_down(self.height)
    }

    fn scroll_up(&mut self, rows: u16) -> bool {
        let top = self.top();
        if self.height == 0 || (top == 0 && self.reading_row.is_some()) {
            return false;
        }
        // Enter reading mode even before the first overflow.
        self.reading_row = Some(top.saturating_sub(rows));
        true
    }

    fn scroll_down(&mut self, rows: u16) -> bool {
        if self.height == 0 || self.reading_row.is_none() {
            return false;
        }
        let next = self.top().saturating_add(rows);
        self.reading_row = (next < self.last_top).then_some(next);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_fold_keeps_the_following_source_line_and_maps_hidden_rows() {
        let full = Text::raw("before\none\ntwo\nthree\nafter\ntail\nend");
        let folded = Text::raw("before\n[Diff hidden]\nafter\ntail\nend");
        let mut viewport = ReplyViewport::start_at_top();
        viewport.reflow_recorded(&full, 16, false);
        viewport.measure(7, 2);
        for _ in 0..4 {
            assert!(viewport.line_down());
        }
        viewport.set_recorded_fold_ranges(std::iter::once(1..4).collect());
        viewport.reflow_recorded(&folded, 16, true);
        assert_eq!(viewport.measure(5, 2), 2);

        viewport.set_recorded_fold_ranges(Vec::new());
        viewport.reflow_recorded(&full, 16, false);
        assert_eq!(viewport.measure(7, 2), 4);

        assert!(viewport.line_up());
        viewport.set_recorded_fold_ranges(std::iter::once(1..4).collect());
        viewport.reflow_recorded(&folded, 8, true);
        assert_eq!(viewport.measure(6, 2), 1);
    }

    #[test]
    fn fold_reflow_keeps_tail_mode_and_clamps_a_pinned_reader() {
        let full = Text::raw("before\none\ntwo\nthree\nafter\ntail\nend");
        let folded = Text::raw("before\nsaved summary\nafter\ntail\nend");
        let ranges = || std::iter::once(1..4).collect();
        let mut viewport = ReplyViewport::start_at_top();
        viewport.reflow_recorded(&full, 16, false);
        viewport.measure(7, 1);
        for _ in 0..5 {
            assert!(viewport.line_down());
        }
        viewport.set_recorded_fold_ranges(ranges());
        viewport.reflow_recorded(&folded, 16, true);
        assert_eq!(viewport.measure(5, 4), 1);
        assert!(viewport.reading_row.is_some());
        assert!(viewport.follow_tail());
        viewport.set_recorded_fold_ranges(Vec::new());
        viewport.reflow_recorded(&full, 16, false);
        assert_eq!(viewport.measure(7, 2), 5);
        assert!(viewport.reading_row.is_none());

        let mut live = ReplyViewport::default();
        live.measure(7, 2);
        live.line_up();
        live.set_recorded_fold_ranges(ranges());
        live.reflow_recorded(&folded, 16, true);
        assert_eq!(live.reading_row, Some(4));
        assert!(live.fold_ranges.is_empty());
    }
    #[test]
    fn unfolding_an_all_visible_capture_pins_the_actual_top() {
        let full = Text::raw("before\none\ntwo\nthree\nafter\ntail\nend");
        let folded = Text::raw("before\nsaved summary\nafter\ntail\nend");
        let mut viewport = ReplyViewport::start_at_top();
        viewport.reflow_recorded(&full, 16, false);
        viewport.measure(7, 1);
        for _ in 0..4 {
            assert!(viewport.line_down());
        }
        viewport.set_recorded_fold_ranges(std::iter::once(1..4).collect());
        viewport.reflow_recorded(&folded, 16, true);
        assert_eq!(viewport.measure(5, 5), 0);
        viewport.set_recorded_fold_ranges(Vec::new());
        viewport.reflow_recorded(&full, 16, false);
        assert_eq!(viewport.measure(7, 5), 0);
    }
    #[test]
    fn restoring_a_hidden_capture_preserves_the_last_visible_anchor() {
        let full = Text::raw("before words\none\ntwo\nthree\nafter\ntail\nend");
        for (previous_height, expected) in [(2, 5), (7, 0)] {
            let mut viewport = ReplyViewport::start_at_top();
            viewport.reflow_recorded(&full, 16, false);
            viewport.measure(7, 2);
            for _ in 0..4 {
                assert!(viewport.line_down());
            }
            viewport.measure(7, previous_height);
            viewport.measure(0, 0);
            viewport.measure(0, 0);
            viewport.reflow_recorded(&full, 8, false);
            assert_eq!(viewport.measure(8, 2), expected);
            assert!(viewport.reading_row.is_some());
        }
    }
}
