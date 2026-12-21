//! The app: a header with the "I'm at" picker, banners (update ready,
//! offline, the notice), the routed screen inside an error boundary, and
//! the bottom nav (Scan, Purchases, Settings).
//!
//! Routing is the page's hash (docs/PLAN.md 2.1): `App` reads it at start
//! and on every `hashchange` with [`Route::parse`]. An unknown hash shows
//! Scan; a bad product link shows Scan with a notice. Either way the address
//! bar is then corrected to the screen's own hash, without a new history
//! entry.

use leptos::prelude::*;

use crate::error::boundary_fallback;
use crate::route::Route;
use crate::screens::card::CardScreen;
use crate::screens::product::ProductScreen;
use crate::screens::purchases::PurchasesScreen;
use crate::screens::scan::ScanScreen;
use crate::screens::settings::SettingsScreen;
use crate::state::{AppState, load_settings};
use crate::store_picker::StorePicker;
use crate::sw;
use crate::ui::LiveRegion;

/// The app's name, as the header and the page title show it.
pub const APP_NAME: &str = "Price Match Scanner";

/// The banner shown while the browser is offline; while a lookup shows
/// saved data, [`crate::lookup::offline_banner`] adds its date.
pub const OFFLINE: &str = "Offline — showing saved data";

/// The banner shown when a new version waits.
pub const UPDATE_READY: &str = "Update ready";

/// Moves today on to `date` once midnight has passed, so a screen left in
/// view shows the new day; the same date sets nothing, so nothing redraws.
/// The page calls it with the browser's date every minute, on each screen
/// change and whenever the page comes back into view.
pub fn roll_today(state: AppState, date: jiff::civil::Date) {
    if state.today.get_untracked() != date {
        state.today.set(date);
    }
}

/// The page title for a screen.
pub fn page_title(route: &Route) -> String {
    format!("{} – {APP_NAME}", route.name())
}

/// What a hash shows, and the notice it raises, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub route: Route,
    pub notice: Option<String>,
}

/// [`Route::parse`], with Scan for any hash that names no screen.
pub fn resolve(hash: &str) -> Resolved {
    match Route::parse(hash) {
        Ok(route) => Resolved {
            route,
            notice: None,
        },
        Err(err) => Resolved {
            route: Route::Scan,
            notice: err.notice(),
        },
    }
}

/// The hash the address bar should show instead of `hash`, if any: the
/// screen's own spelling. A bare address (no hash) is left alone.
pub fn corrected_hash(hash: &str, route: &Route) -> Option<String> {
    let canonical = route.href();
    (!hash.is_empty() && hash != canonical).then_some(canonical)
}

/// The root component. `state` comes from `start()`; `App` provides it as
/// the context every screen reads with [`crate::state::use_app_state`].
#[component]
pub fn App(state: AppState) -> impl IntoView {
    provide_context(state);
    crate::store::provide_store();
    #[cfg(target_arch = "wasm32")]
    browser::start(state);
    leptos::task::spawn_local(async move {
        match load_settings().await {
            Ok(settings) => state.settings.set(settings),
            Err(err) => state.notify(format!("Your settings could not be read: {err}")),
        }
        state.settings_ready.set(true);
    });

    view! {
        <div
            class="app"
            data-settings-ready=move || if state.settings_ready.get() { "true" } else { "false" }
        >
            <header class="app-header">
                <p class="app-name">{APP_NAME}</p>
                <StorePicker />
            </header>
            <Banners />
            <main class="app-main">
                <ErrorBoundary fallback=boundary_fallback>
                    // Keyed by the route, so each screen change builds the
                    // new screen afresh: its h1 is a new element, and moving
                    // the focus to it announces the screen. Unkeyed, screens
                    // of the same shape would be patched in place.
                    <For each=move || [state.route.get()] key=Route::clone children=screen />
                </ErrorBoundary>
            </main>
            <Nav />
            <LiveRegion />
        </div>
    }
}

/// The screen for `route`.
fn screen(route: Route) -> AnyView {
    match route {
        Route::Scan => view! { <ScanScreen /> }.into_any(),
        Route::Product(gtin) => view! { <ProductScreen gtin /> }.into_any(),
        Route::Card(offer) => view! { <CardScreen offer /> }.into_any(),
        Route::Purchases => view! { <PurchasesScreen /> }.into_any(),
        Route::Settings => view! { <SettingsScreen /> }.into_any(),
    }
}

/// The offline banner's words ([`crate::lookup::offline_banner`]), split
/// before the date they end with, if any, so the date can stay on one line.
fn banner_parts(saved_from: Option<jiff::civil::Date>) -> (String, Option<String>) {
    let text = crate::lookup::offline_banner(saved_from);
    let day = saved_from.map(|day| day.to_string());
    match day.as_deref().and_then(|day| text.strip_suffix(day)) {
        Some(words) => (words.to_owned(), day),
        None => (text, None),
    }
}

/// Update ready, offline and the notice, in a polite live region so each
/// is read out as it appears.
#[component]
fn Banners() -> impl IntoView {
    let state = crate::state::use_app_state();
    view! {
        <div class="banners" aria-live="polite">
            {move || {
                state
                    .update_ready
                    .get()
                    .then(|| {
                        view! {
                            <div class="banner banner-update">
                                <p>{UPDATE_READY}</p>
                                <button type="button" on:click=|_| sw::apply_update()>
                                    "Reload"
                                </button>
                            </div>
                        }
                    })
            }}
            {move || {
                (!state.online.get())
                    .then(|| {
                        view! {
                            <div class="banner banner-offline">
                                <p>
                                    {move || {
                                        let (words, day) = banner_parts(state.saved_from.get());
                                        view! {
                                            {words}
                                            {day.map(|day| view! { <span class="banner-date">{day}</span> })}
                                        }
                                    }}
                                </p>
                            </div>
                        }
                    })
            }}
            {move || {
                state
                    .notice
                    .get()
                    .map(|notice| {
                        view! {
                            <div class="banner banner-notice">
                                <p>{notice}</p>
                                <button type="button" on:click=move |_| state.notice.set(None)>
                                    "Dismiss"
                                </button>
                            </div>
                        }
                    })
            }}
        </div>
    }
}

