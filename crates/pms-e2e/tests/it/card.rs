//! The cashier card (T36): flow 4 and the QR round trip (docs/PLAN.md 7.3, A4).
//!
//! Until the lookup (T34) saves real offers, the card opens three fixed
//! offers that only a `test-clock` build has (`cargo xtask dist --base
//! /price-match-scanner/ --features test-clock --out dist-e2e`, then
//! `PMS_DIST=dist-e2e`). Against the production build each test returns at
//! once, and `fixture_offers_exist_only_in_test_builds` checks that those
//! offers are really absent there.

use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::page::AddScriptToEvaluateOnNewDocumentParams;
use chromiumoxide::page::ScreenshotParams;
use pms_e2e::{Error, Launch, Result, Session, StaticServer, Tab, workspace_root};

use crate::shell::{assert_only_static_server, wait_for_screen};

/// A plain offer: tracking on its URL, an Amazon offer for Best Buy's shopper.
const PLAIN: &str = "test-fixture-card";
/// A product named like an attack.
const ESCAPING: &str = "test-fixture-escaping";
/// An offer whose URL is a redirect through a search engine.
const REDIRECT: &str = "test-fixture-redirect";

const ATTACK: &str = "<img src=x onerror=alert(1)>";

/// What the fixture's offer URL becomes once its tracking is stripped.
const CLEAN_URL: &str = "https://www.amazon.com/dp/B09XS7JWHH?th=1";

/// Opens the card for `id` as the test clock sees 2026-12-20. `None` in a
/// production build, which has no fixed offers.
async fn open_card(session: &Session, server: &StaticServer, id: &str) -> Result<Option<Tab>> {
    let tab = session
        .open(&server.url(&format!("?today=2026-12-20#/card/{id}")))
        .await?;
    wait_for_screen(&tab, "Cashier card").await?;
    let test_build: bool = tab
        .eval("document.documentElement.hasAttribute('data-today')")
        .await?;
    Ok(test_build.then_some(tab))
}

/// The trimmed text of the first element matching `selector`.
async fn text_of(tab: &Tab, selector: &str) -> Result<String> {
    tab.wait_for_selector(selector).await?;
    tab.eval(&format!(
        "document.querySelector({}).textContent.trim()",
        serde_json::Value::String(selector.to_owned())
    ))
    .await
}

/// Scrolls the QR code to the middle of the screen, screenshots the screen,
/// decodes the QR code in it with rxing, and returns its text.
async fn decode_qr(tab: &Tab) -> Result<String> {
    tab.wait_for_selector(".card-qr").await?;
    tab.run(
        r#"new Promise((resolve) => {
  document.querySelector(".card-qr").scrollIntoView({ block: "center" });
  requestAnimationFrame(() => requestAnimationFrame(resolve));
})"#,
    )
    .await?;
    let png = tab.page().screenshot(ScreenshotParams::default()).await?;
    let gray = image::load_from_memory(&png)
        .map_err(|err| Error::new(format!("the QR screenshot isn't an image: {err}")))?
        .to_luma8();
    let (width, height) = gray.dimensions();
    let found = rxing::helpers::detect_in_luma(
        gray.into_raw(),
        width,
        height,
        Some(rxing::BarcodeFormat::QR_CODE),
    )
    .map_err(|err| {
        Error::new(format!(
            "no QR code in the {width}×{height} screenshot: {err}"
        ))
    })?;
    Ok(found.getText().to_owned())
}

/// Makes the viewport a 320 × 568 phone with a 2× screen.
async fn small_phone(tab: &Tab) -> Result<()> {
    tab.page()
        .execute(SetDeviceMetricsOverrideParams::new(320, 568, 2.0, true))
        .await?;
    let width: u32 = tab.eval("document.documentElement.clientWidth").await?;
    assert_eq!(width, 320);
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

/// The best-buy policy's quote and check date, from the compiled table.
fn best_buy_policy() -> Result<(String, String)> {
    let path = workspace_root().join("data/policies.compiled.json");
    let table: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)
        .map_err(|err| Error::new(format!("{}: {err}", path.display())))?;
    let policy = table["policies"]
        .as_array()
        .and_then(|all| all.iter().find(|p| p["id"] == "best-buy"))
        .ok_or_else(|| Error::new("no best-buy policy in the compiled table"))?;
    let quote = policy["quote"].as_str().unwrap_or_default().to_owned();
    let checked = policy["checked"].as_str().unwrap_or_default().to_owned();
    assert!(!quote.is_empty() && !checked.is_empty(), "{policy}");
    Ok((quote, checked))
}

