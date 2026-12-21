//! The product screen and typed prices (T35): flow 3 and escaping (docs/PLAN.md 7.3, A4).
//!
//! Every source the screen asks is answered from a fixture: Open Food Facts
//! knows the item, or doesn't, and Open Prices has nothing. The tests pick a
//! store through the header's picker, as a user does.

use chromiumoxide::cdp::browser_protocol::network::OverrideNetworkStateParams;
use pms_e2e::{Fixture, Launch, Result, Session, StaticServer, Tab};
use serde_json::{Value, json};

use crate::shell::wait_for_screen;
use crate::support::{assert_fits, assert_static_or_fixture, pick_store, small_phone, text_size};

/// A valid UPC-A as GTIN-14, and its GTIN-13 (what Open Food Facts is asked).
const GADGET: &str = "00012345678905";
const GADGET_13: &str = "0012345678905";

/// Open Food Facts knows `GADGET`, as `name` by `brand`.
fn knows_gadget(name: &str, brand: &str) -> Launch {
    let body = json!({
        "status": 1,
        "product": { "product_name": name, "brands": brand, "quantity": "1 unit" },
    });
    Launch::new()
        .fixture(Fixture::bytes(
            &format!("https://world.openfoodfacts.org/api/v2/product/{GADGET_13}.json*"),
            "application/json",
            body.to_string(),
        ))
        .open_sources_not_found()
}

/// Picks "The Home Depot" in the header's picker.
async fn pick_home_depot(tab: &Tab) -> Result<()> {
    tab.click(".store-button").await?;
    tab.wait_for("document.querySelector('dialog.picker').open")
        .await?;
    type_into(tab, "#store-filter", "home depot").await?;
    tab.wait_for_text(".picker-list li:first-child button", "The Home Depot")
        .await?;
    tab.click(".picker-list li:first-child button").await?;
    tab.wait_for_text(".store-button", "I'm at The Home Depot")
        .await
}

/// Types into the field `selector`.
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

/// Opens the app, picks a store when asked, and opens the product screen.
async fn open_product(session: &Session, server: &StaticServer, store: bool) -> Result<Tab> {
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    if store {
        pick_home_depot(&tab).await?;
    }
    tab.run(&format!("location.hash = '#/p/{GADGET}'")).await?;
    wait_for_screen(&tab, "Product").await?;
    Ok(tab)
}

/// The text of the first element matching `selector`.
async fn text_of(tab: &Tab, selector: &str) -> Result<String> {
    tab.eval(&format!(
        "document.querySelector({})?.textContent.trim() ?? ''",
        Value::String(selector.to_owned())
    ))
    .await
}

/// What the page's live region says once it says anything.
async fn announced(tab: &Tab) -> Result<String> {
    const SAID: &str = "document.querySelector('p.visually-hidden[aria-live]')?.textContent.trim()";
    tab.wait_for(SAID).await?;
    tab.eval(&format!("{SAID} ?? ''")).await
}

const LEAD_SHOWN: &str = "document.querySelector('.product-lead-text')?.textContent.length > 0";
const ADD: &str = "section[aria-labelledby=product-add-heading] button[type=submit]";

