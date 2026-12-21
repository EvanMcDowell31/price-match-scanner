//! The lookup (T34) against fixtures for every source it asks: the open
//! databases, Open Prices, SearchApi and a fake relay. Every request is
//! recorded, and any host beyond the static server, the API origins in
//! `web/config.toml` and the test relay fails the test (A3).
//!
//! No screen starts a lookup yet, so these tests drive it through
//! `window.__pmsTestOnlyLookup`, which only `--features test-clock` builds
//! carry; the relay must also be in the build's CSP. Against a build
//! without them they skip, and say so:
//!
//! ```text
//! cargo xtask dist --base /price-match-scanner/ --features test-clock \
//!     --relay-origin https://relay.test.example --out dist-e2e
//! PMS_DIST=dist-e2e cargo test -p pms-e2e --locked -- --test-threads=1
//! ```

use chromiumoxide::cdp::browser_protocol::network::OverrideNetworkStateParams;
use jiff::{SignedDuration, Timestamp};
use pms_e2e::{Answer, Fixture, Launch, NetworkLog, Result, Session, StaticServer, Tab};
use serde_json::{Value, json};

use crate::shell::wait_for_screen;

/// The fake relay's origin: the one `--relay-origin` allows in the CSP.
const RELAY: &str = "https://relay.test.example";
/// The API origins the CSP lists (`web/config.toml`).
const API_ORIGINS: [&str; 7] = [
    "https://world.openfoodfacts.org",
    "https://world.openproductsfacts.org",
    "https://world.openbeautyfacts.org",
    "https://prices.openfoodfacts.org",
    "https://api.upcitemdb.com",
    "https://www.searchapi.io",
    "https://google.serper.dev",
];

/// A valid UPC-A, as GTIN-14, and its GTIN-13.
const GADGET: &str = "00012345678905";
const GADGET_13: &str = "0012345678905";
/// Another, never looked up.
const NEW: &str = "00009800895007";

/// The store you're at, with Best Buy switched on.
const OPTIONS: &str = r#"{"store":"best-buy","best_buy":true}"#;

const OFF_FOUND: &str = r#"{"status":1,"product":{"product_name":"Example Gadget","brands":"Example Brand","quantity":"1 unit","categories_tags":["en:gadgets"]}}"#;
const SHOPPING_FOUND: &str = r#"{"shopping_results":[
    {"seller":"Amazon.com","price":"$24.99","product_link":"https://www.amazon.com/dp/B000TEST"},
    {"seller":"Gadget Barn","price":"$21.50","product_link":"https://gadget-barn.example/ex-100"}
]}"#;
const RATE_LIMITED: &str = r#"{"code":"rate_limited","message":"words"}"#;

fn hours_ago(hours: i64) -> Timestamp {
    Timestamp::now() - SignedDuration::from_hours(hours)
}

/// Open Prices: one price at Walmart, one at a shop with no policy on file.
fn prices_found() -> String {
    let day = hours_ago(24).to_string()[..10].to_owned();
    json!({ "items": [
        { "price": 19.49, "currency": "USD", "date": day, "price_per": "UNIT",
          "location": { "osm_brand": "Walmart" } },
        { "price": 17.99, "currency": "USD", "date": day, "price_per": "UNIT",
          "location": { "osm_name": "Corner Shop" } },
    ]})
    .to_string()
}

/// The relay's Best Buy answer: the model number and Best Buy's own price.
fn best_buy_found() -> String {
    let at = hours_ago(1).to_string();
    json!({
        "source": "best_buy", "fetched_at": at, "cache": "miss", "found": true,
        "product": {
            "gtin14": GADGET, "name": "Example Gadget 2000", "brand": "Example Brand",
            "model": "EX-100", "size": null, "color": null, "category": "Headphones",
            "field_sources": [["name", "best_buy"], ["brand", "best_buy"],
                              ["model", "best_buy"], ["category", "best_buy"]],
        },
        "offers": [{
            "merchant_name": "Best Buy", "merchant_domain": "bestbuy.com",
            "seller": "first_party", "price": 2999, "shipping": null, "in_stock": "yes",
            "channel": "online", "url": "https://www.bestbuy.com/site/ex-100.p",
            "observed_at": at, "model": "EX-100", "identity": "exact_gtin",
            "deal_flags": [], "source": "best_buy",
        }],
        "attribution": "Best Buy",
    })
    .to_string()
}

fn upcitemdb_missing() -> String {
    json!({
        "source": "upc_item_db", "fetched_at": hours_ago(1).to_string(), "cache": "hit",
        "found": false, "product": null, "offers": [], "attribution": "UPCitemdb",
    })
    .to_string()
}

