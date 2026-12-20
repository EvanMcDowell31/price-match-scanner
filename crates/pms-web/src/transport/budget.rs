//! Request budgets (docs/PLAN.md 5, "Limit we enforce"): a token bucket per
//! host for the sources with a rate limit, and a call cap per scan for the
//! paid search APIs. Pure: the caller passes the time in milliseconds.
//! Over budget is [`SourceError::RateLimited`], decided before any fetch.

use std::collections::HashMap;

use pms_core::SourceId;
use pms_sources::SourceError;

use super::Purpose;

/// Open Food Facts family and Open Prices: calls a minute, per host (their
/// limit is 15).
pub const OPEN_CALLS_PER_MINUTE: u32 = 10;
/// UPCitemdb's paid DEV plan: 15 lookups per 30 s.
pub const UPCITEMDB_CALLS: u32 = 15;
pub const UPCITEMDB_WINDOW_MS: u64 = 30_000;
/// SearchApi calls a scan unless the setting says otherwise.
pub const DEFAULT_SEARCHAPI_CALLS_PER_SCAN: u32 = 2;
/// Serper calls a scan.
pub const SERPER_CALLS_PER_SCAN: u32 = 1;

/// A token bucket in whole integers. One call costs `window_ms` units; the
/// bucket holds `capacity * window_ms` and gains `capacity` units a
/// millisecond, so `capacity` calls refill over one window, exactly.
#[derive(Clone, Debug)]
struct Bucket {
    capacity: u32,
    window_ms: u64,
    level: u64,
    at_ms: u64,
}

impl Bucket {
    fn full(capacity: u32, window_ms: u64, now_ms: u64) -> Self {
        Self {
            capacity,
            window_ms,
            level: u64::from(capacity) * window_ms,
            at_ms: now_ms,
        }
    }

    fn refill(&mut self, now_ms: u64) {
        // A clock that steps back adds nothing.
        let elapsed = now_ms.saturating_sub(self.at_ms);
        self.at_ms = self.at_ms.max(now_ms);
        let max = u64::from(self.capacity) * self.window_ms;
        self.level = max.min(
            self.level
                .saturating_add(elapsed.saturating_mul(u64::from(self.capacity))),
        );
    }

    /// Takes one call, or says in seconds (rounded up) how long until one is due.
    fn take(&mut self, now_ms: u64) -> Result<(), u32> {
        self.refill(now_ms);
        if self.level >= self.window_ms {
            self.level -= self.window_ms;
            return Ok(());
        }
        let missing = self.window_ms - self.level;
        let wait_ms = missing.div_ceil(u64::from(self.capacity));
        Err(u32::try_from(wait_ms.div_ceil(1000)).unwrap_or(u32::MAX))
    }

    /// Whether a call is due now, without taking it.
    #[cfg(test)]
    fn due(&mut self, now_ms: u64) -> Result<(), u32> {
        let mut probe = self.clone();
        probe.take(now_ms)
    }
}

/// The app's budgets: buckets by host, and this scan's counters.
#[derive(Clone, Debug)]
pub struct Budgets {
    buckets: HashMap<String, Bucket>,
    searchapi_cap: u32,
    searchapi_used: u32,
    serper_used: u32,
}

impl Default for Budgets {
    fn default() -> Self {
        Self::new()
    }
}

impl Budgets {
    pub fn new() -> Self {
        Self {
            buckets: HashMap::new(),
            searchapi_cap: DEFAULT_SEARCHAPI_CALLS_PER_SCAN,
            searchapi_used: 0,
            serper_used: 0,
        }
    }

    /// Starts a scan: the per-scan counters go back to zero, and SearchApi
    /// may be called `searchapi_cap` times (the setting; the default is
    /// [`DEFAULT_SEARCHAPI_CALLS_PER_SCAN`]). The hosts' buckets carry on.
    pub fn begin_scan(&mut self, searchapi_cap: u32) {
        self.searchapi_cap = searchapi_cap;
        self.searchapi_used = 0;
        self.serper_used = 0;
    }

