//! The scan screen (T33): the camera from a tap, the guide box, torch and
//! zoom, the two-read accept, and typed entry (docs/PLAN.md 1.3 steps 1–3, 2.4).

use leptos::prelude::*;

use crate::ui::ScreenHeading;

/// `#/scan`, the default screen.
#[component]
pub fn ScanScreen() -> impl IntoView {
    view! {
        <ScreenHeading>"Scan"</ScreenHeading>
        <p>"Scan a product's barcode, or type the number under it."</p>
    }
}
