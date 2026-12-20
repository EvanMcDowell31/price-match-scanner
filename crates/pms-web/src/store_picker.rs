//! The "I'm at" picker (docs/PLAN.md 1.3 step 5): the header's button, which
//! names the store the user is at, and the dialog that picks it.
//!
//! The list holds the retailers that have a policy in [`pms_policy::table`]
//! and stores to walk into ([`pms_policy::Retailer::has_stores`]), sorted by
//! name. The filter box matches names and aliases through
//! [`pms_policy::normalize_name`], so "lowes" finds "Lowe's".

use leptos::html::Dialog;
use leptos::prelude::*;
use pms_core::RetailerId;
use pms_policy::{Table, normalize_name};

use crate::state::{AppState, save_settings, use_app_state};

/// One store in the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreChoice {
    pub id: RetailerId,
    /// The registry's display name.
    pub name: String,
    /// The name, then each alias, through [`normalize_name`]: what the
    /// filter matches.
    keys: Vec<String>,
}

/// The stores a user can be at: retailers with a policy and stores, sorted
/// by name as [`normalize_name`] spells it (so "The Home Depot" sorts under
/// H), then by display name.
pub fn store_choices(table: &Table) -> Vec<StoreChoice> {
    let mut choices: Vec<StoreChoice> = table
        .policies()
        .iter()
        .filter_map(|policy| table.retailer(&policy.id))
        .filter(|retailer| retailer.has_stores)
        .map(|retailer| StoreChoice {
            id: retailer.id.clone(),
            name: retailer.name.clone(),
            keys: std::iter::once(&retailer.name)
                .chain(&retailer.aliases)
                .map(|name| normalize_name(name))
                .collect(),
        })
        .collect();
    choices.sort_by(|a, b| a.keys[0].cmp(&b.keys[0]).then_with(|| a.name.cmp(&b.name)));
    choices
}

/// The choices whose name or an alias contains `query`, both through
/// [`normalize_name`]. A query that normalises to nothing ("", "the") keeps
/// them all.
pub fn filter_choices<'a>(choices: &'a [StoreChoice], query: &str) -> Vec<&'a StoreChoice> {
    let query = normalize_name(query);
    choices
        .iter()
        .filter(|choice| query.is_empty() || choice.keys.iter().any(|key| key.contains(&query)))
        .collect()
}

/// The display name of the store with `id`, if the table knows it.
pub fn store_name(table: &Table, id: &RetailerId) -> Option<String> {
    table.retailer(id).map(|retailer| retailer.name.clone())
}

/// The header's button text for the chosen store's name.
pub fn header_label(name: Option<&str>) -> String {
    match name {
        Some(name) => format!("I'm at {name}"),
        None => "Pick your store".to_owned(),
    }
}

/// The header's "I'm at" button and its picker dialog.
#[component]
pub fn StorePicker() -> impl IntoView {
    let state = use_app_state();
    let dialog = NodeRef::<Dialog>::new();
    let query = RwSignal::new(String::new());
    let choices = StoredValue::new(store_choices(pms_policy::table()));
    let label = move || {
        let name = state
            .settings
            .with(|settings| settings.home_store.clone())
            .and_then(|id| store_name(pms_policy::table(), &id));
        header_label(name.as_deref())
    };
    let open = move |_| {
        query.set(String::new());
        if let Some(dialog) = dialog.get_untracked()
            && let Err(err) = dialog.show_modal()
        {
            leptos::logging::error!("opening the store picker failed: {err:?}");
        }
    };
    let close = move || {
        if let Some(dialog) = dialog.get_untracked() {
            dialog.close();
        }
    };
    let pick = move |id: RetailerId| {
        choose(state, id);
        close();
    };
    let shown = Memo::new(move |_| {
        query.with(|query| {
            choices.with_value(|choices| {
                filter_choices(choices, query)
                    .into_iter()
                    .cloned()
                    .collect::<Vec<_>>()
            })
        })
    });
    view! {
        <button type="button" class="store-button" aria-haspopup="dialog" on:click=open>
            {label}
        </button>
        <dialog class="picker" node_ref=dialog aria-labelledby="picker-title">
            <div class="picker-head">
                <h2 id="picker-title">"Which store are you in?"</h2>
                <button type="button" on:click=move |_| close()>
                    "Close"
                </button>
            </div>
            <div class="picker-filter">
                <label for="store-filter">"Filter stores"</label>
                <input
                    id="store-filter"
                    type="search"
                    autocomplete="off"
                    enterkeyhint="search"
                    prop:value=move || query.get()
                    on:input=move |event| query.set(event_target_value(&event))
                />
            </div>
            <ul class="picker-list">
                <For
                    each=move || shown.get()
                    key=|choice| choice.id.clone()
                    children=move |choice| {
                        let id = choice.id.clone();
                        let current = {
                            let id = id.clone();
                            move || {
                                state
                                    .settings
                                    .with(|settings| settings.home_store.as_ref() == Some(&id))
                                    .then_some("true")
                            }
                        };
                        view! {
                            <li>
                                <button
                                    type="button"
                                    aria-current=current
                                    on:click=move |_| pick(id.clone())
                                >
                                    {choice.name}
                                </button>
                            </li>
                        }
                    }
                />
            </ul>
            <p class="picker-empty" hidden=move || shown.with(|shown| !shown.is_empty())>
                "No store matches that. Only stores whose price-match policy has been researched are listed."
            </p>
        </dialog>
    }
}

