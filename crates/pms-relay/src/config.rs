//! The relay's configuration, read from the environment once at startup into a
//! typed struct.
//!
//! This is the one module allowed to read environment variables: `clippy.toml`
//! bans `std::env::var` everywhere else.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::env::VarError;
use std::fmt;
use std::net::SocketAddr;

use pms_sources::{bestbuy, keepa, upcitemdb};

use crate::auth::{TokenSet, TokenSetError};

/// Where the relay listens when `BIND_ADDR` is unset.
pub const DEFAULT_BIND_ADDR: &str = "0.0.0.0:8080";

/// The log filter when `RUST_LOG` is unset (docs/PLAN.md 6.1: an INFO floor).
pub const DEFAULT_LOG_FILTER: &str = "info";

/// Every variable the relay reads.
pub const VARS: [&str; 7] = [
    "BIND_ADDR",
    "RELAY_ALLOWED_ORIGINS",
    "RELAY_TOKEN_SHA256",
    "KEEPA_KEY",
    "BESTBUY_KEY",
    "UPCITEMDB_MODE",
    "RUST_LOG",
];

/// The relay's settings.
#[derive(Clone, Debug)]
pub struct Config {
    /// `BIND_ADDR`, default [`DEFAULT_BIND_ADDR`].
    pub bind_addr: SocketAddr,
    /// `RELAY_ALLOWED_ORIGINS`: the exact origins browsers may call from,
    /// comma-separated. Empty means no browser can call.
    pub allowed_origins: Vec<String>,
    /// `RELAY_TOKEN_SHA256`: the device tokens' hashes (see [`TokenSet::parse`]).
    pub tokens: TokenSet,
    /// `KEEPA_KEY`; Keepa is off without it.
    pub keepa_key: Option<Secret>,
    /// `BESTBUY_KEY`; Best Buy is off without it.
    pub bestbuy_key: Option<Secret>,
    /// `UPCITEMDB_MODE`: `trial` (the default) or `off`.
    pub upcitemdb: UpcItemDbMode,
    /// Where each upstream is. Never read from the environment: production
    /// always uses [`Upstreams::production`], and only tests change it.
    pub upstreams: Upstreams,
    /// `RUST_LOG`, default [`DEFAULT_LOG_FILTER`].
    pub log_filter: String,
}

/// A provider key. It never prints: `Debug` shows `Secret(..)`, and there is
/// no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The key itself, for the request builder that needs it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// How the relay serves UPCitemdb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpcItemDbMode {
    /// The keyless trial endpoint: 100 lookups a day per IP address.
    Trial,
    Off,
}

/// The upstream base URLs: a scheme and host, no trailing slash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstreams {
    pub upcitemdb: String,
    pub keepa: String,
    pub bestbuy: String,
}

impl Upstreams {
    /// Each source's fixed origin, as its request builder writes it.
    pub fn production() -> Self {
        Self {
            upcitemdb: upcitemdb::ORIGIN.to_owned(),
            keepa: keepa::ORIGIN.to_owned(),
            bestbuy: bestbuy::ORIGIN.to_owned(),
        }
    }

    /// All three at one base, such as a test's fake upstream.
    pub fn all_at(base: &str) -> Self {
        Self {
            upcitemdb: base.to_owned(),
            keepa: base.to_owned(),
            bestbuy: base.to_owned(),
        }
    }
}

/// Why the configuration can't be used. Messages name the variable and never
/// echo a key.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("BIND_ADDR {0:?} is not an address and port such as 0.0.0.0:8080")]
    BindAddr(String),
    #[error(
        "RELAY_ALLOWED_ORIGINS: {0:?} is not an origin: https://host[:port] in lower case, with no path or trailing slash (http:// only for 127.0.0.1 or localhost)"
    )]
    Origin(String),
    #[error("RELAY_TOKEN_SHA256: {0}")]
    Tokens(#[from] TokenSetError),
    #[error("UPCITEMDB_MODE {0:?} is not \"trial\" or \"off\"")]
    UpcItemDbMode(String),
    #[error("{0} is not valid Unicode")]
    NotUnicode(&'static str),
}

impl Config {
    /// Reads [`VARS`] from the process environment. Call once, at startup.
    pub fn from_env() -> Result<Self, ConfigError> {
        let mut vars = BTreeMap::new();
        for name in VARS {
            match std::env::var(name) {
                Ok(value) => {
                    vars.insert(name, value);
                }
                Err(VarError::NotPresent) => {}
                Err(VarError::NotUnicode(_)) => return Err(ConfigError::NotUnicode(name)),
            }
        }
        Self::from_vars(|name| vars.get(name).map(String::as_str))
    }

    /// Builds the configuration from `get(name)`, the value of each variable
    /// that is set. Blank values count as unset.
    pub fn from_vars<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Result<Self, ConfigError> {
        let var = |name: &str| get(name).map(str::trim).filter(|v| !v.is_empty());
        let bind = var("BIND_ADDR").unwrap_or(DEFAULT_BIND_ADDR);
        let bind_addr = bind
            .parse()
            .map_err(|_| ConfigError::BindAddr(bind.to_owned()))?;
        let allowed_origins = var("RELAY_ALLOWED_ORIGINS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|o| !o.is_empty())
            .map(|o| {
                is_origin(o)
                    .then(|| o.to_owned())
                    .ok_or_else(|| ConfigError::Origin(o.to_owned()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let tokens = TokenSet::parse(var("RELAY_TOKEN_SHA256").unwrap_or_default())?;
        let upcitemdb = match var("UPCITEMDB_MODE")
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            None | Some("trial") => UpcItemDbMode::Trial,
            Some("off") => UpcItemDbMode::Off,
            Some(other) => return Err(ConfigError::UpcItemDbMode(other.to_owned())),
        };
        Ok(Self {
            bind_addr,
            allowed_origins,
            tokens,
            keepa_key: var("KEEPA_KEY").map(Secret::new),
            bestbuy_key: var("BESTBUY_KEY").map(Secret::new),
            upcitemdb,
            upstreams: Upstreams::production(),
            log_filter: var("RUST_LOG").unwrap_or(DEFAULT_LOG_FILTER).to_owned(),
        })
    }
}

/// `https://host[:port]`, or `http://` for a loopback host, as a browser
/// sends it in `Origin`: lower case, no path, no trailing slash.
fn is_origin(s: &str) -> bool {
    let (https, rest) = match (s.strip_prefix("https://"), s.strip_prefix("http://")) {
        (Some(rest), _) => (true, rest),
        (None, Some(rest)) => (false, rest),
        (None, None) => return false,
    };
    let host = match rest.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        Some(_) => return false,
        None => rest,
    };
    let host_ok = !host.is_empty()
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-');
    host_ok && (https || host == "127.0.0.1" || host == "localhost")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        for ok in [
            "https://example.github.io",
            "https://example.com:8443",
            "http://127.0.0.1:4173",
            "http://localhost:8080",
        ] {
            assert!(is_origin(ok), "{ok}");
        }
        for bad in [
            "",
            "example.github.io",
            "https://example.github.io/",
            "https://example.github.io/app",
            "http://example.github.io",
            "https://Example.github.io",
            "https://*.github.io",
            "https://example.com:",
            "https://example.com:x",
            "https://user@example.com",
            "null",
        ] {
            assert!(!is_origin(bad), "{bad}");
        }
    }

    #[test]
    fn secrets_do_not_print() {
        let s = Secret::new("SENTINEL-KEY-123");
        assert_eq!(format!("{s:?}"), "Secret(..)");
        assert_eq!(s.expose(), "SENTINEL-KEY-123");
    }
}
