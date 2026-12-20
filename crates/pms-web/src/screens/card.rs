//! The cashier card (T36): one chosen offer with its QR (made on the device),
//! the quote and date, the store's proof rules, and a wake lock where the
//! browser has one (docs/PLAN.md 1.3 step 9).

use leptos::prelude::*;

use crate::route::OfferId;
use crate::ui::ScreenHeading;

/// `#/card/<offer-id>`: the card for one offer.
#[component]
pub fn CardScreen(offer: OfferId) -> impl IntoView {
    view! {
        <ScreenHeading>"Cashier card"</ScreenHeading>
        <p>"Offer " {offer.to_string()}</p>
    }
}
