//! Settings (T38): the user's own API keys (shown masked, never exported),
//! the relay, member tiers, licences and attribution, and the "not
//! affiliated" note (docs/PLAN.md 1.5, A2).

use leptos::prelude::*;

use crate::ui::ScreenHeading;

/// `#/settings`.
#[component]
pub fn SettingsScreen() -> impl IntoView {
    view! {
        <ScreenHeading>"Settings"</ScreenHeading>
        <p>"Your API keys, the relay and member tiers."</p>
    }
}
