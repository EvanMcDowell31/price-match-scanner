//! docs/PLAN.md A2: every builder that takes a key runs with `SENTINEL-KEY-123`.
//! The key may appear only in a request to that provider's fixed origin, in
//! its URL or headers, and never in a relay request.

use pms_sources::relay::{RelaySource, request as relay_request};
use pms_sources::{HttpRequest, bestbuy, keepa, off, open_prices, searchapi, serper, upcitemdb};

use crate::support::*;

const SENTINEL: &str = "SENTINEL-KEY-123";

fn origin_of(url: &str) -> &str {
    let after_scheme = url.find("://").map_or(0, |i| i + 3);
    let end = url[after_scheme..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| after_scheme + i);
    &url[..end]
}

fn mentions(req: &HttpRequest) -> bool {
    req.url.contains(SENTINEL)
        || req
            .headers
            .iter()
            .any(|(k, v)| k.contains(SENTINEL) || v.contains(SENTINEL))
        || req.body.as_deref().is_some_and(|b| b.contains(SENTINEL))
}

/// Every keyed builder, with the origin its key belongs to.
fn keyed() -> Vec<(&'static str, &'static str, HttpRequest)> {
    let g = nutella();
    vec![
        (
            "upcitemdb paid",
            upcitemdb::ORIGIN,
            upcitemdb::paid_request(&g, SENTINEL).unwrap(),
        ),
        (
            "searchapi shopping (brand+model)",
            searchapi::ORIGIN,
            searchapi::shopping_request(SENTINEL, &g, Some("Sony"), Some("X1")).unwrap(),
        ),
        (
            "searchapi shopping (gtin)",
            searchapi::ORIGIN,
            searchapi::shopping_request(SENTINEL, &g, None, None).unwrap(),
        ),
        (
            "searchapi kroger",
            searchapi::ORIGIN,
            searchapi::kroger_request(SENTINEL, &g),
        ),
        (
            "serper",
            serper::ORIGIN,
            serper::shopping_request(SENTINEL, &g, Some("Sony"), Some("X1")).unwrap(),
        ),
        (
            "keepa",
            keepa::ORIGIN,
            keepa::request(SENTINEL, &g).unwrap(),
        ),
        (
            "best buy",
            bestbuy::ORIGIN,
            bestbuy::request(SENTINEL, &g).unwrap(),
        ),
    ]
}

#[test]
fn the_key_goes_only_to_its_providers_fixed_origin() {
    let all_origins: Vec<&str> = keyed().iter().map(|(_, o, _)| *o).collect();
    for (name, origin, req) in keyed() {
        assert!(
            origin.starts_with("https://") && !origin.ends_with('/'),
            "{name}"
        );
        assert!(mentions(&req), "{name} should carry the key");
        assert_eq!(
            origin_of(&req.url),
            origin,
            "{name}: wrong origin for a keyed request"
        );
        // Once, and not in the body (Serper's body is the query only).
        assert!(
            req.body.as_deref().is_none_or(|b| !b.contains(SENTINEL)),
            "{name}: key in body"
        );
        // No other provider's origin appears anywhere in the request.
        for other in all_origins.iter().filter(|o| **o != origin) {
            assert!(!req.url.contains(other), "{name}: mentions {other}");
        }
    }
}

#[test]
fn headers_are_the_documented_ones() {
    let paid = upcitemdb::paid_request(&nutella(), SENTINEL).unwrap();
    assert!(
        !paid.url.contains(SENTINEL),
        "UPCitemdb's key is a header, not in the URL"
    );
    assert_eq!(
        paid.headers[0],
        ("user_key".to_owned(), SENTINEL.to_owned())
    );
    assert_eq!(
        paid.headers[1],
        ("key_type".to_owned(), "3scale".to_owned())
    );
    let serper = serper::shopping_request(SENTINEL, &nutella(), None, None).unwrap();
    assert!(!serper.url.contains(SENTINEL));
    assert_eq!(
        serper.headers[0],
        ("X-API-KEY".to_owned(), SENTINEL.to_owned())
    );
    let g = nutella();
    for (name, req) in [
        ("searchapi", searchapi::kroger_request(SENTINEL, &g)),
        ("keepa", keepa::request(SENTINEL, &g).unwrap()),
        ("bestbuy", bestbuy::request(SENTINEL, &g).unwrap()),
    ] {
        assert!(req.url.contains(SENTINEL), "{name}: key is a URL parameter");
        assert!(req.headers.is_empty(), "{name}");
    }
}

#[test]
fn a_relay_request_never_carries_a_provider_key() {
    let g = nutella();
    for source in [
        RelaySource::UpcItemDb,
        RelaySource::Keepa,
        RelaySource::BestBuy,
    ] {
        let req = relay_request("https://relay.example.com/", "device-token-abc", source, &g);
        assert!(!mentions(&req), "{source:?}");
        assert_eq!(origin_of(&req.url), "https://relay.example.com");
        assert_eq!(
            req.headers,
            headers(&[("Authorization", "Bearer device-token-abc")])
        );
        assert!(req.url.contains(&format!("gtin={g}")));
        for (_, provider, _) in keyed() {
            assert!(!req.url.contains(provider), "{source:?}");
        }
    }
}

#[test]
fn relay_urls_are_pinned() {
    let g = nutella();
    let url = |s| relay_request("https://relay.example.com", "t", s, &g).url;
    assert_eq!(
        url(RelaySource::UpcItemDb),
        "https://relay.example.com/v1/upcitemdb/lookup?gtin=00009800895007"
    );
    assert_eq!(
        url(RelaySource::Keepa),
        "https://relay.example.com/v1/keepa/product?gtin=00009800895007"
    );
    assert_eq!(
        url(RelaySource::BestBuy),
        "https://relay.example.com/v1/bestbuy/product?gtin=00009800895007"
    );
}

#[test]
fn keyless_requests_have_no_credentials() {
    let g = nutella();
    let mut reqs = vec![
        upcitemdb::trial_request(&g).unwrap(),
        open_prices::request(&g).unwrap(),
    ];
    for db in [
        off::Database::Food,
        off::Database::Products,
        off::Database::Beauty,
    ] {
        reqs.push(off::request(db, &g).unwrap());
    }
    for req in reqs {
        assert!(req.headers.is_empty(), "{}", req.url);
        assert!(!mentions(&req));
        let lower = req.url.to_ascii_lowercase();
        assert!(
            !lower.contains("key") && !lower.contains("token"),
            "{}",
            req.url
        );
    }
}

#[test]
fn a_hostile_key_cannot_change_the_origin_or_add_parameters() {
    let evil = "x@evil.example.com/&apiKey=other";
    for req in [
        keepa::request(evil, &nutella()).unwrap(),
        bestbuy::request(evil, &nutella()).unwrap(),
        searchapi::kroger_request(evil, &nutella()),
    ] {
        assert!(req.url.starts_with("https://"));
        assert!(
            [
                "https://api.keepa.com",
                "https://api.bestbuy.com",
                "https://www.searchapi.io"
            ]
            .contains(&origin_of(&req.url)),
            "{}",
            req.url
        );
        assert!(!req.url.contains("evil.example.com/"), "{}", req.url);
        assert!(!req.url.contains("&apiKey=other"), "{}", req.url);
    }
}
