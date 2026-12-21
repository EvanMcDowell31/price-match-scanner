//! The "Relay" section: the relay's address and this device's token, saved
//! to the store, and "Check the relay" (docs/PLAN.md 6, 1.5). The relay is
//! optional; without one its sources are "not set up".

use leptos::prelude::*;
use pms_sources::relay::{Health, RelaySource, SourceState};

use super::keys::{Held, HeldRelay};
use crate::relay_client::{self, RelayConfig};
use crate::state::{AppState, use_app_state};
use crate::store::{KeyRecord, RelayAccess, Secret, use_store};

/// The address as the store keeps it: no spaces, no trailing slash, lower
/// case. Words for the user when it can't be one.
///
/// The store takes `https://` or `http://`, then a host and maybe a port.
/// Whether the transport will send to it is the health check's answer.
pub fn normalise_origin(text: &str) -> Result<String, String> {
    let text = text.trim().to_ascii_lowercase();
    if text.is_empty() {
        return Err("Type the relay's address first.".to_owned());
    }
    let Some(host) = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
    else {
        return Err("The relay's address must start with https://".to_owned());
    };
    let scheme = &text[..text.len() - host.len()];
    let host = host.trim_end_matches('/');
    let plain = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    if !plain {
        return Err(
            "The relay's address should be just the site, such as https://relay.example, with no path."
                .to_owned(),
        );
    }
    Ok(format!("{scheme}{host}"))
}

/// What the relay's health check said, in a sentence.
pub fn summarize(health: &Health) -> String {
    let name = |source: RelaySource| match source {
        RelaySource::UpcItemDb => "UPCitemdb trial",
        RelaySource::Keepa => "Keepa",
        RelaySource::BestBuy => "Best Buy",
    };
    let list = |wanted: SourceState| {
        let names: Vec<&str> = [
            RelaySource::UpcItemDb,
            RelaySource::Keepa,
            RelaySource::BestBuy,
        ]
        .into_iter()
        .filter(|source| health.state(*source) == wanted)
        .map(name)
        .collect();
        if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        }
    };
    format!(
        "The relay answered. Version {}. Sources on at the relay: {}. Off: {}.",
        health.version,
        list(SourceState::On),
        list(SourceState::Off)
    )
}

/// Asks the saved relay for its health and shows the answer. Does nothing
/// when no relay is saved.
async fn check(
    state: AppState,
    health: RwSignal<Option<Health>>,
    result: RwSignal<String>,
    checking: RwSignal<bool>,
) {
    let access = match use_store().relay().await {
        Ok(Some(access)) => access,
        Ok(None) => {
            result.set("No relay is saved yet.".to_owned());
            return;
        }
        Err(err) => {
            result.set(format!("The saved relay could not be read: {err}"));
            return;
        }
    };
    let config = RelayConfig {
        origin: access.origin.clone(),
        token: access.token.expose().to_owned(),
    };
    checking.set(true);
    result.set("Checking the relay…".to_owned());
    let text = match relay_client::health(&config).await {
        Ok(found) => {
            let text = summarize(&found);
            health.set(Some(found));
            text
        }
        Err(err) => {
            health.set(None);
            format!(
                "The relay can't be used: {}",
                relay_client::error_text(&err)
            )
        }
    };
    checking.set(false);
    state.announce(text.clone());
    result.set(text);
}