fn json_fixture(pattern: &str, status: u16, body: impl Into<Vec<u8>>) -> Fixture {
    Fixture::bytes(pattern, "application/json", body).status(status)
}

/// Every source's answer for `GADGET`. Open Food Facts knows it, so Open
/// Products Facts and Open Beauty Facts are never asked; Keepa is rate
/// limited.
fn fixtures() -> Launch {
    [
        json_fixture(
            &format!("https://world.openfoodfacts.org/api/v2/product/{GADGET_13}.json*"),
            200,
            OFF_FOUND,
        ),
        json_fixture(
            &format!("https://prices.openfoodfacts.org/api/v1/prices?product_code={GADGET_13}&*"),
            200,
            prices_found(),
        ),
        json_fixture(
            "https://www.searchapi.io/api/v1/search?engine=google_shopping&*",
            200,
            SHOPPING_FOUND,
        ),
        json_fixture(
            &format!("{RELAY}/v1/bestbuy/product?gtin={GADGET}"),
            200,
            best_buy_found(),
        ),
        json_fixture(
            &format!("{RELAY}/v1/upcitemdb/lookup?gtin={GADGET}"),
            200,
            upcitemdb_missing(),
        ),
        json_fixture(
            &format!("{RELAY}/v1/keepa/product?gtin={GADGET}"),
            429,
            RATE_LIMITED,
        ),
    ]
    .into_iter()
    .fold(Launch::new(), Launch::fixture)
}

/// Opens the app and checks the build has the hook and lists the fake relay
/// in its CSP. `None` (after saying why) when it doesn't.
async fn start(launch: Launch) -> Result<Option<(StaticServer, Session, Tab)>> {
    let server = StaticServer::dist().await?;
    let session = launch.start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    if !tab
        .eval::<bool>("typeof window.__pmsTestOnlyLookup === 'function'")
        .await?
    {
        eprintln!("skipped: this build has no lookup test hook (build with --features test-clock)");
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

/// Saves a relay and a SearchApi key, as Settings would.
async fn set_up_keys(tab: &Tab) -> Result<()> {
    let relay = json!({ "kind": "relay", "origin": RELAY, "token": "SENTINEL-TOKEN-123" });
    let searchapi = json!({ "kind": "source", "source": "search_api", "key": "SENTINEL-KEY-123" });
    for record in [relay, searchapi] {
        tab.eval::<Value>(&format!(
            "globalThis.__pmsTestOnlyStore.put('keys', {}).then(() => null)",
            Value::String(record.to_string())
        ))
        .await?;
    }
    Ok(())
}

/// Runs one lookup through the hook: its report once every source has
/// answered.
async fn look_up(tab: &Tab, gtin: &str) -> Result<Value> {
    tab.eval(&format!(
        "window.__pmsTestOnlyLookup({}, {}).then(JSON.parse)",
        Value::String(gtin.to_owned()),
        Value::String(OPTIONS.to_owned())
    ))
    .await
}

/// Opens the cashier card for offer `id`: its store line ("At Best Buy")
/// and its price.
async fn open_card(tab: &Tab, id: &str) -> Result<(String, String)> {
    tab.run(&format!(
        "location.hash = {}",
        Value::String(format!("#/card/{id}"))
    ))
    .await?;
    wait_for_screen(tab, "Cashier card").await?;
    tab.wait_for_selector(".card").await?;
    tab.eval("['.card-store', '.card-price'].map(s => document.querySelector(s).textContent)")
        .await
}

fn source<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["sources"]
        .as_array()
        .and_then(|sources| sources.iter().find(|s| s["source"] == name))
        .unwrap_or_else(|| panic!("no source {name} in {report:#}"))
}

fn offer_from<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["offers"]
        .as_array()
        .and_then(|offers| offers.iter().find(|o| o["offer"]["source"] == name))
        .unwrap_or_else(|| panic!("no offer from {name} in {report:#}"))
}

fn has_field(product: &Value, field: &str, from: &str) -> bool {
    product["field_sources"]
        .as_array()
        .is_some_and(|fields| fields.iter().any(|pair| *pair == json!([field, from])))
}

/// The request goes to an API origin or the test relay.
fn to_api(url: &str) -> bool {
    API_ORIGINS
        .iter()
        .chain([&RELAY])
        .any(|origin| url.starts_with(&format!("{origin}/")))
}

