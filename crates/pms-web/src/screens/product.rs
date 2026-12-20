//! The product screen and the typed-price form (T35): "Ask for $X at
//! <store>", the offers with their verdicts and reasons, check-live links,
//! and "Add a price you found" (docs/PLAN.md 1.3 step 8).

use leptos::prelude::*;
use pms_core::Gtin14;

use crate::ui::ScreenHeading;

/// `#/p/<gtin14>`: one product.
#[component]
pub fn ProductScreen(gtin: Gtin14) -> impl IntoView {
    view! {
        <ScreenHeading>"Product"</ScreenHeading>
        <p>"Barcode " {gtin.to_string()}</p>
    }
}
