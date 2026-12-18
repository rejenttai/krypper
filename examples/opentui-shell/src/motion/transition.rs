//! Time-based handoff between trusted status headings.

use std::time::Duration;

pub(super) enum HeadingFrame {
    Fade(f64),
    Reveal(f64),
}

pub(super) fn sample(elapsed: Duration) -> HeadingFrame {
    let seconds = elapsed.as_secs_f64();
    if seconds < 0.1 {
        HeadingFrame::Fade(0.5 * (1.0 - seconds / 0.1))
    } else {
        HeadingFrame::Reveal((1.08 * seconds / 0.74 - 0.08).clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_then_reveal_reaches_full_visibility() {
        assert!(matches!(sample(Duration::ZERO), HeadingFrame::Fade(x) if x == 0.5));
        assert!(
            matches!(sample(Duration::from_millis(100)), HeadingFrame::Reveal(x) if x > 0.0 && x < 1.0)
        );
        assert!(matches!(sample(Duration::from_secs(1)), HeadingFrame::Reveal(x) if x == 1.0));
    }
}
