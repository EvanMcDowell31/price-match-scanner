//! The typed config: defaults, every variable, refusals, and the production
//! upstreams.

use std::collections::HashMap;

use pms_relay::Config;
use pms_relay::config::{ConfigError, DEFAULT_BIND_ADDR, UpcItemDbMode, Upstreams, VARS};
use pms_relay::outbound::{ALLOWED_HOSTS, allowed};
use pms_sources::{bestbuy, keepa, upcitemdb};

use crate::support::*;

fn from(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let map: HashMap<&str, &str> = vars.iter().copied().collect();
    Config::from_vars(|name| map.get(name).copied())
}

#[test]
fn production_upstreams_are_each_sources_fixed_origin() {
    let c = from(&[]).unwrap();
    assert_eq!(c.upstreams, Upstreams::production());
    assert_eq!(c.upstreams.keepa, keepa::ORIGIN);
    assert_eq!(c.upstreams.bestbuy, bestbuy::ORIGIN);
    assert_eq!(c.upstreams.upcitemdb, upcitemdb::ORIGIN);
    // Exactly the allowlist, over https, nothing else.
    let mut hosts: Vec<&str> = [
        &c.upstreams.keepa,
        &c.upstreams.bestbuy,
        &c.upstreams.upcitemdb,
    ]
    .iter()
    .map(|o| {
        assert!(allowed(o), "{o}");
        o.strip_prefix("https://").unwrap()
    })
    .collect();
    hosts.sort_unstable();
    let mut want = ALLOWED_HOSTS.to_vec();
    want.sort_unstable();
    assert_eq!(hosts, want);
    // No variable can move them.
    for name in VARS {
        assert!(!name.contains("UPSTREAM") && !name.contains("BASE") && !name.contains("URL"));
    }
}

#[test]
fn defaults() {
    let c = from(&[]).unwrap();
    assert_eq!(c.bind_addr.to_string(), DEFAULT_BIND_ADDR);
    assert!(c.allowed_origins.is_empty());
    assert!(c.tokens.is_empty());
    assert!(c.keepa_key.is_none() && c.bestbuy_key.is_none());
    assert_eq!(c.upcitemdb, UpcItemDbMode::Trial);
    assert_eq!(c.log_filter, "info");
}

#[test]
fn every_variable() {
    let hashes = format!("{}, {}", device_a().hash_line, device_b().hash_line);
    let c = from(&[
        ("BIND_ADDR", "127.0.0.1:9000"),
        (
            "RELAY_ALLOWED_ORIGINS",
            "https://example.github.io, http://127.0.0.1:4173",
        ),
        ("RELAY_TOKEN_SHA256", &hashes),
        ("KEEPA_KEY", SENTINEL),
        ("BESTBUY_KEY", " SENTINEL-KEY-456 "),
        ("UPCITEMDB_MODE", "Trial"),
        ("RUST_LOG", "warn,pms_relay=debug"),
    ])
    .unwrap();
    assert_eq!(c.bind_addr.to_string(), "127.0.0.1:9000");
    assert_eq!(
        c.allowed_origins,
        ["https://example.github.io", "http://127.0.0.1:4173"]
    );
    assert_eq!(c.tokens.len(), 2);
    assert_eq!(c.tokens.check(&device_b().token).unwrap().label, "phone-b");
    assert_eq!(c.keepa_key.as_ref().unwrap().expose(), SENTINEL);
    assert_eq!(c.bestbuy_key.as_ref().unwrap().expose(), "SENTINEL-KEY-456");
    assert_eq!(c.log_filter, "warn,pms_relay=debug");
    assert_eq!(
        from(&[("UPCITEMDB_MODE", "off")]).unwrap().upcitemdb,
        UpcItemDbMode::Off
    );
    // Debug output names the devices but never shows a key.
    let debug = format!("{c:?}");
    assert!(!debug.contains("SENTINEL"), "{debug}");
    assert!(debug.contains("phone-a"));
}

#[test]
fn refusals_name_the_variable_and_not_the_key() {
    let cases: [(&str, &str, &str); 6] = [
        ("BIND_ADDR", "8080", "BIND_ADDR"),
        (
            "RELAY_ALLOWED_ORIGINS",
            "https://example.github.io/",
            "RELAY_ALLOWED_ORIGINS",
        ),
        (
            "RELAY_ALLOWED_ORIGINS",
            "http://example.github.io",
            "RELAY_ALLOWED_ORIGINS",
        ),
        ("RELAY_TOKEN_SHA256", "phone:abc", "RELAY_TOKEN_SHA256"),
        (
            "RELAY_TOKEN_SHA256",
            "not a label:abc",
            "RELAY_TOKEN_SHA256",
        ),
        ("UPCITEMDB_MODE", "paid", "UPCITEMDB_MODE"),
    ];
    for (name, value, mention) in cases {
        let err = from(&[(name, value), ("KEEPA_KEY", SENTINEL)]).unwrap_err();
        let text = err.to_string();
        assert!(text.contains(mention), "{text}");
        assert!(!text.contains(SENTINEL), "{text}");
    }
}
