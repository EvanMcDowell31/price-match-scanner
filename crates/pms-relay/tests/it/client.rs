//! The app's client and the relay together: requests built by
//! `pms_sources::relay` go through the router, and `pms_sources::relay::parse`
//! reads every reply the relay can give, success and each error.

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use pms_core::Gtin14;
use pms_relay::TransportError;
use pms_sources::relay::{self, HEALTH_PATH, RelaySource, SourceState};
use pms_sources::{HttpRequest, SourceError, SourceReply};

use crate::support::*;

const RELAY: &str = "https://relay.example.net";

/// Sends what the app would send through the router and reads the reply the
/// way the app does.
async fn through(app: &Router, req: &HttpRequest) -> (Got, Vec<(String, String)>) {
    let mut builder = Request::builder()
        .method("GET")
        .uri(path_and_query(&req.url))
        .header("origin", ORIGIN);
    for (k, v) in &req.headers {
        builder = builder.header(k, v);
    }
    let got = send_req(app, builder.body(Body::empty()).unwrap()).await;
    let headers = got
        .headers
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap().to_owned()))
        .collect();
    (got, headers)
}

async fn ask(
    app: &Router,
    token: &str,
    source: RelaySource,
    gtin: &Gtin14,
) -> Result<SourceReply, SourceError> {
    let req = relay::request(RELAY, token, source, gtin);
    let (got, headers) = through(app, &req).await;
    relay::parse(source, got.status.as_u16(), &headers, &got.body)
}

fn token() -> String {
    device_a().token
}

fn gtin_for(source: RelaySource) -> Gtin14 {
    if source == RelaySource::UpcItemDb {
        nutella()
    } else {
        example()
    }
}

const SOURCES: [RelaySource; 3] = [
    RelaySource::UpcItemDb,
    RelaySource::Keepa,
    RelaySource::BestBuy,
];

fn failing(status: u16, headers: &[(&str, &str)], body: &str) -> Router {
    let r = reply(status, headers, body);
    app(config(), Scripted::new(move |_| Ok(r.clone())))
}

#[tokio::test]
async fn a_found_product_is_read_for_every_source() {
    let app = app(config(), Scripted::fixtures());
    for source in SOURCES {
        let got = ask(&app, &token(), source, &gtin_for(source))
            .await
            .unwrap();
        assert!(got.found, "{source:?}");
        assert_eq!(got.source, source.source());
        assert!(!got.offers.is_empty(), "{source:?}");
        assert_eq!(got.attribution, pms_sources::attribution(got.source));
    }
}

#[tokio::test]
async fn nothing_found_is_ok_and_not_an_error() {
    // UPCitemdb answers an empty list for a code with no recording.
    let app = app(config(), Scripted::fixtures());
    let got = ask(&app, &token(), RelaySource::UpcItemDb, &upc(7))
        .await
        .unwrap();
    assert!(!got.found && got.product.is_none() && got.offers.is_empty());
}

#[tokio::test]
async fn upstream_failures_by_class() {
    use SourceError as E;
    let reset = (start().as_second() + 3600).to_string();
    let rows: Vec<(&str, Router, SourceError)> = vec![
        (
            "upstream 429 with Retry-After",
            failing(429, &[("Retry-After", "17")], "slow down"),
            E::RateLimited {
                retry_after: Some(17),
            },
        ),
        (
            "upstream 429 without Retry-After (the relay says 60)",
            failing(429, &[], ""),
            E::RateLimited {
                retry_after: Some(60),
            },
        ),
        (
            "the allowance is spent",
            failing(
                429,
                &[("X-RateLimit-Reset", &reset)],
                r#"{"code":"EXCEED_LIMIT"}"#,
            ),
            E::QuotaExhausted,
        ),
        ("upstream 401", failing(401, &[], "bad key"), E::Unavailable),
        ("upstream 500", failing(500, &[], "oops"), E::Unavailable),
        ("upstream 400", failing(400, &[], "{}"), E::Unavailable),
        (
            "a body that doesn't decode",
            failing(200, &[], "<html>"),
            E::BadPayload(String::new()),
        ),
        (
            "the upstream can't be reached",
            app(config(), Scripted::new(|_| Err(TransportError::Connect))),
            E::Unavailable,
        ),
    ];
    for (what, app, want) in rows {
        // The quota row only exists for UPCitemdb: its reply says so.
        let source = if what == "the allowance is spent" {
            RelaySource::UpcItemDb
        } else {
            RelaySource::Keepa
        };
        let got = ask(&app, &token(), source, &gtin_for(source))
            .await
            .unwrap_err();
        match (&got, &want) {
            (E::BadPayload(_), E::BadPayload(_)) => {}
            _ => assert_eq!(got, want, "{what}"),
        }
    }
}

