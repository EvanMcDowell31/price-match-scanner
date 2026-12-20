//! Rate limits (docs/PLAN.md 6.1): each device token's, and the relay's own
//! budget for each upstream.

use std::collections::VecDeque;
use std::time::Duration;

use jiff::Timestamp;
use tokio::time::Instant;

/// Requests per device token in [`TOKEN_SHORT_WINDOW`].
pub const TOKEN_SHORT_LIMIT: usize = 30;
pub const TOKEN_SHORT_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Requests per device token in [`TOKEN_DAILY_WINDOW`].
pub const TOKEN_DAILY_LIMIT: usize = 300;
pub const TOKEN_DAILY_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

/// Keepa calls a minute: the Starter plan's 20 tokens, one per product lookup.
pub const KEEPA_PER_MINUTE: usize = 20;
/// Best Buy calls a second.
pub const BESTBUY_PER_SECOND: usize = 5;
/// UPCitemdb trial calls a day; the upstream allows 100 per IP address.
pub const UPCITEMDB_PER_DAY: u32 = 90;

/// How long the relay waits before calling an upstream whose allowance ran
/// out when the upstream gave no reset time.
pub const QUOTA_FALLBACK: Duration = Duration::from_secs(60 * 60);

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Whole seconds for `Retry-After`, rounded up, at least 1.
pub fn retry_secs(wait: Duration) -> u64 {
    (wait.as_secs() + u64::from(wait.subsec_nanos() > 0)).max(1)
}

/// At most `limit` events in any `window`: a log of the latest event times.
#[derive(Debug)]
pub struct SlidingWindow {
    limit: usize,
    window: Duration,
    events: VecDeque<Instant>,
}

impl SlidingWindow {
    pub fn new(limit: usize, window: Duration) -> Self {
        Self {
            limit,
            window,
            events: VecDeque::with_capacity(limit),
        }
    }

    /// How long until there is room, or `None` when there is room now.
    fn wait(&mut self, now: Instant) -> Option<Duration> {
        while self
            .events
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= self.window)
        {
            self.events.pop_front();
        }
        if self.events.len() < self.limit {
            return None;
        }
        let oldest = self.events.front().copied().unwrap_or(now);
        Some((oldest + self.window).saturating_duration_since(now))
    }

    /// Records an event at `now` when there is room; else says how long to wait.
    pub fn try_acquire(&mut self, now: Instant) -> Result<(), Duration> {
        acquire_all(&mut [self], now)
    }
}

/// Records one event in every window, or in none, with the longest wait.
fn acquire_all(windows: &mut [&mut SlidingWindow], now: Instant) -> Result<(), Duration> {
    if let Some(wait) = windows.iter_mut().filter_map(|w| w.wait(now)).max() {
        return Err(wait);
    }
    for w in windows.iter_mut() {
        w.events.push_back(now);
    }
    Ok(())
}

/// One device token's two windows.
#[derive(Debug)]
pub struct TokenLimits {
    short: SlidingWindow,
    daily: SlidingWindow,
}

impl Default for TokenLimits {
    fn default() -> Self {
        Self {
            short: SlidingWindow::new(TOKEN_SHORT_LIMIT, TOKEN_SHORT_WINDOW),
            daily: SlidingWindow::new(TOKEN_DAILY_LIMIT, TOKEN_DAILY_WINDOW),
        }
    }
}

impl TokenLimits {
    /// Counts a request, or says how long until one is allowed.
    pub fn try_acquire(&mut self, now: Instant) -> Result<(), Duration> {
        acquire_all(&mut [&mut self.short, &mut self.daily], now)
    }
}

