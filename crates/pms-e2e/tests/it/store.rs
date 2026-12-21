//! Storage (T31): IndexedDB keeps the app's records across reloads, a backup
//! brings them back into a cleared store, and "forget all keys" leaves no
//! key behind (docs/PLAN.md 1.4, 1.5).
//!
//! The first test runs against any build: it picks a store in the header,
//! reloads, and finds the choice both on the page and in IndexedDB itself.
//! The others drive the store through `window.__pmsTestOnlyStore`, which
//! only `--features test-clock` builds carry; against other builds they
//! skip. Run them with
//!
//! ```text
//! cargo xtask dist --base /price-match-scanner/ --features test-clock --out dist-e2e
//! PMS_DIST=dist-e2e cargo test -p pms-e2e --locked -- --test-threads=1 store::
//! ```
//!
//! Every check of what is saved reads the database straight from page
//! script, apart from the app, and never creates it.

use std::collections::BTreeMap;
use std::time::Duration;

use pms_e2e::{Error, Launch, Result, Session, StaticServer, Tab};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::shell::{assert_only_static_server, wait_for_screen};

/// The app's database.
const DB: &str = "pms";

/// The database the store's self-test uses, apart from the app's.
const SELF_TEST_DB: &str = "pms-self-test";

/// Every object store the app keeps.
const KINDS: [&str; 7] = [
    "keys",
    "offers",
    "products",
    "purchases",
    "scans",
    "settings",
    "typed_prices",
];

/// What every sample key and relay token starts with.
const SENTINEL: &str = "SENTINEL-KEY-123";

/// How long a write may take to land in IndexedDB.
const SAVE_WAIT: Duration = Duration::from_secs(10);

/// Each object store's records as IndexedDB holds them: (key, saved text)
/// pairs, in key order. Keys and values that aren't text fail to load.
type Raw = BTreeMap<String, Vec<(String, String)>>;

/// Each store's records as the app lists them, parsed.
type Snapshot = BTreeMap<String, Vec<Value>>;

/// `text` as a JavaScript string literal.
fn js(text: &str) -> String {
    Value::String(text.to_owned()).to_string()
}

/// Reads database `db` straight from IndexedDB: `None` if it doesn't
/// exist yet. Opens it at whatever version it has, so it never creates or
/// upgrades it, and closes it again.
async fn raw(tab: &Tab, db: &str) -> Result<Option<Raw>> {
    let script = format!(
        r#"(async () => {{
  const name = {db};
  if (!(await indexedDB.databases()).some((db) => db.name === name)) return null;
  const db = await new Promise((resolve, reject) => {{
    const open = indexedDB.open(name);
    open.onupgradeneeded = () => open.transaction.abort();
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
  }});
  try {{
    const raw = {{}};
    for (const store of db.objectStoreNames) {{
      raw[store] = await new Promise((resolve, reject) => {{
        const transaction = db.transaction(store, "readonly");
        const keys = transaction.objectStore(store).getAllKeys();
        const values = transaction.objectStore(store).getAll();
        transaction.oncomplete = () => resolve(keys.result.map((key, at) => [key, values.result[at]]));
        transaction.onerror = () => reject(transaction.error);
      }});
    }}
    return raw;
  }} finally {{
    db.close();
  }}
}})()"#,
        db = js(db)
    );
    tab.eval(&script).await
}

