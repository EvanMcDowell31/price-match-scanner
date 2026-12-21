//! Settings (T38): where the user shops (store, member tiers, proof), which
//! sources are on, the user's own API keys (shown masked, never exported
//! unless asked), the relay, the user's data, and the "not affiliated" note
//! and credits (docs/PLAN.md 1.4, 1.5, 5, A2).
//!
//! The sections are in `settings/`, in screen order: [`sources`], [`keys`],
//! [`relay`], [`data`] and [`about`]. This file holds the screen and the
//! first section.

use std::collections::BTreeMap;

use leptos::prelude::*;
use pms_core::{ProofForm, RetailerId};
use pms_policy::Table;
use pms_sources::relay::Health;

use crate::state::{AppState, Settings, save_settings, use_app_state};
use crate::store_picker::store_name;
use crate::ui::ScreenHeading;

mod about;
mod data;
mod keys;
mod relay;
mod sources;

/// Changes the settings and saves them; a failed save shows as a notice.
fn update_settings(state: AppState, change: impl FnOnce(&mut Settings)) {
    state.settings.update(change);
    let settings = state.settings.get_untracked();
    leptos::task::spawn_local(async move {
        if let Err(err) = save_settings(&settings).await {
            state.notify(format!("Your settings could not be saved: {err}"));
        }
    });
}

/// A store whose policy lists member tiers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TierStore {
    pub id: RetailerId,
    pub name: String,
    /// The policy's own names for the tiers.
    pub tiers: Vec<String>,
}

/// The stores whose policy lists member tiers, by name.
pub fn tier_stores(table: &Table) -> Vec<TierStore> {
    let mut stores: Vec<TierStore> = table
        .policies()
        .iter()
        .filter(|policy| !policy.member_tiers.is_empty())
        .map(|policy| TierStore {
            id: policy.id.clone(),
            name: store_name(table, &policy.id).unwrap_or_else(|| policy.name.clone()),
            tiers: policy
                .member_tiers
                .iter()
                .map(|tier| tier.name.clone())
                .collect(),
        })
        .collect();
    stores.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    stores
}

/// Sets the tier the user holds at `store`; an empty name means none.
pub fn set_tier(tiers: &mut BTreeMap<RetailerId, String>, store: &RetailerId, tier: &str) {
    if tier.is_empty() {
        tiers.remove(store);
    } else {
        tiers.insert(store.clone(), tier.to_owned());
    }
}

/// The two forms of proof the user may prefer where a policy allows either,
/// with the words for each.
pub const PROOF_CHOICES: [(ProofForm, &str); 2] = [
    (
        ProofForm::LivePage,
        "The competitor's page, live on my phone",
    ),
    (ProofForm::PrintedAd, "A printed ad"),
];

/// `#/settings`.
#[component]
pub fn SettingsScreen() -> impl IntoView {
    let state = use_app_state();
    let held = RwSignal::new(keys::Held::default());
    let health = RwSignal::new(None::<Health>);
    leptos::task::spawn_local(keys::load_held(held, state));
    view! {
        <ScreenHeading>"Settings"</ScreenHeading>
        <WhereYouShop />
        <sources::Sources held health />
        <keys::Keys held health />
        <relay::Relay held health />
        <data::YourData held />
        <about::About />
    }
}