#[tokio::test]
async fn the_callers_own_errors_by_class() {
    let app = app(config(), Scripted::fixtures());

    // A token the relay doesn't know, or none at all.
    for source in SOURCES {
        assert_eq!(
            ask(&app, "not-a-token", source, &example())
                .await
                .unwrap_err(),
            SourceError::AuthFailed
        );
    }
    let mut no_token = relay::request(RELAY, "x", RelaySource::Keepa, &example());
    no_token.headers.clear();
    let (got, headers) = through(&app, &no_token).await;
    assert_eq!(
        relay::parse(RelaySource::Keepa, got.status.as_u16(), &headers, &got.body).unwrap_err(),
        SourceError::AuthFailed
    );

    // A code the relay won't look up.
    let mut bad = relay::request(RELAY, &token(), RelaySource::Keepa, &example());
    bad.url = bad.url.replace("gtin=00012345678905", "gtin=123");
    let (got, headers) = through(&app, &bad).await;
    assert!(matches!(
        relay::parse(RelaySource::Keepa, got.status.as_u16(), &headers, &got.body),
        Err(SourceError::BadPayload(_))
    ));

    // An origin the relay doesn't list.
    let req = relay::request(RELAY, &token(), RelaySource::Keepa, &example());
    let got = send_req(
        &app,
        Request::builder()
            .uri(path_and_query(&req.url))
            .header("origin", "https://other.example")
            .header("authorization", format!("Bearer {}", token()))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(
        relay::parse(RelaySource::Keepa, got.status.as_u16(), &[], &got.body).unwrap_err(),
        SourceError::Blocked
    );

    // The browser couldn't read a reply at all.
    assert_eq!(
        relay::parse(RelaySource::Keepa, 0, &[], "").unwrap_err(),
        SourceError::Blocked
    );
}

#[tokio::test]
async fn the_devices_own_limit_has_a_wait() {
    let app = app(config(), Scripted::fixtures());
    for i in 0..30 {
        assert!(
            ask(&app, &token(), RelaySource::Keepa, &example())
                .await
                .is_ok(),
            "request {i}"
        );
    }
    let SourceError::RateLimited {
        retry_after: Some(secs),
    } = ask(&app, &token(), RelaySource::Keepa, &example())
        .await
        .unwrap_err()
    else {
        panic!("expected a wait");
    };
    assert!((1..=600).contains(&secs), "{secs}");
}

#[tokio::test]
async fn a_source_that_is_off_is_unavailable() {
    let app = app(config_with(&[("KEEPA_KEY", "")]), Scripted::fixtures());
    assert_eq!(
        ask(&app, &token(), RelaySource::Keepa, &example())
            .await
            .unwrap_err(),
        SourceError::Unavailable
    );
    let (got, headers) = through(&app, &relay::health_request(RELAY)).await;
    let health = relay::parse_health(got.status.as_u16(), &headers, &got.body).unwrap();
    assert_eq!(health.version, pms_relay::VERSION);
    assert_eq!(health.state(RelaySource::Keepa), SourceState::Off);
    assert_eq!(health.state(RelaySource::BestBuy), SourceState::On);
    assert_eq!(health.state(RelaySource::UpcItemDb), SourceState::On);
}

#[tokio::test]
async fn health_needs_no_token_and_the_path_is_shared() {
    let app = app(config(), Scripted::fixtures());
    let req = relay::health_request(RELAY);
    assert!(req.headers.is_empty());
    assert_eq!(path_and_query(&req.url), HEALTH_PATH);
    let (got, headers) = through(&app, &req).await;
    assert!(relay::parse_health(got.status.as_u16(), &headers, &got.body).is_ok());
    // The relay's own type and the app's read the same reply alike.
    let own: pms_relay::Health = serde_json::from_str(&got.body).unwrap();
    let app_side = relay::parse_health(got.status.as_u16(), &headers, &got.body).unwrap();
    assert_eq!(own.version, app_side.version);
    assert_eq!(
        serde_json::to_value(&own).unwrap(),
        serde_json::to_value(&app_side).unwrap()
    );
}

#[tokio::test]
async fn an_unknown_path_is_not_found_and_every_source_path_is_served() {
    let app = app(config(), Scripted::fixtures());
    let (got, headers) = through(
        &app,
        &HttpRequest {
            url: format!("{RELAY}/v1/nope"),
            ..relay::health_request(RELAY)
        },
    )
    .await;
    assert_eq!(
        relay::parse(RelaySource::Keepa, got.status.as_u16(), &headers, &got.body).unwrap_err(),
        SourceError::NotFound
    );
    // Every source's path is the one the router serves.
    for source in SOURCES {
        assert_ne!(
            ask(&app, &token(), source, &gtin_for(source)).await,
            Err(SourceError::NotFound),
            "{source:?}"
        );
    }
}
