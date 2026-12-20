//! Purchases (T37): what "I bought it" recorded, each store's windows
//! counted from today, and the `.ics` download (docs/PLAN.md 1.3 step 9,
//! 4.2).
//!
//! The windows are what the store's policy says; the store decides at the
//! register. Nothing here promises a refund.

mod calendar;
mod form;
mod windows;

use jiff::Timestamp;
use leptos::prelude::*;
use pms_policy::table;

use crate::state::{AppState, use_app_state};
use crate::store::{PurchaseRecord, use_store};
use crate::ui::ScreenHeading;

pub use form::{BoughtButton, BoughtSeed};
use windows::{Standing, WindowRow, channel_words, long_date, rows, store_name};

/// `#/purchases`.
#[component]
pub fn PurchasesScreen() -> impl IntoView {
    let state = use_app_state();
    let store = StoredValue::new_local(use_store());
    let loaded = RwSignal::new(None::<Result<Vec<PurchaseRecord>, String>>);
    let reload = move || {
        let store = store.get_value();
        leptos::task::spawn_local(async move {
            loaded.set(Some(store.purchases().await.map_err(|err| err.to_string())));
        });
    };
    reload();
    let body = move || {
        match loaded.get() {
        None => view! { <p>"Loading your purchases…"</p> }.into_any(),
        Some(Err(why)) => view! {
            <p class="purchases-problem">{format!("Your purchases could not be read: {why}.")}</p>
        }
        .into_any(),
        Some(Ok(list)) if list.is_empty() => view! {
            <p class="purchases-empty">
                "A purchase you record shows its price-adjustment windows here, with the last day to ask. To add one, open an offer's cashier card and tap \"I bought it\"."
            </p>
        }
        .into_any(),
        Some(Ok(list)) => view! {
            <ul class="purchases-list">
                {list
                    .into_iter()
                    .map(|purchase| view! { <PurchaseItem purchase state reload=reload /> })
                    .collect_view()}
            </ul>
        }
        .into_any(),
    }
    };
    view! {
        <ScreenHeading>"Purchases"</ScreenHeading>
        <p>
            "Your purchases and the windows after them. These are what each store's policy says; the store decides at the register."
        </p>
        {body}
    }
}

/// What a purchase shows of what was bought.
fn product_words(purchase: &PurchaseRecord) -> String {
    purchase
        .product_name
        .clone()
        .or_else(|| purchase.model.clone())
        .unwrap_or_else(|| format!("Barcode {}", purchase.gtin14))
}

/// One purchase: what it was, its windows, the calendar and delete.
#[component]
fn PurchaseItem<R>(purchase: PurchaseRecord, state: AppState, reload: R) -> impl IntoView
where
    R: Fn() + Copy + 'static,
{
    let table = table();
    let store = use_store();
    let store_words = store_name(table, &purchase.store);
    let paid = format!(
        "Paid {} on {} ({})",
        purchase.price_paid,
        long_date(purchase.purchased_on),
        channel_words(purchase.channel).to_lowercase()
    );
    let matched = purchase.matched_offer.as_ref().map(|offer| {
        format!(
            "You asked for a match to {} at {}.",
            store_name(table, &offer.competitor),
            offer.price
        )
    });
    let received = purchase
        .received_on
        .map(|day| format!("Received {}", long_date(day)));
    let note = purchase.note.clone();
    let heading_id = format!("purchase-{}", purchase.id);
    let purchase = StoredValue::new(purchase);
    let today = state.today;
    let window_rows = move || {
        let today = today.get();
        purchase.with_value(|p| rows(table, p, today))
    };
    let any_reminder = purchase.with_value(|p| {
        windows::engine_windows(table, p)
            .iter()
            .any(|w| w.closes.is_some())
    });
    let confirming = RwSignal::new(false);
    let working = RwSignal::new(false);
    let add_to_calendar = move |_| {
        let result = purchase.with_value(|p| {
            calendar::calendar_for(table, p, Timestamp::now())
                .map_err(|err| format!("The calendar file could not be made: {err}."))
                .and_then(|text| match text {
                    Some(text) => calendar::download(&calendar::file_name(p), &text)
                        .map_err(|why| format!("The calendar file could not be saved: {why}.")),
                    None => Err("No window here has a last day to remind you of.".to_owned()),
                })
        });
        match result {
            Ok(()) => state.announce("Calendar file downloaded."),
            Err(why) => state.notify(why),
        }
    };
    let delete = move |_| {
        if working.get_untracked() {
            return;
        }
        working.set(true);
        let store = store.clone();
        let id = purchase.with_value(|p| p.id.clone());
        leptos::task::spawn_local(async move {
            match store.delete::<PurchaseRecord>(&id).await {
                Ok(()) => {
                    state.announce("Purchase deleted.");
                    reload();
                }
                Err(err) => {
                    working.set(false);
                    confirming.set(false);
                    state.notify(format!("The purchase could not be deleted: {err}."));
                }
            }
        });
    };
    view! {
        <li class="purchase" aria-labelledby=heading_id>
            <h2 id=heading_id.clone() class="purchase-name">
                {purchase.with_value(product_words)}
            </h2>
            <p class="purchase-store">{store_words}</p>
            <p class="purchase-paid">{paid}</p>
            {received.map(|text| view! { <p>{text}</p> })}
            {matched.map(|text| view! { <p>{text}</p> })}
            {note.map(|text| view! { <p class="purchase-note">{text}</p> })}
            <ul class="windows">
                {move || {
                    window_rows()
                        .into_iter()
                        .map(|row| view! { <WindowItem row /> })
                        .collect_view()
                }}
            </ul>
            <div class="purchase-actions">
                {any_reminder
                    .then(|| {
                        view! {
                            <button type="button" class="purchase-calendar" on:click=add_to_calendar>
                                "Add to calendar"
                            </button>
                        }
                    })}
                <button
                    type="button"
                    class="purchase-delete"
                    hidden=move || confirming.get()
                    on:click=move |_| confirming.set(true)
                >
                    "Delete"
                </button>
            </div>
            <div class="purchase-confirm" hidden=move || !confirming.get()>
                <p>"Delete this purchase? Its windows go with it."</p>
                <button
                    type="button"
                    class="purchase-delete-yes"
                    disabled=move || working.get()
                    on:click=delete
                >
                    "Yes, delete it"
                </button>
                <button type="button" on:click=move |_| confirming.set(false)>
                    "Keep it"
                </button>
            </div>
        </li>
    }
}

