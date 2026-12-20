//! The relay client (T40), against a fake relay: every relay reply is a
//! fixture the harness answers (a request to any other host fails the test).
//!
//! No screen calls the client yet, so these tests drive it through the test
//! hooks that only `--features test-clock` builds carry
//! (`window.__pmsTestOnlyRelayHealth` and `…Lookup`). The fake relay's origin
//! must also be in the build's CSP, which `cargo xtask dist` takes from
//! `--relay-origin`. Against a build with no hook or no such CSP they skip,
//! and say so:
//!
//! ```text
//! cargo xtask dist --base /price-match-scanner/ --features test-clock \
//!     --relay-origin https://relay.test.example --out dist-e2e
//! PMS_DIST=dist-e2e cargo test -p pms-e2e --locked -- --test-threads=1
//! ```

use pms_e2e::{Answer, Fixture, Launch, Result, Session, StaticServer, Tab};
use serde_json::{Value, json};

/// The fake relay's origin: the one `--relay-origin` allows in the CSP.
const RELAY: &str = "https://relay.test.example";
/// An origin the build's CSP does not list.
const UNLISTED: &str = "https://unlisted-relay.test.example";
const TOKEN: &str = "SENTINEL-TOKEN-123";

// Valid UPC-A codes, as GTIN-14.
const FOUND: &str = "00012345678905";
const NOT_FOUND: &str = "00009800895007";
const WAIT: &str = "00036000291452";
const DOWN: &str = "00049000028911";

const HEALTH: &str =
    r#"{"version":"0.1.0","sources":{"upcitemdb":"on","keepa":"on","bestbuy":"off"}}"#;

const FOUND_BODY: &str = r#"{"source":"keepa","fetched_at":"2026-12-20T18:00:00Z","cache":"miss","found":true,"product":{"gtin14":"00012345678905","name":"Example Product, 16 oz","brand":"Example Brand","model":"EX-100","size":null,"color":null,"category":null,"field_sources":[["name","keepa"]]},"offers":[{"merchant_name":"Amazon","merchant_domain":"amazon.com","seller":"first_party","price":1899,"shipping":null,"in_stock":"yes","channel":"online","url":null,"observed_at":"2026-12-20T12:00:00Z","model":"EX-100","identity":"exact_gtin","deal_flags":[],"source":"keepa"}],"attribution":"Data by Keepa"}"#;

const NOT_FOUND_BODY: &str = r#"{"source":"upc_item_db","fetched_at":"2026-12-20T18:00:00Z","cache":"hit","found":false,"product":null,"offers":[],"attribution":"UPCitemdb"}"#;

fn error_body(code: &str) -> String {
    json!({ "code": code, "message": "words" }).to_string()
}

fn json_fixture(origin: &str, path: &str, status: u16, body: impl Into<Vec<u8>>) -> Fixture {
    Fixture::bytes(&format!("{origin}{path}"), "application/json", body).status(status)
}

/// The fake relay: one answer per path and code.
fn relay_fixtures(origin: &str) -> Vec<Fixture> {
    let at = |path: &str, status, body: &str| json_fixture(origin, path, status, body);
    vec![
        at("/v1/health", 200, HEALTH),
        at(&format!("/v1/keepa/product?gtin={FOUND}"), 200, FOUND_BODY),
        at(
            &format!("/v1/upcitemdb/lookup?gtin={NOT_FOUND}"),
            200,
            NOT_FOUND_BODY,
        ),
        at(
            &format!("/v1/bestbuy/product?gtin={FOUND}"),
            401,
            &error_body("unauthorized"),
        ),
        at(
            &format!("/v1/keepa/product?gtin={WAIT}"),
            503,
            &error_body("upstream_rate_limited"),
        ),
        at(
            &format!("/v1/keepa/product?gtin={DOWN}"),
            503,
            &error_body("upstream_unavailable"),
        ),
        at(
            &format!("/v1/upcitemdb/lookup?gtin={DOWN}"),
            503,
            &error_body("upstream_quota"),
        ),
        at(
            &format!("/v1/bestbuy/product?gtin={DOWN}"),
            502,
            &error_body("upstream_bad_response"),
        ),
    ]
}

/// A launch whose only external host is the fake relay at `origin`.
fn fake_relay(origin: &str) -> Launch {
    relay_fixtures(origin)
        .into_iter()
        .fold(Launch::new(), Launch::fixture)
}

fn config(origin: &str) -> String {
    json!({ "origin": origin, "token": TOKEN }).to_string()
}

