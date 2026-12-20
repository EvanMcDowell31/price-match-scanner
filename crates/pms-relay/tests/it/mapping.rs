//! docs/PLAN.md 6.2, row by row, through the real transport (reqwest) to fake
//! upstreams on 127.0.0.1 serving the fixtures and injecting failures.

use pms_sources::{CacheStatus, RelayReply};
use tokio::time::{Duration, Instant};

use crate::support::*;

/// One row: what the fake answers, for which routes, and the relay's reply.
struct Row {
    what: &'static str,
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: String,
    routes: &'static [&'static str],
    want_status: u16,
    want_code: &'static str,
    want_retry_after: Option<&'static str>,
}

fn row(
    what: &'static str,
    status: u16,
    body: &str,
    routes: &'static [&'static str],
    want: (u16, &'static str, Option<&'static str>),
) -> Row {
    Row {
        what,
        status,
        headers: Vec::new(),
        body: body.to_owned(),
        routes,
        want_status: want.0,
        want_code: want.1,
        want_retry_after: want.2,
    }
}

const ALL: &[&str] = &[UPCITEMDB, KEEPA, BESTBUY];

fn gtin_for(route: &str) -> pms_core::Gtin14 {
    if route == UPCITEMDB {
        nutella()
    } else {
        example()
    }
}

#[tokio::test]
async fn found_through_the_real_transport_then_cached() {
    let fake = fake_upstream(|pq| Behaviour::Reply(fixture_reply(pq))).await;
    let app = http_app(&fake.base);
    for (route, gtin) in [
        (UPCITEMDB, nutella()),
        (KEEPA, example()),
        (BESTBUY, example()),
    ] {
        let got = lookup(&app, route, &gtin).await;
        assert_eq!(got.status, 200, "{route}: {}", got.body);
        let reply = got.relay();
        assert!(reply.found, "{route}");
        assert_eq!(reply.cache, CacheStatus::Miss);
        assert!(!reply.offers.is_empty(), "{route}");
        let again = lookup(&app, route, &gtin).await.relay();
        assert_eq!(again.cache, CacheStatus::Hit);
        assert_eq!(again.fetched_at, reply.fetched_at);
        assert_eq!(again.offers, reply.offers);
    }
    // One upstream call per source; the builders' paths and queries arrive
    // intact, the key only where the provider takes it.
    assert_eq!(
        fake.seen(),
        [
            "/prod/trial/lookup?upc=009800895007".to_owned(),
            format!("/product?key={SENTINEL}&domain=1&code=012345678905"),
            format!(
                "/v1/products(upc%20in(012345678905,0012345678905))?format=json&show=sku,name,upc,modelNumber,manufacturer,regularPrice,salePrice,onSale,priceUpdateDate,onlineAvailability,inStoreAvailability,url,categoryPath.name&apiKey={SENTINEL}"
            ),
        ]
    );
}

