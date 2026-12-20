//! The `.ics` for one purchase: one all-day reminder per window that has a
//! last day, and the browser download (docs/PLAN.md 1.3 step 9).

use jiff::Timestamp;
use pms_policy::Table;
use pms_policy::ics::{self, IcsError};

use super::windows::engine_windows;
use crate::store::PurchaseRecord;

/// The calendar text for `purchase`'s windows, or `None` when none has a
/// last day to remind about.
///
/// # Errors
/// [`IcsError`] if the writer refuses a reminder.
pub fn calendar_for(
    table: &Table,
    purchase: &PurchaseRecord,
    stamp: Timestamp,
) -> Result<Option<String>, IcsError> {
    // A uid holds letters, digits and '-' only; a record id may also hold '_'.
    let uid_base: String = purchase
        .id
        .chars()
        .map(|c| if c == '_' { '-' } else { c })
        .collect();
    let reminders: Vec<_> = engine_windows(table, purchase)
        .iter()
        .filter_map(|window| window.reminder(&uid_base))
        .collect();
    if reminders.is_empty() {
        return Ok(None);
    }
    ics::calendar(&reminders, stamp).map(Some)
}

/// The download's file name: `price-match-windows-<purchase date>-<id>.ics`.
pub fn file_name(purchase: &PurchaseRecord) -> String {
    format!(
        "price-match-windows-{}-{}.ics",
        purchase.purchased_on, purchase.id
    )
}

/// Hands `text` to the browser as a `text/calendar` download named `name`:
/// a `Blob`, an object URL on an `<a download>`, revoked after the click.
///
/// # Errors
/// A sentence for the shopper when the browser refuses.
#[cfg(target_arch = "wasm32")]
pub fn download(name: &str, text: &str) -> Result<(), String> {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;

    const REFUSED: &str = "this browser would not start the download";
    let window = web_sys::window().ok_or(REFUSED)?;
    let document = window.document().ok_or(REFUSED)?;
    let parts = js_sys::Array::of1(&wasm_bindgen::JsValue::from_str(text));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("text/calendar");
    let blob =
        web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).map_err(|_| REFUSED)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| REFUSED)?;
    let anchor = document
        .create_element("a")
        .map_err(|_| REFUSED)?
        .dyn_into::<web_sys::HtmlAnchorElement>()
        .map_err(|_| REFUSED)?;
    anchor.set_href(&url);
    anchor.set_download(name);
    anchor.set_hidden(true);
    // Some browsers only follow a link that is in the page.
    let body = document.body().ok_or(REFUSED)?;
    body.append_child(&anchor).map_err(|_| REFUSED)?;
    anchor.click();
    anchor.remove();
    // Revoked after the click, a tick later so the browser has the data.
    let revoke = {
        let url = url.clone();
        Closure::once_into_js(move || {
            if let Err(err) = web_sys::Url::revoke_object_url(&url) {
                web_sys::console::error_1(&err);
            }
        })
    };
    if window
        .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 0)
        .is_err()
    {
        let _ = web_sys::Url::revoke_object_url(&url);
    }
    Ok(())
}

/// Natively there is no browser to download into.
#[cfg(not(target_arch = "wasm32"))]
pub fn download(_name: &str, _text: &str) -> Result<(), String> {
    Err("this build has no browser to download into".to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::windows::tests::record;
    use super::*;
    use jiff::civil::date;
    use pms_policy::table;

    fn stamp() -> Timestamp {
        "2026-12-20T15:04:05Z".parse().unwrap()
    }

    fn events(text: &str) -> Vec<&str> {
        text.split("\r\n")
            .filter(|line| line.starts_with("DTSTART;VALUE=DATE:"))
            .collect()
    }

    #[test]
    fn one_event_per_window_with_a_last_day() {
        let purchase = record("home-depot", date(2026, 12, 1));
        let text = calendar_for(table(), &purchase, stamp()).unwrap().unwrap();
        assert_eq!(events(&text).len(), 2);
        assert_eq!(text.matches("BEGIN:VEVENT").count(), 2);
        assert!(text.contains("DTSTART;VALUE=DATE:20261231\r\n"));
        assert!(text.contains("UID:1-own-price-drop@price-match-scanner\r\n"));
        assert!(text.contains("UID:1-competitor-price-drop@price-match-scanner\r\n"));
    }

    #[test]
    fn a_window_with_no_last_day_gets_no_event() {
        // Best Buy: its own window closes on the holiday claim date; the
        // competitor window has a note and no date.
        let purchase = record("best-buy", date(2026, 12, 20));
        let text = calendar_for(table(), &purchase, stamp()).unwrap().unwrap();
        assert_eq!(events(&text), vec!["DTSTART;VALUE=DATE:20270115"]);
        assert!(!text.contains("competitor-price-drop"));
    }

    #[test]
    fn no_window_with_a_last_day_means_no_file() {
        let purchase = record("zzz-no-such-store", date(2026, 12, 20));
        assert_eq!(calendar_for(table(), &purchase, stamp()), Ok(None));
    }

    #[test]
    fn an_id_with_an_underscore_still_makes_a_valid_uid() {
        let mut purchase = record("costco", date(2026, 6, 1));
        purchase.id = "a_b-1".to_owned();
        let text = calendar_for(table(), &purchase, stamp()).unwrap().unwrap();
        assert!(text.contains("UID:a-b-1-own-price-drop@price-match-scanner\r\n"));
    }

    #[test]
    fn the_file_is_named_for_the_purchase() {
        let purchase = record("costco", date(2026, 6, 1));
        assert_eq!(file_name(&purchase), "price-match-windows-2026-06-01-1.ics");
    }
}
