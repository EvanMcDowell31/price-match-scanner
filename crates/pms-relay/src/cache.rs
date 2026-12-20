//! The reply cache (docs/PLAN.md 6.1): an in-memory TTL map of normalised
//! replies, never upstream bodies. It is best-effort: a host that scales to
//! zero starts empty.

use std::collections::HashMap;
use std::time::Duration;

use pms_core::{Gtin14, SourceId};
use pms_sources::relay::RelaySource;
use pms_sources::{CacheStatus, RelayReply};
use tokio::time::Instant;

pub const KEEPA_TTL: Duration = Duration::from_secs(60 * 60);
pub const BESTBUY_TTL: Duration = Duration::from_secs(6 * 60 * 60);
pub const UPCITEMDB_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// For `found: false` replies, whatever the source.
pub const NEGATIVE_TTL: Duration = Duration::from_secs(60 * 60);

/// Best Buy's terms: its data may be kept 72 hours at most.
pub const BESTBUY_MAX_TTL: Duration = Duration::from_secs(72 * 60 * 60);
const _: () = assert!(BESTBUY_TTL.as_secs() <= BESTBUY_MAX_TTL.as_secs());

/// Entries kept at most.
pub const CAPACITY: usize = 10_000;

/// How long a reply from `source` is kept.
pub fn ttl(source: RelaySource, found: bool) -> Duration {
    if !found {
        return NEGATIVE_TTL;
    }
    match source {
        RelaySource::UpcItemDb => UPCITEMDB_TTL,
        RelaySource::Keepa => KEEPA_TTL,
        RelaySource::BestBuy => BESTBUY_TTL,
    }
}

struct Entry {
    reply: RelayReply,
    expires: Instant,
}

/// Replies by source and GTIN.
pub struct Cache {
    map: HashMap<(SourceId, Gtin14), Entry>,
    capacity: usize,
}

impl Default for Cache {
    fn default() -> Self {
        Self::with_capacity(CAPACITY)
    }
}

impl Cache {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            map: HashMap::new(),
            capacity,
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The reply, marked as a hit, while it is fresh.
    pub fn get(&mut self, source: RelaySource, gtin: &Gtin14, now: Instant) -> Option<RelayReply> {
        let key = (source.source(), gtin.clone());
        let fresh = self.map.get(&key).map(|e| now < e.expires)?;
        if !fresh {
            self.map.remove(&key);
            return None;
        }
        let mut reply = self.map.get(&key)?.reply.clone();
        reply.cache = CacheStatus::Hit;
        Some(reply)
    }