/// One window: its kind, last day, days left and how it pays.
#[component]
fn WindowItem(row: WindowRow) -> impl IntoView {
    let WindowRow {
        title,
        standing,
        last_day,
        status,
        last_day_text,
        paid_as,
        notes,
        has_reminder,
    } = row;
    let state_class = match standing {
        Standing::Open { .. } => "window window-open",
        Standing::Closed { .. } => "window window-closed",
        Standing::Unknown => "window window-unknown",
    };
    let icon = match standing {
        Standing::Open { .. } => "\u{25cf}",
        Standing::Closed { .. } => "\u{25cb}",
        Standing::Unknown => "?",
    };
    let day = last_day.map(|day| {
        view! {
            <p class="window-day">
                <time datetime=day.to_string()>{last_day_text.clone()}</time>
            </p>
        }
    });
    let day = match day {
        Some(day) => day.into_any(),
        None => view! { <p class="window-day">{last_day_text}</p> }.into_any(),
    };
    view! {
        <li class=state_class>
            <h3 class="window-title">{title}</h3>
            <p class="window-status">
                <span aria-hidden="true">{icon}" "</span>
                {status}
            </p>
            {day}
            <p class="window-paid">{paid_as}</p>
            <ul class="window-notes">
                {notes.into_iter().map(|note| view! { <li>{note}</li> }).collect_view()}
                {(!has_reminder)
                    .then(|| view! { <li>"No calendar reminder: there is no last day to remind you of."</li> })}
            </ul>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::windows::tests::record;
    use super::*;
    use crate::store::Store;
    use crate::store::memory::MemoryStore;
    use futures::executor::block_on;
    use jiff::civil::date;
    use std::rc::Rc;

    #[test]
    fn purchases_list_newest_first_then_latest_saved() {
        let store: Rc<dyn Store> = Rc::new(MemoryStore::new());
        let mut old = record("costco", date(2026, 11, 1));
        old.id = "a".to_owned();
        let mut new = record("costco", date(2026, 12, 1));
        new.id = "b".to_owned();
        new.saved_at = Timestamp::from_second(10).unwrap();
        let mut same_day_later = record("costco", date(2026, 12, 1));
        same_day_later.id = "c".to_owned();
        same_day_later.saved_at = Timestamp::from_second(20).unwrap();
        for p in [&old, &new, &same_day_later] {
            block_on(store.save_purchase(p)).unwrap();
        }
        let ids: Vec<String> = block_on(store.purchases())
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(ids, ["c", "b", "a"]);
    }

    #[test]
    fn deleting_a_purchase_removes_it() {
        let store: Rc<dyn Store> = Rc::new(MemoryStore::new());
        let mut p = record("costco", date(2026, 11, 1));
        p.id = "a".to_owned();
        block_on(store.save_purchase(&p)).unwrap();
        block_on(store.delete::<PurchaseRecord>("a")).unwrap();
        assert!(block_on(store.purchases()).unwrap().is_empty());
    }

    #[test]
    fn a_purchase_is_named_by_product_then_model_then_barcode() {
        let mut p = record("costco", date(2026, 11, 1));
        assert_eq!(product_words(&p), "Barcode 00012345678905");
        p.model = Some("WH-1000XM5".to_owned());
        assert_eq!(product_words(&p), "WH-1000XM5");
        p.product_name = Some("Headphones".to_owned());
        assert_eq!(product_words(&p), "Headphones");
    }
}