#[tokio::test]
async fn nothing_found_is_200_found_false() {
    for (route, body) in [
        (
            UPCITEMDB,
            r#"{"code":"OK","total":0,"offset":0,"items":[]}"#.to_owned(),
        ),
        (KEEPA, r#"{"tokensLeft":10,"products":[]}"#.to_owned()),
        (BESTBUY, fixture("docs/bestbuy-products-empty.json")),
    ] {
        let fake = fake_replying(200, &[], &body).await;
        let app = http_app(&fake.base);
        let got = lookup(&app, route, &gtin_for(route)).await;
        assert_eq!(got.status, 200, "{route}: {}", got.body);
        let reply = got.relay();
        assert!(!reply.found, "{route}");
        assert!(reply.product.is_none() && reply.offers.is_empty());
        // Negative results are cached too.
        assert_eq!(
            lookup(&app, route, &gtin_for(route)).await.relay().cache,
            CacheStatus::Hit
        );
        assert_eq!(fake.hits(), 1, "{route}");
    }
}

#[tokio::test]
async fn every_failure_row() {
    let reset = (start().as_second() + 3600).to_string();
    let mut rows = vec![
        row(
            "429 with Retry-After",
            429,
            "slow down",
            ALL,
            (503, "upstream_rate_limited", Some("17")),
        ),
        row(
            "429 without Retry-After",
            429,
            "",
            ALL,
            (503, "upstream_rate_limited", Some("60")),
        ),
        row(
            "Keepa out of tokens (refillIn 12844 ms)",
            429,
            &fixture("docs/keepa-error-429.json"),
            &[KEEPA],
            (503, "upstream_rate_limited", Some("13")),
        ),
        row(
            "UPCitemdb daily allowance spent",
            429,
            r#"{"code":"EXCEED_LIMIT","message":"Exceeded daily limit"}"#,
            &[UPCITEMDB],
            (503, "upstream_quota", Some("3600")),
        ),
        row(
            "Best Buy allowance spent",
            403,
            "<h1>Developer Over Qps</h1> Over quota limit",
            &[BESTBUY],
            (503, "upstream_quota", Some("3600")),
        ),
        row("401", 401, "bad key", ALL, (502, "upstream_auth", None)),
        row("403", 403, "forbidden", ALL, (502, "upstream_auth", None)),
        row(
            "Keepa 402",
            402,
            r#"{"error":{"message":"payment required"}}"#,
            &[KEEPA],
            (502, "upstream_auth", None),
        ),
        row("500", 500, "oops", ALL, (503, "upstream_unavailable", None)),
        row("502", 502, "", ALL, (503, "upstream_unavailable", None)),
        row("503", 503, "", ALL, (503, "upstream_unavailable", None)),
        row(
            "garbage",
            200,
            "<html>not json",
            ALL,
            (502, "upstream_bad_response", None),
        ),
        row(
            "truncated JSON",
            200,
            r#"{"products":[{"name""#,
            ALL,
            (502, "upstream_bad_response", None),
        ),
        row(
            "a redirect is not followed",
            302,
            "",
            ALL,
            (502, "upstream_bad_response", None),
        ),
        row(
            "400",
            400,
            r#"{"code":"INVALID_UPC"}"#,
            ALL,
            (502, "upstream_rejected", None),
        ),
        row(
            "404",
            404,
            "no such path",
            ALL,
            (502, "upstream_rejected", None),
        ),
        row("418", 418, "teapot", ALL, (502, "upstream_rejected", None)),
    ];
    rows[0].headers.push(("Retry-After", "17".to_owned()));
    rows[3].headers.push(("X-RateLimit-Reset", reset));
    rows[13]
        .headers
        .push(("Location", "https://elsewhere.example/".to_owned()));
    for r in &rows {
        for route in r.routes {
            let headers: Vec<(&str, &str)> =
                r.headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let fake = fake_replying(r.status, &headers, &r.body).await;
            let app = http_app(&fake.base);
            let got = lookup(&app, route, &gtin_for(route)).await;
            assert_eq!(
                got.status.as_u16(),
                r.want_status,
                "{}: {route}: {}",
                r.what,
                got.body
            );
            assert_eq!(got.error().code, r.want_code, "{}: {route}", r.what);
            assert_eq!(
                got.header("retry-after"),
                r.want_retry_after,
                "{}: {route}",
                r.what
            );
            assert_eq!(fake.hits(), 1, "{}: {route}", r.what);
        }
    }
}

#[tokio::test]
async fn failures_are_not_cached() {
    let fake = fake_replying(500, &[], "").await;
    let app = http_app(&fake.base);
    for _ in 0..3 {
        lookup(&app, KEEPA, &example())
            .await
            .assert_error(503, "upstream_unavailable", None);
    }
    assert_eq!(fake.hits(), 3);
}

#[tokio::test]
async fn a_body_over_4_mib_is_a_bad_response() {
    let big = format!(r#"{{"products":[],"pad":"{}"}}"#, "x".repeat(5 << 20));
    let fake = fake_replying(200, &[], &big).await;
    let app = http_app(&fake.base);
    lookup(&app, KEEPA, &example())
        .await
        .assert_error(502, "upstream_bad_response", None);
}

// ---------------------------------------------------------------- content coding

/// A reply with the times that differ between two fetches set aside.
fn timeless(mut reply: RelayReply) -> RelayReply {
    reply.fetched_at = jiff::Timestamp::UNIX_EPOCH;
    for offer in &mut reply.offers {
        offer.observed_at = jiff::Timestamp::UNIX_EPOCH;
    }
    reply
}

/// The fixtures gzipped whatever was asked, as Keepa may answer: each reads
/// exactly like the plain fixture, and every request asked for gzip.
#[tokio::test]
async fn gzip_replies_read_like_plain_ones() {
    let zipped = fake_upstream(|pq| gzipped(fixture_reply(pq))).await;
    let plain = fake_upstream(|pq| Behaviour::Reply(fixture_reply(pq))).await;
    let (app, plain_app) = (http_app(&zipped.base), http_app(&plain.base));
    for route in ALL {
        let gtin = gtin_for(route);
        let got = lookup(&app, route, &gtin).await;
        assert_eq!(got.status, 200, "{route}: {}", got.body);
        let reply = got.relay();
        assert!(reply.found, "{route}");
        let want = lookup(&plain_app, route, &gtin).await.relay();
        assert_eq!(timeless(reply), timeless(want), "{route}");
    }
    assert_eq!(zipped.accept_encodings(), vec!["gzip"; ALL.len()]);
}

/// The 4 MiB cap holds after inflating: a small gzip body that inflates past
/// it is refused.
#[tokio::test]
async fn a_gzip_body_inflating_past_4_mib_is_a_bad_response() {
    let big = format!(r#"{{"products":[],"pad":"{}"}}"#, "x".repeat(5 << 20));
    let body = gzip(big.as_bytes());
    assert!(body.len() < 64 << 10, "{} bytes compressed", body.len());
    let fake = fake_bytes(200, &[("Content-Encoding", "gzip")], body).await;
    lookup(&http_app(&fake.base), KEEPA, &example())
        .await
        .assert_error(502, "upstream_bad_response", None);
}

#[tokio::test]
async fn a_corrupt_gzip_body_is_a_bad_response() {
    let plain = fixture("docs/keepa-product.json");
    let good = gzip(plain.as_bytes());
    let mut bad_crc = good.clone();
    let crc = bad_crc.len() - 8;
    bad_crc[crc] ^= 0xff;
    for (what, body) in [
        ("bad CRC", bad_crc),
        ("cut short", good[..good.len() / 2].to_vec()),
        ("not gzip at all", plain.into_bytes()),
    ] {
        let fake = fake_bytes(200, &[("Content-Encoding", "gzip")], body).await;
        let got = lookup(&http_app(&fake.base), KEEPA, &example()).await;
        assert_eq!(got.status, 502, "{what}: {}", got.body);
        assert_eq!(got.error().code, "upstream_bad_response", "{what}");
    }
}

/// Only gzip is read; any other coding is refused, never handed to a parser.
#[tokio::test]
async fn brotli_is_still_refused() {
    let fake = fake_bytes(
        200,
        &[("Content-Encoding", "br")],
        vec![0x1b, 0x0e, 0x00, 0xf8, 0x25, 0x00, 0xa2, 0x03],
    )
    .await;
    let app = http_app(&fake.base);
    for route in ALL {
        lookup(&app, route, &gtin_for(route)).await.assert_error(
            502,
            "upstream_bad_response",
            None,
        );
    }
}

/// An empty body labelled gzip has nothing to inflate, so its status still
/// picks the 6.2 row.
#[tokio::test]
async fn an_empty_gzip_body_keeps_its_status_row() {
    let fake = fake_bytes(503, &[("Content-Encoding", "gzip")], Vec::new()).await;
    lookup(&http_app(&fake.base), KEEPA, &example())
        .await
        .assert_error(503, "upstream_unavailable", None);
    let fake = fake_bytes(
        429,
        &[("Content-Encoding", "gzip"), ("Retry-After", "17")],
        Vec::new(),
    )
    .await;
    lookup(&http_app(&fake.base), BESTBUY, &example())
        .await
        .assert_error(503, "upstream_rate_limited", Some("17"));
}

#[tokio::test]
async fn connection_refused_is_unavailable() {
    let app = http_app(&closed_port().await);
    for route in ALL {
        lookup(&app, route, &gtin_for(route))
            .await
            .assert_error(503, "upstream_unavailable", None);
    }
}

#[tokio::test]
async fn a_tls_error_is_unavailable() {
    // https to a server that speaks plain HTTP: the handshake fails.
    let fake = fake_replying(200, &[], "{}").await;
    let tls_base = fake.base.replacen("http://", "https://", 1);
    let app = http_app(&tls_base);
    for route in ALL {
        lookup(&app, route, &gtin_for(route))
            .await
            .assert_error(503, "upstream_unavailable", None);
    }
}

#[tokio::test(start_paused = true)]
async fn a_stall_times_out_after_8_seconds() {
    let fake = fake_upstream(|_| Behaviour::Stall).await;
    let app = http_app(&fake.base);
    for route in ALL {
        let started = Instant::now();
        lookup(&app, route, &gtin_for(route))
            .await
            .assert_error(503, "upstream_unavailable", None);
        let took = started.elapsed();
        assert!(
            took >= Duration::from_secs(8) && took < Duration::from_secs(9),
            "{route}: {took:?}"
        );
    }
}

#[tokio::test]
async fn a_base_off_the_allowlist_is_never_called() {
    let fake = fake_replying(200, &[], "{}").await;
    // `localhost` is not 127.0.0.1: refused before any request is sent.
    let base = fake.base.replace("127.0.0.1", "localhost");
    let app = http_app(&base);
    lookup(&app, KEEPA, &example())
        .await
        .assert_error(503, "upstream_unavailable", None);
    assert_eq!(fake.hits(), 0);
}