/// Every request went to the static server, an API origin or the test
/// relay, and each external one was answered by a fixture.
fn assert_only_known_hosts(log: &NetworkLog, server: &StaticServer) {
    let own = format!("{}/", server.origin());
    for request in log.requests() {
        let url = &request.url;
        if url.starts_with(&own) {
            assert_eq!(request.answer, Answer::Server, "{request:#?}");
            continue;
        }
        assert!(
            to_api(url),
            "a request beyond the known hosts: {request:#?}"
        );
        assert!(
            matches!(request.answer, Answer::Fixture | Answer::Preflight),
            "a request no fixture answered: {request:#?}"
        );
    }
}

/// The page's console errors are the rate-limited reply's failed load, and
/// nothing broke the CSP.
async fn assert_only_the_429(tab: &Tab) -> Result<()> {
    let problems = tab.problems().await?;
    assert!(problems.csp_violations.is_empty(), "{problems}");
    assert!(
        problems
            .console_errors
            .iter()
            .all(|error| error.contains("429")),
        "{problems}"
    );
    Ok(())
}

async fn go_offline(tab: &Tab, offline: bool) -> Result<()> {
    tab.page()
        .execute(OverrideNetworkStateParams::new(offline, 0.0, -1.0, -1.0))
        .await?;
    Ok(())
}

