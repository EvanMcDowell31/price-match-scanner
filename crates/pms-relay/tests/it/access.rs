//! Router tests (`oneshot`): auth, CORS, validation, 404 and 405, and the
//! browser's own request builder against the routes.

use axum::body::Body;
use axum::extract::Request;
use pms_sources::relay::{RelaySource, request as relay_request};
use pms_sources::{CacheStatus, Method};

use crate::support::*;

fn fixtures_app() -> axum::Router {
    app(config(), Scripted::fixtures())
}

// ---------------------------------------------------------------- the browser's request

// Paused, so `fetched_at` is exactly the clock's start.
#[tokio::test(start_paused = true)]
async fn the_apps_relay_request_reaches_each_route() {
    let transport = Scripted::fixtures();
    let app = app(config(), transport.clone());
    let relay_origin = "https://relay.example.com";
    for (source, gtin) in [
        (RelaySource::UpcItemDb, nutella()),
        (RelaySource::Keepa, example()),
        (RelaySource::BestBuy, example()),
    ] {
        let req = relay_request(relay_origin, &device_a().token, source, &gtin);
        assert_eq!(req.method, Method::Get);
        let uri = req.url.strip_prefix(relay_origin).unwrap();
        let mut builder = Request::builder()
            .method("GET")
            .uri(uri)
            .header("origin", ORIGIN);
        for (k, v) in &req.headers {
            builder = builder.header(k, v);
        }
        let got = send_req(&app, builder.body(Body::empty()).unwrap()).await;
        assert_eq!(got.status, 200, "{source:?}: {}", got.body);
        let reply = got.relay();
        assert_eq!(reply.source, source.source());
        assert!(reply.found, "{source:?}");
        assert_eq!(reply.cache, CacheStatus::Miss);
        assert_eq!(reply.fetched_at, start());
        assert_eq!(reply.product.unwrap().gtin14, gtin);
        assert_eq!(reply.attribution, pms_sources::attribution(source.source()));
    }
    // With the production config each call goes to the source's fixed origin
    // (here answered in process: nothing leaves the machine).
    let urls = transport.urls();
    assert_eq!(urls.len(), 3);
    for (url, origin) in urls.iter().zip([
        pms_sources::upcitemdb::ORIGIN,
        pms_sources::keepa::ORIGIN,
        pms_sources::bestbuy::ORIGIN,
    ]) {
        assert!(url.starts_with(&format!("{origin}/")), "{url}");
    }
}

#[tokio::test]
async fn replies_are_the_shared_shape() {
    let app = fixtures_app();
    let got = lookup(&app, BESTBUY, &example()).await;
    assert_eq!(got.header("content-type"), Some("application/json"));
    let v: serde_json::Value = serde_json::from_str(&got.body).unwrap();
    for key in [
        "source",
        "fetched_at",
        "cache",
        "found",
        "product",
        "offers",
        "attribution",
    ] {
        assert!(v.get(key).is_some(), "{key} in {}", got.body);
    }
    assert_eq!(v["source"], "best_buy");
    assert_eq!(v["cache"], "miss");
    assert_eq!(v["offers"][0]["price"], 19999);
}

// ---------------------------------------------------------------- auth

#[tokio::test]
async fn a_lookup_needs_a_known_token() {
    let app = fixtures_app();
    let path = format!("{KEEPA}?gtin={}", example());
    let with = |auth: Option<&str>| {
        let b = Request::builder()
            .method("GET")
            .uri(&path)
            .header("origin", ORIGIN);
        match auth {
            Some(a) => b.header("authorization", a),
            None => b,
        }
    };
    let unknown = mint_other();
    for auth in [
        None,
        Some(String::new()),
        Some("Bearer".to_owned()),
        Some("Bearer ".to_owned()),
        Some(format!("Basic {}", device_a().token)),
        Some(device_a().token),
        Some(format!("Bearer {}x", device_a().token)),
        Some(format!("Bearer {}", &device_a().token[..63])),
        Some(format!("Bearer {}", unknown.token)),
        Some(format!("Bearer {}", device_a().hash_line)),
    ] {
        let got = send(&app, with(auth.as_deref())).await;
        got.assert_error(401, "unauthorized", None);
        assert_eq!(got.header("www-authenticate"), Some("Bearer"), "{auth:?}");
        assert_eq!(got.header("access-control-allow-origin"), Some(ORIGIN));
    }
    for token in [device_a().token, device_b().token] {
        let got = send(&app, with(Some(&format!("Bearer {token}")))).await;
        assert_eq!(got.status, 200, "{}", got.body);
        let got = send(&app, with(Some(&format!("bearer {token}")))).await;
        assert_eq!(got.status, 200, "{}", got.body);
    }
}