/// The bottom nav (a side rail on wide or landscape screens). The current
/// screen's link has `aria-current="page"`; product and card screens have
/// no link of their own.
#[component]
fn Nav() -> impl IntoView {
    let state = crate::state::use_app_state();
    let link = move |route: Route| {
        let href = route.href();
        let name = route.name();
        let current = move || state.route.with(|shown| *shown == route).then_some("page");
        view! {
            <a href=href aria-current=current>
                {name}
            </a>
        }
    };
    view! {
        <nav class="app-nav" aria-label="Screens">
            {link(Route::Scan)}
            {link(Route::Purchases)}
            {link(Route::Settings)}
        </nav>
    }
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use leptos::prelude::*;
    use wasm_bindgen::JsValue;

    use crate::clock;
    use crate::state::AppState;

    /// Shows the hash's screen now, then on every `hashchange`; reads today
    /// again every minute, on every screen change and whenever the page
    /// comes back into view.
    pub fn start(state: AppState) {
        show_hash(state);
        // The listeners and the timer live as long as the page.
        let _ = window_event_listener_untyped("hashchange", move |_| show_hash(state));
        let _ = window_event_listener_untyped("visibilitychange", move |_| {
            if document().visibility_state() == web_sys::VisibilityState::Visible {
                read_today(state);
            }
        });
        set_interval(
            move || read_today(state),
            std::time::Duration::from_secs(60),
        );
        // Test builds mark the date in use, for the e2e tests.
        #[cfg(feature = "test-clock")]
        Effect::new(move |_| {
            let today = state.today.get().to_string();
            if let Some(root) = document().document_element()
                && let Err(err) = root.set_attribute("data-today", &today)
            {
                web_sys::console::error_1(&err);
            }
        });
    }

    /// Midnight may have passed since today was last read.
    fn read_today(state: AppState) {
        super::roll_today(state, clock::today());
    }

    fn show_hash(state: AppState) {
        read_today(state);
        let hash = window().location().hash().unwrap_or_default();
        let resolved = super::resolve(&hash);
        if let Some(notice) = resolved.notice {
            state.notify(notice);
        }
        if let Some(hash) = super::corrected_hash(&hash, &resolved.route)
            && let Err(err) = window()
                .history()
                .and_then(|history| history.replace_state_with_url(&JsValue::NULL, "", Some(&hash)))
        {
            web_sys::console::error_1(&err);
        }
        document().set_title(&super::page_title(&resolved.route));
        if state.route.get_untracked() != resolved.route {
            state.set_route.set(resolved.route);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::{BAD_PRODUCT_LINK, OfferId};
    use pms_core::Gtin14;

    #[test]
    fn hashes_resolve_to_a_screen() {
        assert_eq!(
            resolve("#/settings"),
            Resolved {
                route: Route::Settings,
                notice: None
            }
        );
        assert_eq!(
            resolve("#/nowhere"),
            Resolved {
                route: Route::Scan,
                notice: None
            }
        );
        assert_eq!(
            resolve("#/p/00012345678906"),
            Resolved {
                route: Route::Scan,
                notice: Some(BAD_PRODUCT_LINK.to_owned())
            }
        );
    }

    #[test]
    fn the_address_bar_is_corrected_to_the_screens_hash() {
        let product = Route::Product(Gtin14::parse("00012345678905").unwrap());
        assert_eq!(corrected_hash("", &Route::Scan), None);
        assert_eq!(corrected_hash("#/scan", &Route::Scan), None);
        assert_eq!(
            corrected_hash("#/", &Route::Scan).as_deref(),
            Some("#/scan")
        );
        assert_eq!(
            corrected_hash("#/nowhere", &Route::Scan).as_deref(),
            Some("#/scan")
        );
        assert_eq!(
            corrected_hash("#/p/012345678905", &product).as_deref(),
            Some("#/p/00012345678905")
        );
        assert_eq!(corrected_hash("#/p/00012345678905", &product), None);
        let card = Route::Card(OfferId::new("a/b").unwrap());
        assert_eq!(
            corrected_hash("#/card/a/b", &card).as_deref(),
            Some("#/card/a%2Fb")
        );
        assert_eq!(corrected_hash("#/card/a%2Fb", &card), None);
    }

    #[test]
    fn page_titles() {
        assert_eq!(page_title(&Route::Scan), "Scan – Price Match Scanner");
        assert_eq!(
            page_title(&Route::Purchases),
            "Purchases – Price Match Scanner"
        );
    }

    #[test]
    fn the_offline_banners_date_is_apart_from_its_words() {
        let day = jiff::civil::date(2026, 12, 19);
        assert_eq!(
            banner_parts(Some(day)),
            (
                "Offline — showing saved data from ".to_owned(),
                Some("2026-12-19".to_owned())
            )
        );
        assert_eq!(banner_parts(None), (OFFLINE.to_owned(), None));
    }

    #[test]
    fn a_new_day_moves_today_on() {
        let state = AppState::new();
        let day = jiff::civil::date(2026, 12, 19);
        state.today.set(day);
        roll_today(state, day);
        assert_eq!(state.today.get_untracked(), day);
        roll_today(state, day.tomorrow().unwrap());
        assert_eq!(state.today.get_untracked(), jiff::civil::date(2026, 12, 20));
    }
}