#[tokio::test]
async fn every_source_answers_in_turn_and_each_offer_gets_its_verdict() -> Result<()> {
    let Some((server, session, tab)) = start(fixtures()).await? else {
        return Ok(());
    };
    set_up_keys(&tab).await?;
    let report = look_up(&tab, GADGET).await?;
    assert_eq!(report["finished"], true, "{report:#}");
    assert_eq!(report["offline"], false);
    assert_eq!(report["code"], "Retail");

    // Name from Open Food Facts, first in order; the model from Best Buy.
    let product = &report["identity"]["product"];
    assert_eq!(product["name"], "Example Gadget", "{report:#}");
    assert_eq!(product["model"], "EX-100");
    assert!(has_field(product, "name", "open_food_facts"), "{product:#}");
    assert!(has_field(product, "model", "best_buy"), "{product:#}");

    // A SearchApi offer and an Open Prices offer, each with a verdict.
    let amazon = offer_from(&report, "search_api");
    assert_eq!(amazon["offer"]["competitor"], "amazon");
    assert_eq!(amazon["offer"]["price"], 2499);
    assert!(amazon["verdict"].is_string(), "{amazon:#}");
    let walmart = offer_from(&report, "open_prices");
    assert_eq!(walmart["offer"]["competitor"], "walmart");
    assert!(walmart["verdict"].is_string(), "{walmart:#}");
    for line in report["offers"].as_array().unwrap() {
        let verdict = line["verdict"].as_str().unwrap();
        assert!(
            ["Will match", "Check first", "Won't match"].contains(&verdict),
            "{line:#}"
        );
        let id = line["id"].as_str().unwrap();
        assert_eq!(id.split('/').count(), 3, "{id}");
        assert!(id.starts_with(&format!("{GADGET}/")), "{id}");
    }

    // Sellers with no policy on file are kept apart, with no verdict.
    let unknown: Vec<&str> = report["unknown_sellers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|seller| seller["offer"]["merchant_name"].as_str())
        .collect();
    assert!(unknown.contains(&"Gadget Barn"), "{unknown:?}");
    assert!(unknown.contains(&"Corner Shop"), "{unknown:?}");

    // The 429 shows as rate limited; everyone else finished.
    let keepa = source(&report, "keepa");
    assert_eq!(keepa["state"], "failed");
    assert!(
        keepa["words"]
            .as_str()
            .unwrap()
            .starts_with("rate limited, try again"),
        "{keepa:#}"
    );
    for (name, state) in [
        ("open_food_facts", "found"),
        ("open_products_facts", "skipped"),
        ("open_beauty_facts", "skipped"),
        ("upc_item_db", "not_found"),
        ("best_buy", "found"),
        ("open_prices", "found"),
        ("search_api", "found"),
        ("serper", "not_set_up"),
    ] {
        assert_eq!(source(&report, name)["state"], state, "{name}: {report:#}");
    }

    // The screen would have drawn each answer as it came, not all at the end.
    let progress = report["progress"].as_array().unwrap();
    assert!(
        progress
            .iter()
            .any(|p| p["answered"].as_u64() >= Some(1) && p["waiting"].as_u64() >= Some(1)),
        "{progress:?}"
    );
    assert_eq!(progress.last().unwrap()["waiting"], 0);

    // After a reload no lookup has run in the page, so the card takes the
    // store you're at from the saved settings (Target, where the lookup
    // had Best Buy), once they have been read.
    let settings = json!({ "home_store": "target" });
    tab.eval::<Value>(&format!(
        "globalThis.__pmsTestOnlyStore.put('settings', {}).then(() => null)",
        Value::String(settings.to_string())
    ))
    .await?;
    tab.goto(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    let (store, price) = open_card(&tab, amazon["id"].as_str().unwrap()).await?;
    assert_eq!(store, "At Target");
    assert!(price.contains("24.99"), "{price}");

    assert_only_the_429(&tab).await?;
    let log = session.close().await?;
    assert_only_known_hosts(&log, &server);
    for origin in [
        "https://world.openproductsfacts.org",
        "https://world.openbeautyfacts.org",
    ] {
        assert!(
            log.requests().iter().all(|r| !r.url.starts_with(origin)),
            "{origin} was asked though Open Food Facts knew the item"
        );
    }
    Ok(())
}

#[tokio::test]
async fn offline_the_saved_lookup_comes_back_stale_with_its_date() -> Result<()> {
    let Some((server, session, tab)) = start(fixtures()).await? else {
        return Ok(());
    };
    tab.service_worker().await?;
    set_up_keys(&tab).await?;
    let online = look_up(&tab, GADGET).await?;
    assert_eq!(online["finished"], true, "{online:#}");
    let offers_online = online["offers"].as_array().unwrap().len();
    assert!(offers_online >= 3, "{online:#}");

    // Eight hours later, as far as the saved prices know: past every
    // source's time to live, within Best Buy's 72 hours.
    let staled: u64 = tab
        .eval(
            r#"(async () => {
  const store = globalThis.__pmsTestOnlyStore;
  const lists = JSON.parse(await store.list("offers"));
  for (const list of lists) {
    const fetched = Date.parse(list.fetched_at) - 8 * 3600 * 1000;
    list.fetched_at = new Date(fetched).toISOString();
    list.expires_at = new Date(fetched + 3600 * 1000).toISOString();
    await store.put("offers", JSON.stringify(list));
  }
  return lists.length;
})()"#,
        )
        .await?;
    assert!(staled >= 3, "{staled} price lists saved");

    go_offline(&tab, true).await?;
    tab.goto(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    // Only requests to an API or the relay count: the page may still be
    // fetching its own files at this point.
    let to_apis = || {
        let requests = session.network().requests();
        requests
            .into_iter()
            .filter(|r| to_api(&r.url))
            .collect::<Vec<_>>()
    };
    let before = to_apis().len();

    let report = look_up(&tab, GADGET).await?;
    assert_eq!(report["offline"], true, "{report:#}");
    assert_eq!(report["finished"], true);
    let identity = &report["identity"];
    assert_eq!(identity["product"]["model"], "EX-100", "{report:#}");
    assert_eq!(
        identity["saved"]["stale"], false,
        "the product keeps 30 days"
    );
    let offers = report["offers"].as_array().unwrap();
    assert_eq!(offers.len(), offers_online, "{report:#}");
    let saved_from = report["saved_from"].as_str().unwrap();
    for line in offers {
        assert_eq!(line["saved"]["stale"], true, "{line:#}");
        let day = line["saved"]["day"].as_str().unwrap();
        assert!(saved_from <= day, "{saved_from} is after {day}");
        assert!(
            line["verdict"].is_string(),
            "verdicts work offline: {line:#}"
        );
    }
    assert_eq!(
        report["banner"],
        format!("Offline — showing saved data from {saved_from}")
    );
    for name in ["open_prices", "search_api", "best_buy", "keepa"] {
        assert_eq!(source(&report, name)["state"], "offline", "{name}");
    }

    // A new item can't be looked up offline, and says so.
    let new = look_up(&tab, NEW).await?;
    assert_eq!(new["identity"], Value::Null);
    assert_eq!(new["offers"], json!([]));
    assert_eq!(
        new["notes"],
        json!([
            "You're offline, and this item hasn't been looked up on this device: \
             its lookup needs the network."
        ])
    );
    assert_eq!(new["banner"], "Offline — showing saved data");

    // The card opens offline, from the store, with the store the lookup
    // used (no settings are saved).
    let id = offer_from(&report, "search_api")["id"].as_str().unwrap();
    let (store, price) = open_card(&tab, id).await?;
    assert_eq!(store, "At Best Buy");
    assert!(price.contains("24.99"), "{price}");

    let after = to_apis();
    assert_eq!(
        after.len(),
        before,
        "a request left for an API while offline: {:#?}",
        &after[before..]
    );
    go_offline(&tab, false).await?;
    assert_only_the_429(&tab).await?;
    let log = session.close().await?;
    assert_only_known_hosts(&log, &server);
    Ok(())
}
