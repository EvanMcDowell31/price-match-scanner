//! The "Sources" section: every source with on or off and why, the three
//! switches for sources whose terms haven't been reviewed (docs/PLAN.md 9),
//! and SearchApi's calls per scan. The rules are plain functions
//! ([`SourceRow::standing`]) so native tests pin them.

use leptos::prelude::*;
use pms_sources::relay::{Health, RelaySource, SourceState};

use super::keys::Held;
use super::update_settings;
use crate::state::{Settings, use_app_state};
use crate::store::KeySource;

/// The fewest SearchApi calls a scan may make, and the most the setting
/// offers.
pub const MIN_CALLS: u32 = 1;
pub const MAX_CALLS: u32 = 5;

/// What stays off until the owner turns it on, one line under its switch.
const TERMS_NOT_REVIEWED: &str = "Off until you turn it on. Its terms haven't been reviewed yet.";

/// A switch in the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    KrogerSearch,
    Serper,
    BestBuy,
}

impl Switch {
    fn is_on(self, settings: &Settings) -> bool {
        match self {
            Switch::KrogerSearch => settings.kroger_search,
            Switch::Serper => settings.serper,
            Switch::BestBuy => settings.best_buy,
        }
    }

    fn set(self, settings: &mut Settings, on: bool) {
        match self {
            Switch::KrogerSearch => settings.kroger_search = on,
            Switch::Serper => settings.serper = on,
            Switch::BestBuy => settings.best_buy = on,
        }
    }

    /// The switch's accessible name.
    fn label(self) -> &'static str {
        match self {
            Switch::KrogerSearch => "Use SearchApi's Kroger search",
            Switch::Serper => "Use Serper",
            Switch::BestBuy => "Use Best Buy through the relay",
        }
    }
}

/// One line of the sources list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceRow {
    OpenFacts,
    OpenPrices,
    SearchApi,
    SearchApiKroger,
    Serper,
    UpcItemDbPaid,
    UpcItemDbTrial,
    Keepa,
    BestBuy,
}

/// Whether a source is on, and the reason in plain words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Standing {
    pub on: bool,
    pub why: String,
}

impl Standing {
    fn on(why: &str) -> Self {
        Self {
            on: true,
            why: why.to_owned(),
        }
    }

    fn off(why: &str) -> Self {
        Self {
            on: false,
            why: why.to_owned(),
        }
    }
}

impl SourceRow {
    pub const ALL: [SourceRow; 9] = [
        SourceRow::OpenFacts,
        SourceRow::OpenPrices,
        SourceRow::SearchApi,
        SourceRow::SearchApiKroger,
        SourceRow::Serper,
        SourceRow::UpcItemDbPaid,
        SourceRow::UpcItemDbTrial,
        SourceRow::Keepa,
        SourceRow::BestBuy,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SourceRow::OpenFacts => "Open Food Facts, Open Products Facts, Open Beauty Facts",
            SourceRow::OpenPrices => "Open Prices",
            SourceRow::SearchApi => "SearchApi (Google Shopping)",
            SourceRow::SearchApiKroger => "SearchApi's Kroger search",
            SourceRow::Serper => "Serper",
            SourceRow::UpcItemDbPaid => "UPCitemdb, paid plan",
            SourceRow::UpcItemDbTrial => "UPCitemdb, free trial (through the relay)",
            SourceRow::Keepa => "Keepa (through the relay)",
            SourceRow::BestBuy => "Best Buy (through the relay)",
        }
    }

    /// The switch that must be turned on first, for the sources whose terms
    /// haven't been reviewed.
    pub fn switch(self) -> Option<Switch> {
        match self {
            SourceRow::SearchApiKroger => Some(Switch::KrogerSearch),
            SourceRow::Serper => Some(Switch::Serper),
            SourceRow::BestBuy => Some(Switch::BestBuy),
            _ => None,
        }
    }

    fn key(self) -> Option<KeySource> {
        match self {
            SourceRow::SearchApi | SourceRow::SearchApiKroger => Some(KeySource::SearchApi),
            SourceRow::Serper => Some(KeySource::Serper),
            SourceRow::UpcItemDbPaid => Some(KeySource::UpcItemDbPaid),
            _ => None,
        }
    }

    fn relay(self) -> Option<RelaySource> {
        match self {
            SourceRow::UpcItemDbTrial => Some(RelaySource::UpcItemDb),
            SourceRow::Keepa => Some(RelaySource::Keepa),
            SourceRow::BestBuy => Some(RelaySource::BestBuy),
            _ => None,
        }
    }

    /// Whether the source is on, and why. `health` is the relay's last
    /// health check, if the user ran one.
    pub fn standing(self, settings: &Settings, held: &Held, health: Option<&Health>) -> Standing {
        if let Some(switch) = self.switch()
            && !switch.is_on(settings)
        {
            return Standing::off(TERMS_NOT_REVIEWED);
        }
        if let Some(source) = self.key() {
            return if held.has_key(source) {
                Standing::on("On. Your key is saved.")
            } else {
                Standing::off("Off. It needs your own key: add it under Your keys.")
            };
        }
        if let Some(source) = self.relay() {
            if held.relay.is_none() {
                return Standing::off("Off. It needs a relay: set one up under Relay.");
            }
            return match health.map(|health| health.state(source)) {
                Some(SourceState::Off) => Standing::off("Off. The relay has this source off."),
                Some(SourceState::On) => Standing::on("On. The relay has it on."),
                None => Standing::on("On if the relay has it on. Use Check the relay to see."),
            };
        }
        Standing::on("On. Free, and it needs no key.")
    }
}

