//! The relay's state and its one operation: look a GTIN up at a source,
//! through the cache and the budgets.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::http::{HeaderMap, header};
use pms_core::Gtin14;
use pms_sources::relay::RelaySource;
use pms_sources::{CacheStatus, RelayReply};
use serde::{Deserialize, Serialize};

use crate::auth::{self, Device};
use crate::cache::Cache;
use crate::clock::Clock;
use crate::config::Config;
use crate::error::{ApiError, UpstreamError};
use crate::limits::{Budgets, QUOTA_FALLBACK, TokenLimits, retry_secs};
use crate::outbound::Transport;
use crate::upstream::{self, NoRequest};

/// Shared by every request.
pub struct Relay {
    config: Config,
    transport: Arc<dyn Transport>,
    clock: Clock,
    devices: Mutex<HashMap<usize, TokenLimits>>,
    budgets: Mutex<Budgets>,
    cache: Mutex<Cache>,
}

/// `GET /v1/health`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    pub version: String,
    pub sources: HealthSources,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthSources {
    pub upcitemdb: SourceState,
    pub keepa: SourceState,
    pub bestbuy: SourceState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceState {
    On,
    Off,
}

/// A poisoned lock still holds usable counters.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Relay {
    pub fn new(config: Config, transport: Arc<dyn Transport>, clock: Clock) -> Self {
        Self {
            config,
            transport,
            clock,
            devices: Mutex::new(HashMap::new()),
            budgets: Mutex::new(Budgets::default()),
            cache: Mutex::new(Cache::default()),
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn health(&self) -> Health {
        let state = |s| {
            if upstream::is_on(&self.config, s) {
                SourceState::On
            } else {
                SourceState::Off
            }
        };
        Health {
            version: crate::VERSION.to_owned(),
            sources: HealthSources {
                upcitemdb: state(RelaySource::UpcItemDb),
                keepa: state(RelaySource::Keepa),
                bestbuy: state(RelaySource::BestBuy),
            },
        }
    }

    /// Whether a browser at `origin` may call.
    pub fn allows_origin(&self, origin: &str) -> bool {
        self.config.allowed_origins.iter().any(|o| o == origin)
    }

    /// The device whose token the request carries.
    pub fn authenticate(&self, headers: &HeaderMap) -> Result<Device, ApiError> {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(auth::bearer)
            .and_then(|token| self.config.tokens.check(token))
            .ok_or(ApiError::Unauthorized)
    }

    /// Counts a request against the device's limits.
    pub fn admit(&self, device: &Device) -> Result<(), ApiError> {
        let now = self.clock.instant();
        lock(&self.devices)
            .entry(device.index)
            .or_default()
            .try_acquire(now)
            .map_err(|wait| ApiError::RateLimited {
                retry_after: retry_secs(wait),
            })
    }

    /// The source's reply for `gtin`, from the cache or the upstream.
    pub async fn lookup(&self, source: RelaySource, gtin: &Gtin14) -> Result<RelayReply, ApiError> {
        let name = upstream::name(source);
        let req = upstream::build(&self.config, source, gtin).map_err(|e| match e {
            NoRequest::Off => ApiError::SourceOff,
            NoRequest::NoSpelling => ApiError::BadGtin(format!(
                "{name} looks codes up by their 12- or 13-digit form, and this code has neither"
            )),
        })?;
        if let Some(hit) = lock(&self.cache).get(source, gtin, self.clock.instant()) {
            return Ok(hit);
        }
        self.spend(source)?;
        let Some(req) = upstream::rebase(req, &self.config.upstreams, source) else {
            tracing::error!(
                source = name,
                "the configured upstream is not on the outbound allowlist"
            );
            return Err(UpstreamError::Unavailable.into());
        };
        let raw = match self.transport.send(&req).await {
            Ok(raw) => raw,
            Err(e) => {
                let err = upstream::classify_transport(e);
                tracing::warn!(source = name, error = %e, code = err.code(), "upstream call failed");
                return Err(err.into());
            }
        };
        let now = self.clock.now();
        if source == RelaySource::UpcItemDb {
            lock(&self.budgets).upcitemdb.observe(&raw.headers, now);
        }
        match upstream::parse(source, gtin, now, raw.status, &raw.headers, &raw.body) {
            Ok(reply) => {
                let reply = reply.into_relay(now, CacheStatus::Miss);
                lock(&self.cache).insert(source, gtin, reply.clone(), self.clock.instant());
                Ok(reply)
            }
            Err(e) => {
                let mut err = upstream::classify(raw.status, &e);
                if let UpstreamError::Quota { .. } = err {
                    err = UpstreamError::Quota {
                        retry_after: self.exhausted(source),
                    };
                }
                if err == UpstreamError::Auth {
                    tracing::error!(
                        source = name,
                        status = raw.status,
                        "the upstream refused the relay's key"
                    );
                } else {
                    tracing::warn!(
                        source = name,
                        status = raw.status,
                        code = err.code(),
                        "upstream reply not usable"
                    );
                }
                Err(err.into())
            }
        }
    }

    /// Spends one call of the source's budget.
    fn spend(&self, source: RelaySource) -> Result<(), UpstreamError> {
        let mut budgets = lock(&self.budgets);
        let spent = match source {
            RelaySource::UpcItemDb => budgets.upcitemdb.try_spend(self.clock.now()),
            RelaySource::Keepa => budgets.keepa.try_acquire(self.clock.instant()),
            RelaySource::BestBuy => budgets.bestbuy.try_acquire(self.clock.instant()),
        };
        spent.map_err(|wait| {
            tracing::warn!(
                source = upstream::name(source),
                "the relay's budget for this upstream is spent"
            );
            UpstreamError::Quota {
                retry_after: retry_secs(wait),
            }
        })
    }

    /// The upstream says its allowance is spent: seconds until it may be
    /// called again. UPCitemdb's budget stops until its reset.
    fn exhausted(&self, source: RelaySource) -> u64 {
        match source {
            RelaySource::UpcItemDb => {
                let now = self.clock.now();
                let mut budgets = lock(&self.budgets);
                budgets.upcitemdb.exhaust(now);
                retry_secs(budgets.upcitemdb.retry_after(now))
            }
            RelaySource::Keepa | RelaySource::BestBuy => retry_secs(QUOTA_FALLBACK),
        }
    }
}
