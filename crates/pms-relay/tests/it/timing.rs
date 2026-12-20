//! Paused time (`start_paused = true`): cache TTLs, each device's windows,
//! the upstream budgets and the UPCitemdb daily reset. The transport answers
//! in process, so moving the clock is exact and nothing sleeps.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::Request;
use pms_sources::CacheStatus;
use tokio::time::advance;

use crate::support::*;

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);

/// Device B, for a fresh set of windows.
fn as_b(path: &str) -> axum::http::request::Builder {
    Request::builder()
        .uri(path)
        .header("origin", ORIGIN)
        .header("authorization", format!("Bearer {}", device_b().token))
}

#[tokio::test(start_paused = true)]
async fn ttls_keepa_1h_best_buy_6h_upcitemdb_24h() {
    for (route, gtin, ttl) in [
        (KEEPA, example(), HOUR),
        (BESTBUY, example(), 6 * HOUR),
        (UPCITEMDB, nutella(), 24 * HOUR),
    ] {
        let transport = Scripted::fixtures();
        let app = app(config(), transport.clone());
        let first = lookup(&app, route, &gtin).await.relay();
        assert!(first.found, "{route}");
        assert_eq!(first.cache, CacheStatus::Miss);
        advance(ttl - SECOND).await;
        let hit = lookup(&app, route, &gtin).await.relay();
        assert_eq!(hit.cache, CacheStatus::Hit, "{route}");
        assert_eq!(hit.fetched_at, first.fetched_at);
        assert_eq!(transport.calls(), 1);
        advance(SECOND).await;
        let fresh = lookup(&app, route, &gtin).await.relay();
        assert_eq!(fresh.cache, CacheStatus::Miss, "{route}");
        assert!(fresh.fetched_at > first.fetched_at);
        assert_eq!(transport.calls(), 2, "{route}");
    }
}