fn mint_other() -> pms_relay::auth::Minted {
    pms_relay::auth::mint_from("phone-c", &[0xc3; 32]).unwrap()
}

#[tokio::test]
async fn removing_a_hash_revokes_its_device() {
    let config = config_with(&[("RELAY_TOKEN_SHA256", &device_b().hash_line)]);
    let app = app(config, Scripted::fixtures());
    let path = format!("{KEEPA}?gtin={}", example());
    let as_device = |token: String| {
        Request::builder()
            .uri(&path)
            .header("origin", ORIGIN)
            .header("authorization", format!("Bearer {token}"))
    };
    send(&app, as_device(device_a().token))
        .await
        .assert_error(401, "unauthorized", None);
    assert_eq!(send(&app, as_device(device_b().token)).await.status, 200);
}

#[tokio::test]
async fn health_needs_no_token() {
    let app = fixtures_app();
    let got = send(
        &app,
        Request::builder()
            .uri("/v1/health")
            .header("origin", ORIGIN),
    )
    .await;
    assert_eq!(got.status, 200);
    let health: pms_relay::Health = serde_json::from_str(&got.body).unwrap();
    assert_eq!(health.version, pms_relay::VERSION);
}

// ---------------------------------------------------------------- CORS

#[tokio::test]
async fn an_allowed_origin_gets_cors_headers() {
    let app = fixtures_app();
    let got = lookup(&app, KEEPA, &example()).await;
    assert_eq!(got.status, 200);
    assert_eq!(got.header("access-control-allow-origin"), Some(ORIGIN));
    assert_eq!(got.header("vary"), Some("origin"));
    assert_eq!(
        got.header("access-control-expose-headers"),
        Some("retry-after")
    );
    assert_eq!(got.header("access-control-allow-credentials"), None);
}

#[tokio::test]
async fn preflight() {
    let app = fixtures_app();
    let preflight = |origin: &str| {
        Request::builder()
            .method("OPTIONS")
            .uri(format!("{KEEPA}?gtin={}", example()))
            .header("origin", origin)
            .header("access-control-request-method", "GET")
            .header("access-control-request-headers", "authorization")
    };
    let got = send(&app, preflight(ORIGIN)).await;
    assert_eq!(got.status, 204);
    assert_eq!(got.header("access-control-allow-origin"), Some(ORIGIN));
    assert_eq!(got.header("access-control-allow-methods"), Some("GET"));
    assert_eq!(
        got.header("access-control-allow-headers"),
        Some("authorization")
    );
    assert_eq!(got.header("access-control-max-age"), Some("600"));
    assert_eq!(got.header("vary"), Some("origin"));
    assert!(got.body.is_empty());

    let got = send(&app, preflight("https://other.example")).await;
    got.assert_error(403, "origin_not_allowed", None);
    assert_eq!(got.header("access-control-allow-origin"), None);
    assert_eq!(got.header("vary"), Some("origin"));
}

#[tokio::test]
async fn any_other_origin_gets_403() {
    let app = fixtures_app();
    for origin in [
        "https://other.example",
        "null",
        "http://127.0.0.1:4174",
        "https://127.0.0.1:4173",
        "http://127.0.0.1:4173/",
        "HTTP://127.0.0.1:4173",
        "http://localhost:4173",
        "",
    ] {
        for path in [
            format!("{KEEPA}?gtin={}", example()),
            "/v1/health".to_owned(),
            "/nope".to_owned(),
        ] {
            let req = Request::builder()
                .uri(&path)
                .header("origin", origin)
                .header("authorization", format!("Bearer {}", device_a().token));
            let got = send(&app, req).await;
            got.assert_error(403, "origin_not_allowed", None);
            assert_eq!(got.header("access-control-allow-origin"), None, "{origin}");
        }
    }
}