/// Flow 3: open the product, see its identity, add a typed Amazon price,
/// and see its verdict as a word and an icon.
#[tokio::test]
async fn flow_3_a_typed_amazon_price_gets_a_verdict() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = knows_gadget("Example Gadget", "Example Brand")
        .start(&server)
        .await?;
    let tab = open_product(&session, &server, true).await?;

    // The identity from Open Food Facts, with its credit.
    tab.wait_for_text(".product-name", "Example Gadget").await?;
    tab.wait_for_text(".product-brand", "Example Brand").await?;
    let credit = text_of(&tab, ".product-identity .product-credit").await?;
    assert!(credit.contains("Open Food Facts"), "{credit}");
    tab.wait_for(LEAD_SHOWN).await?;

    // Add a typed Amazon price: type to narrow, then the price.
    type_into(&tab, "#product-competitor-filter", "amazon").await?;
    tab.wait_for("document.querySelector('#product-competitor')?.value === 'amazon'")
        .await?;
    type_into(&tab, "#product-price", "$24.999").await?;
    tab.click(ADD).await?;

    // Its row appears with a verdict chip: a word and an icon.
    tab.wait_for("document.querySelectorAll('.product-offer').length === 1")
        .await?;
    tab.wait_for("document.querySelector('.product-offer .verdict-label')")
        .await?;
    let row: Value = tab
        .eval(
            r#"(() => {
  const row = document.querySelector(".product-offer");
  return {
    text: row.textContent,
    label: row.querySelector(".verdict-label").textContent.trim(),
    icon: Boolean(row.querySelector(".verdict-word svg")),
    note: row.querySelector(".verdict-note")?.textContent.trim() ?? "",
    card: row.querySelector("a.product-button")?.getAttribute("href") ?? "",
  };
})()"#,
        )
        .await?;
    let label = row["label"].as_str().unwrap_or_default();
    assert!(
        ["Will match", "Check first", "Won't match"].contains(&label),
        "{row}"
    );
    assert_eq!(row["icon"], true, "{row}");
    assert_eq!(row["note"], "the store decides at the register", "{row}");
    // Rounded half up, with a note saying so.
    let text = row["text"].as_str().unwrap_or_default();
    assert!(text.contains("Amazon") && text.contains("$25.00"), "{text}");
    assert!(text.contains("typed in by you"), "{text}");
    assert!(
        row["card"]
            .as_str()
            .unwrap_or_default()
            .starts_with("#/card/"),
        "{row}"
    );
    let saved = text_of(&tab, ".product-saved").await?;
    assert!(saved.contains("rounded to $25.00"), "{saved}");

    // Nothing in the copy overclaims.
    let page: String = tab.eval("document.body.innerText.toLowerCase()").await?;
    for banned in ["lowest", "cheapest", "guarantee", "you'll get"] {
        assert!(!page.contains(banned), "the page says {banned:?}");
    }

    // The card opens from the row.
    tab.click(".product-offer a.product-button").await?;
    wait_for_screen(&tab, "Cashier card").await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

/// What the lead says for a new item opened with no connection.
const NEEDS_NETWORK: &str = "You're offline, and this item hasn't been looked up on this device: \
                             its lookup needs the network.";

/// Tells the page the connection is gone, or back.
async fn go_offline(tab: &Tab, offline: bool) -> Result<()> {
    tab.page()
        .execute(OverrideNetworkStateParams::new(offline, 0.0, -1.0, -1.0))
        .await?;
    let banner = if offline { "" } else { "!" };
    tab.wait_for(&format!(
        "{banner}document.querySelector('.banner-offline')"
    ))
    .await
}

/// Opens a new item at The Home Depot with no connection.
async fn open_offline(session: &Session, server: &StaticServer) -> Result<Tab> {
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    pick_home_depot(&tab).await?;
    go_offline(&tab, true).await?;
    tab.run(&format!("location.hash = '#/p/{GADGET}'")).await?;
    wait_for_screen(&tab, "Product").await?;
    tab.wait_for(LEAD_SHOWN).await?;
    Ok(tab)
}

/// A new item opened offline says why there's nothing to ask for, not that
/// no offer is one the store may match.
#[tokio::test]
async fn offline_a_new_item_says_it_needs_the_network() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = knows_gadget("Example Gadget", "Example Brand")
        .start(&server)
        .await?;
    let tab = open_offline(&session, &server).await?;
    // Said once the lookup has ended.
    assert_eq!(announced(&tab).await?, NEEDS_NETWORK);
    assert_eq!(text_of(&tab, ".product-lead-text").await?, NEEDS_NETWORK);

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

/// Opened offline, the item is looked up once the connection comes back:
/// the screen doesn't stay saying it's offline.
#[tokio::test]
async fn back_online_the_item_is_looked_up() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = knows_gadget("Example Gadget", "Example Brand")
        .start(&server)
        .await?;
    let tab = open_offline(&session, &server).await?;
    assert_eq!(announced(&tab).await?, NEEDS_NETWORK);

    go_offline(&tab, false).await?;
    tab.wait_for_text(".product-name", "Example Gadget").await?;
    tab.wait_for(&format!(
        "document.querySelector('p.visually-hidden[aria-live]')?.textContent.trim() !== {:?}",
        NEEDS_NETWORK
    ))
    .await?;
    let lead = text_of(&tab, ".product-lead-text").await?;
    assert_ne!(lead, NEEDS_NETWORK);
    assert_eq!(announced(&tab).await?, lead, "the new lead is said");

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

