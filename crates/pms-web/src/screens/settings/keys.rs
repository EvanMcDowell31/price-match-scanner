//! The "Your keys" section: one password field per browser-direct source,
//! saved to the store and shown afterwards only masked, and "Forget all
//! keys" (docs/PLAN.md 1.5, A2).
//!
//! Screens never hold a saved key: [`Held`] keeps only what the page may
//! show, the masked form.

use leptos::html::Button;
use leptos::prelude::*;
use pms_sources::relay::Health;

use crate::state::{AppState, use_app_state};
use crate::store::{KeyRecord, KeySource, RelayAccess, Secret, SourceKey, use_store};

/// What the screen knows about the saved keys: their masked forms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Held {
    keys: Vec<(KeySource, String)>,
    pub relay: Option<HeldRelay>,
}

/// The saved relay, with its token masked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldRelay {
    pub origin: String,
    pub token: String,
}

impl Held {
    /// What `records` (the whole `keys` store) show.
    pub fn from_records(records: &[KeyRecord]) -> Self {
        let mut held = Held::default();
        for record in records {
            match record {
                KeyRecord::Source(SourceKey { source, key }) => held.set_key(*source, key),
                KeyRecord::Relay(access) => held.set_relay(access),
            }
        }
        held
    }

    pub fn has_key(&self, source: KeySource) -> bool {
        self.masked(source).is_some()
    }

    /// The key's masked form, if one is saved.
    pub fn masked(&self, source: KeySource) -> Option<&str> {
        self.keys
            .iter()
            .find(|(held, _)| *held == source)
            .map(|(_, masked)| masked.as_str())
    }

    pub fn set_key(&mut self, source: KeySource, key: &Secret) {
        self.keys.retain(|(held, _)| *held != source);
        self.keys.push((source, key.masked()));
    }

    pub fn set_relay(&mut self, access: &RelayAccess) {
        self.relay = Some(HeldRelay {
            origin: access.origin.clone(),
            token: access.token.masked(),
        });
    }
}

/// Reads the saved keys into `held`.
pub async fn load_held(held: RwSignal<Held>, state: AppState) {
    match use_store().list::<KeyRecord>("").await {
        Ok(records) => held.set(Held::from_records(&records)),
        Err(err) => state.notify(format!("Your saved keys could not be read: {err}")),
    }
}

/// The provider's name, as the field's label uses it.
pub fn provider(source: KeySource) -> &'static str {
    match source {
        KeySource::SearchApi => "SearchApi",
        KeySource::Serper => "Serper",
        KeySource::UpcItemDbPaid => "UPCitemdb paid plan",
    }
}

/// The note on what protects keys, and what doesn't.
pub const PROTECTION: &str = "Keys stay on this device and go only to their provider's address. Other sites served from the same web address as this app could read them, so use keys with a spending cap.";

/// The "Your keys" section.
#[component]
pub fn Keys(held: RwSignal<Held>, health: RwSignal<Option<Health>>) -> impl IntoView {
    let state = use_app_state();
    let confirming = RwSignal::new(false);
    let fields = KeySource::ALL
        .into_iter()
        .map(|source| view! { <KeyField source held /> })
        .collect_view();
    let forget = Callback::new(move |()| {
        confirming.set(false);
        leptos::task::spawn_local(async move {
            match use_store().clear_keys().await {
                Ok(()) => {
                    held.set(Held::default());
                    health.set(None);
                    state.announce("All keys forgotten.");
                }
                Err(err) => state.notify(format!("The keys could not be forgotten: {err}")),
            }
        });
    });
    view! {
        <section class="settings-section" aria-labelledby="keys-title">
            <h2 id="keys-title">"Your keys"</h2>
            <p>
                "Add your own key for a source to turn it on. A saved key shows only its last 4 characters."
            </p>
            {fields}
            <p>{PROTECTION}</p>
            <div class="actions">
                <button
                    id="forget-keys"
                    type="button"
                    class="danger"
                    on:click=move |_| {
                        confirming.set(true);
                        state.announce("Forget all keys? Confirm or cancel below.");
                    }
                >
                    "Forget all keys"
                </button>
            </div>
            <Show when=move || confirming.get()>
                <ForgetConfirm
                    forget=forget
                    cancel=Callback::new(move |()| confirming.set(false))
                />
            </Show>
        </section>
    }
}

/// The question under "Forget all keys". Focus goes to Cancel, the safe
/// answer.
#[component]
fn ForgetConfirm(forget: Callback<()>, cancel: Callback<()>) -> impl IntoView {
    let no = NodeRef::<Button>::new();
    no.on_load(|button| {
        if let Err(err) = button.focus() {
            leptos::logging::error!("focusing the button failed: {err:?}");
        }
    });
    view! {
        <div class="confirm" role="group" aria-labelledby="forget-question">
            <p id="forget-question">
                "Forget every key, and the relay's address and token, on this device? Your other data stays."
            </p>
            <div class="actions">
                <button type="button" class="danger" on:click=move |_| forget.run(())>
                    "Yes, forget all keys"
                </button>
                <button type="button" node_ref=no on:click=move |_| cancel.run(())>
                    "Cancel"
                </button>
            </div>
        </div>
    }
}

