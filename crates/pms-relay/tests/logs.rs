//! Keys and tokens never reach the logs (docs/PLAN.md 6.1). A full request
//! cycle runs with `SENTINEL-KEY-123` as both keys and a known token, through
//! the real transport to a fake upstream, with every target logging at TRACE
//! (far below the relay's INFO floor).
//!
//! This test has a binary of its own, unlike the rest of the relay's tests
//! (`tests/it/`). The capture is the process's global subscriber, and tracing
//! caches each callsite's interest. In a shared binary, another test that
//! first hit the request log's callsite while this one was installing the
//! subscriber could leave that callsite switched off for the whole process,
//! and the capture then missed this test's own lines (seen on 20 Dec 2026).
//! Alone in its process, the subscriber goes in before any callsite registers.

// clippy.toml allows unwrap and expect inside #[test] functions only; the
// helpers here are test code too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::sync::{Arc, Mutex, OnceLock};

use axum::extract::Request;
use pms_relay::auth::{hash_token, hex};
use tracing_subscriber::fmt::MakeWriter;

#[allow(dead_code)]
#[path = "it/support.rs"]
mod support;

use support::*;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = Capture;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Installs the capturing subscriber once for the whole test binary.
fn capture() -> &'static Capture {
    static CAPTURE: OnceLock<Capture> = OnceLock::new();
    CAPTURE.get_or_init(|| {
        let capture = Capture::default();
        tracing_subscriber::fmt()
            .with_env_filter("trace")
            .with_ansi(false)
            .with_writer(capture.clone())
            .try_init()
            .unwrap();
        capture
    })
}

#[tokio::test]
async fn a_full_request_cycle_logs_no_key_and_no_token() {
    let capture = capture();
    let token = device_a().token;
    let fake = fake_upstream(|pq| {
        if pq.starts_with("/v1/products(") {
            // Best Buy refuses the key: logged at error.
            Behaviour::Reply(reply(403, &[], "Invalid API key"))
        } else {
            Behaviour::Reply(fixture_reply(pq))
        }
    })
    .await;
    let app = http_app(&fake.base);

    assert_eq!(
        send(&app, Request::builder().uri("/v1/health"))
            .await
            .status,
        200
    );
    let preflight = Request::builder()
        .method("OPTIONS")
        .uri(KEEPA)
        .header("origin", ORIGIN)
        .header("access-control-request-method", "GET")
        .header("access-control-request-headers", "authorization");
    assert_eq!(send(&app, preflight).await.status, 204);
    for _ in 0..2 {
        assert_eq!(lookup(&app, KEEPA, &example()).await.status, 200);
    }
    assert_eq!(lookup(&app, UPCITEMDB, &nutella()).await.status, 200);
    assert_eq!(lookup(&app, BESTBUY, &example()).await.status, 502);
    let wrong = Request::builder()
        .uri(format!("{KEEPA}?gtin={}", example()))
        .header("origin", ORIGIN)
        .header("authorization", format!("Bearer {token}0"));
    assert_eq!(send(&app, wrong).await.status, 401);
    let elsewhere = Request::builder()
        .uri(format!("{KEEPA}?gtin={}", example()))
        .header("origin", "https://other.example")
        .header("authorization", format!("Bearer {token}"));
    assert_eq!(send(&app, elsewhere).await.status, 403);
    // The key did go upstream, so the logs had the chance to see it.
    assert!(fake.seen().iter().any(|pq| pq.contains(SENTINEL)));

    let logs = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    // The capture works: this test's own request lines are in it.
    assert!(logs.contains("/v1/keepa/product"), "{logs}");
    assert!(logs.contains("phone-a"), "{logs}");
    assert!(logs.contains("hit") && logs.contains("miss"), "{logs}");
    assert!(
        logs.lines()
            .any(|l| l.contains("ERROR") && l.contains("refused the relay's key")),
        "{logs}"
    );
    // And holds no secret, nor an upstream URL with a key in it.
    for secret in [
        SENTINEL.to_owned(),
        token.clone(),
        hex(&hash_token(&token)),
        "key=".to_owned(),
        "apiKey".to_owned(),
    ] {
        assert!(!logs.contains(&secret), "{secret:?} in the logs");
    }
}
