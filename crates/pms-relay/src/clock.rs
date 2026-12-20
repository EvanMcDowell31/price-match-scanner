//! Wall-clock time that moves with tokio's clock.

use jiff::Timestamp;
use tokio::time::Instant;

/// `now()` is a start time plus the tokio time elapsed since, so a test with
/// paused time moves timestamps (`fetched_at`, the UPCitemdb reset) and
/// `Instant`s (TTLs, rate windows) together.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    wall: Timestamp,
    mono: Instant,
}

impl Clock {
    /// Starts at the system time.
    pub fn system() -> Self {
        Self::starting_at(Timestamp::now())
    }

    /// Starts at `wall`, now.
    pub fn starting_at(wall: Timestamp) -> Self {
        Self {
            wall,
            mono: Instant::now(),
        }
    }

    pub fn now(&self) -> Timestamp {
        self.wall
            .checked_add(self.mono.elapsed())
            .unwrap_or(Timestamp::MAX)
    }

    pub fn instant(&self) -> Instant {
        Instant::now()
    }
}
