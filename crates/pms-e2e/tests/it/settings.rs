//! Settings and keys (T38): masked keys, the SENTINEL key and "Forget all
//! keys" (docs/PLAN.md A2, A4), the relay's health check, backups, saved
//! choices, and the screen's accessibility and fit at 320 px.
//!
//! Some tests need a `--features test-clock` build (the store and transport
//! test hooks), and the relay tests also its CSP's relay origin; against a
//! build without them they skip, and say so:
//!
//! ```text
//! cargo xtask dist --base /price-match-scanner/ --features test-clock \
//!     --relay-origin https://relay.test.example --out dist-e2e
//! PMS_DIST=dist-e2e cargo test -p pms-e2e --locked -- --test-threads=1 settings::
//! ```

use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::page::{FontSizes, SetFontSizesParams};
use pms_e2e::{Answer, Error, Fixture, Launch, Result, Session, StaticServer, Tab};
use serde_json::{Value, json};

use crate::shell::{assert_only_static_server, wait_for_screen};

const SENTINEL: &str = "SENTINEL-KEY-123";
const SENTINEL_TOKEN: &str = "SENTINEL-TOKEN-123";

/// The origin `--relay-origin` puts in the test build's CSP, and one it
/// doesn't.
const RELAY: &str = "https://relay.test.example";
const UNLISTED: &str = "https://unlisted-relay.test.example";
const HEALTH: &str =
    r#"{"version":"0.1.0","sources":{"upcitemdb":"on","keepa":"on","bestbuy":"off"}}"#;

/// How long a save may take to land in IndexedDB.
const SAVE_WAIT: Duration = Duration::from_secs(10);

/// `text` as a JavaScript string literal.
fn js(text: &str) -> String {
    Value::String(text.to_owned()).to_string()
}

/// A session on the Settings screen.
async fn open_settings(launch: Launch) -> Result<(StaticServer, Session, Tab)> {
    let server = StaticServer::dist().await?;
    let session = launch.start(&server).await?;
    let tab = session.open(&server.url("#/settings")).await?;
    wait_for_screen(&tab, "Settings").await?;
    // Settings can't be changed until the app has read the saved ones.
    tab.wait_for_selector("[data-settings-ready=true]").await?;
    Ok((server, session, tab))
}

/// Clicks the field and types `text`, as a user would.
async fn type_into(tab: &Tab, selector: &str, text: &str) -> Result<()> {
    tab.page()
        .find_element(selector)
        .await?
        .click()
        .await?
        .type_str(text)
        .await?;
    Ok(())
}

/// Empties a field the way the app sees it: its value, then an input event.
async fn clear_field(tab: &Tab, id: &str) -> Result<()> {
    tab.run(&format!(
        "(() => {{ const el = document.getElementById({}); el.value = ''; \
         el.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()",
        js(id)
    ))
    .await
}

/// Sets a field to `value` and fires `change`, as choosing from a menu or
/// leaving a number box does.
async fn set_and_change(tab: &Tab, id: &str, value: &str) -> Result<()> {
    tab.run(&format!(
        "(() => {{ const el = document.getElementById({}); el.value = {}; \
         el.dispatchEvent(new Event('change', {{ bubbles: true }})); }})()",
        js(id),
        js(value)
    ))
    .await
}

/// Records what the page writes to the console (the app should write
/// nothing about a key).
async fn record_console(tab: &Tab) -> Result<()> {
    tab.run(
        r#"globalThis.__pmsConsole = [];
for (const level of ["log", "info", "warn", "error", "debug"]) {
  const real = console[level].bind(console);
  console[level] = (...args) => {
    globalThis.__pmsConsole.push(args.map((arg) => { try { return typeof arg === "string" ? arg : JSON.stringify(arg); } catch { return String(arg); } }).join(" "));
    real(...args);
  };
}"#,
    )
    .await
}

