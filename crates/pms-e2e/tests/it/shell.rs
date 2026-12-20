//! The app shell (T30): routes, history, focus, the "I'm at" picker, the
//! banners and the layout at 320 × 568.
//!
//! [`wait_for_screen`] knows a screen by the page title the shell sets
//! ("Purchases – Price Match Scanner"), not by its heading, so each screen
//! may word its own `h1`.

use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::network::OverrideNetworkStateParams;
use chromiumoxide::cdp::browser_protocol::page::{
    EventLoadEventFired, FontSizes, SetFontSizesParams,
};
use futures::StreamExt as _;
use pms_e2e::{Answer, BASE, Error, Launch, NetworkLog, Request, Result, StaticServer, Tab};

use crate::support::TempDir;

/// What the shell shows for a product link with a bad barcode number.
const BAD_PRODUCT_LINK: &str =
    "That product link has a barcode number that isn't valid. Scan the barcode or type its number.";

/// How long a screen change may take.
const SCREEN_WAIT: Duration = Duration::from_secs(15);

/// Waits until the page shows `screen` (its name in the page title), with
/// exactly one `h1` that is new since the last call and has the focus.
/// Re-checks on DOM mutations and focus changes, never by sleeping.
pub(crate) async fn wait_for_screen(tab: &Tab, screen: &str) -> Result<()> {
    let title = js(&format!("{screen} – Price Match Scanner"));
    let script = format!(
        r#"new Promise((resolve) => {{
  let done = false;
  const ready = () => {{
    const headings = document.querySelectorAll("h1");
    return document.title === {title} && headings.length === 1
      && document.activeElement === headings[0] && headings[0] !== globalThis.__pmsHeading;
  }};
  const check = () => {{ if (ready()) finish(true); }};
  const observer = new MutationObserver(check);
  const timer = setTimeout(() => finish(false), {ms});
  function finish(ok) {{
    if (done) return;
    done = true;
    observer.disconnect();
    removeEventListener("focusin", check, true);
    clearTimeout(timer);
    if (ok) globalThis.__pmsHeading = document.querySelector("h1");
    resolve(ok);
  }}
  observer.observe(document, {{ subtree: true, childList: true, attributes: true, characterData: true }});
  addEventListener("focusin", check, true);
  check();
}})"#,
        ms = SCREEN_WAIT.as_millis()
    );
    if tab.eval::<bool>(&script).await? {
        return Ok(());
    }
    let found: String = tab
        .eval(
            r#"(() => {
  const headings = [...document.querySelectorAll("h1")].map((h) => JSON.stringify(h.textContent.trim()));
  const focus = document.activeElement;
  return `title ${JSON.stringify(document.title)}, h1 ${headings.join(" ") || "none"}, `
    + `focus on ${focus ? focus.tagName.toLowerCase() + "." + [...focus.classList].join(".") : "nothing"}`;
})()"#,
        )
        .await?;
    // A wait that fails at once saves a screenshot, the HTML and a report.
    let saved = match tab.wait_for_within("false", Duration::ZERO).await {
        Err(err) => err.to_string(),
        Ok(()) => String::new(),
    };
    Err(Error::new(format!(
        "waited {} ms for the {screen} screen with its h1 focused; found {found}\n{saved}",
        SCREEN_WAIT.as_millis()
    )))
}

/// Every request in `log`, after checking each went to `server` and was
/// let through: nothing reached any other origin.
pub(crate) fn assert_only_static_server(log: &NetworkLog, server: &StaticServer) -> Vec<Request> {
    let requests = log.requests();
    let origin = format!("{}/", server.origin());
    let elsewhere: Vec<&Request> = requests
        .iter()
        .filter(|request| request.answer != Answer::Server || !request.url.starts_with(&origin))
        .collect();
    assert!(
        elsewhere.is_empty(),
        "requests beyond the static server: {elsewhere:#?}"
    );
    requests
}