/// The shelf price typed on the screen is still there, and still counts,
/// when the shopper comes back from a card.
#[tokio::test]
async fn the_shelf_price_stays_after_a_card() -> Result<()> {
    const ABOVE_SHELF: &str = "isn't below the shelf price of $20.00";
    let server = StaticServer::dist().await?;
    let session = knows_gadget("Example Gadget", "Example Brand")
        .start(&server)
        .await?;
    let tab = open_product(&session, &server, true).await?;
    tab.wait_for(LEAD_SHOWN).await?;
    type_into(&tab, "#product-competitor-filter", "amazon").await?;
    tab.wait_for("document.querySelector('#product-competitor')?.value === 'amazon'")
        .await?;
    type_into(&tab, "#product-price", "25.00").await?;
    tab.click(ADD).await?;
    tab.wait_for("document.querySelector('.product-offer a.product-button')")
        .await?;
    type_into(&tab, "#product-shelf", "20").await?;
    let above = format!("document.body.innerText.includes({ABOVE_SHELF:?})");
    tab.wait_for(&above).await?;

    tab.click(".product-offer a.product-button").await?;
    wait_for_screen(&tab, "Cashier card").await?;
    tab.run("history.back()").await?;
    wait_for_screen(&tab, "Product").await?;
    tab.wait_for("document.querySelector('.product-offer .verdict-label')")
        .await?;
    let shelf: String = tab
        .eval("document.querySelector('#product-shelf').value")
        .await?;
    assert_eq!(shelf, "$20.00", "the shelf price field");
    let counted: bool = tab.eval(&above).await?;
    assert!(counted, "the verdict still weighs the shelf price");

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a_typed_price_with_no_store_picked_says_to_pick_one() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = knows_gadget("Example Gadget", "Example Brand")
        .start(&server)
        .await?;
    let tab = open_product(&session, &server, false).await?;
    tab.wait_for_text(
        ".product-lead-text",
        "Pick the store you're at to see which prices it may match.",
    )
    .await?;
    type_into(&tab, "#product-competitor-filter", "amazon").await?;
    type_into(&tab, "#product-price", "19.99").await?;
    tab.click(ADD).await?;
    tab.wait_for("document.querySelectorAll('.product-offer').length === 1")
        .await?;
    // No store: a price, but no verdict and no card to open.
    let chips: u32 = tab
        .eval("document.querySelectorAll('.product-offer .verdict').length")
        .await?;
    assert_eq!(chips, 0);
    // A bad price is refused in words, and nothing more is saved.
    type_into(&tab, "#product-price", "abc").await?;
    tab.click(ADD).await?;
    tab.wait_for("document.querySelector('.product-error')?.textContent.startsWith('Price:')")
        .await?;
    let rows: u32 = tab
        .eval("document.querySelectorAll('.product-offer').length")
        .await?;
    assert_eq!(rows, 1);
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

#[tokio::test]
async fn editing_the_model_number_survives_a_reload() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = knows_gadget("Example Gadget", "Example Brand")
        .start(&server)
        .await?;
    let tab = open_product(&session, &server, true).await?;
    tab.wait_for_text(".product-name", "Example Gadget").await?;
    tab.wait_for(LEAD_SHOWN).await?;
    let before = text_of(&tab, ".product-identity").await?;
    assert!(before.contains("Model number not known"), "{before}");

    tab.click(".product-edit-button").await?;
    tab.wait_for("document.querySelector('#product-edit-model')")
        .await?;
    // The fields start with what is known.
    let brand: String = tab
        .eval("document.querySelector('#product-edit-brand').value")
        .await?;
    assert_eq!(brand, "Example Brand");
    type_into(&tab, "#product-edit-model", "EX-100").await?;
    tab.click(".product-edit button[type=submit]").await?;
    tab.wait_for("!document.querySelector('.product-edit')")
        .await?;
    tab.wait_for_text(".product-model strong", "EX-100 (your edit)")
        .await?;

    // After a reload the lookup asks again, and the user's model still wins.
    tab.page().reload().await?;
    wait_for_screen(&tab, "Product").await?;
    tab.wait_for_text(".product-model strong", "EX-100 (your edit)")
        .await?;
    tab.wait_for_text(".product-name", "Example Gadget").await?;
    tab.wait_for(LEAD_SHOWN).await?;
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

/// Types `brand` in the Edit form ("" clears it) and saves.
async fn edit_brand(tab: &Tab, brand: &str) -> Result<()> {
    tab.click(".product-edit-button").await?;
    tab.wait_for("document.querySelector('#product-edit-brand')")
        .await?;
    tab.run(&format!(
        r##"(() => {{
  const field = document.querySelector("#product-edit-brand");
  field.value = {brand};
  field.dispatchEvent(new Event("input", {{ bubbles: true }}));
}})()"##,
        brand = Value::String(brand.to_owned())
    ))
    .await?;
    tab.click(".product-edit button[type=submit]").await?;
    tab.wait_for("!document.querySelector('.product-edit')")
        .await
}

