//! The app's shared state, [`AppState`], provided as a Leptos context by
//! `App` and read anywhere below it with [`use_app_state`].
//!
//! Every field is a signal, so `AppState` is `Copy`: move it into closures.

use jiff::civil::Date;
use leptos::prelude::*;
use pms_core::RetailerId;
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::route::Route;

/// The user's settings. Every field has a default and unknown fields are
/// ignored, so settings saved by an older or newer version still load.
///
/// T38 adds fields here; T31 stores them ([`load_settings`],
/// [`save_settings`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The store the user is at ("I'm at"), picked in the header.
    pub home_store: Option<RetailerId>,
}

/// Everything the screens share.
#[derive(Clone, Copy, Debug)]
pub struct AppState {
    /// The user's settings. Change them, then save them with
    /// [`save_settings`].
    pub settings: RwSignal<Settings>,
    /// Today's date where the browser is ([`clock::today`]), read again
    /// whenever the page comes back into view.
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
            today: RwSignal::new(clock::today()),
            online: RwSignal::new(true),
            update_ready: RwSignal::new(false),
            notice: RwSignal::new(None),
            route,
            set_route,
            announcement: RwSignal::new(String::new()),
        }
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

// Until T31: the session's settings, in memory.
thread_local! {
    static SAVED: std::cell::RefCell<Option<Settings>> = const { std::cell::RefCell::new(None) };
}

/// Reads the saved settings, or the defaults when none are saved. The app
/// calls it once at start-up.
///
/// For now settings live in memory for the session. T31 reads them from
/// IndexedDB here (the `settings` store), keeping this signature.
///
/// # Errors
/// [`SettingsError`] when the saved settings can't be read; the app then
/// keeps the defaults and shows the error as a notice.
pub async fn load_settings() -> Result<Settings, SettingsError> {
    Ok(SAVED
        .with(|saved| saved.borrow().clone())
        .unwrap_or_default())
}

/// Saves `settings`, which [`load_settings`] then returns.
///
/// For now settings live in memory for the session. T31 writes them to
/// IndexedDB here, keeping this signature.
///
/// # Errors
/// [`SettingsError`] when they can't be saved; callers show it as a notice.
pub async fn save_settings(settings: &Settings) -> Result<(), SettingsError> {
    SAVED.with(|saved| *saved.borrow_mut() = Some(settings.clone()));
    Ok(())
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
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(json, r#"{"home_store":"best-buy"}"#);
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
        assert_eq!(
            serde_json::to_string(&Settings::default()).unwrap(),
            r#"{"home_store":null}"#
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
    fn notices() {
        let state = AppState::new();
        state.notify("Saved.");
        assert_eq!(state.notice.get_untracked().as_deref(), Some("Saved."));
    }
}
