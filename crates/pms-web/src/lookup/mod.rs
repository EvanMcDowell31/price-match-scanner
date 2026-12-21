//! The lookup orchestrator (T34): identity from the cache and the open
//! databases, then offers from each source within its budget, merged, cached
//! and given verdicts; offline, saved data with its age (docs/PLAN.md 1.3
//! steps 4–8, 1.6). It makes the offer ids that `#/card/<offer-id>` carries.
//!
//! The product screen starts a [`Lookup`] and shows its [`Report`], which is
//! rebuilt as each source answers and whenever the options change. The
//! logic is plain functions over plain data (`merge`, `report`, `words`,
//! `ids`); `run` is the thin async glue over the transport and the store.

mod card;
#[cfg(all(feature = "test-clock", target_arch = "wasm32"))]
mod hook;
mod ids;
pub(crate) mod merge;
mod report;
mod run;
mod words;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use jiff::Timestamp;
use jiff::civil::Date;
use leptos::prelude::*;
use pms_core::{Cents, Gtin14, Offer, Product, ProofForm, RetailerId};
use pms_policy::Verdict;
use serde::{Deserialize, Serialize};

pub use report::{
    BOOK, CheckLive, CodeKind, Identity, Note, OfferLine, Report, Saved, SourceStatus,
    UnknownSeller,
};
pub use words::{SourceState, failure_words};

use crate::route::OfferId;
use crate::state::{AppState, Settings};
use crate::store::Store;
use crate::transport::DEFAULT_SEARCHAPI_CALLS_PER_SCAN;
use report::{Clock, Found};

/// What a lookup takes from the user's settings. The product screen fills
/// it from `Settings` ([`LookupOptions::from_settings`]) and may add the
/// shelf price the shopper typed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LookupOptions {
    /// The store the shopper is at ("I'm at"). `None`: no verdicts, and the
    /// report says "Pick the store you're at".
    pub store: Option<RetailerId>,
    /// The shopper's member tier at that store, by the policy's name for it.
    pub member_tier: Option<String>,
    /// The proof the shopper will show (a typed price carries its own).
    pub proof: ProofForm,
    /// The store's shelf price for the item, when the shopper typed it.
    pub shelf_price: Option<Cents>,
    /// SearchApi calls one scan may make: 0 leaves SearchApi off; Kroger's
    /// own listing needs 2.
    pub searchapi_calls_per_scan: u32,
    /// Also search Kroger's own listing on SearchApi, when Kroger is the
    /// store you're at or on its list.
    pub kroger_search: bool,
    /// Ask Serper (with the user's Serper key).
    pub serper: bool,
    /// Ask Best Buy through the relay.
    pub best_buy: bool,
}

impl Default for LookupOptions {
    /// No store, the live page as proof, 2 SearchApi calls per scan, every
    /// switch off (docs/PLAN.md 9).
    fn default() -> Self {
        LookupOptions {
            store: None,
            member_tier: None,
            proof: ProofForm::LivePage,
            shelf_price: None,
            searchapi_calls_per_scan: DEFAULT_SEARCHAPI_CALLS_PER_SCAN,
            kroger_search: false,
            serper: false,
            best_buy: false,
        }
    }
}

impl LookupOptions {
    /// The options `settings` gives: the store you're at and your tier
    /// there, the proof you'd rather show, SearchApi calls per scan and the
    /// three switches. No shelf price: that is typed per item.
    pub fn from_settings(settings: &Settings) -> LookupOptions {
        let store = settings.home_store.clone();
        let member_tier = store
            .as_ref()
            .and_then(|store| settings.member_tiers.get(store).cloned());
        LookupOptions {
            store,
            member_tier,
            proof: settings.proof,
            shelf_price: None,
            searchapi_calls_per_scan: settings.searchapi_calls_per_scan,
            kroger_search: settings.kroger_search,
            serper: settings.serper,
            best_buy: settings.best_buy,
        }
    }
}