/// One provider's key: the field, what is saved and the Save button.
#[component]
fn KeyField(source: KeySource, held: RwSignal<Held>) -> impl IntoView {
    let state = use_app_state();
    let draft = RwSignal::new(String::new());
    let message = RwSignal::new(String::new());
    let name = provider(source);
    let id = format!("key-{}", source.slot());
    let saved = move || match held.with(|held| held.masked(source).map(str::to_owned)) {
        Some(masked) => format!("Saved: {masked}"),
        None => "No key saved.".to_owned(),
    };
    let save = move |_| {
        let text = draft.get_untracked().trim().to_owned();
        if text.is_empty() {
            message.set("Type or paste the key first.".to_owned());
            return;
        }
        let key = Secret::new(text);
        leptos::task::spawn_local(async move {
            let record = KeyRecord::Source(SourceKey { source, key });
            match use_store().put(&record).await {
                Ok(()) => {
                    if let KeyRecord::Source(SourceKey { key, .. }) = &record {
                        held.update(|held| held.set_key(source, key));
                    }
                    draft.set(String::new());
                    message.set(String::new());
                    state.announce(format!("{name} key saved."));
                }
                Err(err) => message.set(format!("The key could not be saved: {err}")),
            }
        });
    };
    view! {
        <div class="field">
            <label for=id.clone()>{format!("{name} key")}</label>
            <input
                id=id
                type="password"
                autocomplete="off"
                autocapitalize="off"
                spellcheck="false"
                prop:value=move || draft.get()
                on:input=move |event| draft.set(event_target_value(&event))
            />
            <p class="hint">{saved}</p>
            <p class="problem" hidden=move || message.with(String::is_empty)>
                {move || message.get()}
            </p>
            <div class="actions">
                <button type="button" aria-label=format!("Save the {name} key") on:click=save>
                    "Save"
                </button>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(source: KeySource, key: &str) -> KeyRecord {
        KeyRecord::Source(SourceKey {
            source,
            key: Secret::new(key),
        })
    }

    #[test]
    fn held_keeps_only_the_masked_forms() {
        let held = Held::from_records(&[
            source(KeySource::SearchApi, "SENTINEL-KEY-123"),
            KeyRecord::Relay(RelayAccess {
                origin: "https://relay.example".to_owned(),
                token: Secret::new("SENTINEL-TOKEN-987654"),
            }),
        ]);
        assert_eq!(held.masked(KeySource::SearchApi), Some("••••-123"));
        assert_eq!(held.masked(KeySource::Serper), None);
        assert!(!held.has_key(KeySource::UpcItemDbPaid));
        let relay = held.relay.as_ref().unwrap();
        assert_eq!(relay.origin, "https://relay.example");
        assert_eq!(relay.token, "••••7654");
        assert!(!format!("{held:?}").contains("SENTINEL"));
    }

    #[test]
    fn short_keys_show_no_characters() {
        // 8 characters or fewer: only the dots. Longer: the last 4.
        for (key, shown) in [
            ("a", "••••"),
            ("abcd", "••••"),
            ("abcde", "••••"),
            ("abcdefgh", "••••"),
            ("abcdefghi", "••••fghi"),
            ("ключ-секретный-ключ", "••••ключ"),
            ("鍵鍵鍵鍵鍵鍵鍵鍵鍵", "••••鍵鍵鍵鍵"),
            ("12345678🔑🔑🔑🔑", "••••🔑🔑🔑🔑"),
            ("1234🔑🔑🔑🔑", "••••"),
        ] {
            let held = Held::from_records(&[source(KeySource::Serper, key)]);
            assert_eq!(held.masked(KeySource::Serper), Some(shown), "{key}");
        }
    }

    #[test]
    fn saving_a_key_again_replaces_what_is_shown() {
        let mut held = Held::default();
        held.set_key(KeySource::Serper, &Secret::new("first-key-1111"));
        held.set_key(KeySource::Serper, &Secret::new("second-key-2222"));
        assert_eq!(held.masked(KeySource::Serper), Some("••••2222"));
        assert_eq!(held.keys.len(), 1);
    }

    #[test]
    fn every_provider_has_a_name() {
        for source in KeySource::ALL {
            assert!(!provider(source).is_empty());
        }
        assert!(PROTECTION.contains("spending cap"));
        assert!(!PROTECTION.contains("github"));
    }
}