/// Reads object store `store` of the app's database straight from
/// IndexedDB: (key, saved text) pairs.
async fn raw_store(tab: &Tab, store: &str) -> Result<Vec<(String, String)>> {
    let script = format!(
        r#"(async () => {{
  const db = await new Promise((resolve, reject) => {{
    const open = indexedDB.open("pms");
    open.onupgradeneeded = () => open.transaction.abort();
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
  }});
  try {{
    return await new Promise((resolve, reject) => {{
      const transaction = db.transaction({store}, "readonly");
      const keys = transaction.objectStore({store}).getAllKeys();
      const values = transaction.objectStore({store}).getAll();
      transaction.oncomplete = () => resolve(keys.result.map((key, at) => [key, values.result[at]]));
      transaction.onerror = () => reject(transaction.error);
    }});
  }} finally {{
    db.close();
  }}
}})()"#,
        store = js(store)
    );
    tab.eval(&script).await
}

/// Every record of every object store, as text: what a search for a key
/// would read.
async fn everything_saved(tab: &Tab) -> Result<String> {
    let mut all = String::new();
    for store in [
        "keys",
        "offers",
        "products",
        "purchases",
        "scans",
        "settings",
        "typed_prices",
    ] {
        for (key, text) in raw_store(tab, store).await? {
            all.push_str(&format!("{store}/{key} {text}\n"));
        }
    }
    Ok(all)
}

