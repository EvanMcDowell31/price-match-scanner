//! Purchases, windows and .ics (T37): flow 5, with the test clock (docs/PLAN.md 7.3, A4).
//!
//! The card's fixed offer exists only in a `test-clock` build (`cargo xtask
//! dist --base /price-match-scanner/ --features test-clock --out dist-e2e`,
//! then `PMS_DIST=dist-e2e`); against the production build each test returns
//! at once. The fixture is a Best Buy shopper's card: Best Buy's own window is
//! 15 days from receipt, the holiday terms stretch it to 2027-01-15 for a
//! purchase on 2026-12-20, and its competitor window has a note and no last
//! day, so one reminder.

use chromiumoxide::cdp::browser_protocol::browser::{
    SetDownloadBehaviorBehavior, SetDownloadBehaviorParams,
};
use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use pms_e2e::{Error, Launch, Result, Session, StaticServer, Tab};

use crate::shell::{assert_only_static_server, wait_for_screen};

const CARD: &str = "test-fixture-card";

/// `text` as a JavaScript string literal.
fn js(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

/// Opens the card as the test clock sees `today`. `None` in a production
/// build, which has no fixed offers.
async fn open_card(session: &Session, server: &StaticServer, today: &str) -> Result<Option<Tab>> {
    let tab = session
        .open(&server.url(&format!("?today={today}#/card/{CARD}")))
        .await?;
    wait_for_screen(&tab, "Cashier card").await?;
    let test_build: bool = tab
        .eval("document.documentElement.hasAttribute('data-today')")
        .await?;
    Ok(test_build.then_some(tab))
}

/// Types `value` into the field `selector` the way a user's input event does.
async fn fill(tab: &Tab, selector: &str, value: &str) -> Result<()> {
    tab.wait_for_selector(selector).await?;
    tab.run(&format!(
        r#"(() => {{
  const el = document.querySelector({selector});
  el.value = {value};
  el.dispatchEvent(new Event("input", {{ bubbles: true }}));
  el.dispatchEvent(new Event("change", {{ bubbles: true }}));
}})()"#,
        selector = js(selector),
        value = js(value),
    ))
    .await
}

/// The trimmed text of every element matching `selector`.
async fn texts(tab: &Tab, selector: &str) -> Result<Vec<String>> {
    tab.eval(&format!(
        "[...document.querySelectorAll({})].map((el) => el.textContent.trim())",
        js(selector)
    ))
    .await
}

/// Records a purchase from the card: price, day bought, and a receipt day.
async fn record_purchase(tab: &Tab, bought: &str, received: &str) -> Result<()> {
    let closed: bool = tab
        .eval("document.querySelector('#bought-form').hidden")
        .await?;
    if closed {
        tab.click(".bought-open").await?;
    }
    tab.wait_for("!document.querySelector('#bought-form').hidden")
        .await?;
    fill(tab, "#bought-price", "265.99").await?;
    fill(tab, "#bought-date", bought).await?;
    if !received.is_empty() {
        fill(tab, "#bought-received", received).await?;
    }
    fill(tab, "#bought-note", "Gift receipt in the car").await?;
    tab.click(".bought-save").await?;
    wait_for_screen(tab, "Purchases").await
}