/// A brand typed over Open Food Facts' and then cleared shows Open Food
/// Facts' again at once, and after a reload, with no request for it.
#[tokio::test]
async fn clearing_a_typed_brand_brings_back_the_sources() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = knows_gadget("Example Gadget", "Example Brand")
        .start(&server)
        .await?;
    let tab = open_product(&session, &server, true).await?;
    tab.wait_for_text(".product-brand", "Example Brand").await?;
    tab.wait_for(LEAD_SHOWN).await?;
    edit_brand(&tab, "My Brand").await?;
    tab.wait_for_text(".product-brand", "My Brand (your edit)")
        .await?;

    // A reload asks Open Food Facts nothing more: its answer is saved.
    tab.page().reload().await?;
    wait_for_screen(&tab, "Product").await?;
    tab.wait_for(LEAD_SHOWN).await?;
    tab.wait_for_text(".product-brand", "My Brand (your edit)")
        .await?;
    edit_brand(&tab, "").await?;
    tab.wait_for_text(".product-brand", "Example Brand").await?;

    tab.page().reload().await?;
    wait_for_screen(&tab, "Product").await?;
    tab.wait_for(LEAD_SHOWN).await?;
    tab.wait_for_text(".product-brand", "Example Brand").await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    let asked = log
        .requests()
        .iter()
        .filter(|r| r.url.starts_with("https://world.openfoodfacts.org/"))
        .count();
    assert_eq!(asked, 1, "Open Food Facts is asked on the first visit only");
    Ok(())
}

#[tokio::test]
async fn a_hostile_name_renders_as_text() -> Result<()> {
    let server = StaticServer::dist().await?;
    let name = "<img src=x onerror=alert(1)>";
    let session = knows_gadget(name, "<script>alert(2)</script>")
        .start(&server)
        .await?;
    let tab = open_product(&session, &server, true).await?;
    tab.wait_for_text(".product-name", name).await?;
    tab.wait_for_text(".product-brand", "<script>alert(2)</script>")
        .await?;
    let found: Value = tab
        .eval(
            r#"({
  images: document.images.length,
  injected: document.querySelectorAll("main script, main img").length,
  name: document.querySelector(".product-name").textContent,
})"#,
        )
        .await?;
    assert_eq!(found["images"], 0, "{found}");
    assert_eq!(found["injected"], 0, "{found}");
    assert_eq!(found["name"], name, "{found}");

    // A typed model number is text too, in the form and on the screen.
    tab.click(".product-edit-button").await?;
    tab.wait_for("document.querySelector('#product-edit-model')")
        .await?;
    type_into(&tab, "#product-edit-model", "<b>X</b>").await?;
    tab.click(".product-edit button[type=submit]").await?;
    tab.wait_for_text(".product-model strong", "<b>X</b> (your edit)")
        .await?;
    let bold: u32 = tab
        .eval("document.querySelectorAll('.product-model b').length")
        .await?;
    assert_eq!(bold, 0);
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