async fn health(tab: &Tab, origin: &str) -> Result<Value> {
    let script = format!(
        "window.__pmsTestOnlyRelayHealth({}).then(JSON.parse)",
        Value::String(config(origin))
    );
    tab.eval(&script).await
}

async fn lookup(tab: &Tab, origin: &str, source: &str, gtin: &str) -> Result<Value> {
    let script = format!(
        "window.__pmsTestOnlyRelayLookup({}, {}, {}).then(JSON.parse)",
        Value::String(config(origin)),
        Value::String(source.to_owned()),
        Value::String(gtin.to_owned())
    );
    tab.eval(&script).await
}

/// Opens the app and checks the build has the hooks and lists the fake relay
/// in its CSP. `None` (after saying why) when it doesn't.
async fn start(launch: Launch) -> Result<Option<(StaticServer, Session, Tab)>> {
    let server = StaticServer::dist().await?;
    let session = launch.start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    tab.wait_for("document.querySelector('h1') !== null")
        .await?;
    if !tab
        .eval::<bool>("typeof window.__pmsTestOnlyRelayHealth === 'function'")
        .await?
    {
        eprintln!("skipped: this build has no relay test hook (build with --features test-clock)");
        return Ok(None);
    }
    let csp: String = tab
        .eval("document.querySelector('meta[http-equiv=\"Content-Security-Policy\"]').content")
        .await?;
    if !csp.contains(RELAY) {
        eprintln!("skipped: this build's CSP doesn't list {RELAY} (build with --relay-origin)");
        return Ok(None);
    }
    Ok(Some((server, session, tab)))
}

/// Records what the page's `fetch` is asked for: the URL and the
/// `Authorization` header of each call.
async fn record_fetches(tab: &Tab) -> Result<()> {
    tab.run(
        r#"globalThis.__pmsFetches = [];
const real = window.fetch;
window.fetch = function (input, init) {
  const req = new Request(input, init);
  globalThis.__pmsFetches.push({ url: req.url, authorization: req.headers.get('authorization') });
  return real.call(this, input, init);
};"#,
    )
    .await
}

fn relay_urls(log: &pms_e2e::NetworkLog) -> Vec<String> {
    log.requests()
        .into_iter()
        .filter(|r| r.url.starts_with(RELAY) && r.answer == Answer::Fixture)
        .map(|r| r.url)
        .collect()
}

#[tokio::test]
async fn the_health_check_reads_the_relays_state() -> Result<()> {
    let launch = fake_relay(RELAY);
    let Some((_server, session, tab)) = start(launch).await? else {
        return Ok(());
    };
    record_fetches(&tab).await?;
    let outcome = health(&tab, RELAY).await?;
    assert_eq!(
        outcome,
        json!({ "health": {
            "version": "0.1.0",
            "sources": { "upcitemdb": "on", "keepa": "on", "bestbuy": "off" }
        }})
    );
    // A trailing slash on the origin makes no difference.
    let again = health(&tab, &format!("{RELAY}/")).await?;
    assert_eq!(again, outcome);

    // The health check needs no token and sends none.
    let fetches: Vec<Value> = tab.eval("globalThis.__pmsFetches").await?;
    assert_eq!(fetches.len(), 2, "{fetches:?}");
    for fetch in &fetches {
        assert_eq!(fetch["url"], format!("{RELAY}/v1/health"));
        assert_eq!(fetch["authorization"], Value::Null);
    }
    tab.assert_clean().await?;
    session.close().await?;
    Ok(())
}

#[tokio::test]
async fn each_reply_shows_the_right_class() -> Result<()> {
    let launch = fake_relay(RELAY);
    let Some((_server, session, tab)) = start(launch).await? else {
        return Ok(());
    };
    let found = lookup(&tab, RELAY, "keepa", FOUND).await?;
    assert_eq!(
        found,
        json!({ "found": true, "source": "keepa", "offers": 1, "has_product": true })
    );
    let none = lookup(&tab, RELAY, "upcitemdb", NOT_FOUND).await?;
    assert_eq!(
        none,
        json!({ "found": false, "source": "upcitemdb", "offers": 0, "has_product": false })
    );

    let class = |outcome: &Value| outcome["error"].as_str().map(str::to_owned);
    let cases = [
        ("bestbuy", FOUND, "auth_failed"),
        ("keepa", WAIT, "rate_limited"),
        ("keepa", DOWN, "unavailable"),
        ("upcitemdb", DOWN, "quota_exhausted"),
        ("bestbuy", DOWN, "bad_payload"),
    ];
    for (source, gtin, want) in cases {
        let outcome = lookup(&tab, RELAY, source, gtin).await?;
        assert_eq!(
            class(&outcome).as_deref(),
            Some(want),
            "{source} {gtin}: {outcome}"
        );
    }
    // A wrong token reads "ask for a new one", not "blocked".
    let denied = lookup(&tab, RELAY, "bestbuy", FOUND).await?;
    assert!(
        denied["text"].as_str().is_some_and(|t| t.contains("token")),
        "{denied}"
    );

    // The browser logs each error status as a failed load, and nothing else.
    let problems = tab.problems().await?;
    assert!(problems.csp_violations.is_empty(), "{problems}");
    assert_eq!(problems.console_errors.len(), 6, "{problems}");
    assert!(
        problems.console_errors.iter().all(|error| {
            error.starts_with(
                "network Failed to load resource: the server responded with a status of",
            ) && error.contains(RELAY)
        }),
        "{problems}"
    );
    session.close().await?;
    Ok(())
}

