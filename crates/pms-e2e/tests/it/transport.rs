//! The fetch transport (T32), in the browser: what the page's `fetch` is
//! told to do, the 8 s limit, redirects, the binding that keeps a request
//! from leaving for the wrong origin, and the call budgets.
//!
//! No screen calls the transport yet, so these tests drive it through the
//! test hook that only `--features test-clock` builds carry
//! (`window.__pmsTestOnlyTransportSend`). Against any other build they skip,
//! and say so: build with `cargo xtask dist --base /price-match-scanner/
//! --features test-clock --out dist-e2e` and run with `PMS_DIST=dist-e2e`.

use std::path::Path;
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::network::{
    EnableParams as NetworkEnableParams, EventRequestWillBeSent, OverrideNetworkStateParams,
};
use futures::StreamExt as _;
use pms_e2e::{Answer, BASE, Error, Fixture, Launch, Result, Session, StaticServer, Tab};
use serde_json::{Value, json};

use crate::support::TempDir;

const OFF: &str = "https://world.openfoodfacts.org";
const SENTINEL: &str = "SENTINEL-KEY-123";
const PRODUCT: &str = r#"{"status":1,"code":"0012345678905","product":{"product_name":"Fixture"}}"#;

/// The limit the transport enforces, and the most a test waits for it.
const LIMIT: Duration = Duration::from_secs(8);
const LIMIT_PLUS: Duration = Duration::from_secs(20);

fn get(url: &str) -> Value {
    json!({ "method": "Get", "url": url, "headers": [], "body": null })
}

fn source(id: &str) -> Value {
    json!({ "Source": id })
}

fn relay(origin: &str) -> Value {
    json!({ "Relay": { "origin": origin } })
}

/// Sends through the transport, and returns its JSON outcome:
/// `{"reply": {status, headers, body}}` or `{"error": class}`.
async fn send(tab: &Tab, request: &Value, purpose: &Value) -> Result<Value> {
    let script = format!(
        "window.__pmsTestOnlyTransportSend({}, {}).then(JSON.parse)",
        Value::String(request.to_string()),
        Value::String(purpose.to_string())
    );
    tab.eval(&script).await
}

/// Whether the page has the hook, once the app has started: a build that
/// has none is told by the app's own screen showing up first.
async fn has_hook(tab: &Tab) -> Result<bool> {
    tab.wait_for("document.querySelector('h1') !== null")
        .await?;
    tab.eval("typeof window.__pmsTestOnlyTransportSend === 'function'")
        .await
}

/// Starts a session on the dist site (or `site`), opens the app and checks
/// the build has the hook. `None` when it doesn't.
async fn start(
    launch: Launch,
    site: Option<&Path>,
) -> Result<Option<(StaticServer, Session, Tab)>> {
    let server = match site {
        Some(dir) => StaticServer::start(dir, BASE).await?,
        None => StaticServer::dist().await?,
    };
    let session = launch.start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    if !has_hook(&tab).await? {
        eprintln!(
            "skipped: this build has no transport test hook (build with --features test-clock)"
        );
        return Ok(None);
    }
    Ok(Some((server, session, tab)))
}

fn json_fixture(pattern: &str) -> Fixture {
    Fixture::bytes(pattern, "application/json", PRODUCT)
}