/// One `h1`, focused; the screen fits 320 px; every control is at least
/// 44 px square and its text at least 16 px; no CSP violation.
#[tokio::test]
async fn the_screen_is_accessible_on_a_small_phone() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = knows_gadget("Example Gadget", "Example Brand")
        .start(&server)
        .await?;
    let tab = session.open(&server.url("")).await?;
    small_phone(&tab).await?;
    wait_for_screen(&tab, "Scan").await?;
    pick_home_depot(&tab).await?;
    tab.run(&format!("location.hash = '#/p/{GADGET}'")).await?;
    // `wait_for_screen` checks the one `h1` and that it has the focus.
    wait_for_screen(&tab, "Product").await?;
    tab.wait_for_text(".product-name", "Example Gadget").await?;
    tab.wait_for(LEAD_SHOWN).await?;

    // Open the edit form and add a price, so every kind of control is there.
    tab.click(".product-edit-button").await?;
    tab.wait_for("document.querySelector('#product-edit-model')")
        .await?;
    type_into(&tab, "#product-competitor-filter", "amazon").await?;
    type_into(&tab, "#product-price", "24.99").await?;
    tab.click(ADD).await?;
    tab.wait_for("document.querySelectorAll('.product-offer').length === 1")
        .await?;
    assert_fits(&tab, "the product screen").await?;

    let small: Vec<String> = tab
        .eval(
            r##"[...document.querySelectorAll("main a, main button, main summary, main input, main select")]
  .filter((el) => el.getClientRects().length > 0)
  .flatMap((el) => {
    const box = el.getBoundingClientRect();
    const size = parseFloat(getComputedStyle(el).fontSize);
    const name = el.tagName.toLowerCase() + (el.id ? "#" + el.id : "") + "." + [...el.classList].join(".");
    const found = [];
    if (box.width < 43.5 || box.height < 43.5) found.push(`${name} is ${box.width} x ${box.height}`);
    if (/^(INPUT|SELECT)$/.test(el.tagName) && size < 16) found.push(`${name} text is ${size}px`);
    return found;
  })"##,
        )
        .await?;
    assert!(small.is_empty(), "controls too small: {small:#?}");

    // Every field has a visible label.
    let unlabelled: Vec<String> = tab
        .eval(
            r#"[...document.querySelectorAll("main input, main select")]
  .filter((el) => !document.querySelector(`label[for="${el.id}"]`)?.textContent.trim())
  .map((el) => el.id || el.outerHTML)"#,
        )
        .await?;
    assert!(
        unlabelled.is_empty(),
        "fields with no visible label: {unlabelled:?}"
    );

    // At 200 % text it still fits.
    text_size(&tab, 32).await?;
    assert_fits(&tab, "the product screen at 200% text").await?;
    text_size(&tab, 16).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

/// A book isn't looked up: no source is asked, and the screen says so.
#[tokio::test]
async fn a_book_is_not_looked_up() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    tab.run("location.hash = '#/p/09780306406157'").await?;
    wait_for_screen(&tab, "Product").await?;
    // The scan screen's words (plan A4), then what to do.
    let words = "Book, not looked up: this is a book or magazine number (ISBN or ISSN). \
                 Check the stores' own sites instead.";
    tab.wait_for_text(".product-note", words).await?;
    // It says the note it shows, not the lead of a looked-up item.
    assert_eq!(announced(&tab).await?, words);
    tab.assert_clean().await?;
    // No fixtures at all: the lookup asked nobody.
    let log = session.close().await?;
    crate::shell::assert_only_static_server(&log, &server);
    Ok(())
}

/// A price typed for a book shows, with its verdict and its card, as it
/// does for any item.
#[tokio::test]
async fn a_typed_price_for_a_book_shows_with_its_verdict() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    pick_home_depot(&tab).await?;
    tab.run("location.hash = '#/p/09780306406157'").await?;
    wait_for_screen(&tab, "Product").await?;
    type_into(&tab, "#product-competitor-filter", "amazon").await?;
    tab.wait_for("document.querySelector('#product-competitor')?.value === 'amazon'")
        .await?;
    type_into(&tab, "#product-price", "9.99").await?;
    tab.click(ADD).await?;
    tab.wait_for("document.querySelector('.product-saved')")
        .await?;
    tab.wait_for("document.querySelectorAll('.product-offer').length === 1")
        .await?;
    let row = text_of(&tab, ".product-offer").await?;
    assert!(row.contains("Amazon") && row.contains("$9.99"), "{row}");
    tab.wait_for("document.querySelector('.product-offer .verdict-label')")
        .await?;
    tab.click(".product-offer a.product-button").await?;
    wait_for_screen(&tab, "Cashier card").await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    crate::shell::assert_only_static_server(&log, &server);
    Ok(())
}