/// `text` as a JavaScript string literal.
fn js(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

/// Changes the hash as typing it into the address bar would.
async fn type_hash(tab: &Tab, hash: &str) -> Result<()> {
    tab.run(&format!("location.hash = {}", js(hash))).await
}

/// Waits for `screen`, then checks the address bar shows `hash` and the nav
/// marks `current` (the href of its link), or no link.
async fn shows(tab: &Tab, screen: &str, hash: &str, current: Option<&str>) -> Result<()> {
    wait_for_screen(tab, screen).await?;
    let shown: String = tab.eval("location.hash").await?;
    assert_eq!(shown, hash, "the address bar on the {screen} screen");
    let marked: Vec<String> = tab
        .eval(
            r#"[...document.querySelectorAll("nav a[aria-current='page']")]
  .map((link) => link.getAttribute("href"))"#,
        )
        .await?;
    let expected: Vec<String> = current.into_iter().map(str::to_owned).collect();
    assert_eq!(marked, expected, "the current link on the {screen} screen");
    Ok(())
}

/// Clicks the nav's link to `hash`, as a user would.
async fn tap_nav(tab: &Tab, hash: &str) -> Result<()> {
    tab.click(&format!("nav a[href='{hash}']")).await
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

/// Sets the browser's default text size in px (16 is 100%), as a user's
/// text-size setting does, and waits a frame for the page to follow.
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

/// Fails if anything sticks out sideways or scrolls sideways (the page, or
/// any element), or if the nav covers the focused element. Saves a
/// screenshot named after `what` if so.
async fn assert_fits(tab: &Tab, what: &str) -> Result<()> {
    let found: Vec<String> = tab
        .eval(
            r#"(() => {
  const width = document.documentElement.clientWidth;
  const name = (el) => el.tagName.toLowerCase() + [...el.classList].map((c) => "." + c).join("");
  const found = [];
  if (document.documentElement.scrollWidth > width) {
    found.push(`the page is ${document.documentElement.scrollWidth} px wide in ${width} px`);
  }
  const focus = document.activeElement;
  const nav = document.querySelector(".app-nav");
  if (focus && focus !== document.body && nav && !nav.contains(focus) && !focus.closest("dialog")) {
    const a = focus.getBoundingClientRect();
    const b = nav.getBoundingClientRect();
    if (a.bottom > b.top && a.top < b.bottom && a.right > b.left && a.left < b.right) {
      found.push(`the nav covers the focused ${name(focus)}`);
    }
  }
  for (const el of document.querySelectorAll("body *")) {
    const box = el.getBoundingClientRect();
    if (box.width > 1 && box.height > 1 && (box.left < -0.5 || box.right > width + 0.5)) {
      found.push(`${name(el)} spans ${Math.round(box.left)} to ${Math.round(box.right)} px`);
    }
    const overflow = getComputedStyle(el).overflowX;
    if ((overflow === "auto" || overflow === "scroll") && el.scrollWidth > el.clientWidth) {
      found.push(`${name(el)} scrolls sideways`);
    }
  }
  return found;
})()"#,
        )
        .await?;
    if found.is_empty() {
        return Ok(());
    }
    let shot = tab.screenshot(what).await?;
    Err(Error::new(format!(
        "{what} doesn't fit 320 px:\n  {}\n  screenshot: {}",
        found.join("\n  "),
        shot.display()
    )))
}

#[tokio::test]
async fn the_nav_reaches_every_screen() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;

    shows(&tab, "Scan", "", Some("#/scan")).await?;
    tap_nav(&tab, "#/purchases").await?;
    shows(&tab, "Purchases", "#/purchases", Some("#/purchases")).await?;
    tap_nav(&tab, "#/settings").await?;
    shows(&tab, "Settings", "#/settings", Some("#/settings")).await?;
    tap_nav(&tab, "#/scan").await?;
    shows(&tab, "Scan", "#/scan", Some("#/scan")).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn typed_and_linked_hashes_reach_every_screen() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("#/settings")).await?;

    shows(&tab, "Settings", "#/settings", Some("#/settings")).await?;
    type_hash(&tab, "#/purchases").await?;
    shows(&tab, "Purchases", "#/purchases", Some("#/purchases")).await?;
    type_hash(&tab, "#/scan").await?;
    shows(&tab, "Scan", "#/scan", Some("#/scan")).await?;
    // Loose spellings show their screen, and the address bar is corrected.
    type_hash(&tab, "#settings").await?;
    shows(&tab, "Settings", "#/settings", Some("#/settings")).await?;
    type_hash(&tab, "#/").await?;
    shows(&tab, "Scan", "#/scan", Some("#/scan")).await?;
    tab.assert_clean().await?;

    let linked = session.open(&server.url("#/purchases")).await?;
    shows(&linked, "Purchases", "#/purchases", Some("#/purchases")).await?;
    linked.assert_clean().await?;

    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

