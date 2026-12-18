//! Frame cadence on the existing OpenTUI event loop.

use std::time::Duration;

pub(crate) const FRAME_INTERVAL: Duration = Duration::from_millis(32);

pub(crate) fn status_interval(motion: bool) -> Duration {
    if motion {
        FRAME_INTERVAL
    } else {
        Duration::from_secs(1)
    }
}