#[tokio::test]
async fn a_fixture_answers_and_the_reply_comes_back_whole() -> Result<()> {
    let launch = Launch::new()
        .fixture(json_fixture(&format!("{OFF}/api/v2/product/*")))
        .fixture(json_fixture("https://api.upcitemdb.com/prod/v1/lookup*"));
    let Some((_server, session, tab)) = start(launch, None).await? else {
        return Ok(());
    };
    let url = format!("{OFF}/api/v2/product/0012345678905.json?fields=code");
    let outcome = send(&tab, &get(&url), &source("open_food_facts")).await?;
    assert_eq!(outcome["reply"]["status"], 200, "{outcome}");
    assert_eq!(outcome["reply"]["body"], PRODUCT);
    let headers = outcome["reply"]["headers"].to_string().to_ascii_lowercase();
    assert!(headers.contains("application/json"), "{headers}");

    // A header outside the CORS safelist (a key) sends a preflight first.
    let paid = json!({
        "method": "Get",
        "url": "https://api.upcitemdb.com/prod/v1/lookup?upc=012345678905",
        "headers": [["user_key", SENTINEL], ["key_type", "3scale"]],
        "body": null,
    });
    let outcome = send(&tab, &paid, &source("upc_item_db")).await?;
    assert_eq!(outcome["reply"]["status"], 200, "{outcome}");

    tab.assert_clean().await?;
    let log = session.close().await?;
    let sent: Vec<(Answer, String)> = log
        .requests()
        .into_iter()
        .filter(|r| !r.url.starts_with("http://127.0.0.1"))
        .map(|r| (r.answer, format!("{} {}", r.method, r.url)))
        .collect();
    assert_eq!(
        sent,
        [
            (Answer::Fixture, format!("GET {url}")),
            (
                Answer::Preflight,
                "OPTIONS https://api.upcitemdb.com/prod/v1/lookup?upc=012345678905".to_owned()
            ),
            (
                Answer::Fixture,
                "GET https://api.upcitemdb.com/prod/v1/lookup?upc=012345678905".to_owned()
            ),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn a_request_for_the_wrong_origin_is_never_sent() -> Result<()> {
    let launch = Launch::new().fixture(json_fixture(&format!("{OFF}/api/v2/product/*")));
    let Some((server, session, tab)) = start(launch, None).await? else {
        return Ok(());
    };
    let relay_purpose = relay(server.origin());
    let keyed_searchapi = json!({
        "method": "Get",
        "url": format!("https://www.searchapi.io/api/v1/search?engine=google_shopping&q=x&api_key={SENTINEL}"),
        "headers": [],
        "body": null,
    });
    let keyed_serper = json!({
        "method": "Post",
        "url": "https://google.serper.dev/shopping",
        "headers": [["X-API-KEY", SENTINEL]],
        "body": "{\"q\":\"x\"}",
    });
    let cases = [
        // Its own source's request, aimed at another source's purpose.
        (&keyed_searchapi, source("serper")),
        (&keyed_serper, source("search_api")),
        (&keyed_serper, source("open_food_facts")),
        (&keyed_searchapi, relay_purpose.clone()),
        // A lookalike host, user info, plain http, a relative URL.
        (
            &get("https://world.openfoodfacts.org.evil.invalid/x"),
            source("open_food_facts"),
        ),
        (
            &get("https://world.openfoodfacts.org@evil.invalid/x"),
            source("open_food_facts"),
        ),
        (
            &get("http://world.openfoodfacts.org/x"),
            source("open_food_facts"),
        ),
        (&get("/api/v2/product/1.json"), source("open_food_facts")),
        // A source the browser never calls itself.
        (
            &get("https://api.keepa.com/product?key=SENTINEL-KEY-123"),
            source("keepa"),
        ),
    ];
    for (request, purpose) in &cases {
        let outcome = send(&tab, request, purpose).await?;
        assert_eq!(
            outcome,
            json!({ "error": "refused" }),
            "{request} for {purpose}"
        );
    }
    // The allowed one still goes (the transport is not simply shut).
    let ok = send(
        &tab,
        &get(&format!("{OFF}/api/v2/product/0012345678905.json")),
        &source("open_food_facts"),
    )
    .await?;
    assert_eq!(ok["reply"]["status"], 200, "{ok}");

    tab.assert_clean().await?;
    // `close` fails if any external request went unanswered, so a request
    // that had left for another host would fail here as well.
    let log = session.close().await?;
    let urls: Vec<String> = log.requests().into_iter().map(|r| r.url).collect();
    let external: Vec<&String> = urls
        .iter()
        .filter(|url| !url.starts_with(server.origin()))
        .collect();
    assert_eq!(external.len(), 1, "{external:?}");
    assert!(external[0].starts_with(OFF), "{external:?}");
    assert!(urls.iter().all(|url| !url.contains(SENTINEL)), "{urls:?}");
    Ok(())
}

/// A site folder with the built site's files, linked, and a named pipe
/// `stall`: opening it blocks until someone writes, so the static server
/// never answers a request for it. (The harness has no stalled fixture.)
fn stalling_site() -> Result<TempDir> {
    let site = TempDir::new("stall");
    for entry in std::fs::read_dir(pms_e2e::dist_dir())? {
        let entry = entry?;
        std::os::unix::fs::symlink(entry.path(), site.path().join(entry.file_name()))?;
    }
    let made = std::process::Command::new("mkfifo")
        .arg(site.path().join("stall"))
        .status()?;
    if !made.success() {
        return Err(Error::new("mkfifo failed"));
    }
    Ok(site)
}

#[tokio::test]
async fn a_stalled_reply_hits_the_limit_and_is_unavailable() -> Result<()> {
    let site = stalling_site()?;
    let Some((server, session, tab)) = start(Launch::new(), Some(site.path())).await? else {
        return Ok(());
    };
    let url = format!("{}stall", server.url(""));
    let started = std::time::Instant::now();
    let outcome = tokio::time::timeout(LIMIT_PLUS, send(&tab, &get(&url), &relay(server.origin())))
        .await
        .map_err(|_| Error::new("the transport never gave up on a stalled reply"))??;
    let took = started.elapsed();
    assert_eq!(outcome, json!({ "error": "unavailable" }));
    assert!(
        took >= LIMIT - Duration::from_millis(200),
        "gave up after {took:?}"
    );
    assert!(
        took < LIMIT + Duration::from_secs(6),
        "gave up after {took:?}"
    );

    tab.assert_clean().await?;
    // Let the static server's blocked open finish, so shutting down is clean.
    let pipe = site.path().join("stall");
    std::thread::spawn(move || drop(std::fs::OpenOptions::new().write(true).open(pipe)));
    let log = session.close().await?;
    assert_eq!(
        log.requests().iter().filter(|r| r.url == url).count(),
        1,
        "the request was sent once, and not again"
    );
    Ok(())
}

#[tokio::test]
async fn a_redirect_is_refused_and_not_followed() -> Result<()> {
    let Some((server, session, tab)) = start(Launch::new(), None).await? else {
        return Ok(());
    };
    // The mount without its slash answers 308 to the mount with it.
    let bare = format!("{}{}", server.origin(), BASE.trim_end_matches('/'));
    let followed = server.url("");
    let outcome = send(&tab, &get(&bare), &relay(server.origin())).await?;
    // A refused redirect is a network error: status 0, which parsers call Blocked.
    assert_eq!(outcome["reply"]["status"], 0, "{outcome}");
    assert_eq!(outcome["reply"]["body"], "");

    // The browser logs the refused redirect as a failed load; nothing else.
    let problems = tab.problems().await?;
    assert!(problems.csp_violations.is_empty(), "{problems}");
    let expected = format!("network Failed to load resource: net::ERR_FAILED {followed}");
    assert!(
        problems
            .console_errors
            .iter()
            .all(|error| *error == expected),
        "{problems}"
    );
    let log = session.close().await?;
    let fetches: Vec<String> = log
        .requests()
        .into_iter()
        .filter(|r| r.resource_type != "Document")
        .filter(|r| r.url == bare || r.url == followed)
        .map(|r| r.url)
        .collect();
    assert_eq!(
        fetches,
        [bare],
        "the redirect's target {followed} was requested"
    );
    Ok(())
}

#[tokio::test]
async fn a_request_carries_no_cookie_and_no_referer() -> Result<()> {
    let Some((server, session, tab)) = start(Launch::new(), None).await? else {
        return Ok(());
    };
    // The page holds a cookie for the server's own origin, where a plain
    // fetch would send it. The page's `fetch` records the options it gets.
    tab.run(
        r#"document.cookie = 'pms_test=1; path=/';
globalThis.__pmsFetchOptions = [];
const real = window.fetch;
window.fetch = function (url, init) {
  globalThis.__pmsFetchOptions.push({
    url: String(url),
    credentials: init?.credentials, referrerPolicy: init?.referrerPolicy,
    mode: init?.mode, cache: init?.cache, redirect: init?.redirect,
    signal: init?.signal instanceof AbortSignal,
  });
  return real.call(this, url, init);
};"#,
    )
    .await?;
    tab.page().execute(NetworkEnableParams::default()).await?;
    let mut sent = tab
        .page()
        .event_listener::<EventRequestWillBeSent>()
        .await?;

    // A plain fetch of the same page sends the page's address as Referer,
    // so the check below can fail.
    let control = format!("{}manifest.webmanifest?control", server.url(""));
    let ours = format!("{}manifest.webmanifest?transport", server.url(""));
    tab.run(&format!(
        "fetch({}).then((r) => r.text())",
        Value::String(control.clone())
    ))
    .await?;
    let reply = send(&tab, &get(&ours), &relay(server.origin())).await?;
    assert_eq!(reply["reply"]["status"], 200, "{reply}");

    let mut seen: Vec<(String, Value)> = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while seen.len() < 2 {
            let Some(event) = sent.next().await else {
                break;
            };
            if event.request.url == control || event.request.url == ours {
                seen.push((
                    event.request.url.clone(),
                    event.request.headers.inner().clone(),
                ));
            }
        }
    })
    .await;
    let headers_of = |url: &str| {
        seen.iter()
            .find(|(seen_url, _)| seen_url == url)
            .map(|(_, headers)| headers.clone())
            .ok_or_else(|| Error::new("the browser reported no request"))
    };
    // The browser lists an empty `Referer` for a request that sends none.
    let has_referer = |headers: &Value| {
        headers.as_object().is_some_and(|h| {
            h.iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("referer") && v.as_str() != Some(""))
        })
    };
    assert!(
        has_referer(&headers_of(&control)?),
        "the control sent no Referer"
    );
    assert!(
        !has_referer(&headers_of(&ours)?),
        "the transport sent a Referer"
    );

    // No cookie: `credentials: "omit"` is what the browser was given, with
    // the other options the transport fixes. (CDP's request headers don't
    // show cookies, which the network stack adds later.)
    let options: Vec<Value> = tab.eval("globalThis.__pmsFetchOptions").await?;
    let ours_options = options
        .iter()
        .find(|o| o["url"] == ours)
        .ok_or_else(|| Error::new("the transport didn't call fetch"))?;
    assert_eq!(
        ours_options,
        &json!({
            "url": ours,
            "credentials": "omit",
            "referrerPolicy": "no-referrer",
            "mode": "cors",
            "cache": "no-store",
            "redirect": "error",
            "signal": true,
        })
    );
    tab.assert_clean().await?;
    session.close().await?;
    Ok(())
}