/// The product and card screens, which the nav doesn't link to. They will
/// look things up once T34 and T35 land; this test then needs fixtures.
#[tokio::test]
async fn product_and_card_links_open_their_screens() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    small_phone(&tab).await?;
    shows(&tab, "Scan", "", Some("#/scan")).await?;

    type_hash(&tab, "#/p/00012345678905").await?;
    shows(&tab, "Product", "#/p/00012345678905", None).await?;
    assert_fits(&tab, "product").await?;
    // A 12-digit UPC is the same product as its 14-digit GTIN.
    type_hash(&tab, "#/p/036000291452").await?;
    shows(&tab, "Product", "#/p/00036000291452", None).await?;

    // An offer id is text, escaped in the hash and never markup.
    tab.run(r##"location.hash = "#/card/" + encodeURIComponent("<img src=x onerror=alert(1)>")"##)
        .await?;
    shows(
        &tab,
        "Cashier card",
        "#/card/%3Cimg%20src%3Dx%20onerror%3Dalert%281%29%3E",
        None,
    )
    .await?;
    let images: u32 = tab.eval("document.images.length").await?;
    assert_eq!(images, 0);
    assert_fits(&tab, "card").await?;
    type_hash(&tab, "#/card/a/b").await?;
    shows(&tab, "Cashier card", "#/card/a%2Fb", None).await?;

    tab.run("history.back()").await?;
    shows(
        &tab,
        "Cashier card",
        "#/card/%3Cimg%20src%3Dx%20onerror%3Dalert%281%29%3E",
        None,
    )
    .await?;
    tab.run("history.back()").await?;
    shows(&tab, "Product", "#/p/00036000291452", None).await?;
    tab.assert_clean().await?;

    let linked = session.open(&server.url("#/p/00012345678905")).await?;
    shows(&linked, "Product", "#/p/00012345678905", None).await?;
    linked.assert_clean().await?;

    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn back_and_forward_retrace_the_screens() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;

    shows(&tab, "Scan", "", Some("#/scan")).await?;
    tap_nav(&tab, "#/purchases").await?;
    shows(&tab, "Purchases", "#/purchases", Some("#/purchases")).await?;
    tap_nav(&tab, "#/settings").await?;
    shows(&tab, "Settings", "#/settings", Some("#/settings")).await?;

    tab.run("history.back()").await?;
    shows(&tab, "Purchases", "#/purchases", Some("#/purchases")).await?;
    tab.run("history.back()").await?;
    shows(&tab, "Scan", "", Some("#/scan")).await?;
    tab.run("history.forward()").await?;
    shows(&tab, "Purchases", "#/purchases", Some("#/purchases")).await?;
    tab.run("history.forward()").await?;
    shows(&tab, "Settings", "#/settings", Some("#/settings")).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn unknown_hashes_and_bad_barcodes_go_to_scan() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("#/purchases")).await?;
    shows(&tab, "Purchases", "#/purchases", Some("#/purchases")).await?;

    // Unknown: Scan, quietly.
    type_hash(&tab, "#/nowhere").await?;
    shows(&tab, "Scan", "#/scan", Some("#/scan")).await?;
    let notices: u32 = tab
        .eval("document.querySelectorAll('.banner-notice').length")
        .await?;
    assert_eq!(notices, 0);

    // A bad check digit: Scan, with a notice until it is dismissed.
    tap_nav(&tab, "#/settings").await?;
    shows(&tab, "Settings", "#/settings", Some("#/settings")).await?;
    type_hash(&tab, "#/p/00012345678906").await?;
    shows(&tab, "Scan", "#/scan", Some("#/scan")).await?;
    tab.wait_for_text(".banner-notice p", BAD_PRODUCT_LINK)
        .await?;
    tab.click(".banner-notice button").await?;
    tab.wait_for("!document.querySelector('.banner-notice')")
        .await?;
    tab.assert_clean().await?;

    let linked = session.open(&server.url("#/p/123")).await?;
    shows(&linked, "Scan", "#/scan", Some("#/scan")).await?;
    linked
        .wait_for_text(".banner-notice p", BAD_PRODUCT_LINK)
        .await?;
    linked.assert_clean().await?;

    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn picking_a_store_shows_it_in_the_header() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    shows(&tab, "Scan", "", Some("#/scan")).await?;
    tab.wait_for_text(".store-button", "Pick your store")
        .await?;

    tab.click(".store-button").await?;
    tab.wait_for("document.querySelector('dialog.picker').open")
        .await?;
    let stores: u32 = tab
        .eval("document.querySelectorAll('.picker-list button').length")
        .await?;
    assert!(stores >= 40, "{stores} stores");
    tab.page()
        .find_element("#store-filter")
        .await?
        .click()
        .await?
        .type_str("depot")
        .await?;
    tab.wait_for("document.querySelectorAll('.picker-list button').length === 2")
        .await?;
    let names: Vec<String> = tab
        .eval("[...document.querySelectorAll('.picker-list button')].map((b) => b.textContent.trim())")
        .await?;
    assert_eq!(names, ["The Home Depot", "Office Depot/OfficeMax"]);
    tab.click(".picker-list li:first-child button").await?;
    tab.wait_for("!document.querySelector('dialog.picker').open")
        .await?;
    tab.wait_for_text(".store-button", "I'm at The Home Depot")
        .await?;

    // The header shows it on every screen, and the picker marks it.
    tap_nav(&tab, "#/purchases").await?;
    shows(&tab, "Purchases", "#/purchases", Some("#/purchases")).await?;
    tab.wait_for_text(".store-button", "I'm at The Home Depot")
        .await?;
    tab.click(".store-button").await?;
    tab.wait_for("document.querySelector('dialog.picker').open")
        .await?;
    let filter: String = tab
        .eval("document.querySelector('#store-filter').value")
        .await?;
    assert_eq!(filter, "", "the filter starts empty each time");
    tab.wait_for_text(".picker-list button[aria-current='true']", "The Home Depot")
        .await?;
    tab.page()
        .find_element("#store-filter")
        .await?
        .click()
        .await?
        .type_str("zzz")
        .await?;
    tab.wait_for("!document.querySelector('.picker-empty').hidden")
        .await?;
    tab.click(".picker-head button").await?;
    tab.wait_for("!document.querySelector('dialog.picker').open")
        .await?;
    tab.wait_for_text(".store-button", "I'm at The Home Depot")
        .await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn every_screen_fits_a_small_phone() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    small_phone(&tab).await?;
    shows(&tab, "Scan", "", Some("#/scan")).await?;

    // At the default text size, then at 200%, set as a user would set it
    // in the browser. Each round starts and ends on Scan.
    for px in [16, 32] {
        let text = format!("{}%", px * 100 / 16);
        text_size(&tab, px).await?;
        assert_fits(&tab, &format!("scan at {text}")).await?;
        tap_nav(&tab, "#/purchases").await?;
        shows(&tab, "Purchases", "#/purchases", Some("#/purchases")).await?;
        assert_fits(&tab, &format!("purchases at {text}")).await?;
        tap_nav(&tab, "#/settings").await?;
        shows(&tab, "Settings", "#/settings", Some("#/settings")).await?;
        assert_fits(&tab, &format!("settings at {text}")).await?;

        // The longest banner, and the picker over it.
        type_hash(&tab, "#/p/00012345678906").await?;
        shows(&tab, "Scan", "#/scan", Some("#/scan")).await?;
        tab.wait_for_text(".banner-notice p", BAD_PRODUCT_LINK)
            .await?;
        assert_fits(&tab, &format!("the notice at {text}")).await?;
        tab.click(".store-button").await?;
        tab.wait_for("document.querySelector('dialog.picker').open")
            .await?;
        assert_fits(&tab, &format!("the picker at {text}")).await?;
        tab.click(".picker-head button").await?;
        tab.wait_for("!document.querySelector('dialog.picker').open")
            .await?;
        tab.click(".banner-notice button").await?;
        tab.wait_for("!document.querySelector('.banner-notice')")
            .await?;
    }

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn the_offline_banner_follows_the_connection() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    shows(&tab, "Scan", "", Some("#/scan")).await?;
    let offline: u32 = tab
        .eval("document.querySelectorAll('.banner-offline').length")
        .await?;
    assert_eq!(offline, 0);

    tab.page()
        .execute(OverrideNetworkStateParams::new(true, 0.0, -1.0, -1.0))
        .await?;
    tab.wait_for_text(".banner-offline p", "Offline — showing saved data")
        .await?;
    tab.page()
        .execute(OverrideNetworkStateParams::new(false, 0.0, -1.0, -1.0))
        .await?;
    tab.wait_for("!document.querySelector('.banner-offline')")
        .await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