/// The "Relay" section.
#[component]
pub fn Relay(held: RwSignal<Held>, health: RwSignal<Option<Health>>) -> impl IntoView {
    let state = use_app_state();
    let origin = RwSignal::new(String::new());
    let token = RwSignal::new(String::new());
    let message = RwSignal::new(String::new());
    let result = RwSignal::new(String::new());
    let checking = RwSignal::new(false);
    // The address isn't a secret: the field starts with the saved one.
    Effect::new(move |filled: Option<bool>| {
        if !filled.unwrap_or(false)
            && let Some(relay) = held.with(|held| held.relay.clone())
        {
            origin.set(relay.origin);
            return true;
        }
        filled.unwrap_or(false)
    });
    let saved = move || match held.with(|held| held.relay.clone()) {
        Some(HeldRelay { origin, token }) => format!("Saved: {origin}, device token {token}"),
        None => "No relay saved.".to_owned(),
    };
    let save = move |_| {
        let address = match normalise_origin(&origin.get_untracked()) {
            Ok(address) => address,
            Err(why) => {
                message.set(why);
                return;
            }
        };
        let typed = token.get_untracked().trim().to_owned();
        leptos::task::spawn_local(async move {
            let store = use_store();
            // Leaving the token empty keeps the saved one.
            let secret = if typed.is_empty() {
                match store.relay().await {
                    Ok(Some(access)) => access.token,
                    Ok(None) => {
                        message.set("Type this device's token first.".to_owned());
                        return;
                    }
                    Err(err) => {
                        message.set(format!("The saved relay could not be read: {err}"));
                        return;
                    }
                }
            } else {
                Secret::new(typed)
            };
            let access = RelayAccess {
                origin: address.clone(),
                token: secret,
            };
            match store.put(&KeyRecord::Relay(access.clone())).await {
                Ok(()) => {
                    held.update(|held| held.set_relay(&access));
                    origin.set(address);
                    token.set(String::new());
                    message.set(String::new());
                    health.set(None);
                    check(state, health, result, checking).await;
                }
                Err(err) => message.set(format!("The relay could not be saved: {err}")),
            }
        });
    };
    let run_check = move |_| {
        leptos::task::spawn_local(check(state, health, result, checking));
    };
    view! {
        <section class="settings-section" aria-labelledby="relay-title">
            <h2 id="relay-title">"Relay (optional)"</h2>
            <p>
                "A relay is a small server that looks up Keepa, Best Buy and UPCitemdb's free trial for you, because their keys can't be kept in a browser. You need its address and a token for this device from whoever runs it. Skip this section if you have none."
            </p>
            <div class="field">
                <label for="relay-origin">"Relay address"</label>
                <input
                    id="relay-origin"
                    type="url"
                    inputmode="url"
                    autocomplete="off"
                    autocapitalize="off"
                    spellcheck="false"
                    placeholder="https://"
                    prop:value=move || origin.get()
                    on:input=move |event| origin.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label for="relay-token">"This device's token"</label>
                <input
                    id="relay-token"
                    type="password"
                    autocomplete="off"
                    autocapitalize="off"
                    spellcheck="false"
                    prop:value=move || token.get()
                    on:input=move |event| token.set(event_target_value(&event))
                />
                <p class="hint">{saved}</p>
            </div>
            <p class="problem" hidden=move || message.with(String::is_empty)>
                {move || message.get()}
            </p>
            <div class="actions">
                <button id="relay-save" type="button" on:click=save>
                    "Save relay"
                </button>
                <button
                    id="relay-check"
                    type="button"
                    disabled=move || checking.get() || held.with(|held| held.relay.is_none())
                    on:click=run_check
                >
                    "Check the relay"
                </button>
            </div>
            <p class="relay-result" hidden=move || result.with(String::is_empty)>
                {move || result.get()}
            </p>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pms_sources::relay::HealthSources;

    #[test]
    fn an_address_is_tidied_or_refused_in_words() {
        assert_eq!(
            normalise_origin("  https://Relay.Example/ "),
            Ok("https://relay.example".to_owned())
        );
        assert_eq!(
            normalise_origin("https://relay.example:8443"),
            Ok("https://relay.example:8443".to_owned())
        );
        assert_eq!(
            normalise_origin("http://127.0.0.1:8787"),
            Ok("http://127.0.0.1:8787".to_owned())
        );
        for (text, start) in [
            ("", "Type the relay's address"),
            ("   ", "Type the relay's address"),
            ("relay.example", "must start with https://"),
            ("ftp://relay.example", "must start with https://"),
            ("https://", "just the site"),
            ("https://relay.example/v1", "just the site"),
            ("https://relay.example?x=1", "just the site"),
            ("https://relay example", "just the site"),
            ("https://user@relay.example", "just the site"),
        ] {
            let why = normalise_origin(text).unwrap_err();
            assert!(why.contains(start), "{text:?}: {why}");
        }
    }

    #[test]
    fn a_tidy_address_is_one_the_store_takes() {
        use crate::store::Record as _;
        for text in [
            "https://relay.example/",
            "HTTP://127.0.0.1:9",
            "https://[::1]:1",
        ] {
            let origin = normalise_origin(text).unwrap();
            let record = KeyRecord::Relay(RelayAccess {
                origin,
                token: Secret::new("token-1234"),
            });
            assert_eq!(record.validate(), Ok(()), "{text}");
        }
    }

    #[test]
    fn the_health_check_is_summed_up() {
        let health = Health {
            version: "0.1.0".to_owned(),
            sources: HealthSources {
                upcitemdb: SourceState::On,
                keepa: SourceState::On,
                bestbuy: SourceState::Off,
            },
        };
        assert_eq!(
            summarize(&health),
            "The relay answered. Version 0.1.0. Sources on at the relay: UPCitemdb trial, Keepa. Off: Best Buy."
        );
        let none = Health {
            version: "2".to_owned(),
            sources: HealthSources {
                upcitemdb: SourceState::Off,
                keepa: SourceState::Off,
                bestbuy: SourceState::Off,
            },
        };
        assert_eq!(
            summarize(&none),
            "The relay answered. Version 2. Sources on at the relay: none. Off: UPCitemdb trial, Keepa, Best Buy."
        );
    }
}