/// Waits until the keys in IndexedDB satisfy `done`.
async fn wait_for_keys(
    tab: &Tab,
    what: &str,
    done: impl Fn(&[(String, String)]) -> bool,
) -> Result<Vec<(String, String)>> {
    let deadline = tokio::time::Instant::now() + SAVE_WAIT;
    loop {
        let keys = raw_store(tab, "keys").await?;
        if done(&keys) {
            return Ok(keys);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(Error::new(format!(
                "waited {} ms for {what}; the keys are {keys:?}",
                SAVE_WAIT.as_millis()
            )));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits until the saved settings hold `want`.
async fn wait_for_settings(tab: &Tab, want: &Value) -> Result<()> {
    let deadline = tokio::time::Instant::now() + SAVE_WAIT;
    loop {
        let found = raw_store(tab, "settings").await?;
        if let [(key, text)] = found.as_slice()
            && key == "settings"
            && serde_json::from_str::<Value>(text).ok().as_ref() == Some(want)
        {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(Error::new(format!(
                "waited {} ms for the settings {want}; found {found:?}",
                SAVE_WAIT.as_millis()
            )));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The page's visible text.
async fn page_text(tab: &Tab) -> Result<String> {
    tab.eval("document.body.innerText").await
}

/// Fails if `secret` is anywhere on the page: its text, its markup, or the
/// value of any field.
async fn assert_not_on_page(tab: &Tab, secret: &str) -> Result<()> {
    let found: Vec<String> = tab
        .eval(&format!(
            r#"(() => {{
  const secret = {secret};
  const found = [];
  if (document.body.innerText.includes(secret)) found.push("the page's text");
  if (document.documentElement.outerHTML.includes(secret)) found.push("the page's markup");
  for (const el of document.querySelectorAll("input, textarea, select")) {{
    if (el.value.includes(secret)) found.push("the value of #" + el.id);
  }}
  return found;
}})()"#,
            secret = js(secret)
        ))
        .await?;
    if found.is_empty() {
        Ok(())
    } else {
        Err(Error::new(format!("{secret} is on the page: {found:?}")))
    }
}

/// Whether the build has the store's test hooks. A test build without them
/// fails; others skip.
async fn has_store_hooks(tab: &Tab) -> Result<bool> {
    let (hooks, today): (bool, Option<String>) = tab
        .eval(
            "[typeof globalThis.__pmsTestOnlyStore === 'object', \
             document.documentElement.dataset.today ?? null]",
        )
        .await?;
    match (hooks, today) {
        (true, _) => Ok(true),
        (false, Some(_)) => Err(Error::new(
            "this test build has no window.__pmsTestOnlyStore",
        )),
        (false, None) => {
            eprintln!(
                "skipped: this build has no store test hooks (build with --features test-clock)"
            );
            Ok(false)
        }
    }
}

/// Runs `__pmsTestOnlyStore.<call>` and waits for it.
async fn store_hook(tab: &Tab, call: &str) -> Result<()> {
    tab.run(&format!("globalThis.__pmsTestOnlyStore.{call}"))
        .await
}

/// Makes the viewport a 320 × 568 phone.
async fn small_phone(tab: &Tab) -> Result<()> {
    tab.page()
        .execute(SetDeviceMetricsOverrideParams::new(320, 568, 2.0, true))
        .await?;
    let width: u32 = tab.eval("document.documentElement.clientWidth").await?;
    assert_eq!(width, 320);
    Ok(())
}

/// Sets the browser's default text size in px (16 is 100%).
async fn text_size(tab: &Tab, px: i64) -> Result<()> {
    let sizes = FontSizes {
        standard: Some(px),
        fixed: None,
    };
    tab.page().execute(SetFontSizesParams::new(sizes)).await?;
    let root: String = tab
        .eval(
            "new Promise((resolve) => requestAnimationFrame(() =>
  resolve(getComputedStyle(document.documentElement).fontSize)))",
        )
        .await?;
    assert_eq!(root, format!("{px}px"));
    Ok(())
}

#[tokio::test]
async fn a_key_reaches_only_its_provider_and_shows_only_masked() -> Result<()> {
    let launch = Launch::new().fixture(Fixture::bytes(
        "https://www.searchapi.io/api/v1/search*",
        "application/json",
        r#"{"shopping_results":[]}"#,
    ));
    let (server, session, tab) = open_settings(launch).await?;
    record_console(&tab).await?;
    let field = "#key-search_api";

    // A password field that doesn't autocomplete.
    let (kind, autocomplete): (String, String) = tab
        .eval(&format!(
            "[document.querySelector({0}).type, document.querySelector({0}).autocomplete]",
            js(field)
        ))
        .await?;
    assert_eq!((kind.as_str(), autocomplete.as_str()), ("password", "off"));

    type_into(&tab, field, SENTINEL).await?;
    tab.click("button[aria-label='Save the SearchApi key']")
        .await?;
    tab.wait_for("document.body.innerText.includes('Saved: ••••-123')")
        .await?;

    // Saved as typed, in the keys store, under its slot.
    let keys = wait_for_keys(&tab, "the SearchApi key", |keys| keys.len() == 1).await?;
    assert_eq!(keys[0].0, "search_api");
    let record: Value = serde_json::from_str(&keys[0].1)
        .map_err(|err| Error::new(format!("{err}: {}", keys[0].1)))?;
    assert_eq!(
        record,
        json!({ "kind": "source", "source": "search_api", "key": SENTINEL })
    );
    // The field is empty again and the page shows only the masked form.
    assert_not_on_page(&tab, SENTINEL).await?;
    // SearchApi switched on with its key.
    tab.wait_for(
        "[...document.querySelectorAll('.source')].some((li) => \
         li.innerText.includes('SearchApi (Google Shopping)') && li.innerText.includes('On. Your key is saved.'))",
    )
    .await?;

    // Use the saved key as a lookup would, through the transport's hook.
    let hooked: bool = tab
        .eval("typeof window.__pmsTestOnlyTransportSend === 'function'")
        .await?;
    if hooked {
        let request = json!({
            "method": "Get",
            "url": format!("https://www.searchapi.io/api/v1/search?engine=google_shopping&q=x&gl=us&api_key={SENTINEL}"),
            "headers": [],
            "body": null,
        });
        let script = format!(
            "window.__pmsTestOnlyTransportSend({}, {}).then(JSON.parse)",
            js(&request.to_string()),
            js(&json!({ "Source": "search_api" }).to_string())
        );
        let outcome: Value = tab.eval(&script).await?;
        assert_eq!(outcome["reply"]["status"], 200, "{outcome}");
    } else {
        eprintln!("note: no transport hook in this build, so no lookup was sent");
    }

    // No service-worker cache holds it, and nothing was said in the console.
    let cached: Vec<String> = tab
        .eval(&format!(
            r#"(async () => {{
  const secret = {secret};
  const found = [];
  for (const name of await caches.keys()) {{
    const cache = await caches.open(name);
    for (const request of await cache.keys()) {{
      if (request.url.includes(secret)) found.push(name + " " + request.url);
      const response = await cache.match(request);
      // A test build's wasm carries its own sample key as data, so only
      // what isn't code is read.
      const code = request.url.endsWith(".wasm");
      if (response && !code && (await response.text()).includes(secret)) found.push(name + " body of " + request.url);
    }}
  }}
  return found;
}})()"#,
            secret = js(SENTINEL)
        ))
        .await?;
    assert_eq!(cached, Vec::<String>::new());
    let console: Vec<String> = tab.eval("globalThis.__pmsConsole").await?;
    assert!(
        console.iter().all(|line| !line.contains(SENTINEL)),
        "{console:?}"
    );

    // After a reload the key is still saved, and still only masked.
    tab.page().reload().await?;
    wait_for_screen(&tab, "Settings").await?;
    tab.wait_for_selector("[data-settings-ready=true]").await?;
    tab.wait_for("document.body.innerText.includes('Saved: ••••-123')")
        .await?;
    assert_not_on_page(&tab, SENTINEL).await?;

    // "Forget all keys" asks first, with focus on Cancel; Cancel keeps them.
    tab.click("#forget-keys").await?;
    tab.wait_for("document.querySelector('.confirm') !== null")
        .await?;
    let focused: String = tab
        .eval("document.activeElement.textContent.trim()")
        .await?;
    assert_eq!(focused, "Cancel");
    tab.click(".confirm button:not(.danger)").await?;
    tab.wait_for("document.querySelector('.confirm') === null")
        .await?;
    assert_eq!(raw_store(&tab, "keys").await?.len(), 1);

    // Yes empties the store, and no record anywhere holds the key.
    tab.click("#forget-keys").await?;
    tab.wait_for("document.querySelector('.confirm') !== null")
        .await?;
    tab.click(".confirm .danger").await?;
    wait_for_keys(&tab, "the keys to be forgotten", <[_]>::is_empty).await?;
    tab.wait_for("!document.body.innerText.includes('••••-123')")
        .await?;
    assert!(
        !everything_saved(&tab).await?.contains(SENTINEL),
        "a record still holds the key"
    );
    tab.page().reload().await?;
    wait_for_screen(&tab, "Settings").await?;
    tab.wait_for_selector("[data-settings-ready=true]").await?;
    assert!(raw_store(&tab, "keys").await?.is_empty());
    assert_not_on_page(&tab, SENTINEL).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    // Every request went to the static server, except the lookup, which
    // went to SearchApi alone; and the key was in that one only.
    let origin = format!("{}/", server.origin());
    for request in log.requests() {
        if request
            .url
            .starts_with("https://www.searchapi.io/api/v1/search?")
        {
            assert_eq!(request.answer, Answer::Fixture, "{request:?}");
            assert!(request.url.contains(SENTINEL), "{request:?}");
        } else {
            assert_eq!(request.answer, Answer::Server, "{request:?}");
            assert!(request.url.starts_with(&origin), "{request:?}");
            assert!(!request.url.contains(SENTINEL), "{request:?}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_short_key_shows_no_characters_and_a_bad_one_is_refused() -> Result<()> {
    let (server, session, tab) = open_settings(Launch::new()).await?;
    type_into(&tab, "#key-serper", "abcd1234").await?;
    tab.click("button[aria-label='Save the Serper key']")
        .await?;
    tab.wait_for("document.body.innerText.includes('Saved: ••••')")
        .await?;
    let text = page_text(&tab).await?;
    assert!(!text.contains("abcd1234"), "{text}");
    assert!(!text.contains("••••1234"), "{text}");

    // A key with a space in it is refused in words, and nothing is saved for it.
    type_into(&tab, "#key-upc_item_db_paid", "has space inside").await?;
    tab.click("button[aria-label='Save the UPCitemdb paid plan key']")
        .await?;
    tab.wait_for("document.body.innerText.includes('The key could not be saved')")
        .await?;
    let keys = raw_store(&tab, "keys").await?;
    let slots: Vec<&str> = keys.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(slots, ["serper"]);

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn choices_are_saved_and_come_back_after_a_reload() -> Result<()> {
    let (server, session, tab) = open_settings(Launch::new()).await?;
    // The Kroger search, Serper and Best Buy start off.
    let switches: Vec<bool> = tab
        .eval("[...document.querySelectorAll('input[role=switch]')].map((el) => el.checked)")
        .await?;
    assert_eq!(switches, [false, false, false]);
    let off: String = tab
        .eval("document.querySelectorAll('.source')[3].innerText")
        .await?;
    assert!(
        off.contains("Off until you turn it on. Its terms haven't been reviewed yet."),
        "{off}"
    );

    // A member tier: the second option of the first store that has tiers.
    let (select, tier): (String, String) = tab
        .eval(
            "(() => { const select = document.querySelector('select[id^=tier-]'); \
             return [select.id, select.options[1].value]; })()",
        )
        .await?;
    set_and_change(&tab, &select, &tier).await?;
    // A switch, a proof preference and the calls per scan.
    tab.click(".source-list li:nth-child(5) input").await?;
    tab.click(".choices label:nth-of-type(2) input").await?;
    set_and_change(&tab, "searchapi-calls", "4").await?;
    let retailer = select.trim_start_matches("tier-");
    let want = json!({
        "home_store": null,
        "member_tiers": { retailer: tier },
        "proof": "printed_ad",
        "searchapi_calls_per_scan": 4,
        "kroger_search": false,
        "serper": true,
        "best_buy": false,
    });
    wait_for_settings(&tab, &want).await?;
    // Serper is on in the settings but has no key.
    tab.wait_for(
        "document.querySelectorAll('.source')[4].innerText.includes('It needs your own key')",
    )
    .await?;

    tab.page().reload().await?;
    wait_for_screen(&tab, "Settings").await?;
    tab.wait_for_selector("[data-settings-ready=true]").await?;
    let shown: Value = tab
        .eval(&format!(
            "({{ switches: [...document.querySelectorAll('input[role=switch]')].map((el) => el.checked), \
             proof: [...document.querySelectorAll('input[name=proof]')].map((el) => el.checked), \
             calls: document.getElementById('searchapi-calls').value, \
             tier: document.getElementById({}).value }})",
            js(&select)
        ))
        .await?;
    assert_eq!(
        shown,
        json!({
            "switches": [false, true, false],
            "proof": [false, true],
            "calls": "4",
            "tier": tier,
        })
    );
    wait_for_settings(&tab, &want).await?;

    // Back to no tier.
    set_and_change(&tab, &select, "").await?;
    let mut cleared = want.clone();
    cleared["member_tiers"] = json!({});
    wait_for_settings(&tab, &cleared).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

/// A launch whose only external host is the fake relay at `origin`.
fn fake_relay(origin: &str) -> Launch {
    Launch::new().fixture(Fixture::bytes(
        &format!("{origin}/v1/health"),
        "application/json",
        HEALTH,
    ))
}

/// Whether this build's CSP lists the fake relay.
async fn lists_relay(tab: &Tab) -> Result<bool> {
    let csp: String = tab
        .eval("document.querySelector('meta[http-equiv=\"Content-Security-Policy\"]').content")
        .await?;
    if csp.contains(RELAY) {
        Ok(true)
    } else {
        eprintln!("skipped: this build's CSP doesn't list {RELAY} (build with --relay-origin)");
        Ok(false)
    }
}

#[tokio::test]
async fn saving_a_relay_checks_it_and_shows_what_it_has_on() -> Result<()> {
    let (_server, session, tab) = open_settings(fake_relay(RELAY)).await?;
    if !lists_relay(&tab).await? {
        return Ok(());
    }
    // Before a relay, its sources are not set up, and there is nothing to check.
    tab.wait_for(
        "[...document.querySelectorAll('.source')].some((li) => \
         li.innerText.includes('Keepa') && li.innerText.includes('It needs a relay'))",
    )
    .await?;
    let disabled: bool = tab
        .eval("document.getElementById('relay-check').disabled")
        .await?;
    assert!(disabled);

    // A bad address is refused in words, before anything is sent.
    type_into(&tab, "#relay-origin", "relay.test.example").await?;
    type_into(&tab, "#relay-token", SENTINEL_TOKEN).await?;
    tab.click("#relay-save").await?;
    tab.wait_for("document.body.innerText.includes('must start with https://')")
        .await?;
    assert!(raw_store(&tab, "keys").await?.is_empty());

    // The right one (with a slash the app drops) is saved, checked at
    // once, and its token shown masked.
    clear_field(&tab, "relay-origin").await?;
    type_into(&tab, "#relay-origin", &format!("{RELAY}/")).await?;
    tab.click("#relay-save").await?;
    tab.wait_for("document.querySelector('.relay-result')?.innerText.includes('Version 0.1.0')")
        .await?;
    let result: String = tab
        .eval("document.querySelector('.relay-result').innerText")
        .await?;
    assert_eq!(
        result,
        "The relay answered. Version 0.1.0. Sources on at the relay: UPCitemdb trial, Keepa. Off: Best Buy."
    );
    let keys = raw_store(&tab, "keys").await?;
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].0, "relay");
    assert_eq!(
        serde_json::from_str::<Value>(&keys[0].1).map_err(|err| Error::new(err.to_string()))?,
        json!({ "kind": "relay", "origin": RELAY, "token": SENTINEL_TOKEN })
    );
    assert_not_on_page(&tab, SENTINEL_TOKEN).await?;
    let text = page_text(&tab).await?;
    assert!(
        text.contains(&format!("Saved: {RELAY}, device token ••••-123")),
        "{text}"
    );
    // The sources list follows the relay's own state.
    tab.wait_for(
        "[...document.querySelectorAll('.source')].some((li) => \
         li.innerText.includes('Keepa') && li.innerText.includes('On. The relay has it on.'))",
    )
    .await?;

    // "Check the relay" asks again.
    tab.click("#relay-check").await?;
    tab.wait_for("document.querySelector('.relay-result').innerText.includes('Version 0.1.0')")
        .await?;
    tab.assert_clean().await?;
    let log = session.close().await?;
    // Only the relay's health fixture was asked: no token, no lookup.
    let asked: Vec<String> = log
        .requests()
        .into_iter()
        .filter(|r| r.answer == Answer::Fixture)
        .map(|r| r.url)
        .collect();
    assert!(!asked.is_empty());
    assert!(
        asked.iter().all(|url| url == &format!("{RELAY}/v1/health")),
        "{asked:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_relay_the_build_does_not_list_is_explained() -> Result<()> {
    let (_server, session, tab) = open_settings(fake_relay(UNLISTED)).await?;
    if !lists_relay(&tab).await? {
        return Ok(());
    }
    type_into(&tab, "#relay-origin", UNLISTED).await?;
    type_into(&tab, "#relay-token", SENTINEL_TOKEN).await?;
    tab.click("#relay-save").await?;
    tab.wait_for("document.querySelector('.relay-result')?.innerText.includes('allowed list')")
        .await?;
    let result: String = tab
        .eval("document.querySelector('.relay-result').innerText")
        .await?;
    assert!(result.starts_with("The relay can't be used: "), "{result}");
    // Saved all the same.
    assert_eq!(raw_store(&tab, "keys").await?.len(), 1);
    // The browser itself refused the address: that is the only problem.
    let problems = tab.problems().await?;
    assert!(
        problems
            .csp_violations
            .iter()
            .all(|violation| violation.contains("unlisted-relay.test.example")),
        "{problems}"
    );
    session.close().await?;
    Ok(())
}

/// Starts capturing what the page offers as a download.
async fn capture_downloads(tab: &Tab) -> Result<()> {
    tab.run(
        r#"globalThis.__pmsBlobs = [];
const real = URL.createObjectURL.bind(URL);
URL.createObjectURL = (blob) => { globalThis.__pmsBlobs.push(blob); return real(blob); };"#,
    )
    .await
}

/// The text of download number `at` (0 is the first), once it is offered.
async fn downloaded(tab: &Tab, at: usize) -> Result<String> {
    tab.wait_for(&format!("globalThis.__pmsBlobs.length > {at}"))
        .await?;
    tab.eval(&format!("globalThis.__pmsBlobs[{at}].text()"))
        .await
}

/// Puts `text` in the page's backup file field, as choosing a file does.
async fn choose_file(tab: &Tab, text: &str) -> Result<()> {
    tab.run(&format!(
        "(() => {{ const input = document.getElementById('import-file'); const files = new DataTransfer(); \
         files.items.add(new File([{}], 'backup.json', {{ type: 'application/json' }})); \
         input.files = files.files; }})()",
        js(text)
    ))
    .await
}

#[tokio::test]
async fn a_backup_leaves_the_keys_out_unless_asked_and_imports_back() -> Result<()> {
    let (server, session, tab) = open_settings(Launch::new()).await?;
    if !has_store_hooks(&tab).await? {
        return Ok(());
    }
    store_hook(&tab, "clear()").await?;
    store_hook(&tab, "sample()").await?;
    tab.page().reload().await?;
    wait_for_screen(&tab, "Settings").await?;
    tab.wait_for_selector("[data-settings-ready=true]").await?;
    tab.wait_for("document.body.innerText.includes('Saved: ••••')")
        .await?;
    capture_downloads(&tab).await?;

    // Without keys.
    tab.click("#export-backup").await?;
    let plain = downloaded(&tab, 0).await?;
    assert!(!plain.contains(SENTINEL), "the backup holds a key");
    let doc: Value = serde_json::from_str(&plain).map_err(|err| Error::new(err.to_string()))?;
    assert_eq!(doc["format"], "price-match-scanner-backup");
    assert!(doc.get("keys").is_none(), "{doc:#}");
    tab.wait_for("document.body.innerText.includes('without your keys')")
        .await?;

    // With keys, after a warning.
    let hidden: bool = tab
        .eval("document.querySelector('.warning').hidden")
        .await?;
    assert!(hidden);
    tab.click("#include-keys").await?;
    tab.wait_for("!document.querySelector('.warning').hidden")
        .await?;
    tab.click("#export-backup").await?;
    let full = downloaded(&tab, 1).await?;
    assert!(full.contains(SENTINEL), "the backup has no key");
    tab.wait_for("document.body.innerText.includes('with your keys in it')")
        .await?;

    // Import without asking for keys: records come back, the keys do not.
    store_hook(&tab, "clear()").await?;
    choose_file(&tab, &full).await?;
    tab.click("#import-backup").await?;
    tab.wait_for("document.body.innerText.includes('Imported')")
        .await?;
    let said = page_text(&tab).await?;
    assert!(
        said.contains("were left out, as you didn't ask for keys"),
        "{said}"
    );
    assert!(raw_store(&tab, "keys").await?.is_empty());
    assert_eq!(raw_store(&tab, "purchases").await?.len(), 1);
    // The imported settings reached the header.
    tab.wait_for_text(".store-button", "I'm at Best Buy")
        .await?;

    // Asking for them brings them back.
    store_hook(&tab, "clear()").await?;
    tab.click("#import-keys").await?;
    choose_file(&tab, &full).await?;
    tab.click("#import-backup").await?;
    wait_for_keys(&tab, "the imported keys", |keys| keys.len() == 4).await?;
    tab.wait_for("document.body.innerText.includes('Saved: ••••')")
        .await?;
    assert_not_on_page(&tab, SENTINEL).await?;

    // A file that isn't a backup changes nothing, and says why.
    let before = everything_saved(&tab).await?;
    choose_file(&tab, "hello").await?;
    tab.click("#import-backup").await?;
    tab.wait_for(
        "document.body.innerText.includes(\"Nothing was changed. this file isn't a Price Match Scanner backup\")",
    )
    .await?;
    assert_eq!(everything_saved(&tab).await?, before);

    // The storage line counts what is saved; the browser's promise is stated.
    let text = page_text(&tab).await?;
    assert!(text.contains("saved records using about"), "{text}");
    assert!(
        text.contains("hasn't promised to keep this data")
            || text.contains("has agreed to keep this data")
            || text.contains("doesn't say whether it keeps the data"),
        "{text}"
    );

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn the_screen_is_accessible_and_fits_a_small_phone() -> Result<()> {
    let (server, session, tab) = open_settings(Launch::new()).await?;
    let headings: Vec<String> = tab
        .eval(
            "[...document.querySelectorAll('main h1, main h2')].map((h) => h.tagName.toLowerCase() + ' ' + h.textContent.trim())",
        )
        .await?;
    assert_eq!(
        headings,
        [
            "h1 Settings",
            "h2 Where you shop",
            "h2 Sources",
            "h2 Your keys",
            "h2 Relay (optional)",
            "h2 Your data",
            "h2 About",
        ]
    );

    // The words the plan asks for, and none it forbids.
    let text = page_text(&tab).await?;
    for said in [
        "Not affiliated with any retailer. The store decides every price match at the register.",
        "Product data and prices from Best Buy.",
        "Open Database Licence (ODbL)",
        "Keys stay on this device and go only to their provider's address.",
        "use keys with a spending cap",
        "Prices for electronics will be rare.",
    ] {
        assert!(text.contains(said), "{said}\n{text}");
    }
    let prose: String = tab
        .eval(
            "[...document.querySelectorAll('.settings-section')].map((s) => \
             [...s.children].filter((c) => !c.matches('details')).map((c) => c.innerText).join(' ')).join(' ')",
        )
        .await?;
    let lower = prose.to_lowercase();
    for banned in [
        "secure",
        "cheapest",
        "lowest",
        "best price",
        "guarantee",
        "private",
    ] {
        assert!(!lower.contains(banned), "{banned}: {prose}");
    }
    // The crate list is read from THIRD_PARTY.md.
    tab.click(".settings-section summary").await?;
    let crates: u32 = tab
        .eval("document.querySelectorAll('.packages li').length")
        .await?;
    assert!(crates >= 30, "{crates}");

    small_phone(&tab).await?;
    for px in [16, 32] {
        text_size(&tab, px).await?;
        let found: Vec<String> = tab
            .eval(
                r##"(() => {
  const found = [];
  const name = (el) => el.tagName.toLowerCase() + (el.id ? "#" + el.id : "") + [...el.classList].map((c) => "." + c).join("");
  const width = document.documentElement.clientWidth;
  if (document.documentElement.scrollWidth > width) found.push(`the page is ${document.documentElement.scrollWidth} px wide in ${width} px`);
  for (const el of document.querySelectorAll("body *")) {
    const box = el.getBoundingClientRect();
    if (box.width > 1 && box.height > 1 && (box.left < -0.5 || box.right > width + 0.5)) {
      found.push(`${name(el)} spans ${Math.round(box.left)} to ${Math.round(box.right)} px`);
    }
  }
  const named = (el) => {
    const label = [...(el.labels ?? [])].map((l) => l.textContent.trim()).join("");
    const by = (el.getAttribute("aria-labelledby") ?? "").split(" ").map((id) => document.getElementById(id)?.textContent.trim() ?? "").join("");
    return (el.getAttribute("aria-label") ?? "").trim() || by || label || (el.matches("button, summary") ? el.textContent.trim() : "");
  };
  for (const el of document.querySelectorAll("main button, main input, main select, main textarea, main summary")) {
    const box = el.getBoundingClientRect();
    if (box.width === 0 || box.height === 0) continue;
    if (!named(el)) found.push(`${name(el)} has no accessible name`);
    if (box.width < 43.5 || box.height < 43.5) found.push(`${name(el)} is ${Math.round(box.width)} x ${Math.round(box.height)} px`);
    if (el.matches("input, select, textarea") && parseFloat(getComputedStyle(el).fontSize) < 16) found.push(`${name(el)} has text under 16 px`);
  }
  return found;
})()"##,
            )
            .await?;
        assert!(
            found.is_empty(),
            "at {}%:\n  {}",
            px * 100 / 16,
            found.join("\n  ")
        );
    }

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}