/// Everything the cashier card shows about one offer: the store the shopper
/// is at, the product, the competitor's offer and the engine's verdict on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardData {
    /// The store the shopper is at ("I'm at").
    pub store: RetailerId,
    pub product: Product,
    pub offer: Offer,
    pub verdict: Verdict,
}

/// The saved offer with this id, for the card, read from the store (so it
/// works after a reload and offline) and evaluated again for `today`.
///
/// The options are the ones the item's lookup last used in this session
/// (so the card's verdict is the one the product screen showed), else
/// `settings`' (pass `AppState::settings` once `settings_ready`). `None`
/// when the id is malformed, the offer isn't saved (any more), or no store
/// is picked.
pub async fn card_data(offer: &OfferId, today: Date, settings: &Settings) -> Option<CardData> {
    let key = ids::parse(offer)?;
    let store = crate::store::app_store();
    let options =
        remembered_options(&key.gtin).unwrap_or_else(|| LookupOptions::from_settings(settings));
    let clock = Clock {
        today,
        now: Timestamp::now(),
        utc_offset_mins: utc_offset_mins(),
    };
    card::card_data_in(&*store, pms_policy::table(), &key, &options, &clock).await
}

/// The offline banner's words: "Offline — showing saved data from
/// 2026-12-19" once a lookup shows saved data, else without the date.
pub fn offline_banner(saved_from: Option<Date>) -> String {
    match saved_from {
        Some(day) => format!("{} from {day}", crate::app::OFFLINE),
        None => crate::app::OFFLINE.to_owned(),
    }
}

/// A lookup in progress, for the product screen. `Copy`: move it into
/// closures. It lives as long as the reactive owner it was started under
/// (the screen); a source that answers after that is dropped.
#[derive(Clone, Copy)]
pub struct Lookup {
    found: RwSignal<Found>,
    report: Memo<Report>,
    store: StoredValue<Rc<dyn Store>, LocalStorage>,
}

impl Lookup {
    /// Starts looking `gtin` up: what the device has saved shows at once,
    /// then each source's answer as it arrives.
    ///
    /// Which sources are asked is decided from the options when the lookup
    /// begins: at once, or, while the saved settings are still being read
    /// (`AppState::settings_ready`), once they are. When the options change
    /// later, the verdicts and the sort follow at once (start a new lookup
    /// to ask the sources again). Call it inside a component: it reads the
    /// app's store and state from context, and sets the offline banner's
    /// date while it lives.
    pub fn start(gtin: Gtin14, options: Signal<LookupOptions>) -> Lookup {
        let store = crate::store::use_store();
        let app_state = use_context::<AppState>();
        let today: Signal<Date> = app_state.map_or_else(
            || Signal::stored(crate::clock::today()),
            |state| state.today.into(),
        );
        let found = RwSignal::new(Found::new(&gtin));
        let report = Memo::new(move |_| {
            let clock = Clock {
                today: today.get(),
                now: Timestamp::now(),
                utc_offset_mins: utc_offset_mins(),
            };
            options.with(|options| {
                found.with(|found| report::build(found, options, pms_policy::table(), &clock))
            })
        });

        let begin = {
            let store = store.clone();
            let gtin = gtin.clone();
            move || {
                let first = options.get_untracked();
                remember_options(&gtin, &first);
                let store = store.clone();
                let gtin = gtin.clone();
                leptos::task::spawn_local(async move {
                    let env = run::Env {
                        net: &run::Browser,
                        store: &*store,
                        table: pms_policy::table(),
                        now: Timestamp::now(),
                    };
                    run::run(&env, &gtin, &first, &SignalSink(found)).await;
                });
            }
        };
        // Ended offline: ask again once the connection is back.
        if let Some(state) = app_state {
            let again = begin.clone();
            Effect::new(move |_| {
                let ended_offline = found.with_untracked(|found| found.offline && found.finished);
                if state.online.get() && ended_offline {
                    found.update(|found| found.finished = false);
                    again();
                }
            });
        }
        match app_state {
            // Settings not read yet: the options are still the defaults.
            Some(state) if !state.settings_ready.get_untracked() => {
                Effect::new(move |begun: Option<bool>| {
                    if begun == Some(true) {
                        return true;
                    }
                    let ready = state.settings_ready.get();
                    if ready {
                        begin();
                    }
                    ready
                });
            }
            _ => begin(),
        }

        // The card evaluates an offer with the options the screen used.
        Effect::new(move |_| {
            let options = options.get();
            let gtin = found.with_untracked(|found| found.gtin.clone());
            remember_options(&gtin, &options);
        });
        if let Some(state) = app_state {
            Effect::new(move |_| {
                let from = report.with(|report| report.saved_from);
                state.saved_from.set(from);
            });
            on_cleanup(move || {
                state.saved_from.try_set(None);
            });
        }

        Lookup {
            found,
            report,
            store: StoredValue::new_local(store),
        }
    }

