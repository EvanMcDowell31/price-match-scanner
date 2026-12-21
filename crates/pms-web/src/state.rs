//! The app's shared state, [`AppState`], provided as a Leptos context by
//! `App` and read anywhere below it with [`use_app_state`].
//!
//! Every field is a signal, so `AppState` is `Copy`: move it into closures.

use std::collections::BTreeMap;

use jiff::civil::Date;
use leptos::prelude::*;
use pms_core::{ProofForm, RetailerId};
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::route::Route;
use crate::transport::budget::DEFAULT_SEARCHAPI_CALLS_PER_SCAN;

/// The user's settings. Every field has a default and unknown fields are
/// ignored, so settings saved by an older or newer version still load.
///
/// T31 stores them ([`load_settings`], [`save_settings`]); the Settings screen
/// (T38) changes them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The store the user is at ("I'm at"), picked in the header.
    pub home_store: Option<RetailerId>,
    /// The tier the user holds at a store, by the policy's own name for it
    /// (`member_tiers` in that store's policy). No entry means no tier.
    pub member_tiers: BTreeMap<RetailerId, String>,
    /// What the user would rather show where a policy allows either.
    pub proof: ProofForm,
    /// How many SearchApi calls one scan may make; the lookup passes it to
    /// `transport::begin_scan`.
    pub searchapi_calls_per_scan: u32,
    /// SearchApi's Kroger search, which stays off until the owner turns it
    /// on (docs/PLAN.md 9).
    pub kroger_search: bool,
    /// Serper, off until the owner turns it on.
    pub serper: bool,
    /// Best Buy through the relay, off until the owner turns it on.
    pub best_buy: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            home_store: None,
            member_tiers: BTreeMap::new(),
            proof: ProofForm::LivePage,
            searchapi_calls_per_scan: DEFAULT_SEARCHAPI_CALLS_PER_SCAN,
            kroger_search: false,
            serper: false,
            best_buy: false,
        }
    }
}

/// Everything the screens share.
#[derive(Clone, Copy, Debug)]
pub struct AppState {
    /// The user's settings. Change them, then save them with
    /// [`save_settings`].
    pub settings: RwSignal<Settings>,
    /// The saved settings have been read (or could not be). Until then
    /// nothing writes settings: a save would put the defaults over them.
    pub settings_ready: RwSignal<bool>,
    /// Today's date where the browser is ([`clock::today`]), read again
    /// every minute, on every screen change and whenever the page comes
    /// back into view.
    pub today: RwSignal<Date>,
    /// Whether the browser is online (`navigator.onLine` and the
    /// `online`/`offline` events). The app shows "Offline — showing saved
    /// data" while it is false.
    pub online: RwSignal<bool>,
    /// A new version is installed and waits; the app shows "Update ready"
    /// with a Reload button.
    pub update_ready: RwSignal<bool>,
    /// A one-line message any screen can raise. It shows under the header
    /// until the user dismisses it or another notice replaces it; set it to
    /// `None` once it no longer applies.
    pub notice: RwSignal<Option<String>>,
    /// The day of the oldest data a lookup shows, which the offline banner
    /// adds ("… from 2026-12-19"); set by the lookup while it lives.
    pub saved_from: RwSignal<Option<Date>>,
    /// The screen on show. Move with [`AppState::navigate`].
    pub route: ReadSignal<Route>,
    pub(crate) set_route: WriteSignal<Route>,
    /// What the live region says ([`AppState::announce`]).
    pub(crate) announcement: RwSignal<String>,
}

impl AppState {
    /// A fresh state: default settings, today's date, online, the Scan
    /// screen and no messages.
    pub fn new() -> Self {
        let (route, set_route) = signal(Route::Scan);
        Self {
            settings: RwSignal::new(Settings::default()),
            settings_ready: RwSignal::new(false),
            today: RwSignal::new(clock::today()),
            online: RwSignal::new(true),
            update_ready: RwSignal::new(false),
            notice: RwSignal::new(None),
            saved_from: RwSignal::new(None),
            route,
            set_route,
            announcement: RwSignal::new(String::new()),
        }
    }

    /// Changes the settings and saves them, unless the saved ones haven't
    /// been read yet; then nothing changes and this returns false.
    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> bool {
        if !self.settings_ready.get_untracked() {
            return false;
        }
        self.settings.update(change);
        let settings = self.settings.get_untracked();
        let state = *self;
        leptos::task::spawn_local(async move {
            if let Err(err) = save_settings(&settings).await {
                state.notify(format!("Your settings could not be saved: {err}"));
            }
        });
        true
    }

    /// Shows `route`: sets the page's hash, which adds a history entry and
    /// fires `hashchange`, so back and forward work. Nothing happens if the
    /// route is already on show.
    pub fn navigate(&self, route: &Route) {
        #[cfg(target_arch = "wasm32")]
        if let Some(window) = web_sys::window() {
            if let Err(err) = window.location().set_hash(&route.href()) {
                web_sys::console::error_1(&err);
            }
            return;
        }
        if self.route.get_untracked() != *route {
            self.set_route.set(route.clone());
        }
    }

    /// Says `text` through the page's live region (`aria-live="polite"`),
    /// for screen readers. Saying the same text twice in a row says it
    /// again.
    pub fn announce(&self, text: impl Into<String>) {
        let text = text.into();
        self.announcement.update(|said| {
            *said = if *said == text {
                format!("{text}\u{a0}")
            } else {
                text
            };
        });
    }