#[tokio::test]
async fn the_card_shows_the_offer_the_quote_and_the_date() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, PLAIN).await? else {
        return Ok(());
    };

    // One h1, which has the focus (wait_for_screen checked); the store, the
    // price to ask for and the verdict.
    let headings: u32 = tab.eval("document.querySelectorAll('h1').length").await?;
    assert_eq!(headings, 1);
    assert_eq!(text_of(&tab, ".card-store").await?, "At Best Buy");
    let ask = text_of(&tab, ".card-ask").await?;
    assert!(
        ask.starts_with("Ask for $") && !ask.contains("get"),
        "{ask:?}"
    );
    let word = text_of(&tab, ".verdict-label").await?;
    assert!(
        ["Will match", "Check first", "Won't match"].contains(&word.as_str()),
        "{word:?}"
    );
    assert_eq!(
        text_of(&tab, ".verdict-note").await?,
        "the store decides at the register"
    );
    let icons: u32 = tab
        .eval("document.querySelectorAll('.verdict svg.verdict-icon').length")
        .await?;
    assert_eq!(icons, 1);

    // The competitor's offer, and where it came from.
    let offer = text_of(&tab, "#card-offer-heading").await?;
    assert_eq!(offer, "The offer at Amazon");
    assert_eq!(text_of(&tab, ".card-price").await?, "$279.99");
    let facts: String = tab
        .eval("document.querySelector('#card-offer-heading').parentElement.textContent")
        .await?;
    for fact in [
        "Sold by Amazon itself",
        "In stock",
        "Free shipping",
        "Seen 20",
        "Source: typed in by you",
    ] {
        assert!(facts.contains(fact), "{fact:?} is missing from {facts:?}");
    }

    // The item: the model number is big, the UPC and the basis are said.
    assert_eq!(text_of(&tab, ".card-model").await?, "WH-1000XM5");
    let size: String = tab
        .eval("getComputedStyle(document.querySelector('.card-model')).fontSize")
        .await?;
    let px: f64 = size.trim_end_matches("px").parse().unwrap_or(0.0);
    assert!(px >= 28.0, "the model number is {size}");
    assert_eq!(text_of(&tab, ".card-barcode").await?, "UPC 012345678905");
    let item: String = tab
        .eval("document.querySelector('#card-item-heading').parentElement.textContent")
        .await?;
    assert!(item.contains("Matched on the model number"), "{item}");

    // The policy's own words, verbatim, with the day the research read them.
    let (quote, checked) = best_buy_policy()?;
    assert_eq!(text_of(&tab, ".card-quote").await?, quote.trim());
    assert_eq!(
        text_of(&tab, ".card-checked").await?,
        format!("Policy checked {checked}")
    );
    let url = text_of(&tab, ".card-policy-url").await?;
    assert!(url.starts_with("https://"), "{url}");

    // Words the card never uses, in what the card itself says: the policy's
    // quote and the engine's reasons are theirs, and may say "Guarantee".
    let page: String = tab
        .eval(
            r#"(() => {
  const main = document.querySelector("main").cloneNode(true);
  main.querySelectorAll(".card-quote, .card-policy-url, .verdict-reason, .verdict-why, .card-credit")
    .forEach((el) => el.remove());
  return main.textContent.toLowerCase();
})()"#,
        )
        .await?;
    for banned in ["lowest", "cheapest", "guarantee", "you'll get"] {
        assert!(!page.contains(banned), "{banned} on the card");
    }

    // The slot for "I bought it" is not a visible control yet, and nothing
    // on the card is a link to a retailer's page.
    let anchors: u32 = tab
        .eval("document.querySelectorAll('main a[href^=\"http\"]:not([target=\"_blank\"])').length")
        .await?;
    assert_eq!(anchors, 0);

    small_phone(&tab).await?;
    assert_fits(&tab, "card at 320 px").await?;
    tab.screenshot("card-at-320-px").await?;
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn the_qr_code_decodes_to_the_url_under_it() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, PLAIN).await? else {
        return Ok(());
    };

    // The offer's own page, tracking stripped, shown in text under the code.
    let shown = text_of(&tab, ".card-qr-url").await?;
    assert_eq!(shown, CLEAN_URL);
    let svgs: u32 = tab
        .eval("document.querySelectorAll('svg.card-qr path').length")
        .await?;
    assert_eq!(svgs, 1);
    let label: String = tab
        .eval("document.querySelector('svg.card-qr').getAttribute('aria-label')")
        .await?;
    assert_eq!(label, format!("QR code for {CLEAN_URL}"));
    assert_eq!(decode_qr(&tab).await?, shown);

    // The same on a small phone's 2× screen.
    small_phone(&tab).await?;
    assert_fits(&tab, "card with its QR at 320 px").await?;
    assert_eq!(decode_qr(&tab).await?, shown);

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a_redirect_url_gives_way_to_the_competitors_own_search() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, REDIRECT).await? else {
        return Ok(());
    };

    let shown = text_of(&tab, ".card-qr-url").await?;
    assert_eq!(shown, "https://www.amazon.com/s?k=WH-1000XM5");
    assert_eq!(decode_qr(&tab).await?, shown);
    let page: String = tab
        .eval("document.querySelector('main').textContent")
        .await?;
    assert!(!page.contains("google"), "{page}");
    assert!(
        page.contains("Opens Amazon's own search for the model number."),
        "{page}"
    );

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a_product_named_like_an_attack_is_shown_as_text() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, ESCAPING).await? else {
        return Ok(());
    };

    // The name, the brand and the model show as the characters they are.
    assert_eq!(text_of(&tab, ".card-model").await?, ATTACK);
    assert_eq!(text_of(&tab, ".card-name").await?, ATTACK);
    let page: String = tab
        .eval("document.querySelector('main').textContent")
        .await?;
    assert!(page.contains(ATTACK), "{page}");
    // No element came out of it: no image, no handler, no script.
    let made: u32 = tab
        .eval("document.querySelectorAll('main img, main [onerror], main [src=\"x\"], main script, main [onload]').length")
        .await?;
    assert_eq!(made, 0);
    // A `javascript:` offer URL is never used; the code carries a search.
    let shown = text_of(&tab, ".card-qr-url").await?;
    assert!(shown.starts_with("https://www.amazon.com/s?k="), "{shown}");
    assert!(!shown.contains('<'), "{shown}");
    assert_eq!(decode_qr(&tab).await?, shown);

    small_phone(&tab).await?;
    assert_fits(&tab, "attack card at 320 px").await?;
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn the_screen_stays_on_while_the_card_is_open() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    let test_build: bool = tab
        .eval("document.documentElement.hasAttribute('data-today')")
        .await?;
    if !test_build {
        return Ok(());
    }
    // A browser with a wake lock, which records what the card asks of it.
    tab.page()
        .execute(AddScriptToEvaluateOnNewDocumentParams::new(
            r#"Object.defineProperty(navigator, "wakeLock", { value: {
  request: async (kind) => {
    const lock = { kind, released: false };
    (globalThis.__locks ??= []).push(lock);
    return { release: async () => { lock.released = true; } };
  },
} });"#,
        ))
        .await?;
    tab.goto(&server.url(&format!("?today=2026-12-20#/card/{PLAIN}")))
        .await?;
    wait_for_screen(&tab, "Cashier card").await?;
    tab.wait_for("globalThis.__locks?.length === 1").await?;
    let kind: String = tab.eval("__locks[0].kind").await?;
    assert_eq!(kind, "screen");
    assert!(!tab.eval::<bool>("__locks[0].released").await?);

    // Leaving the card lets the screen sleep.
    tab.run("location.hash = '#/purchases'").await?;
    wait_for_screen(&tab, "Purchases").await?;
    tab.wait_for("__locks[0].released").await?;

    tab.assert_clean().await?;
    Ok(())
}