    /// Takes one call from the budget that `purpose` falls under, for a
    /// request to `host`. Nothing is taken when the call is refused.
    pub fn admit(&mut self, purpose: &Purpose, host: &str, now_ms: u64) -> Result<(), SourceError> {
        let Purpose::Source(source) = purpose else {
            return Ok(());
        };
        match source {
            SourceId::SearchApi => {
                if self.searchapi_used >= self.searchapi_cap {
                    return Err(SourceError::RateLimited { retry_after: None });
                }
                self.searchapi_used += 1;
                Ok(())
            }
            SourceId::Serper => {
                if self.serper_used >= SERPER_CALLS_PER_SCAN {
                    return Err(SourceError::RateLimited { retry_after: None });
                }
                self.serper_used += 1;
                Ok(())
            }
            SourceId::OpenFoodFacts
            | SourceId::OpenProductsFacts
            | SourceId::OpenBeautyFacts
            | SourceId::OpenPrices => self.take(host, OPEN_CALLS_PER_MINUTE, 60_000, now_ms),
            SourceId::UpcItemDb => self.take(host, UPCITEMDB_CALLS, UPCITEMDB_WINDOW_MS, now_ms),
            SourceId::Keepa | SourceId::BestBuy | SourceId::Typed => Ok(()),
        }
    }

    fn take(
        &mut self,
        host: &str,
        capacity: u32,
        window_ms: u64,
        now_ms: u64,
    ) -> Result<(), SourceError> {
        let bucket = self
            .buckets
            .entry(host.to_owned())
            .or_insert_with(|| Bucket::full(capacity, window_ms, now_ms));
        bucket
            .take(now_ms)
            .map_err(|secs| SourceError::RateLimited {
                retry_after: Some(secs),
            })
    }