/// Passes against both builds: a test-clock build (`--features test-clock`)
/// takes today from `?today=`, and any other build ignores it.
#[tokio::test]
async fn only_a_test_build_takes_today_from_the_address() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session
        .open(&server.url("?today=2027-02-14#/purchases"))
        .await?;
    shows(&tab, "Purchases", "#/purchases", Some("#/purchases")).await?;
    let today: Option<String> = tab
        .eval("document.documentElement.dataset.today ?? null")
        .await?;
    if let Some(today) = today {
        assert_eq!(today, "2027-02-14");
        // Anything but a real date in that one shape is today's date.
        let other = session
            .open(&server.url("?today=2027-02-30#/purchases"))
            .await?;
        shows(&other, "Purchases", "#/purchases", Some("#/purchases")).await?;
        let (shown, local): (Option<String>, String) = other
            .eval(
                r#"(() => {
  const now = new Date();
  const pad = (n) => String(n).padStart(2, "0");
  return [document.documentElement.dataset.today ?? null,
    `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`];
})()"#,
            )
            .await?;
        assert_eq!(shown, Some(local));
        other.assert_clean().await?;
    }
    tab.assert_clean().await?;

    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

/// A new version waits until the user taps Reload; then the page reloads
/// under the new service worker.
#[tokio::test]
async fn a_new_version_waits_for_the_user() -> Result<()> {
    let site = TempDir::new("update");
    for entry in std::fs::read_dir(pms_e2e::dist_dir())? {
        let entry = entry?;
        std::fs::copy(entry.path(), site.path().join(entry.file_name()))?;
    }
    let server = StaticServer::start(site.path(), BASE).await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    shows(&tab, "Scan", "", Some("#/scan")).await?;
    tab.service_worker().await?;
    let updates: u32 = tab
        .eval("document.querySelectorAll('.banner-update').length")
        .await?;
    assert_eq!(updates, 0);

    // The next build: its service worker differs.
    let worker = site.path().join("sw.js");
    let mut script = std::fs::read_to_string(&worker)?;
    script.push_str("\n// the next build\n");
    std::fs::write(&worker, script)?;
    tab.run("globalThis.__pmsSamePage = true").await?;
    tab.run(
        "navigator.serviceWorker.getRegistration().then((registration) => registration.update())",
    )
    .await?;
    tab.wait_for_text(".banner-update p", "Update ready")
        .await?;
    let same: bool = tab.eval("globalThis.__pmsSamePage === true").await?;
    assert!(same, "the page reloaded before the user asked");

    let mut loads = tab.page().event_listener::<EventLoadEventFired>().await?;
    tab.click(".banner-update button").await?;
    match tokio::time::timeout(SCREEN_WAIT, loads.next()).await {
        Ok(Some(_)) => {}
        _ => return Err(Error::new("tapping Reload didn't reload the page")),
    }
    shows(&tab, "Scan", "", Some("#/scan")).await?;
    let (same, waiting, updates): (bool, bool, u32) = tab
        .eval(
            r#"navigator.serviceWorker.getRegistration().then((registration) => [
  globalThis.__pmsSamePage === true,
  Boolean(registration.waiting),
  document.querySelectorAll(".banner-update").length,
])"#,
        )
        .await?;
    assert!(!same, "the page didn't reload");
    assert!(!waiting, "the new worker is still waiting");
    assert_eq!(updates, 0);

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}