/// Makes `id` the user's store, and saves the settings.
fn choose(state: AppState, id: RetailerId) {
    state
        .settings
        .update(|settings| settings.home_store = Some(id));
    let settings = state.settings.get_untracked();
    leptos::task::spawn_local(async move {
        if let Err(err) = save_settings(&settings).await {
            state.notify(format!("Your store choice could not be saved: {err}"));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(choices: &[&StoreChoice]) -> Vec<String> {
        choices.iter().map(|choice| choice.id.to_string()).collect()
    }

    fn table() -> &'static Table {
        pms_policy::try_table().unwrap()
    }

    #[test]
    fn the_list_holds_researched_stores_you_can_walk_into() {
        let table = table();
        let choices = store_choices(table);
        let expected: Vec<&RetailerId> = table
            .policies()
            .iter()
            .map(|policy| &policy.id)
            .filter(|id| {
                table
                    .retailer(id)
                    .is_some_and(|retailer| retailer.has_stores)
            })
            .collect();
        assert_eq!(choices.len(), expected.len());
        assert!(choices.len() >= 40, "{}", choices.len());
        for choice in &choices {
            assert!(table.policy(&choice.id).is_some(), "{}", choice.id);
            let retailer = table.retailer(&choice.id).unwrap();
            assert!(retailer.has_stores, "{}", choice.id);
            assert_eq!(choice.name, retailer.name);
        }
        // Online only: no store to be at.
        for online in ["amazon", "chewy", "newegg", "wayfair"] {
            assert!(
                choices.iter().all(|choice| choice.id.as_str() != online),
                "{online}"
            );
        }
        // Retailers in the registry without a researched policy are left out.
        assert!(
            table.retailers().len() > table.policies().len(),
            "the registry also names unresearched competitors"
        );
    }

    #[test]
    fn the_list_is_sorted_by_name() {
        let choices = store_choices(table());
        for pair in choices.windows(2) {
            assert!(
                normalize_name(&pair[0].name) <= normalize_name(&pair[1].name),
                "{} before {}",
                pair[0].name,
                pair[1].name
            );
        }
        let position = |id: &str| {
            choices
                .iter()
                .position(|choice| choice.id.as_str() == id)
                .unwrap()
        };
        // "The Home Depot" sorts under H.
        assert!(position("hobby-lobby") < position("home-depot"));
        assert!(position("home-depot") < position("ikea"));
        assert_eq!(position("academy-sports-outdoors"), 0);
    }

    #[test]
    fn the_filter_matches_names_and_aliases_loosely() {
        let choices = store_choices(table());
        let found = |query: &str| ids(&filter_choices(&choices, query));
        assert_eq!(found("depot"), ["home-depot", "office-depot"]);
        assert_eq!(found("The Home Depot"), ["home-depot"]);
        assert_eq!(found("lowes"), ["lowes"]);
        assert_eq!(found("LOWE’S"), ["lowes"]);
        assert_eq!(found("  sam's  "), ["sams-club"]);
        // Aliases: Cabela's is part of Bass Pro Shops, Safeway of Albertsons.
        assert_eq!(found("cabelas"), ["bass-pro-shops-cabelas"]);
        assert_eq!(found("safeway"), ["albertsons-safeway"]);
        assert_eq!(found("heb"), ["h-e-b"]);
        assert_eq!(found("Toys R Us"), ["toys-r-us"]);
        assert!(found("zzz").is_empty());
    }

    #[test]
    fn an_empty_filter_keeps_every_store() {
        let choices = store_choices(table());
        for query in ["", "   ", "the", "Inc."] {
            assert_eq!(
                filter_choices(&choices, query).len(),
                choices.len(),
                "{query:?}"
            );
        }
    }

    #[test]
    fn the_header_names_the_store() {
        let table = table();
        let target = RetailerId::new("target").unwrap();
        assert_eq!(store_name(table, &target).as_deref(), Some("Target"));
        assert_eq!(header_label(Some("Target")), "I'm at Target");
        assert_eq!(header_label(None), "Pick your store");
        let unknown = RetailerId::new("no-such-store").unwrap();
        assert_eq!(store_name(table, &unknown), None);
    }
}
