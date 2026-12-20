//! Purchases (T37): what "I bought it" recorded, each store's own-price
//! window with its reminders, and the .ics download (docs/PLAN.md 1.3 step 9,
//! 4.2).

use leptos::prelude::*;

use crate::ui::ScreenHeading;

/// `#/purchases`.
#[component]
pub fn PurchasesScreen() -> impl IntoView {
    view! {
        <ScreenHeading>"Purchases"</ScreenHeading>
        <p>"Your purchases and their price-adjustment windows."</p>
    }
}