    /// Keeps `reply` for its source's TTL. When full, expired entries go
    /// first, then the one that would expire soonest.
    pub fn insert(&mut self, source: RelaySource, gtin: &Gtin14, reply: RelayReply, now: Instant) {
        let key = (source.source(), gtin.clone());
        if self.capacity == 0 {
            return;
        }
        if !self.map.contains_key(&key) && self.map.len() >= self.capacity {
            self.map.retain(|_, e| now < e.expires);
            if self.map.len() >= self.capacity
                && let Some(soonest) = self
                    .map
                    .iter()
                    .min_by_key(|(_, e)| e.expires)
                    .map(|(k, _)| k.clone())
            {
                self.map.remove(&soonest);
            }
        }
        let expires = now + ttl(source, reply.found);
        self.map.insert(key, Entry { reply, expires });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gtin(n: u64) -> Gtin14 {
        let body = format!("{n:013}");
        let digits: Vec<u8> = body.bytes().map(|b| b - b'0').collect();
        Gtin14::parse(&format!("{body}{}", pms_core::check_digit(&digits))).unwrap()
    }

    fn reply(found: bool) -> RelayReply {
        RelayReply {
            source: SourceId::Keepa,
            fetched_at: jiff::Timestamp::UNIX_EPOCH,
            cache: CacheStatus::Miss,
            found,
            product: None,
            offers: Vec::new(),
            attribution: "Data by Keepa".to_owned(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn hits_until_the_ttl_then_misses() {
        let mut c = Cache::default();
        let t0 = Instant::now();
        c.insert(RelaySource::Keepa, &gtin(1), reply(true), t0);
        let hit = c
            .get(
                RelaySource::Keepa,
                &gtin(1),
                t0 + KEEPA_TTL - Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(hit.cache, CacheStatus::Hit);
        assert_eq!(hit.fetched_at, jiff::Timestamp::UNIX_EPOCH);
        assert!(c.get(RelaySource::BestBuy, &gtin(1), t0).is_none());
        assert!(c.get(RelaySource::Keepa, &gtin(2), t0).is_none());
        assert!(
            c.get(RelaySource::Keepa, &gtin(1), t0 + KEEPA_TTL)
                .is_none()
        );
        assert!(c.is_empty());
    }

    #[test]
    fn full_drops_expired_entries_then_the_soonest_to_expire() {
        let mut c = Cache::with_capacity(3);
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(10);
        c.insert(RelaySource::UpcItemDb, &gtin(1), reply(true), t0); // expires t0 + 24 h
        c.insert(RelaySource::Keepa, &gtin(2), reply(true), t0); // t0 + 1 h
        c.insert(RelaySource::BestBuy, &gtin(3), reply(true), t0); // t0 + 6 h
        // Replacing an entry needs no room.
        c.insert(RelaySource::BestBuy, &gtin(3), reply(true), t0);
        assert_eq!(c.len(), 3);
        c.insert(RelaySource::UpcItemDb, &gtin(4), reply(true), later);
        assert_eq!(c.len(), 3);
        assert!(c.get(RelaySource::Keepa, &gtin(2), later).is_none());
        for (s, g) in [
            (RelaySource::UpcItemDb, 1),
            (RelaySource::BestBuy, 3),
            (RelaySource::UpcItemDb, 4),
        ] {
            assert!(c.get(s, &gtin(g), later).is_some(), "{s:?} {g}");
        }
        // Expired entries go before any fresh one.
        let next_day = t0 + UPCITEMDB_TTL;
        c.insert(RelaySource::Keepa, &gtin(5), reply(false), next_day);
        assert_eq!(c.len(), 2);
        assert!(c.get(RelaySource::UpcItemDb, &gtin(4), next_day).is_some());
        assert!(c.get(RelaySource::Keepa, &gtin(5), next_day).is_some());
    }

    #[test]
    fn holds_ten_thousand() {
        let mut c = Cache::default();
        let t0 = Instant::now();
        for n in 0..(CAPACITY as u64 + 5) {
            c.insert(RelaySource::Keepa, &gtin(n), reply(true), t0);
        }
        assert_eq!(c.len(), CAPACITY);
    }

    #[test]
    fn best_buy_is_kept_72_hours_at_most() {
        assert!(BESTBUY_TTL <= BESTBUY_MAX_TTL);
        assert!(ttl(RelaySource::BestBuy, true) <= BESTBUY_MAX_TTL);
        assert!(ttl(RelaySource::BestBuy, false) <= BESTBUY_MAX_TTL);
    }

    #[test]
    fn ttls_are_the_plans() {
        assert_eq!(ttl(RelaySource::Keepa, true), Duration::from_secs(3600));
        assert_eq!(
            ttl(RelaySource::BestBuy, true),
            Duration::from_secs(6 * 3600)
        );
        assert_eq!(
            ttl(RelaySource::UpcItemDb, true),
            Duration::from_secs(24 * 3600)
        );
        for s in [
            RelaySource::Keepa,
            RelaySource::BestBuy,
            RelaySource::UpcItemDb,
        ] {
            assert_eq!(ttl(s, false), Duration::from_secs(3600));
        }
        assert_eq!(CAPACITY, 10_000);
        assert_eq!(Cache::default().capacity, CAPACITY);
    }
}