/// The app's database, once the app has made it: it starts opening it at
/// start-up, without waiting.
async fn saved(tab: &Tab) -> Result<Raw> {
    let deadline = tokio::time::Instant::now() + SAVE_WAIT;
    loop {
        if let Some(raw) = raw(tab, DB).await? {
            return Ok(raw);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(Error::new(format!(
                "waited {} ms for the app's IndexedDB database",
                SAVE_WAIT.as_millis()
            )));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `text` parsed as JSON.
fn parse(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|err| Error::new(format!("{err}: {text}")))
}

/// Waits until IndexedDB's `settings` store holds `want` under the key
/// `settings`, reading it again every 50 ms.
async fn wait_for_saved_settings(tab: &Tab, want: &Value) -> Result<()> {
    let deadline = tokio::time::Instant::now() + SAVE_WAIT;
    loop {
        let found = saved(tab).await?.remove("settings").unwrap_or_default();
        if let [(key, text)] = found.as_slice()
            && key == "settings"
            && serde_json::from_str::<Value>(text).ok().as_ref() == Some(want)
        {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(Error::new(format!(
                "waited {} ms for the settings {want} in IndexedDB; found {found:?}",
                SAVE_WAIT.as_millis()
            )));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Whether this build carries the store's test hooks. A test build (one
/// that marks `<html data-today>`) without them fails; others skip.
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

/// Runs `__pmsTestOnlyStore.<call>` and what its promise resolves to.
async fn hook<T: DeserializeOwned>(tab: &Tab, call: &str) -> Result<T> {
    tab.eval(&format!("globalThis.__pmsTestOnlyStore.{call}"))
        .await
}

/// Runs `__pmsTestOnlyStore.<call>`, which must fail: its error's message.
async fn hook_error(tab: &Tab, call: &str) -> Result<String> {
    let message: Option<String> = tab
        .eval(&format!(
            "globalThis.__pmsTestOnlyStore.{call}.then(() => null, (err) => String(err.message))"
        ))
        .await?;
    message.ok_or_else(|| Error::new(format!("{call} should have failed")))
}

/// Every store's records as the app lists them.
async fn snapshot(tab: &Tab) -> Result<Snapshot> {
    let script = format!(
        r#"(async () => {{
  const all = {{}};
  for (const kind of {kinds}) all[kind] = JSON.parse(await globalThis.__pmsTestOnlyStore.list(kind));
  return all;
}})()"#,
        kinds = json!(KINDS)
    );
    tab.eval(&script).await
}

/// How many records each store holds.
fn counts(snapshot: &Snapshot) -> BTreeMap<&str, usize> {
    snapshot
        .iter()
        .map(|(kind, records)| (kind.as_str(), records.len()))
        .collect()
}

/// What `sample()` saves, one of each, with a key for each of four slots.
fn sample_counts() -> BTreeMap<&'static str, usize> {
    KINDS
        .into_iter()
        .map(|kind| (kind, if kind == "keys" { 4 } else { 1 }))
        .collect()
}

/// Opens the app on the session's fresh profile and waits for its first
/// screen.
async fn open_app(server: &StaticServer, session: &Session) -> Result<Tab> {
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    tab.wait_for_selector("[data-settings-ready=true]").await?;
    Ok(tab)
}

/// Reloads the page and waits for the app's first screen again.
async fn reload(tab: &Tab) -> Result<()> {
    tab.page().reload().await?;
    wait_for_screen(tab, "Scan").await?;
    tab.wait_for_selector("[data-settings-ready=true]").await
}

#[tokio::test]
async fn the_picked_store_is_saved_and_survives_a_reload() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = open_app(&server, &session).await?;
    tab.wait_for_text(".store-button", "Pick your store")
        .await?;

    // The app made its database and every store at start, empty.
    let fresh = saved(&tab).await?;
    let stores: Vec<&str> = fresh.keys().map(String::as_str).collect();
    assert_eq!(stores, KINDS);
    assert!(fresh.values().all(Vec::is_empty), "{fresh:?}");

    tab.click(".store-button").await?;
    tab.wait_for("document.querySelector('dialog.picker').open")
        .await?;
    tab.page()
        .find_element("#store-filter")
        .await?
        .click()
        .await?
        .type_str("depot")
        .await?;
    tab.wait_for_text(".picker-list li:first-child button", "The Home Depot")
        .await?;
    tab.click(".picker-list li:first-child button").await?;
    tab.wait_for_text(".store-button", "I'm at The Home Depot")
        .await?;

    // Saved as JSON text under an explicit key.
    let want = json!({
        "home_store": "home-depot",
        "member_tiers": {},
        "proof": "live_page",
        "searchapi_calls_per_scan": 2,
        "kroger_search": false,
        "serper": false,
        "best_buy": false,
    });
    wait_for_saved_settings(&tab, &want).await?;

    reload(&tab).await?;
    tab.wait_for_text(".store-button", "I'm at The Home Depot")
        .await?;
    wait_for_saved_settings(&tab, &want).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn records_of_every_kind_survive_a_reload() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = open_app(&server, &session).await?;
    if !has_store_hooks(&tab).await? {
        return Ok(());
    }
    hook::<()>(&tab, "clear()").await?;
    hook::<()>(&tab, "sample()").await?;
    // One record written from page script, as the scan screen would.
    let scan = json!({
        "gtin14": "00012345678905",
        "scanned_at": "2026-12-01T10:00:00Z",
        "method": "typed",
    });
    hook::<()>(&tab, &format!("put('scans', {})", js(&scan.to_string()))).await?;
    // A record that breaks the rules is refused, and nothing is written.
    let refused = hook_error(
        &tab,
        &format!(
            "put('scans', {})",
            js(r#"{"gtin14":"00012345678906","scanned_at":"2026-12-01T10:00:00Z","method":"typed"}"#)
        ),
    )
    .await?;
    assert!(!refused.is_empty());

    let before = snapshot(&tab).await?;
    let mut want = sample_counts();
    want.insert("scans", 2);
    assert_eq!(counts(&before), want, "{before:#?}");
    assert!(before["scans"].contains(&scan), "{:#?}", before["scans"]);

    // IndexedDB holds the same records, as text under explicit keys.
    let raw = saved(&tab).await?;
    for (kind, records) in &before {
        let stored: Vec<Value> = raw[kind]
            .iter()
            .map(|(_, text)| parse(text))
            .collect::<Result<_>>()?;
        assert_eq!(&stored, records, "{kind}");
    }
    assert_eq!(raw["settings"][0].0, "settings");
    assert_eq!(raw["purchases"][0].0, "p1");

    reload(&tab).await?;
    // The app read the sample's settings back at start.
    tab.wait_for_text(".store-button", "I'm at Best Buy")
        .await?;
    assert_eq!(snapshot(&tab).await?, before);

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a_backup_brings_every_record_back_into_a_cleared_store() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = open_app(&server, &session).await?;
    if !has_store_hooks(&tab).await? {
        return Ok(());
    }
    hook::<()>(&tab, "clear()").await?;
    hook::<()>(&tab, "sample()").await?;
    let before = snapshot(&tab).await?;
    assert_eq!(counts(&before), sample_counts());

    // Without keys, unless asked for.
    let backup: String = hook(&tab, "export(false)").await?;
    assert!(!backup.contains(SENTINEL));
    let doc = parse(&backup)?;
    assert_eq!(doc["format"], "price-match-scanner-backup");
    assert_eq!(doc["version"], 1);
    assert!(doc.get("keys").is_none(), "{doc:#}");

    hook::<()>(&tab, "clear()").await?;
    assert!(snapshot(&tab).await?.values().all(Vec::is_empty));
    let report: String = hook(&tab, &format!("import({}, false)", js(&backup))).await?;
    let report = parse(&report)?;
    for kind in KINDS {
        let added = if kind == "keys" { 0 } else { 1 };
        assert_eq!(
            report[kind],
            json!({ "added": added, "replaced": 0 }),
            "{kind}: {report:#}"
        );
    }
    let mut want = before.clone();
    want.insert("keys".to_owned(), Vec::new());
    let restored = snapshot(&tab).await?;
    assert_eq!(restored, want);

    // With keys, when asked for.
    hook::<()>(&tab, "sample()").await?;
    let full = snapshot(&tab).await?;
    assert_eq!(counts(&full), sample_counts());
    let backup: String = hook(&tab, "export(true)").await?;
    assert!(backup.contains(SENTINEL));
    hook::<()>(&tab, "clear()").await?;
    hook::<String>(&tab, &format!("import({}, true)", js(&backup))).await?;
    assert_eq!(snapshot(&tab).await?, full);

    // A bad file changes nothing and says why.
    let mut damaged = parse(&backup)?;
    damaged["purchases"][0]["price_paid"] = json!(-5);
    let mut newer = damaged.clone();
    newer["version"] = json!(2);
    for (file, start) in [
        (
            "hello".to_owned(),
            "this file isn't a Price Match Scanner backup",
        ),
        (
            newer.to_string(),
            "this backup is from a newer version of the app",
        ),
        (damaged.to_string(), "the backup file is damaged"),
    ] {
        let message = hook_error(&tab, &format!("import({}, true)", js(&file))).await?;
        assert!(message.starts_with(start), "{message}");
        assert_eq!(snapshot(&tab).await?, full, "after {message}");
    }

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn forgetting_all_keys_leaves_none_in_indexeddb() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = open_app(&server, &session).await?;
    if !has_store_hooks(&tab).await? {
        return Ok(());
    }
    hook::<()>(&tab, "clear()").await?;
    hook::<()>(&tab, "sample()").await?;
    let raw = saved(&tab).await?;
    let slots: Vec<&str> = raw["keys"].iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(slots, ["relay", "search_api", "serper", "upc_item_db_paid"]);
    assert!(raw["keys"].iter().all(|(_, text)| text.contains(SENTINEL)));

    hook::<()>(&tab, "forgetKeys()").await?;
    let left = |raw: &Raw| -> Vec<String> {
        raw.iter()
            .flat_map(|(store, records)| {
                records
                    .iter()
                    .filter(|(key, text)| key.contains(SENTINEL) || text.contains(SENTINEL))
                    .map(move |(key, _)| format!("{store}/{key}"))
            })
            .collect()
    };
    let raw = saved(&tab).await?;
    assert!(raw["keys"].is_empty(), "{:?}", raw["keys"]);
    assert_eq!(left(&raw), Vec::<String>::new());
    // Everything else stays.
    for kind in KINDS.into_iter().filter(|kind| *kind != "keys") {
        assert_eq!(raw[kind].len(), 1, "{kind}");
    }

    reload(&tab).await?;
    let raw = saved(&tab).await?;
    assert!(raw["keys"].is_empty(), "{:?}", raw["keys"]);
    assert_eq!(left(&raw), Vec::<String>::new());

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn the_shared_store_tests_pass_on_indexeddb() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = open_app(&server, &session).await?;
    if !has_store_hooks(&tab).await? {
        return Ok(());
    }
    hook::<()>(&tab, "sample()").await?;
    let before = snapshot(&tab).await?;

    // The same checks the memory store passes natively.
    let checks: u32 = hook(&tab, "selfTest()").await?;
    assert_eq!(checks, 13);

    // On a database of their own, left empty; the app's is untouched.
    let own = raw(&tab, SELF_TEST_DB)
        .await?
        .ok_or_else(|| Error::new("the self-test made no database"))?;
    assert_eq!(own.keys().map(String::as_str).collect::<Vec<_>>(), KINDS);
    assert!(own.values().all(Vec::is_empty), "{own:?}");
    assert_eq!(snapshot(&tab).await?, before);

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}