    /// Whether a call to `host` would be admitted now, taking nothing.
    #[cfg(test)]
    fn would_admit(&mut self, host: &str, now_ms: u64) -> bool {
        self.buckets
            .get_mut(host)
            .is_none_or(|bucket| bucket.due(now_ms).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFF: &str = "world.openfoodfacts.org";

    fn source(id: SourceId) -> Purpose {
        Purpose::Source(id)
    }

    fn calls(budgets: &mut Budgets, id: SourceId, host: &str, at_ms: u64, n: u32) -> u32 {
        (0..n)
            .filter(|_| budgets.admit(&source(id), host, at_ms).is_ok())
            .count() as u32
    }

    #[test]
    fn ten_a_minute_per_open_host() {
        let mut b = Budgets::new();
        assert_eq!(calls(&mut b, SourceId::OpenFoodFacts, OFF, 0, 25), 10);
        assert_eq!(
            b.admit(&source(SourceId::OpenFoodFacts), OFF, 0),
            Err(SourceError::RateLimited {
                retry_after: Some(6)
            })
        );
        // One token comes back every 6 s.
        assert!(
            b.admit(&source(SourceId::OpenFoodFacts), OFF, 5_999)
                .is_err()
        );
        assert!(
            b.admit(&source(SourceId::OpenFoodFacts), OFF, 6_000)
                .is_ok()
        );
        assert!(
            b.admit(&source(SourceId::OpenFoodFacts), OFF, 6_001)
                .is_err()
        );
        // After a minute of quiet the bucket is full again, and no fuller.
        assert_eq!(calls(&mut b, SourceId::OpenFoodFacts, OFF, 400_000, 25), 10);
    }

    #[test]
    fn each_host_has_its_own_bucket() {
        let mut b = Budgets::new();
        assert_eq!(calls(&mut b, SourceId::OpenFoodFacts, OFF, 0, 10), 10);
        assert_eq!(
            calls(
                &mut b,
                SourceId::OpenProductsFacts,
                "world.openproductsfacts.org",
                0,
                10
            ),
            10
        );
        assert_eq!(
            calls(
                &mut b,
                SourceId::OpenBeautyFacts,
                "world.openbeautyfacts.org",
                0,
                10
            ),
            10
        );
        assert_eq!(
            calls(
                &mut b,
                SourceId::OpenPrices,
                "prices.openfoodfacts.org",
                0,
                12
            ),
            10
        );
        assert!(b.admit(&source(SourceId::OpenFoodFacts), OFF, 0).is_err());
    }

    #[test]
    fn upcitemdb_paid_is_fifteen_per_thirty_seconds() {
        let mut b = Budgets::new();
        let host = "api.upcitemdb.com";
        assert_eq!(calls(&mut b, SourceId::UpcItemDb, host, 1_000, 20), 15);
        assert_eq!(
            b.admit(&source(SourceId::UpcItemDb), host, 1_000),
            Err(SourceError::RateLimited {
                retry_after: Some(2)
            })
        );
        assert!(b.admit(&source(SourceId::UpcItemDb), host, 2_999).is_err());
        assert!(b.admit(&source(SourceId::UpcItemDb), host, 3_000).is_ok());
        assert_eq!(calls(&mut b, SourceId::UpcItemDb, host, 100_000, 20), 15);
    }

    #[test]
    fn a_refused_call_takes_nothing() {
        let mut b = Budgets::new();
        calls(&mut b, SourceId::OpenFoodFacts, OFF, 0, 10);
        for _ in 0..50 {
            assert!(b.admit(&source(SourceId::OpenFoodFacts), OFF, 100).is_err());
        }
        assert!(!b.would_admit(OFF, 5_000));
        assert!(b.would_admit(OFF, 6_000));
        assert!(
            b.admit(&source(SourceId::OpenFoodFacts), OFF, 6_000)
                .is_ok()
        );
    }

    #[test]
    fn a_clock_that_steps_back_adds_nothing() {
        let mut b = Budgets::new();
        calls(&mut b, SourceId::OpenFoodFacts, OFF, 100_000, 10);
        assert!(b.admit(&source(SourceId::OpenFoodFacts), OFF, 0).is_err());
        assert!(
            b.admit(&source(SourceId::OpenFoodFacts), OFF, 100_100)
                .is_err()
        );
    }

    #[test]
    fn searchapi_is_capped_per_scan_by_the_setting() {
        let mut b = Budgets::new();
        let host = "www.searchapi.io";
        assert_eq!(calls(&mut b, SourceId::SearchApi, host, 0, 5), 2);
        assert_eq!(
            b.admit(&source(SourceId::SearchApi), host, 0),
            Err(SourceError::RateLimited { retry_after: None })
        );
        b.begin_scan(1);
        assert_eq!(calls(&mut b, SourceId::SearchApi, host, 0, 5), 1);
        b.begin_scan(0);
        assert_eq!(calls(&mut b, SourceId::SearchApi, host, 0, 5), 0);
        b.begin_scan(3);
        assert_eq!(calls(&mut b, SourceId::SearchApi, host, 0, 5), 3);
    }

    #[test]
    fn serper_is_one_call_a_scan() {
        let mut b = Budgets::new();
        let host = "google.serper.dev";
        assert_eq!(calls(&mut b, SourceId::Serper, host, 0, 3), 1);
        b.begin_scan(2);
        assert_eq!(calls(&mut b, SourceId::Serper, host, 0, 3), 1);
    }

    #[test]
    fn a_new_scan_does_not_refill_a_rate_limited_host() {
        let mut b = Budgets::new();
        calls(&mut b, SourceId::OpenFoodFacts, OFF, 0, 10);
        b.begin_scan(2);
        assert!(b.admit(&source(SourceId::OpenFoodFacts), OFF, 1).is_err());
    }

    #[test]
    fn the_relay_has_no_budget_here() {
        let mut b = Budgets::new();
        let relay = Purpose::Relay {
            origin: "https://relay.example.test".to_owned(),
        };
        for _ in 0..100 {
            assert_eq!(b.admit(&relay, "relay.example.test", 0), Ok(()));
        }
    }
}
