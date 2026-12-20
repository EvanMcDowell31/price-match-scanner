//! Installable, offline and updating (T39): flows 6 and 7 (docs/PLAN.md 7.3),
//! the manifest's installability and its icons. The shell's own banner tests
//! live in `shell.rs`; these prove the service worker and the manifest.

use chromiumoxide::cdp::browser_protocol::network::OverrideNetworkStateParams;
use chromiumoxide::cdp::browser_protocol::page::{
    AddScriptToEvaluateOnNewDocumentParams, EventLoadEventFired, GetAppManifestParams,
    GetInstallabilityErrorsParams,
};
use futures::StreamExt as _;
use pms_e2e::{BASE, Error, Launch, Result, StaticServer, Tab};

use crate::shell::{assert_only_static_server, wait_for_screen};
use crate::support::TempDir;

/// A copy of the built site, so a test can change it as a deploy would.
fn copy_of_dist() -> Result<TempDir> {
    let site = TempDir::new("offline");
    for entry in std::fs::read_dir(pms_e2e::dist_dir())? {
        let entry = entry?;
        std::fs::copy(entry.path(), site.path().join(entry.file_name()))?;
    }
    Ok(site)
}

/// What the next build changes: a file joins the precache list and the
/// worker's version changes, which is what `cargo xtask dist` does whenever
/// a precached file differs. The page's own files stay as they are.
///
/// This edits the built `sw.js` instead of running `cargo xtask dist` a
/// second time: a second wasm build takes minutes inside a test and would
/// fight the first for cargo's lock, and the edit changes exactly what
/// makes a browser see a new worker (the script's bytes) and install it
/// (the list it precaches).
fn deploy_next_build(site: &TempDir) -> Result<()> {
    site.write("next-build.txt", "the next build\n");
    let worker = site.path().join("sw.js");
    let script = std::fs::read_to_string(&worker)?;
    let script = script
        .replace("const VERSION = \"", "const VERSION = \"next-")
        .replace(
            "const PRECACHE = [",
            "const PRECACHE = [\"./next-build.txt\",",
        );
    assert!(
        script.contains("next-build.txt") && script.contains("\"next-"),
        "sw.js has no VERSION or PRECACHE line to change"
    );
    std::fs::write(&worker, script)?;
    Ok(())
}

async fn go_offline(tab: &Tab, offline: bool) -> Result<()> {
    tab.page()
        .execute(OverrideNetworkStateParams::new(offline, 0.0, -1.0, -1.0))
        .await?;
    Ok(())
}