    /// Raises a one-line notice (see [`AppState::notice`]).
    pub fn notify(&self, text: impl Into<String>) {
        self.notice.set(Some(text.into()));
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

/// The app's state, from the context `App` provides. Panics outside the
/// app's view tree, where there is none.
pub fn use_app_state() -> AppState {
    expect_context::<AppState>()
}

/// Why settings could not be read or written.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SettingsError(pub String);

/// Reads the saved settings, or the defaults when none are saved. The app
/// calls it once at start-up.
///
/// Settings live in IndexedDB's `settings` store ([`crate::store`]);
/// natively, in memory.
///
/// # Errors
/// [`SettingsError`] when the saved settings can't be read; the app then
/// keeps the defaults and shows the error as a notice.
pub async fn load_settings() -> Result<Settings, SettingsError> {
    let store = crate::store::app_store();
    store
        .settings()
        .await
        .map_err(|err| SettingsError(err.to_string()))
}

/// Saves `settings`, which [`load_settings`] then returns.
///
/// # Errors
/// [`SettingsError`] when they can't be saved; callers show it as a notice.
pub async fn save_settings(settings: &Settings) -> Result<(), SettingsError> {
    let store = crate::store::app_store();
    store
        .put(settings)
        .await
        .map_err(|err| SettingsError(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;

    fn retailer(id: &str) -> RetailerId {
        RetailerId::new(id).unwrap()
    }

    #[test]
    fn missing_fields_take_their_defaults() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, Settings::default());
        assert_eq!(settings.home_store, None);
        let settings: Settings = serde_json::from_str(r#"{"home_store":null}"#).unwrap();
        assert_eq!(settings.home_store, None);
    }

    #[test]
    fn the_defaults_keep_the_unreviewed_sources_off() {
        let settings = Settings::default();
        assert!(settings.member_tiers.is_empty());
        assert_eq!(settings.proof, ProofForm::LivePage);
        assert_eq!(settings.searchapi_calls_per_scan, 2);
        assert!(!settings.kroger_search && !settings.serper && !settings.best_buy);
        // An old save, from before these fields, loads with them.
        let old: Settings = serde_json::from_str(r#"{"home_store":"target"}"#).unwrap();
        assert_eq!(
            old,
            Settings {
                home_store: Some(retailer("target")),
                ..Settings::default()
            }
        );
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let settings: Settings = serde_json::from_str(
            r#"{"home_store":"target","proof":"screenshot","tiers":{"costco":"executive"},"v":2}"#,
        )
        .unwrap();
        assert_eq!(settings.home_store, Some(retailer("target")));
    }

    #[test]
    fn settings_round_trip() {
        let settings = Settings {
            home_store: Some(retailer("best-buy")),
            member_tiers: BTreeMap::from([(retailer("costco"), "executive".to_owned())]),
            proof: ProofForm::PrintedAd,
            searchapi_calls_per_scan: 3,
            kroger_search: true,
            serper: true,
            best_buy: true,
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            json,
            r#"{"home_store":"best-buy","member_tiers":{"costco":"executive"},"proof":"printed_ad","searchapi_calls_per_scan":3,"kroger_search":true,"serper":true,"best_buy":true}"#
        );
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
        assert_eq!(
            serde_json::to_string(&Settings::default()).unwrap(),
            r#"{"home_store":null,"member_tiers":{},"proof":"live_page","searchapi_calls_per_scan":2,"kroger_search":false,"serper":false,"best_buy":false}"#
        );
    }

    #[test]
    fn a_bad_store_id_is_refused() {
        assert!(serde_json::from_str::<Settings>(r#"{"home_store":"Best Buy"}"#).is_err());
        assert!(serde_json::from_str::<Settings>(r#"{"home_store":7}"#).is_err());
    }

    #[test]
    fn settings_keep_for_the_session() {
        assert_eq!(block_on(load_settings()), Ok(Settings::default()));
        let settings = Settings {
            home_store: Some(retailer("home-depot")),
            ..Settings::default()
        };
        block_on(save_settings(&settings)).unwrap();
        assert_eq!(block_on(load_settings()), Ok(settings));
    }

    #[test]
    fn a_fresh_state() {
        let state = AppState::new();
        assert_eq!(state.route.get_untracked(), Route::Scan);
        assert_eq!(state.settings.get_untracked(), Settings::default());
        assert!(state.online.get_untracked());
        assert!(!state.update_ready.get_untracked());
        assert_eq!(state.notice.get_untracked(), None);
        assert!(state.today.get_untracked().year() >= 2026);
    }

    #[test]
    fn navigating_natively_sets_the_route() {
        let state = AppState::new();
        state.navigate(&Route::Purchases);
        assert_eq!(state.route.get_untracked(), Route::Purchases);
    }

    #[test]
    fn the_same_announcement_twice_still_changes_the_text() {
        let state = AppState::new();
        state.announce("Scanned");
        assert_eq!(state.announcement.get_untracked(), "Scanned");
        state.announce("Scanned");
        assert_eq!(state.announcement.get_untracked(), "Scanned\u{a0}");
        state.announce("Scanned");
        assert_eq!(state.announcement.get_untracked(), "Scanned");
        state.announce("Saved");
        assert_eq!(state.announcement.get_untracked(), "Saved");
    }

    #[test]
    fn settings_are_not_changed_before_they_are_read() {
        let state = AppState::new();
        assert!(!state.change_settings(|settings| settings.serper = true));
        assert_eq!(state.settings.get_untracked(), Settings::default());
        state.settings_ready.set(true);
        // Ready: the change is made (the save is spawned in the browser).
        assert!(state.settings_ready.get_untracked());
    }

    #[test]
    fn notices() {
        let state = AppState::new();
        state.notify("Saved.");
        assert_eq!(state.notice.get_untracked().as_deref(), Some("Saved."));
    }
}