#[tokio::test]
async fn the_card_form_checks_what_it_is_given() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, "2026-12-20").await? else {
        return Ok(());
    };
    tab.click(".bought-open").await?;
    tab.wait_for("!document.querySelector('#bought-form').hidden")
        .await?;
    // The day starts as today, and the price as the card's ask.
    let day: String = tab
        .eval("document.querySelector('#bought-date').value")
        .await?;
    assert_eq!(day, "2026-12-20");
    let ask: String = tab
        .eval("document.querySelector('#bought-price').value")
        .await?;
    assert!(!ask.is_empty(), "the price starts as the card's ask");

    fill(&tab, "#bought-price", "free").await?;
    tab.click(".bought-save").await?;
    tab.wait_for("document.querySelector('#bought-price-error').textContent.trim() !== ''")
        .await?;
    assert_eq!(
        texts(&tab, "#bought-price-error").await?,
        ["a price can't contain 'f': use digits, one decimal point and commas between thousands"]
    );

    fill(&tab, "#bought-price", "265.99").await?;
    fill(&tab, "#bought-received", "2026-12-19").await?;
    tab.click(".bought-save").await?;
    tab.wait_for("document.querySelector('#bought-received-error').textContent.trim() !== ''")
        .await?;
    assert_eq!(
        texts(&tab, "#bought-received-error").await?,
        ["That day is before the day you bought it."]
    );
    let hash: String = tab.eval("location.hash").await?;
    assert_eq!(hash, format!("#/card/{CARD}"), "nothing was saved");

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a_purchase_shows_its_windows_and_downloads_one_reminder_each() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, "2026-12-20").await? else {
        return Ok(());
    };
    // A download would land in a folder; refuse it, and read the Blob instead.
    tab.page()
        .execute(SetDownloadBehaviorParams::new(
            SetDownloadBehaviorBehavior::Deny,
        ))
        .await?;

    record_purchase(&tab, "2026-12-20", "2026-12-22").await?;
    tab.wait_for_selector(".purchase").await?;
    assert_eq!(
        texts(&tab, ".purchase-name").await?,
        ["Wireless noise-cancelling headphones"]
    );
    assert_eq!(texts(&tab, ".purchase-store").await?, ["Best Buy"]);
    let paid = texts(&tab, ".purchase-paid").await?;
    assert!(
        paid[0].starts_with("Paid $265.99 on Sunday, December 20, 2026"),
        "{paid:?}"
    );

    // Two windows: the store's own, with its last day, and the competitor
    // one, which has no last day.
    let windows: u32 = tab
        .eval("document.querySelectorAll('.window').length")
        .await?;
    assert_eq!(windows, 2);
    let days: Vec<String> = tab
        .eval("[...document.querySelectorAll('.window time')].map((t) => t.dateTime)")
        .await?;
    assert_eq!(days, ["2027-01-15"]);
    assert_eq!(
        texts(&tab, ".window-status").await?,
        ["● 26 days left", "? Check the store's policy"]
    );
    let competitor = texts(&tab, ".window-unknown").await?;
    assert!(
        competitor[0].contains("Check the store's policy")
            && competitor[0].contains("No calendar reminder"),
        "{competitor:?}"
    );
    let refund = texts(&tab, ".window-paid").await?;
    assert!(
        refund.iter().all(|line| line.contains("The policy")),
        "{refund:?}"
    );

    // Catch what the page hands the browser: its Blob's text, the link's
    // file name, and whether the URL was revoked.
    tab.run(
        r#"(() => {
  const seen = { urls: [], types: [], texts: [], revoked: [], links: [] };
  globalThis.__ics = seen;
  const create = URL.createObjectURL.bind(URL);
  URL.createObjectURL = (blob) => {
    const url = create(blob);
    seen.urls.push(url);
    seen.types.push(blob.type);
    // The page's CSP has no connect-src for blob:, so read the Blob itself.
    seen.texts.push(blob.text());
    return url;
  };
  const revoke = URL.revokeObjectURL.bind(URL);
  URL.revokeObjectURL = (url) => { seen.revoked.push(url); revoke(url); };
  document.addEventListener("click", (event) => {
    const link = event.target.closest && event.target.closest("a[download]");
    if (link) seen.links.push({ name: link.download, href: link.href });
  }, true);
})()"#,
    )
    .await?;
    tab.click(".purchase-calendar").await?;
    // The revoke comes a tick after the click, with no DOM change to watch.
    let revoked: bool = tab
        .eval(
            r#"new Promise((resolve) => {
  const deadline = Date.now() + 10000;
  const check = () => {
    if (globalThis.__ics.revoked.length === 1) resolve(true);
    else if (Date.now() > deadline) resolve(false);
    else setTimeout(check, 20);
  };
  check();
})"#,
        )
        .await?;
    assert!(revoked, "the Blob URL was not revoked");
    let ics: String = tab.eval("globalThis.__ics.texts[0]").await?;
    let kind: String = tab.eval("globalThis.__ics.types[0]").await?;
    let name: String = tab.eval("globalThis.__ics.links[0].name").await?;
    let same: bool = tab
        .eval("globalThis.__ics.links[0].href === globalThis.__ics.urls[0] && globalThis.__ics.revoked[0] === globalThis.__ics.urls[0]")
        .await?;
    assert!(
        same,
        "the link points at the Blob URL, which is then revoked"
    );
    assert_eq!(kind, "text/calendar");
    assert!(
        name.starts_with("price-match-windows-2026-12-20-") && name.ends_with(".ics"),
        "{name}"
    );
    assert_eq!(ics.matches("BEGIN:VEVENT\r\n").count(), 1, "{ics}");
    assert!(ics.starts_with("BEGIN:VCALENDAR\r\n"), "{ics}");
    assert!(ics.contains("DTSTART;VALUE=DATE:20270115\r\n"), "{ics}");
    assert!(ics.contains("DTEND;VALUE=DATE:20270116\r\n"), "{ics}");
    assert!(
        ics.contains("-own-price-drop@price-match-scanner\r\n"),
        "{ics}"
    );
    assert!(!ics.contains("competitor-price-drop"), "{ics}");
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn days_left_follow_the_test_clock_through_the_last_day() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, "2026-12-20").await? else {
        return Ok(());
    };
    record_purchase(&tab, "2026-12-20", "").await?;
    tab.wait_for_selector(".purchase").await?;
    let first = texts(&tab, ".window-status").await?;
    assert_eq!(first[0], "● 26 days left");

    // The same purchase, seen on other days (the saved data stays).
    for (today, status) in [
        ("2027-01-14", "● 1 day left"),
        ("2027-01-15", "● Last day is today"),
        ("2027-01-16", "○ Closed yesterday"),
        ("2027-02-01", "○ Closed 17 days ago"),
    ] {
        tab.goto(&server.url(&format!("?today={today}#/purchases")))
            .await?;
        wait_for_screen(&tab, "Purchases").await?;
        tab.wait_for_selector(".purchase").await?;
        assert_eq!(
            texts(&tab, ".window-status").await?[0],
            status,
            "on {today}"
        );
    }
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn deleting_a_purchase_asks_first_and_it_stays_gone_after_a_reload() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, "2026-12-20").await? else {
        return Ok(());
    };
    record_purchase(&tab, "2026-12-20", "").await?;
    tab.wait_for_selector(".purchase").await?;

    // Asked first: "Keep it" leaves the purchase.
    tab.click(".purchase-delete").await?;
    tab.wait_for("!document.querySelector('.purchase-confirm').hidden")
        .await?;
    let delete_hidden: bool = tab
        .eval("document.querySelector('.purchase-delete').hidden")
        .await?;
    assert!(delete_hidden);
    let keep = ".purchase-confirm button:not(.purchase-delete-yes)";
    tab.click(keep).await?;
    tab.wait_for("document.querySelector('.purchase-confirm').hidden")
        .await?;
    let count: u32 = tab
        .eval("document.querySelectorAll('.purchase').length")
        .await?;
    assert_eq!(count, 1);

    tab.click(".purchase-delete").await?;
    tab.wait_for("!document.querySelector('.purchase-confirm').hidden")
        .await?;
    tab.click(".purchase-delete-yes").await?;
    tab.wait_for_selector(".purchases-empty").await?;
    let count: u32 = tab
        .eval("document.querySelectorAll('.purchase').length")
        .await?;
    assert_eq!(count, 0);

    // A new query is a full page load, as a reload is.
    tab.goto(&server.url("?today=2026-12-21#/purchases"))
        .await?;
    wait_for_screen(&tab, "Purchases").await?;
    tab.wait_for_selector(".purchases-empty").await?;
    let count: u32 = tab
        .eval("document.querySelectorAll('.purchase').length")
        .await?;
    assert_eq!(count, 0, "gone after a reload");
    let empty = texts(&tab, ".purchases-empty").await?;
    assert!(empty[0].contains("I bought it"), "{empty:?}");

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn the_empty_screen_says_how_to_add_a_purchase() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("#/purchases")).await?;
    wait_for_screen(&tab, "Purchases").await?;
    tab.wait_for_selector(".purchases-empty").await?;
    let empty = texts(&tab, ".purchases-empty").await?;
    assert!(
        empty[0].contains("cashier card") && empty[0].contains("I bought it"),
        "{empty:?}"
    );
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a_member_tier_from_settings_lengthens_the_stores_own_window() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, "2026-12-20").await? else {
        return Ok(());
    };
    // Best Buy's paid members get 60 days (data/overlay/best-buy.toml), past
    // the holiday terms' 15 January.
    tab.run("location.hash = '#/settings'").await?;
    wait_for_screen(&tab, "Settings").await?;
    tab.wait_for_selector("[data-settings-ready=true]").await?;
    fill(&tab, "#tier-best-buy", "My Best Buy Plus or Total").await?;
    tab.run(&format!(
        "location.hash = {}",
        js(&format!("#/card/{CARD}"))
    ))
    .await?;
    wait_for_screen(&tab, "Cashier card").await?;
    tab.click(".bought-open").await?;
    tab.wait_for("!document.querySelector('#bought-form').hidden")
        .await?;
    assert_eq!(
        texts(&tab, ".bought-tier").await?,
        ["Your member tier from Settings, My Best Buy Plus or Total, is saved with this purchase."]
    );
    record_purchase(&tab, "2026-12-20", "2026-12-20").await?;
    tab.wait_for_selector(".purchase").await?;
    let days: Vec<String> = tab
        .eval("[...document.querySelectorAll('.window time')].map((t) => t.dateTime)")
        .await?;
    assert_eq!(days, ["2027-02-18"]);
    let notes = texts(&tab, ".window-notes").await?;
    assert!(
        notes[0].contains("60 days for My Best Buy Plus or Total members."),
        "{notes:?}"
    );
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