/// The UPCitemdb trial's daily allowance as the relay spends it. It stops at
/// [`UPCITEMDB_PER_DAY`] calls and starts again at the reset time the
/// upstream sends in `X-RateLimit-Reset` (Unix seconds); until a reply says
/// when, the reset is a day after the first call. The upstream's own count
/// (`X-RateLimit-Limit` minus `X-RateLimit-Remaining`) is taken when it is
/// higher, so a restart that forgets the count still stops in time.
#[derive(Debug)]
pub struct DailyBudget {
    limit: u32,
    used: u32,
    reset_at: Option<Timestamp>,
}

impl DailyBudget {
    pub fn new(limit: u32) -> Self {
        Self {
            limit,
            used: 0,
            reset_at: None,
        }
    }

    fn roll(&mut self, now: Timestamp) {
        if self.reset_at.is_some_and(|r| now >= r) {
            self.used = 0;
            self.reset_at = None;
        }
    }

    fn until_reset(&self, now: Timestamp) -> Duration {
        self.reset_at
            .map(|r| now.duration_until(r))
            .and_then(|d| Duration::try_from(d).ok())
            .unwrap_or(DAY)
    }

    /// Spends one call at `now`, or says how long until the reset.
    pub fn try_spend(&mut self, now: Timestamp) -> Result<(), Duration> {
        self.roll(now);
        if self.used >= self.limit {
            return Err(self.until_reset(now));
        }
        self.used += 1;
        if self.reset_at.is_none() {
            self.reset_at = now.checked_add(DAY).ok();
        }
        Ok(())
    }

    /// Reads `X-RateLimit-Reset`, `-Limit` and `-Remaining` from any reply.
    pub fn observe(&mut self, headers: &[(String, String)], now: Timestamp) {
        let num = |name: &str| {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .and_then(|(_, v)| v.trim().parse::<i64>().ok())
        };
        if let Some(reset) = num("x-ratelimit-reset").and_then(|s| Timestamp::from_second(s).ok())
            && reset > now
        {
            self.reset_at = Some(reset);
        }
        if let (Some(limit), Some(remaining)) =
            (num("x-ratelimit-limit"), num("x-ratelimit-remaining"))
            && let Ok(spent) = u32::try_from(limit.saturating_sub(remaining.max(0)))
        {
            self.used = self.used.max(spent);
        }
    }

    /// The upstream says the allowance is spent: stop until the reset.
    pub fn exhaust(&mut self, now: Timestamp) {
        self.used = self.used.max(self.limit);
        if self.reset_at.is_none() {
            self.reset_at = now.checked_add(DAY).ok();
        }
    }

    /// How long until the reset, while the budget is spent.
    pub fn retry_after(&mut self, now: Timestamp) -> Duration {
        self.roll(now);
        self.until_reset(now)
    }
}