#[tokio::test]
async fn a_browser_without_a_wake_lock_says_nothing() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let Some(tab) = open_card(&session, &server, PLAIN).await? else {
        return Ok(());
    };
    let has_lock: bool = tab.eval("'wakeLock' in navigator").await?;
    if has_lock {
        // This browser has one: nothing to see on a page without it.
        return Ok(());
    }
    let notice: bool = tab
        .eval("!!document.querySelector('.banner-notice')")
        .await?;
    assert!(!notice);
    tab.assert_clean().await?;
    Ok(())
}

#[tokio::test]
async fn fixture_offers_exist_only_in_test_builds() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session
        .open(&server.url(&format!("?today=2026-12-20#/card/{PLAIN}")))
        .await?;
    wait_for_screen(&tab, "Cashier card").await?;
    let test_build: bool = tab
        .eval("document.documentElement.hasAttribute('data-today')")
        .await?;
    let cards: u32 = tab
        .eval("document.querySelectorAll('.card').length")
        .await?;
    if test_build {
        assert_eq!(cards, 1);
    } else {
        // The production build knows no such offer: it says so, and shows no card.
        assert_eq!(cards, 0);
        let page: String = tab
            .eval("document.querySelector('main').textContent")
            .await?;
        assert!(page.contains("isn't saved on this device"), "{page}");
        let qr: u32 = tab.eval("document.querySelectorAll('svg').length").await?;
        assert_eq!(qr, 0);
    }
    tab.assert_clean().await?;
    Ok(())
}