/// Fails if the page scrolls sideways or anything sticks out of the screen.
async fn assert_fits(tab: &Tab, what: &str) -> Result<()> {
    let found: Vec<String> = tab
        .eval(
            r#"(() => {
  const width = document.documentElement.clientWidth;
  const found = [];
  if (document.documentElement.scrollWidth > width) {
    found.push(`the page is ${document.documentElement.scrollWidth} px wide in ${width} px`);
  }
  for (const el of document.querySelectorAll("main *")) {
    const box = el.getBoundingClientRect();
    if (box.width > 1 && box.height > 1 && (box.left < -0.5 || box.right > width + 0.5)) {
      found.push(`${el.tagName.toLowerCase()}.${[...el.classList].join(".")} spans ${Math.round(box.left)} to ${Math.round(box.right)} px`);
    }
    if (el.matches("button, input, textarea, .bought-channel label") && box.height > 1 && box.height < 43.5 && !el.closest("[hidden]")) {
      found.push(`${el.tagName.toLowerCase()}.${[...el.classList].join(".")} is ${Math.round(box.height)} px tall`);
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
async fn the_form_and_the_list_fit_a_small_phone() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, "2026-12-20").await? else {
        return Ok(());
    };
    tab.page()
        .execute(SetDeviceMetricsOverrideParams::new(320, 568, 2.0, true))
        .await?;
    tab.click(".bought-open").await?;
    tab.wait_for("!document.querySelector('#bought-form').hidden")
        .await?;
    assert_fits(&tab, "the I bought it form at 320 px").await?;
    record_purchase(&tab, "2026-12-20", "2026-12-22").await?;
    tab.wait_for_selector(".purchase").await?;
    assert_fits(&tab, "the purchases list at 320 px").await?;
    tab.click(".purchase-delete").await?;
    tab.wait_for("!document.querySelector('.purchase-confirm').hidden")
        .await?;
    assert_fits(&tab, "the delete question at 320 px").await?;
    tab.assert_clean().await?;
    Ok(())
}
