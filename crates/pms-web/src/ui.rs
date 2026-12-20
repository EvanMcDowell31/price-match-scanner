//! Shared pieces for every screen: [`ScreenHeading`], the screen's one `h1`,
//! which takes focus when it appears, and [`LiveRegion`], the page's
//! `aria-live="polite"` element (docs/PLAN.md 7.4, A5).

use leptos::html::H1;
use leptos::prelude::*;

use crate::state::use_app_state;

/// A screen's heading: its one `h1`. When it appears, the page scrolls to
/// the top and the heading takes focus, so every route change moves focus
/// to the new screen and screen readers read its name. Every screen starts
/// with exactly one.
///
/// ```ignore
/// view! { <ScreenHeading>"Purchases"</ScreenHeading> }
/// ```
#[component]
pub fn ScreenHeading(children: Children) -> impl IntoView {
    let heading = NodeRef::<H1>::new();
    heading.on_load(|h1| {
        // The page scrolls, not the screen: a new screen starts at the top,
        // under the header.
        window().scroll_to_with_x_and_y(0.0, 0.0);
        if let Err(err) = h1.focus() {
            leptos::logging::error!("focusing the heading failed: {err:?}");
        }
    });
    view! {
        <h1 class="screen-heading" tabindex="-1" node_ref=heading>
            {children()}
        </h1>
    }
}

/// The page's polite live region, which screen readers read out when its
/// text changes. `App` renders the one the page has; screens write to it
/// with [`crate::state::AppState::announce`] (scan results, for instance),
/// never by rendering another.
#[component]
pub fn LiveRegion() -> impl IntoView {
    let state = use_app_state();
    view! {
        <p class="visually-hidden" aria-live="polite" aria-atomic="true">
            {move || state.announcement.get()}
        </p>
    }
}