#[tokio::test(start_paused = true)]
async fn not_found_is_kept_1h_whatever_the_source() {
    for route in SOURCES {
        let transport = Scripted::new(|req| {
            Ok(match path_and_query(&req.url) {
                pq if pq.starts_with("/prod/") => reply(200, &[], r#"{"code":"OK","items":[]}"#),
                pq if pq.starts_with("/product?") => reply(200, &[], r#"{"products":[]}"#),
                _ => reply(200, &[], r#"{"total":0,"products":[]}"#),
            })
        });
        let app = app(config(), transport.clone());
        assert!(!lookup(&app, route, &example()).await.relay().found);
        advance(HOUR - SECOND).await;
        assert_eq!(
            lookup(&app, route, &example()).await.relay().cache,
            CacheStatus::Hit
        );
        advance(SECOND).await;
        assert_eq!(
            lookup(&app, route, &example()).await.relay().cache,
            CacheStatus::Miss
        );
        assert_eq!(transport.calls(), 2, "{route}");
    }
}

#[tokio::test(start_paused = true)]
async fn each_device_gets_30_per_10_minutes() {
    let transport = Scripted::fixtures();
    let app = app(config(), transport.clone());
    let path = format!("{KEEPA}?gtin={}", example());
    for i in 0..30 {
        assert_eq!(send(&app, get(&path)).await.status, 200, "request {i}");
        advance(SECOND).await;
    }
    // The first request was 30 s ago: room again in 570 s.
    let got = send(&app, get(&path)).await;
    got.assert_error(429, "rate_limited", Some("570"));
    assert_eq!(got.header("access-control-allow-origin"), Some(ORIGIN));
    // Another device is not held back.
    assert_eq!(send(&app, as_b(&path)).await.status, 200);
    advance(Duration::from_secs(569)).await;
    send(&app, get(&path))
        .await
        .assert_error(429, "rate_limited", Some("1"));
    advance(SECOND).await;
    assert_eq!(send(&app, get(&path)).await.status, 200);
    // Cache hits count; the upstream was called once.
    assert_eq!(transport.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn each_device_gets_300_a_day() {
    let app = app(config(), Scripted::fixtures());
    let path = format!("{UPCITEMDB}?gtin={}", nutella());
    for batch in 0..10 {
        for i in 0..30 {
            let got = send(&app, get(&path)).await;
            assert_eq!(got.status, 200, "batch {batch} request {i}: {}", got.body);
        }
        advance(10 * MINUTE).await;
    }
    // 300 in the last 100 minutes; the first leaves the day's window 24 h
    // after it was made.
    let wait = 24 * HOUR - 100 * MINUTE;
    let got = send(&app, get(&path)).await;
    got.assert_error(429, "rate_limited", Some(&wait.as_secs().to_string()));
    advance(wait - SECOND).await;
    send(&app, get(&path))
        .await
        .assert_error(429, "rate_limited", Some("1"));
    advance(SECOND).await;
    assert_eq!(send(&app, get(&path)).await.status, 200);
}

#[tokio::test(start_paused = true)]
async fn keepa_budget_20_a_minute() {
    let transport = Scripted::fixtures();
    let app = app(config(), transport.clone());
    for n in 0..20 {
        assert_eq!(lookup(&app, KEEPA, &upc(n)).await.status, 200, "call {n}");
    }
    advance(20 * SECOND).await;
    lookup(&app, KEEPA, &upc(20))
        .await
        .assert_error(503, "upstream_quota", Some("40"));
    // Cached replies still come back.
    assert_eq!(
        lookup(&app, KEEPA, &upc(0)).await.relay().cache,
        CacheStatus::Hit
    );
    assert_eq!(transport.calls(), 20);
    advance(40 * SECOND).await;
    assert_eq!(as_b_lookup(&app, KEEPA, 20).await, 200);
    assert_eq!(transport.calls(), 21);
}

async fn as_b_lookup(app: &axum::Router, route: &str, n: u32) -> u16 {
    send(app, as_b(&format!("{route}?gtin={}", upc(n))))
        .await
        .status
        .as_u16()
}

#[tokio::test(start_paused = true)]
async fn best_buy_budget_5_a_second() {
    let transport = Scripted::fixtures();
    let app = app(config(), transport.clone());
    for n in 0..5 {
        assert_eq!(lookup(&app, BESTBUY, &upc(n)).await.status, 200, "call {n}");
    }
    lookup(&app, BESTBUY, &upc(5))
        .await
        .assert_error(503, "upstream_quota", Some("1"));
    advance(SECOND).await;
    assert_eq!(lookup(&app, BESTBUY, &upc(5)).await.status, 200);
    assert_eq!(transport.calls(), 6);
}

/// A UPCitemdb trial that resets at `reset` (Unix seconds) and answers
/// `found: false` with its rate headers.
fn upcitemdb_trial(reset: i64) -> Arc<Scripted> {
    Scripted::new(move |_| {
        Ok(reply(
            200,
            &[("X-RateLimit-Reset", &reset.to_string())],
            r#"{"code":"OK","total":0,"offset":0,"items":[]}"#,
        ))
    })
}

#[tokio::test(start_paused = true)]
async fn upcitemdb_stops_at_90_until_the_upstreams_reset() {
    let reset = start().as_second() + 6 * 3600;
    let transport = upcitemdb_trial(reset);
    let app = app(config(), transport.clone());
    // 90 calls, in three batches so the device's own limit stays clear.
    for batch in 0..3 {
        for i in 0..30 {
            let n = batch * 30 + i;
            assert_eq!(
                lookup(&app, UPCITEMDB, &upc(n)).await.status,
                200,
                "call {n}"
            );
        }
        advance(10 * MINUTE).await;
    }
    assert_eq!(transport.calls(), 90);
    // 30 minutes in, the reset is 5 h 30 min away.
    lookup(&app, UPCITEMDB, &upc(90))
        .await
        .assert_error(503, "upstream_quota", Some("19800"));
    assert_eq!(transport.calls(), 90);
    advance(Duration::from_secs(19_799)).await;
    lookup(&app, UPCITEMDB, &upc(91))
        .await
        .assert_error(503, "upstream_quota", Some("1"));
    advance(SECOND).await;
    assert_eq!(lookup(&app, UPCITEMDB, &upc(92)).await.status, 200);
    assert_eq!(transport.calls(), 91);
}

#[tokio::test(start_paused = true)]
async fn upcitemdb_says_the_allowance_is_spent() {
    let reset = start().as_second() + 2 * 3600;
    let transport = Scripted::new(move |_| {
        Ok(reply(
            429,
            &[("X-RateLimit-Reset", &reset.to_string())],
            r#"{"code":"EXCEED_LIMIT","message":"Exceeded daily limit"}"#,
        ))
    });
    let app = app(config(), transport.clone());
    lookup(&app, UPCITEMDB, &upc(1))
        .await
        .assert_error(503, "upstream_quota", Some("7200"));
    advance(HOUR).await;
    // The relay stops calling until the reset.
    lookup(&app, UPCITEMDB, &upc(2))
        .await
        .assert_error(503, "upstream_quota", Some("3600"));
    assert_eq!(transport.calls(), 1);
    // After the reset it calls again.
    advance(HOUR).await;
    let got = lookup(&app, UPCITEMDB, &upc(3)).await;
    assert_eq!(got.error().code, "upstream_quota");
    assert_eq!(transport.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_upstreams_count_survives_a_restart() {
    // A new relay (empty counters) whose upstream says 12 of 100 calls are
    // left after the first: 2 more reach it, then the relay stops at 90.
    let reset = start().as_second() + 3600;
    let transport = Scripted::new(move |_| {
        Ok(reply(
            200,
            &[
                ("X-RateLimit-Limit", "100"),
                ("X-RateLimit-Remaining", "12"),
                ("X-RateLimit-Reset", &reset.to_string()),
            ],
            r#"{"code":"OK","total":0,"offset":0,"items":[]}"#,
        ))
    });
    let app = app(config(), transport.clone());
    for n in 1..=3 {
        assert_eq!(
            lookup(&app, UPCITEMDB, &upc(n)).await.status,
            200,
            "call {n}"
        );
    }
    lookup(&app, UPCITEMDB, &upc(4))
        .await
        .assert_error(503, "upstream_quota", Some("3600"));
    assert_eq!(transport.calls(), 3);
}