#[tokio::test]
async fn the_token_is_only_in_the_authorization_header() -> Result<()> {
    let launch = fake_relay(RELAY);
    let Some((_server, session, tab)) = start(launch).await? else {
        return Ok(());
    };
    record_fetches(&tab).await?;
    lookup(&tab, RELAY, "keepa", FOUND).await?;
    lookup(&tab, RELAY, "upcitemdb", NOT_FOUND).await?;
    health(&tab, RELAY).await?;

    let fetches: Vec<Value> = tab.eval("globalThis.__pmsFetches").await?;
    let with_token: Vec<&Value> = fetches
        .iter()
        .filter(|f| !f["url"].as_str().is_some_and(|u| u.contains("/v1/health")))
        .collect();
    assert_eq!(with_token.len(), 2, "{fetches:?}");
    for fetch in with_token {
        assert_eq!(fetch["authorization"], format!("Bearer {TOKEN}"));
    }
    for fetch in &fetches {
        let url = fetch["url"].as_str().unwrap_or_default();
        assert!(!url.contains(TOKEN), "the token is in a URL: {url}");
        assert!(!url.to_ascii_lowercase().contains("key"), "{url}");
    }

    tab.assert_clean().await?;
    let log = session.close().await?;
    let urls = relay_urls(&log);
    assert_eq!(
        urls,
        [
            format!("{RELAY}/v1/keepa/product?gtin={FOUND}"),
            format!("{RELAY}/v1/upcitemdb/lookup?gtin={NOT_FOUND}"),
            format!("{RELAY}/v1/health"),
        ]
    );
    assert!(log.requests().iter().all(|r| !r.url.contains(TOKEN)));
    Ok(())
}

#[tokio::test]
async fn a_relay_outside_the_csp_is_blocked_and_says_so() -> Result<()> {
    // The fake answers for the unlisted origin too, so only the CSP stops it.
    let launch = fake_relay(UNLISTED);
    let Some((_server, session, tab)) = start(launch).await? else {
        return Ok(());
    };
    let outcome = health(&tab, UNLISTED).await?;
    assert_eq!(outcome["error"], "blocked", "{outcome}");
    let text = outcome["text"].as_str().unwrap_or_default();
    assert!(
        text.contains("this relay isn't in the app's allowed list; rebuild with its origin"),
        "{text}"
    );
    let lookup = lookup(&tab, UNLISTED, "keepa", FOUND).await?;
    assert_eq!(lookup["error"], "blocked", "{lookup}");

    // The browser reported the refusals, and nothing reached the network.
    let problems = tab.problems().await?;
    assert!(!problems.csp_violations.is_empty(), "{problems}");
    let log = session.close().await?;
    assert!(
        log.requests().iter().all(|r| !r.url.starts_with(UNLISTED)),
        "{:?}",
        log.requests()
    );
    Ok(())
}

#[tokio::test]
async fn a_relay_that_is_not_https_is_refused_before_any_fetch() -> Result<()> {
    let launch = fake_relay(RELAY);
    let Some((_server, session, tab)) = start(launch).await? else {
        return Ok(());
    };
    for origin in [
        "http://relay.test.example",
        "https://relay.test.example/v1",
        "https://user@relay.test.example",
        "",
    ] {
        let outcome = health(&tab, origin).await?;
        assert_eq!(outcome["error"], "refused", "{origin:?}: {outcome}");
        let outcome = lookup(&tab, origin, "keepa", FOUND).await?;
        assert_eq!(outcome["error"], "refused", "{origin:?}: {outcome}");
    }
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert!(relay_urls(&log).is_empty());
    Ok(())
}