/// "Where you shop": the store, member tiers and the proof preference.
#[component]
fn WhereYouShop() -> impl IntoView {
    let state = use_app_state();
    let current = move || {
        state
            .settings
            .with(|settings| settings.home_store.clone())
            .and_then(|id| store_name(pms_policy::table(), &id))
    };
    let tier_rows = tier_stores(pms_policy::table())
        .into_iter()
        .map(|store| {
            let id = format!("tier-{}", store.id);
            let held = {
                let store_id = store.id.clone();
                move || state.settings.with(|s| s.member_tiers.get(&store_id).cloned())
            };
            let options = store
                .tiers
                .iter()
                .cloned()
                .map(|tier| {
                    let value = tier.clone();
                    let held = held.clone();
                    view! {
                        <option value=value.clone() selected=move || held().as_deref() == Some(&value)>
                            {tier}
                        </option>
                    }
                })
                .collect_view();
            let store_id = store.id.clone();
            view! {
                <div class="field">
                    <label for=id.clone()>{store.name.clone()}</label>
                    <select
                        id=id
                        on:change=move |event| {
                            let tier = event_target_value(&event);
                            update_settings(state, |settings| {
                                set_tier(&mut settings.member_tiers, &store_id, &tier);
                            });
                        }
                    >
                        <option value="" selected=move || held().is_none()>
                            "No tier"
                        </option>
                        {options}
                    </select>
                </div>
            }
        })
        .collect_view();
    let proofs = PROOF_CHOICES
        .into_iter()
        .map(|(form, label)| {
            view! {
                <label class="switch">
                    <input
                        type="radio"
                        name="proof"
                        prop:checked=move || state.settings.with(|s| s.proof == form)
                        on:change=move |_| update_settings(state, |settings| settings.proof = form)
                    />
                    <span>{label}</span>
                </label>
            }
        })
        .collect_view();
    view! {
        <section class="settings-section" aria-labelledby="shop-title">
            <h2 id="shop-title">"Where you shop"</h2>
            <p>
                {move || match current() {
                    Some(name) => format!("You're at {name}."),
                    None => "You haven't picked a store yet.".to_owned(),
                }}
            </p>
            <div class="actions">
                <button type="button" on:click=move |_| data::open_store_picker()>
                    {move || if current().is_some() { "Change store" } else { "Pick your store" }}
                </button>
            </div>
            <h3>"Member tiers"</h3>
            <p>"If you hold a tier at a store whose policy lists them, pick it so its terms are used."</p>
            {tier_rows}
            <fieldset class="choices">
                <legend>"Where a store takes either, I'd rather show"</legend>
                {proofs}
            </fieldset>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> RetailerId {
        RetailerId::new(text).unwrap()
    }

    #[test]
    fn the_tier_list_holds_the_stores_whose_policy_has_tiers() {
        let table = pms_policy::try_table().unwrap();
        let stores = tier_stores(table);
        let expected = table
            .policies()
            .iter()
            .filter(|policy| !policy.member_tiers.is_empty())
            .count();
        assert!(expected > 0);
        assert_eq!(stores.len(), expected);
        for store in &stores {
            assert!(!store.tiers.is_empty(), "{}", store.id);
            let policy = table.policy(&store.id).unwrap();
            let names: Vec<&str> = policy
                .member_tiers
                .iter()
                .map(|t| t.name.as_str())
                .collect();
            assert_eq!(store.tiers, names);
        }
        for pair in stores.windows(2) {
            assert!(pair[0].name <= pair[1].name);
        }
    }

    #[test]
    fn a_tier_is_set_changed_and_cleared() {
        let mut tiers = BTreeMap::new();
        set_tier(&mut tiers, &id("costco"), "executive");
        set_tier(&mut tiers, &id("sams-club"), "plus");
        assert_eq!(
            tiers.get(&id("costco")).map(String::as_str),
            Some("executive")
        );
        set_tier(&mut tiers, &id("costco"), "gold-star");
        assert_eq!(
            tiers.get(&id("costco")).map(String::as_str),
            Some("gold-star")
        );
        set_tier(&mut tiers, &id("costco"), "");
        assert!(!tiers.contains_key(&id("costco")));
        assert_eq!(tiers.len(), 1);
        // Clearing what was never set changes nothing.
        set_tier(&mut tiers, &id("target"), "");
        assert_eq!(tiers.len(), 1);
    }

    #[test]
    fn the_proof_choices_are_the_live_page_and_the_printed_ad() {
        let forms: Vec<ProofForm> = PROOF_CHOICES.iter().map(|(form, _)| *form).collect();
        assert_eq!(forms, [ProofForm::LivePage, ProofForm::PrintedAd]);
        assert_eq!(Settings::default().proof, ProofForm::LivePage);
    }
}