#[tokio::test]
async fn no_origin_reaches_only_health() {
    let app = fixtures_app();
    let got = send(&app, Request::builder().uri("/v1/health")).await;
    assert_eq!(got.status, 200);
    assert_eq!(got.header("access-control-allow-origin"), None);
    assert_eq!(got.header("vary"), Some("origin"));
    for path in [
        format!("{KEEPA}?gtin={}", example()),
        format!("{UPCITEMDB}?gtin={}", nutella()),
        format!("{BESTBUY}?gtin={}", example()),
        "/nope".to_owned(),
    ] {
        let got = send(
            &app,
            Request::builder()
                .uri(&path)
                .header("authorization", format!("Bearer {}", device_a().token)),
        )
        .await;
        got.assert_error(403, "origin_not_allowed", None);
    }
}

// ---------------------------------------------------------------- validation, 404, 405

#[tokio::test]
async fn bad_gtins_get_400() {
    for path in SOURCES {
        // A fresh relay per route: refused requests count against the device.
        let transport = Scripted::fixtures();
        let app = app(config(), transport.clone());
        for query in [
            "",
            "?gtin=",
            "?upc=009800895007",
            "?gtin=009800895008",
            "?gtin=12345670",
            "?gtin=0098008950070000",
            "?gtin=0098008950a7",
            "?gtin=10009800895004",
            "?gtin=9812345678902",
            "?gtin=0212345678909",
            "?gtin=9780306406157",
        ] {
            let got = send(&app, get(&format!("{path}{query}"))).await;
            got.assert_error(400, "bad_gtin", None);
            assert!(!got.error().message.is_empty());
        }
        assert_eq!(transport.calls(), 0);
    }
}

#[tokio::test]
async fn twelve_thirteen_and_fourteen_digits_are_one_key() {
    let transport = Scripted::fixtures();
    let app = app(config(), transport.clone());
    let a = send(&app, get(&format!("{UPCITEMDB}?gtin=009800895007"))).await;
    let b = send(&app, get(&format!("{UPCITEMDB}?gtin=0009800895007"))).await;
    let c = send(&app, get(&format!("{UPCITEMDB}?gtin=00009800895007"))).await;
    assert_eq!(a.relay().cache, CacheStatus::Miss);
    assert_eq!(b.relay().cache, CacheStatus::Hit);
    assert_eq!(c.relay().cache, CacheStatus::Hit);
    assert_eq!(transport.calls(), 1);
}

#[tokio::test]
async fn unknown_paths_get_json_404() {
    let app = fixtures_app();
    for path in [
        "/",
        "/nope",
        "/v1",
        "/v1/keepa",
        "/v2/keepa/product",
        "/v1/health/x",
    ] {
        send(&app, get(path))
            .await
            .assert_error(404, "not_found", None);
    }
}

#[tokio::test]
async fn other_methods_get_json_405() {
    let app = fixtures_app();
    for method in ["POST", "PUT", "DELETE", "PATCH"] {
        for path in ["/v1/health", KEEPA, UPCITEMDB, BESTBUY] {
            let got = send(&app, get(path).method(method)).await;
            got.assert_error(405, "method_not_allowed", None);
            assert_eq!(got.header("allow"), Some("GET, HEAD"));
        }
    }
    // OPTIONS without a preflight's request method is a plain request.
    let got = send(&app, get(KEEPA).method("OPTIONS")).await;
    got.assert_error(405, "method_not_allowed", None);
}

// ---------------------------------------------------------------- sources that are off

#[tokio::test]
async fn a_source_without_its_key_is_off_not_a_crash() {
    let config = config_with(&[
        ("KEEPA_KEY", ""),
        ("BESTBUY_KEY", " "),
        ("UPCITEMDB_MODE", "off"),
    ]);
    let transport = Scripted::fixtures();
    let app = app(config, transport.clone());
    let got = send(&app, Request::builder().uri("/v1/health")).await;
    let v: serde_json::Value = serde_json::from_str(&got.body).unwrap();
    assert_eq!(
        v["sources"],
        serde_json::json!({"upcitemdb": "off", "keepa": "off", "bestbuy": "off"})
    );
    for path in SOURCES {
        lookup(&app, path, &example())
            .await
            .assert_error(503, "source_off", None);
    }
    assert_eq!(transport.calls(), 0);

    let app = fixtures_app();
    let got = send(&app, Request::builder().uri("/v1/health")).await;
    let v: serde_json::Value = serde_json::from_str(&got.body).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "version": pms_relay::VERSION,
            "sources": {"upcitemdb": "on", "keepa": "on", "bestbuy": "on"}
        })
    );
}