    /// What the screen shows; it changes as sources answer.
    pub fn report(&self) -> Signal<Report> {
        self.report.into()
    }

    /// Reads the saved product and typed prices again, after the screen
    /// saved a typed price or a corrected field, so the report shows them.
    pub fn reload_saved(&self) {
        let (Some(store), Some(gtin)) = (
            self.store.try_get_value(),
            self.found.try_with_untracked(|found| found.gtin.clone()),
        ) else {
            return;
        };
        let found = self.found;
        leptos::task::spawn_local(async move {
            run::reload_saved(&*store, &gtin, Timestamp::now(), &SignalSink(found)).await;
        });
    }

    /// Removes the price the user typed whose [`OfferLine::id`] is `id`,
    /// then reads the saved data again so the report drops it.
    ///
    /// # Errors
    /// Why it wasn't removed, in words.
    pub async fn remove_typed(self, id: OfferId) -> Result<(), String> {
        let key = ids::typed_key(&id).ok_or("it isn't a price you typed")?;
        let store = self.store.try_get_value().ok_or("the screen has closed")?;
        store
            .delete::<crate::store::TypedPriceRecord>(&key)
            .await
            .map_err(|err| err.to_string())?;
        self.reload_saved();
        Ok(())
    }
}

/// Found data kept in a signal: changes after the screen has gone are
/// dropped.
struct SignalSink(RwSignal<Found>);

impl run::Sink for SignalSink {
    fn update(&self, change: &mut dyn FnMut(&mut Found)) {
        self.0.try_update(|found| change(found));
    }

    fn alive(&self) -> bool {
        self.0.try_with_untracked(|_| ()).is_some()
    }
}

thread_local! {
    /// The options each item's lookup last used in this session, by GTIN.
    static OPTIONS: RefCell<HashMap<Gtin14, LookupOptions>> = RefCell::new(HashMap::new());
}

fn remember_options(gtin: &Gtin14, options: &LookupOptions) {
    OPTIONS.with_borrow_mut(|remembered| {
        remembered.insert(gtin.clone(), options.clone());
    });
}

fn remembered_options(gtin: &Gtin14) -> Option<LookupOptions> {
    OPTIONS.with_borrow(|remembered| remembered.get(gtin).cloned())
}

/// The shelf price typed for `gtin` earlier in this session, at `store`:
/// what the product screen shows again when the shopper comes back to it.
pub fn remembered_shelf_price(gtin: &Gtin14, store: Option<&RetailerId>) -> Option<Cents> {
    remembered_options(gtin)
        .filter(|options| options.store.as_ref() == store)
        .and_then(|options| options.shelf_price)
}

/// The shopper's offset from UTC in minutes, east positive (UTC−5 is −300).
fn utc_offset_mins() -> i32 {
    #[cfg(target_arch = "wasm32")]
    {
        // JavaScript counts minutes west of UTC, and may give a fraction.
        -(js_sys::Date::new_0().get_timezone_offset().round() as i32)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        0
    }
}