#[tokio::test]
async fn open_hosts_allow_ten_a_minute_and_the_rest_are_rate_limited_unsent() -> Result<()> {
    let launch = Launch::new().fixture(json_fixture(&format!("{OFF}/api/v2/product/*")));
    let Some((_server, session, tab)) = start(launch, None).await? else {
        return Ok(());
    };
    let mut classes = Vec::new();
    for n in 0..12 {
        let url = format!("{OFF}/api/v2/product/00123456789{n:02}.json");
        let outcome = send(&tab, &get(&url), &source("open_food_facts")).await?;
        classes.push(if outcome["reply"]["status"] == 200 {
            "ok".to_owned()
        } else {
            outcome["error"].as_str().unwrap_or("?").to_owned()
        });
    }
    assert_eq!(
        classes.iter().filter(|c| *c == "ok").count(),
        10,
        "{classes:?}"
    );
    assert_eq!(
        classes.iter().filter(|c| *c == "rate_limited").count(),
        2,
        "{classes:?}"
    );
    tab.assert_clean().await?;
    let log = session.close().await?;
    let sent = log
        .requests()
        .into_iter()
        .filter(|r| r.url.starts_with(OFF))
        .count();
    assert_eq!(sent, 10, "over-budget calls must not be sent");
    Ok(())
}

#[tokio::test]
async fn offline_says_offline_and_sends_nothing() -> Result<()> {
    let Some((server, session, tab)) = start(Launch::new(), None).await? else {
        return Ok(());
    };
    tab.page()
        .execute(OverrideNetworkStateParams::new(true, 0.0, -1.0, -1.0))
        .await?;
    tab.wait_for("navigator.onLine === false").await?;
    // Only requests to the API count: the page may still be fetching its own
    // files (the decoder worker's, the service worker's) at this point, as
    // it was on CI's slower runner.
    let to_api = || {
        session
            .network()
            .requests()
            .into_iter()
            .filter(|r| r.url.starts_with(OFF))
            .count()
    };
    let before = to_api();
    let outcome = send(
        &tab,
        &get(&format!("{OFF}/api/v2/product/1.json")),
        &source("open_food_facts"),
    )
    .await?;
    assert_eq!(outcome, json!({ "error": "offline" }));
    assert_eq!(to_api(), before, "nothing goes to the API while offline");
    tab.page()
        .execute(OverrideNetworkStateParams::new(false, 0.0, -1.0, -1.0))
        .await?;
    drop(server);
    session.close().await?;
    Ok(())
}