/// A coupon gets no lookup and no Edit, so once the screen has settled it
/// offers neither: it says what the code is.
#[tokio::test]
async fn a_coupon_says_what_it_is_and_offers_no_edit() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    tab.run("location.hash = '#/p/09912345678909'").await?;
    wait_for_screen(&tab, "Product").await?;
    // The screen speaks once the (empty) lookup has finished, and says
    // what it shows.
    assert_eq!(announced(&tab).await?, "This is a coupon, not a product.");
    let page = text_of(&tab, "main").await?;
    assert!(page.contains("This is a coupon, not a product."), "{page}");
    for wrong in ["Edit", "No source knows", "Looking this item up"] {
        assert!(
            !page.contains(wrong),
            "the coupon's screen says {wrong:?}: {page}"
        );
    }
    let edit: u32 = tab
        .eval("document.querySelectorAll('.product-edit-button').length")
        .await?;
    assert_eq!(edit, 0);
    tab.assert_clean().await?;
    let log = session.close().await?;
    crate::shell::assert_only_static_server(&log, &server);
    Ok(())
}

/// Open Food Facts knows `GADGET`; Open Prices has Walmart's price and one
/// from a shop with no policy on file.
fn knows_gadget_with_prices() -> Launch {
    let day = (jiff::Timestamp::now() - jiff::SignedDuration::from_hours(24)).to_string()[..10]
        .to_owned();
    let prices = json!({ "items": [
        { "price": 19.49, "currency": "USD", "date": day, "price_per": "UNIT",
          "location": { "osm_brand": "Walmart" } },
        { "price": 17.99, "currency": "USD", "date": day, "price_per": "UNIT",
          "location": { "osm_name": "Corner Shop" } },
    ]});
    Launch::new()
        .fixture(Fixture::bytes(
            &format!("https://prices.openfoodfacts.org/api/v1/prices?product_code={GADGET_13}&*"),
            "application/json",
            prices.to_string(),
        ))
        .fixture(Fixture::bytes(
            &format!("https://world.openfoodfacts.org/api/v2/product/{GADGET_13}.json*"),
            "application/json",
            json!({ "status": 1, "product": { "product_name": "Example Gadget" } }).to_string(),
        ))
        .open_sources_not_found()
}

/// Adds a typed price through the form without moving the focus, as a
/// source answering would change the report under the user.
async fn add_quietly(tab: &Tab, competitor: &str, price: &str) -> Result<()> {
    tab.run(&format!(
        r##"(() => {{
  const set = (selector, value) => {{
    const el = document.querySelector(selector);
    el.value = value;
    el.dispatchEvent(new Event("input", {{ bubbles: true }}));
  }};
  set("#product-competitor-filter", {competitor});
  set("#product-price", {price});
  document.querySelector("section[aria-labelledby=product-add-heading] form").requestSubmit();
}})()"##,
        competitor = Value::String(competitor.to_owned()),
        price = Value::String(price.to_owned()),
    ))
    .await
}

/// A "Check first" lead says that the store decides at the register, on
/// the screen and in the live region.
#[tokio::test]
async fn a_check_first_lead_says_the_store_decides() -> Result<()> {
    const CHECK: &str = "Check first: Staples may match Walmart's price; the store decides at \
                         the register. Open its card to see what to confirm.";
    let server = StaticServer::dist().await?;
    let session = knows_gadget_with_prices().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    pick_store(&tab, "staples", "Staples").await?;
    tab.run(&format!("location.hash = '#/p/{GADGET}'")).await?;
    wait_for_screen(&tab, "Product").await?;
    assert_eq!(announced(&tab).await?, CHECK);
    assert_eq!(text_of(&tab, ".product-lead-text").await?, CHECK);

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

/// The lead keeps its place while the report changes under it: focus on
/// its "Open card" and its open "Why" survive another price arriving that
/// doesn't change what to ask for.
#[tokio::test]
async fn the_lead_keeps_focus_while_the_report_changes() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = knows_gadget_with_prices().start(&server).await?;
    let tab = open_product(&session, &server, false).await?;
    pick_store(&tab, "staples", "Staples").await?;
    add_quietly(&tab, "office depot", "18.99").await?;
    tab.wait_for_text(".product-lead-text", "Ask for $18.99 at Staples")
        .await?;
    tab.run(
        r#"(() => {
  globalThis.__card = document.querySelector(".product-lead a.product-button");
  globalThis.__card.focus();
  document.querySelector(".product-lead details.verdict-why").open = true;
})()"#,
    )
    .await?;

    // A price Staples won't match: a new row, the same lead.
    add_quietly(&tab, "lowe", "30.00").await?;
    tab.wait_for("[...document.querySelectorAll('.product-offer-head')].some((el) => el.textContent.includes('$30.00'))")
        .await?;
    let kept: Value = tab
        .eval(
            r#"({
  connected: globalThis.__card.isConnected,
  focused: document.activeElement === globalThis.__card,
  why: document.querySelector(".product-lead details.verdict-why")?.open ?? false,
  lead: document.querySelector(".product-lead-text").textContent,
})"#,
        )
        .await?;
    assert_eq!(
        kept,
        json!({ "connected": true, "focused": true, "why": true, "lead": "Ask for $18.99 at Staples" }),
        "the lead was rebuilt under the user"
    );
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}