/// A SearchApi calls-per-scan setting kept within what the screen offers.
pub fn clamp_calls(calls: u32) -> u32 {
    calls.clamp(MIN_CALLS, MAX_CALLS)
}

/// What the number box said, as a setting: `None` for text that isn't a
/// number.
pub fn parse_calls(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().map(clamp_calls)
}

/// The "Sources" section.
#[component]
pub fn Sources(held: RwSignal<Held>, health: RwSignal<Option<Health>>) -> impl IntoView {
    let state = use_app_state();
    let items = SourceRow::ALL
        .into_iter()
        .map(|row| {
            let standing = move || {
                state.settings.with(|settings| {
                    held.with(|held| health.with(|h| row.standing(settings, held, h.as_ref())))
                })
            };
            let switch = row.switch().map(|switch| {
                view! {
                    <label class="switch">
                        <input
                            type="checkbox"
                            role="switch"
                            disabled=move || !state.settings_ready.get()

                            prop:checked=move || state.settings.with(|s| switch.is_on(s))
                            on:change=move |event| {
                                let on = event_target_checked(&event);
                                update_settings(state, |settings| switch.set(settings, on));
                            }
                        />
                        <span>{switch.label()}</span>
                    </label>
                }
            });
            view! {
                <li class="source">
                    <p class="source-name">
                        <strong>{row.name()}</strong>
                        " "
                        <span class="source-state">
                            {move || if standing().on { "On" } else { "Off" }}
                        </span>
                    </p>
                    <p class="source-why">{move || standing().why}</p>
                    {switch}
                </li>
            }
        })
        .collect_view();
    view! {
        <section class="settings-section" aria-labelledby="sources-title">
            <h2 id="sources-title">"Sources"</h2>
            <p>
                "With no keys, the app gives store policies, prices you type in, links to check a price live, the cashier card and your purchases. Prices for electronics will be rare."
            </p>
            <ul class="source-list">{items}</ul>
            <div class="field">
                <label for="searchapi-calls">"SearchApi calls per scan (1 to 5)"</label>
                <input
                    id="searchapi-calls"
                    disabled=move || !state.settings_ready.get()

                    type="number"
                    inputmode="numeric"
                    min=MIN_CALLS
                    max=MAX_CALLS
                    prop:value=move || state.settings.with(|s| s.searchapi_calls_per_scan)
                    on:change=move |event| {
                        if let Some(calls) = parse_calls(&event_target_value(&event)) {
                            update_settings(state, |settings| settings.searchapi_calls_per_scan = calls);
                        }
                    }
                />
                <p class="hint">"Each call uses some of your SearchApi allowance. The default is 2."</p>
            </div>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{RelayAccess, Secret};

    fn settings() -> Settings {
        Settings::default()
    }

    fn with_key(source: KeySource) -> Held {
        let mut held = Held::default();
        held.set_key(source, &Secret::new("sk-not-a-real-key-1234"));
        held
    }

    fn with_relay() -> Held {
        let mut held = Held::default();
        held.set_relay(&RelayAccess {
            origin: "https://relay.example".to_owned(),
            token: Secret::new("a-device-token"),
        });
        held
    }

    fn standing(row: SourceRow, settings: &Settings, held: &Held, health: Option<&Health>) -> bool {
        row.standing(settings, held, health).on
    }

    fn health(upc: SourceState, keepa: SourceState, best_buy: SourceState) -> Health {
        use pms_sources::relay::HealthSources;
        Health {
            version: "0.1.0".to_owned(),
            sources: HealthSources {
                upcitemdb: upc,
                keepa,
                bestbuy: best_buy,
            },
        }
    }

    #[test]
    fn with_nothing_set_up_only_the_free_sources_are_on() {
        let on: Vec<SourceRow> = SourceRow::ALL
            .into_iter()
            .filter(|row| standing(*row, &settings(), &Held::default(), None))
            .collect();
        assert_eq!(on, [SourceRow::OpenFacts, SourceRow::OpenPrices]);
    }

    #[test]
    fn a_key_turns_on_only_its_own_source() {
        let held = with_key(KeySource::SearchApi);
        assert!(standing(SourceRow::SearchApi, &settings(), &held, None));
        // The Kroger search also waits for its switch.
        assert!(!standing(
            SourceRow::SearchApiKroger,
            &settings(),
            &held,
            None
        ));
        assert!(!standing(SourceRow::Serper, &settings(), &held, None));
        assert!(!standing(
            SourceRow::UpcItemDbPaid,
            &settings(),
            &held,
            None
        ));
        let held = with_key(KeySource::UpcItemDbPaid);
        assert!(standing(SourceRow::UpcItemDbPaid, &settings(), &held, None));
        assert!(!standing(SourceRow::SearchApi, &settings(), &held, None));
    }

    #[test]
    fn the_unreviewed_sources_need_their_switch_and_what_they_need() {
        let mut on = settings();
        on.kroger_search = true;
        on.serper = true;
        on.best_buy = true;
        // Switched on, but nothing to run them with.
        for row in [
            SourceRow::SearchApiKroger,
            SourceRow::Serper,
            SourceRow::BestBuy,
        ] {
            assert!(!standing(row, &on, &Held::default(), None), "{row:?}");
        }
        let mut held = with_key(KeySource::SearchApi);
        held.set_key(KeySource::Serper, &Secret::new("serper-key-5678"));
        assert!(standing(SourceRow::SearchApiKroger, &on, &held, None));
        assert!(standing(SourceRow::Serper, &on, &held, None));
        // A key alone isn't enough: the switch stays off by default.
        assert!(!standing(SourceRow::Serper, &settings(), &held, None));
        let off = row_why(SourceRow::Serper, &settings(), &held);
        assert!(off.contains("terms haven't been reviewed"), "{off}");
        // Best Buy: the relay too.
        let relay = with_relay();
        assert!(standing(SourceRow::BestBuy, &on, &relay, None));
        assert!(!standing(SourceRow::BestBuy, &settings(), &relay, None));
    }

    fn row_why(row: SourceRow, settings: &Settings, held: &Held) -> String {
        row.standing(settings, held, None).why
    }

    #[test]
    fn the_relay_sources_follow_the_relay_and_its_health() {
        let relay = with_relay();
        let mut on = settings();
        on.best_buy = true;
        for row in [SourceRow::UpcItemDbTrial, SourceRow::Keepa] {
            assert!(!standing(row, &settings(), &Held::default(), None));
            // Saved, not checked yet: on, and it says the relay decides.
            assert!(standing(row, &settings(), &relay, None));
        }
        let checked = health(SourceState::On, SourceState::Off, SourceState::Off);
        assert!(standing(
            SourceRow::UpcItemDbTrial,
            &on,
            &relay,
            Some(&checked)
        ));
        assert!(!standing(SourceRow::Keepa, &on, &relay, Some(&checked)));
        assert!(!standing(SourceRow::BestBuy, &on, &relay, Some(&checked)));
        let why = row_why_health(SourceRow::Keepa, &on, &relay, &checked);
        assert_eq!(why, "Off. The relay has this source off.");
    }

    fn row_why_health(row: SourceRow, settings: &Settings, held: &Held, health: &Health) -> String {
        row.standing(settings, held, Some(health)).why
    }

    #[test]
    fn every_switch_row_is_the_one_with_a_switch() {
        let with: Vec<SourceRow> = SourceRow::ALL
            .into_iter()
            .filter(|row| row.switch().is_some())
            .collect();
        assert_eq!(
            with,
            [
                SourceRow::SearchApiKroger,
                SourceRow::Serper,
                SourceRow::BestBuy
            ]
        );
        let mut settings = settings();
        for switch in [Switch::KrogerSearch, Switch::Serper, Switch::BestBuy] {
            assert!(!switch.is_on(&settings));
            switch.set(&mut settings, true);
            assert!(switch.is_on(&settings));
        }
    }

    #[test]
    fn calls_per_scan_stay_within_one_to_five() {
        assert_eq!(parse_calls("2"), Some(2));
        assert_eq!(parse_calls(" 3 "), Some(3));
        assert_eq!(parse_calls("0"), Some(1));
        assert_eq!(parse_calls("99"), Some(5));
        assert_eq!(parse_calls(""), None);
        assert_eq!(parse_calls("-1"), None);
        assert_eq!(parse_calls("two"), None);
        assert_eq!(clamp_calls(Settings::default().searchapi_calls_per_scan), 2);
    }
}