/// The relay's budget for each upstream.
#[derive(Debug)]
pub struct Budgets {
    pub upcitemdb: DailyBudget,
    pub keepa: SlidingWindow,
    pub bestbuy: SlidingWindow,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            upcitemdb: DailyBudget::new(UPCITEMDB_PER_DAY),
            keepa: SlidingWindow::new(KEEPA_PER_MINUTE, Duration::from_secs(60)),
            bestbuy: SlidingWindow::new(BESTBUY_PER_SECOND, Duration::from_secs(1)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_rounds_up() {
        assert_eq!(retry_secs(Duration::ZERO), 1);
        assert_eq!(retry_secs(Duration::from_millis(1)), 1);
        assert_eq!(retry_secs(Duration::from_secs(5)), 5);
        assert_eq!(retry_secs(Duration::from_millis(5001)), 6);
    }

    #[tokio::test(start_paused = true)]
    async fn sliding_window() {
        let mut w = SlidingWindow::new(2, Duration::from_secs(10));
        let t0 = Instant::now();
        assert!(w.try_acquire(t0).is_ok());
        assert!(w.try_acquire(t0 + Duration::from_secs(4)).is_ok());
        assert_eq!(
            w.try_acquire(t0 + Duration::from_secs(5)),
            Err(Duration::from_secs(5))
        );
        // The refused attempt is not counted.
        assert!(w.try_acquire(t0 + Duration::from_secs(10)).is_ok());
        assert_eq!(
            w.try_acquire(t0 + Duration::from_secs(10)),
            Err(Duration::from_secs(4))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn both_token_windows_or_neither() {
        let mut l = TokenLimits::default();
        let t0 = Instant::now();
        for _ in 0..TOKEN_SHORT_LIMIT {
            assert!(l.try_acquire(t0).is_ok());
        }
        assert_eq!(
            l.try_acquire(t0 + Duration::from_secs(60)),
            Err(TOKEN_SHORT_WINDOW - Duration::from_secs(60))
        );
        // The refusal was not counted in the daily window: 30 in, 270 left.
        let mut used = TOKEN_SHORT_LIMIT;
        let mut t = t0 + TOKEN_SHORT_WINDOW;
        while used < TOKEN_DAILY_LIMIT {
            for _ in 0..TOKEN_SHORT_LIMIT {
                assert!(l.try_acquire(t).is_ok(), "request {used}");
                used += 1;
            }
            t += TOKEN_SHORT_WINDOW;
        }
        let wait = l.try_acquire(t).unwrap_err();
        assert_eq!(t + wait, t0 + TOKEN_DAILY_WINDOW);
    }

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn rate_headers(limit: &str, remaining: &str, reset: &str) -> Vec<(String, String)> {
        vec![
            ("X-RateLimit-Limit".to_owned(), limit.to_owned()),
            ("X-RateLimit-Remaining".to_owned(), remaining.to_owned()),
            ("X-RateLimit-Reset".to_owned(), reset.to_owned()),
        ]
    }

    #[test]
    fn daily_budget_stops_at_the_limit_and_resets_at_the_upstreams_time() {
        let mut b = DailyBudget::new(3);
        let now = ts("2026-12-20T17:00:00Z");
        let reset = ts("2026-12-21T00:00:00Z");
        assert!(b.try_spend(now).is_ok());
        b.observe(
            &rate_headers("100", "99", &reset.as_second().to_string()),
            now,
        );
        assert!(b.try_spend(now).is_ok());
        assert!(b.try_spend(now).is_ok());
        assert_eq!(b.try_spend(now), Err(Duration::from_secs(7 * 3600)));
        let just_before = ts("2026-12-20T23:59:59Z");
        assert_eq!(b.try_spend(just_before), Err(Duration::from_secs(1)));
        assert!(b.try_spend(reset).is_ok());
    }

    #[test]
    fn the_upstreams_count_wins_when_higher() {
        let mut b = DailyBudget::new(90);
        let now = ts("2026-12-20T17:00:00Z");
        assert!(b.try_spend(now).is_ok());
        // A restart forgot 88 calls: the upstream has 11 of 100 left.
        b.observe(&rate_headers("100", "11", "1797872708"), now);
        assert!(b.try_spend(now).is_ok());
        assert!(b.try_spend(now).is_err());
        // A lower upstream count never lowers ours.
        b.observe(&rate_headers("100", "99", "1797872708"), now);
        assert!(b.try_spend(now).is_err());
    }

    #[test]
    fn a_reset_in_the_past_or_garbage_is_ignored() {
        let mut b = DailyBudget::new(1);
        let now = ts("2026-12-20T17:00:00Z");
        assert!(b.try_spend(now).is_ok());
        b.observe(&rate_headers("x", "y", "12"), now);
        b.observe(&rate_headers("100", "99", "soon"), now);
        // The provisional reset, a day after the first call, stands.
        assert_eq!(b.try_spend(now), Err(DAY));
    }

    #[test]
    fn exhausted_by_the_upstream() {
        let mut b = DailyBudget::new(90);
        let now = ts("2026-12-20T17:00:00Z");
        b.exhaust(now);
        assert_eq!(b.try_spend(now), Err(DAY));
        assert_eq!(b.retry_after(now), DAY);
    }
}