/// Waits for the focus to be on the control that says `text`. A focus
/// change alone isn't a DOM change, so it listens for focus too.
async fn focus_on(tab: &Tab, text: &str) -> Result<()> {
    let script = format!(
        r#"new Promise((resolve) => {{
  let done = false;
  const check = () => {{ if (document.activeElement?.textContent.trim() === {text}) finish(true); }};
  const observer = new MutationObserver(check);
  const timer = setTimeout(() => finish(false), 15000);
  function finish(ok) {{
    if (done) return;
    done = true;
    observer.disconnect();
    removeEventListener("focusin", check, true);
    clearTimeout(timer);
    resolve(ok);
  }}
  observer.observe(document, {{ subtree: true, childList: true, attributes: true }});
  addEventListener("focusin", check, true);
  check();
}})"#,
        text = Value::String(text.to_owned())
    );
    if tab.eval::<bool>(&script).await? {
        return Ok(());
    }
    let focus: String = tab
        .eval("document.activeElement?.outerHTML ?? 'nothing'")
        .await?;
    Err(pms_e2e::Error::new(format!(
        "the focus never reached {text:?}: it is on {focus}"
    )))
}

/// A price the shopper typed has "Remove", behind a question whose safe
/// answer has the focus; a source's price has none. Removed, it is gone
/// from the device too.
#[tokio::test]
async fn a_typed_price_can_be_removed() -> Result<()> {
    const ROWS: &str = "document.querySelectorAll('section[aria-labelledby=product-offers-heading] \
                        .product-offer').length";
    let server = StaticServer::dist().await?;
    let session = knows_gadget_with_prices().start(&server).await?;
    let tab = open_product(&session, &server, true).await?;
    tab.wait_for(&format!("{ROWS} === 1")).await?;
    add_quietly(&tab, "amazon", "24.99").await?;
    tab.wait_for(&format!("{ROWS} === 2")).await?;
    let label: Vec<String> = tab
        .eval("[...document.querySelectorAll('.product-remove button')].map((b) => b.getAttribute('aria-label'))")
        .await?;
    assert_eq!(label, ["Remove your price: Amazon at $24.99"]);

    // Asked first, with the focus on keeping it; kept, the focus is back.
    tab.click(".product-remove button").await?;
    tab.wait_for_text(
        ".product-confirm p",
        "Remove this price? Its card goes with it.",
    )
    .await?;
    focus_on(&tab, "Keep it").await?;
    tab.click(".product-confirm button:last-of-type").await?;
    tab.wait_for("!document.querySelector('.product-confirm')")
        .await?;
    focus_on(&tab, "Remove").await?;
    assert_eq!(tab.eval::<u32>(ROWS).await?, 2);

    tab.click(".product-remove button").await?;
    tab.wait_for_text(".product-confirm button", "Yes, remove it")
        .await?;
    tab.click(".product-confirm button").await?;
    tab.wait_for(&format!("{ROWS} === 1")).await?;
    tab.wait_for("document.querySelector('p.visually-hidden[aria-live]')?.textContent.trim() === 'Price removed.'")
        .await?;

    tab.page().reload().await?;
    wait_for_screen(&tab, "Product").await?;
    announced(&tab).await?;
    assert_eq!(tab.eval::<u32>(ROWS).await?, 1);
    let row = text_of(&tab, ".product-offer").await?;
    assert!(row.contains("Walmart"), "{row}");

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    Ok(())
}