/// Flow 6: a second visit with no connection still shows the app.
#[tokio::test]
async fn the_shell_loads_with_no_connection() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    tab.service_worker().await?;
    // Everything the worker precaches is in its cache before the page goes.
    let (cached, listed): (Vec<String>, Vec<String>) = tab
        .eval(
            r#"caches.keys().then(async (names) => {
  const cache = await caches.open(names.find((name) => name.startsWith("pms-")));
  const keys = (await cache.keys()).map((request) => new URL(request.url).pathname);
  const source = await fetch("./sw.js").then((response) => response.text());
  const list = JSON.parse(source.match(/const PRECACHE = (\[.*\]);/)[1]);
  return [keys.sort(), list.map((path) => new URL(path, location.href).pathname).sort()];
})"#,
        )
        .await?;
    assert!(
        listed.len() > 10 && listed == cached,
        "cached {cached:?}\n   listed {listed:?}"
    );
    let before = session.network().requests().len();

    go_offline(&tab, true).await?;
    tab.goto(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    let heading: String = tab.eval("document.querySelector('h1').textContent").await?;
    assert!(!heading.trim().is_empty());
    let online: bool = tab.eval("navigator.onLine").await?;
    assert!(!online, "the browser should be offline");
    tab.wait_for_text(".banner-offline p", "Offline — showing saved data")
        .await?;
    // A shell file and an icon come from the cache too.
    let icon: u16 = tab
        .eval("fetch('./icon-192.png').then((r) => r.status)")
        .await?;
    assert_eq!(icon, 200);
    assert_eq!(
        session.network().requests().len(),
        before,
        "a request left the browser while offline: {:#?}",
        &session.network().requests()[before..]
    );

    go_offline(&tab, false).await?;
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

/// Flow 7: a new build waits for the user, then takes over with one reload.
#[tokio::test]
async fn a_new_build_installs_beside_the_old_one_and_takes_over_on_reload() -> Result<()> {
    let site = copy_of_dist()?;
    let server = StaticServer::start(site.path(), BASE).await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    tab.service_worker().await?;
    let first: Vec<String> = tab.eval("caches.keys()").await?;
    assert_eq!(first.len(), 1, "{first:?}");
    // Counts documents loaded from here on, and marks this one.
    tab.page()
        .execute(AddScriptToEvaluateOnNewDocumentParams::new(
            "sessionStorage.pmsLoads = String(Number(sessionStorage.pmsLoads || 0) + 1)",
        ))
        .await?;
    tab.run("globalThis.__pmsSamePage = true").await?;

    deploy_next_build(&site)?;
    tab.run(
        "navigator.serviceWorker.getRegistration().then((registration) => registration.update())",
    )
    .await?;
    tab.wait_for_text(".banner-update p", "Update ready")
        .await?;
    // The new worker is installed and waiting; the old one still serves.
    let (waiting, cache_names, same): (bool, Vec<String>, bool) = tab
        .eval(
            r#"Promise.all([navigator.serviceWorker.getRegistration(), caches.keys()]).then(
  ([registration, names]) => [Boolean(registration.waiting), names.sort(),
    globalThis.__pmsSamePage === true])"#,
        )
        .await?;
    assert!(waiting, "the new worker should wait");
    assert!(same, "the page reloaded before the user asked");
    assert_eq!(
        cache_names.len(),
        2,
        "the new cache sits beside the old: {cache_names:?}"
    );
    assert!(cache_names.contains(&first[0]), "{cache_names:?}");

    let mut loads = tab.page().event_listener::<EventLoadEventFired>().await?;
    tab.click(".banner-update button").await?;
    match tokio::time::timeout(std::time::Duration::from_secs(15), loads.next()).await {
        Ok(Some(_)) => {}
        _ => return Err(Error::new("tapping Reload didn't reload the page")),
    }
    wait_for_screen(&tab, "Scan").await?;
    // Waits for the new worker to control the page, then reads the state.
    tab.service_worker().await?;
    let (documents, same, waiting, updates, names, next): (
        String,
        bool,
        bool,
        u32,
        Vec<String>,
        bool,
    ) = tab
        .eval(
            r#"Promise.all([navigator.serviceWorker.getRegistration(), caches.keys()]).then(
  async ([registration, names]) => [
    sessionStorage.pmsLoads,
    globalThis.__pmsSamePage === true,
    Boolean(registration.waiting),
    document.querySelectorAll(".banner-update").length,
    names,
    await caches.match("./next-build.txt").then((hit) => Boolean(hit)),
  ])"#,
        )
        .await?;
    assert_eq!(documents, "1", "the page should reload exactly once");
    assert!(!same, "the page didn't reload");
    assert!(!waiting, "the new worker is still waiting");
    assert_eq!(updates, 0);
    assert_eq!(names.len(), 1, "the old cache should be gone: {names:?}");
    assert_ne!(names[0], first[0]);
    assert!(next, "the new build's files are served from its cache");

    // Offline now, the new version is what loads.
    go_offline(&tab, true).await?;
    tab.goto(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    go_offline(&tab, false).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn the_app_can_be_installed() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    tab.service_worker().await?;

    let result = tab.page().execute(GetInstallabilityErrorsParams {}).await?;
    assert!(
        result.result.installability_errors.is_empty(),
        "{:#?}",
        result.result.installability_errors
    );

    // The headless shell answers the call above with no errors even for a
    // page with no manifest at all, so it can't fail on its own. These
    // checks do: the browser's own parse of the manifest, against what
    // Chrome requires of an installable app (a name, a start URL, a
    // standalone display and a 192 and a 512 px PNG icon).
    let manifest = tab.page().execute(GetAppManifestParams::default()).await?;
    let manifest = manifest.result;
    assert!(
        manifest.url.ends_with("/manifest.webmanifest"),
        "the page's manifest: {:?}",
        manifest.url
    );
    assert!(manifest.errors.is_empty(), "{:#?}", manifest.errors);
    let data: serde_json::Value = serde_json::from_str(manifest.data.as_deref().unwrap_or("null"))
        .map_err(|err| Error::new(format!("the manifest isn't JSON: {err}")))?;
    assert_eq!(data["display"], "standalone");
    assert_eq!(data["start_url"], "./");
    assert_eq!(data["scope"], "./");
    assert!(data["name"].as_str().is_some_and(|name| !name.is_empty()));
    assert!(
        data["short_name"]
            .as_str()
            .is_some_and(|name| !name.is_empty())
    );
    let icons = data["icons"].as_array().cloned().unwrap_or_default();
    for (sizes, purpose) in [
        ("192x192", "any"),
        ("512x512", "any"),
        ("192x192", "maskable"),
        ("512x512", "maskable"),
    ] {
        assert!(
            icons.iter().any(|icon| icon["sizes"] == sizes
                && icon["purpose"] == purpose
                && icon["type"] == "image/png"),
            "no {sizes} {purpose} PNG icon in {icons:#?}"
        );
    }
    let theme: String = tab
        .eval(
            r#"[...document.querySelectorAll("meta[name=theme-color]")]
  .map((meta) => `${meta.media}|${meta.content}`).join(";")"#,
        )
        .await?;
    assert_eq!(theme, "|#ffffff;(prefers-color-scheme: dark)|#121212");

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn the_icons_load_as_pngs_of_their_size() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;

    // Each icon the manifest lists and each the head links, with the size
    // its declaration promises (none for a head link without one).
    #[derive(serde::Deserialize, Debug)]
    struct Icon {
        src: String,
        status: u16,
        content_type: String,
        declared: String,
        actual: String,
        purpose: String,
    }
    let icons: Vec<Icon> = tab
        .eval(
            r#"(async () => {
  const link = document.querySelector("link[rel=manifest]");
  const manifest = await fetch(link.href).then((response) => response.json());
  const declared = manifest.icons.map((icon) => ({
    url: new URL(icon.src, link.href).href, sizes: icon.sizes, purpose: icon.purpose }));
  for (const el of document.querySelectorAll("link[rel=icon], link[rel=apple-touch-icon]")) {
    declared.push({ url: el.href, sizes: el.sizes.value, purpose: el.rel });
  }
  return Promise.all(declared.map(async (icon) => {
    const response = await fetch(icon.url);
    const bitmap = await createImageBitmap(await response.blob());
    return { src: icon.url, status: response.status,
      content_type: response.headers.get("content-type"), declared: icon.sizes,
      actual: `${bitmap.width}x${bitmap.height}`, purpose: icon.purpose };
  }));
})()"#,
        )
        .await?;
    let purposes: Vec<&str> = icons.iter().map(|icon| icon.purpose.as_str()).collect();
    assert_eq!(
        purposes,
        [
            "any",
            "any",
            "maskable",
            "maskable",
            "icon",
            "apple-touch-icon"
        ],
        "{icons:#?}"
    );
    for icon in &icons {
        assert_eq!(icon.status, 200, "{icon:#?}");
        assert_eq!(icon.content_type, "image/png", "{icon:#?}");
        assert_eq!(icon.declared, icon.actual, "{icon:#?}");
        assert!(icon.src.starts_with(&server.url("")), "{icon:#?}");
    }

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}
