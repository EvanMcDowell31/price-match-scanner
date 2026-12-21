//! "I bought it" (docs/PLAN.md 1.3 step 9): a short form on the cashier card
//! that saves a purchase. [`build`] reads the form; [`BoughtButton`] is the
//! screen part.

use jiff::Timestamp;
use jiff::civil::Date;
use leptos::prelude::*;
use pms_core::{Cents, Channel, Gtin14, Offer, RetailerId, SourceId};
use pms_policy::Table;
use pms_policy::policy::WindowStart;

use crate::lookup::CardData;
use crate::route::Route;
use crate::screens::product::{parse_price, rounded_note};
use crate::state::use_app_state;
use crate::store::{PurchaseRecord, new_id, use_store};

/// What "I bought it" starts from: the card's own facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoughtSeed {
    pub gtin14: Gtin14,
    pub product_name: Option<String>,
    pub model: Option<String>,
    pub store: RetailerId,
    /// The card's ask, which prefills the price.
    pub ask: Option<Cents>,
    /// The offer the shopper asked the store to match.
    pub offer: Offer,
    /// What the store's own window counts from, when not the purchase day.
    pub counts_from: Option<ReceivedOn>,
}

/// The day the store's window counts from instead of the purchase day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceivedOn {
    Receipt,
    Delivery,
}

impl ReceivedOn {
    fn label(self) -> &'static str {
        match self {
            ReceivedOn::Receipt => "Day you received it (optional)",
            ReceivedOn::Delivery => "Delivery date (optional)",
        }
    }
}

impl BoughtSeed {
    /// The seed for the card's `data`.
    pub fn from_card(data: &CardData, table: &Table) -> Self {
        let counts_from =
            table
                .policy(&data.store)
                .and_then(|policy| match policy.own_window.starts_from {
                    WindowStart::Purchase => None,
                    WindowStart::Receipt => Some(ReceivedOn::Receipt),
                    WindowStart::Delivery => Some(ReceivedOn::Delivery),
                });
        Self {
            gtin14: data.product.gtin14.clone(),
            product_name: data.product.name.clone(),
            model: data.product.model.clone(),
            store: data.store.clone(),
            ask: data.verdict.ask,
            offer: data.offer.clone(),
            counts_from,
        }
    }

    /// The price field's first text: the ask, or nothing.
    pub fn price_text(&self) -> String {
        self.ask.map(plain_amount).unwrap_or_default()
    }
}

/// `26599` cents as `265.99`, with no sign or separators.
pub fn plain_amount(cents: Cents) -> String {
    format!("{}.{:02}", cents.0 / 100, cents.0 % 100)
}

/// The form as typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormInput {
    pub price: String,
    /// `YYYY-MM-DD`, as a date input gives it.
    pub bought_on: String,
    pub channel: Channel,
    pub received_on: String,
    pub note: String,
    /// The member tier Settings holds for the store, which the form shows.
    pub member_tier: Option<String>,
}

/// The field a [`FormError`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Price,
    BoughtOn,
    ReceivedOn,
}

/// Why the form can't be saved, in words for the shopper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormError {
    pub field: Field,
    pub message: String,
}

fn parse_day(text: &str, field: Field, what: &str) -> Result<Date, FormError> {
    text.trim().parse::<Date>().map_err(|_| FormError {
        field,
        message: format!("Enter {what} as year-month-day, like 2026-12-20."),
    })
}

/// What the shopper's own record of the match keeps of `offer`. Best Buy's
/// data may not be kept past 72 hours, so its link, merchant name, model and
/// deal flags go; the competitor, price, shipping, channel and date stay.
pub fn keep_own_record(mut offer: Offer) -> Offer {
    if offer.source == SourceId::BestBuy {
        offer.url = None;
        offer.merchant_name = None;
        offer.model = None;
        offer.deal_flags.clear();
    }
    offer
}

/// What the live region says once the purchase is saved: with more than 2
/// decimals in `price`, the product form's note on the rounding too.
pub fn saved_words(price: &str) -> String {
    match parse_price(price) {
        Ok(price) if price.rounded => format!("Purchase saved. {}", rounded_note(price.cents)),
        _ => "Purchase saved.".to_owned(),
    }
}

/// Reads the form into a purchase with id `id`, saved at `now`. The price
/// reads as the product form's does: above $0.00, rounded to the cent.
///
/// # Errors
/// [`FormError`] for a price that isn't an amount, a date that isn't a date,
/// or a receipt day before the purchase day.
pub fn build(
    seed: &BoughtSeed,
    input: &FormInput,
    id: String,
    now: Timestamp,
) -> Result<PurchaseRecord, FormError> {
    let price_paid = parse_price(&input.price)
        .map_err(|message| FormError {
            field: Field::Price,
            message,
        })?
        .cents;
    if input.bought_on.trim().is_empty() {
        return Err(FormError {
            field: Field::BoughtOn,
            message: "Enter the day you bought it.".to_owned(),
        });
    }
    let purchased_on = parse_day(&input.bought_on, Field::BoughtOn, "the day you bought it")?;
    let received_on = if input.received_on.trim().is_empty() {
        None
    } else {
        let day = parse_day(&input.received_on, Field::ReceivedOn, "that day")?;
        if day < purchased_on {
            return Err(FormError {
                field: Field::ReceivedOn,
                message: "That day is before the day you bought it.".to_owned(),
            });
        }
        Some(day)
    };
    let note = input.note.trim();
    Ok(PurchaseRecord {
        id,
        gtin14: seed.gtin14.clone(),
        product_name: seed.product_name.clone(),
        model: seed.model.clone(),
        store: seed.store.clone(),
        price_paid,
        purchased_on,
        channel: input.channel,
        received_on,
        note: (!note.is_empty()).then(|| note.to_owned()),
        matched_offer: Some(keep_own_record(seed.offer.clone())),
        member_tier: input.member_tier.clone(),
        saved_at: now,
    })
}

/// Safari on an iPhone or iPad in a browser tab: the note that a home-screen
/// app keeps its data.
fn home_note_needed() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        crate::store::home_screen_note_needed()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// The card's "I bought it" button and the form it opens.
#[component]
pub fn BoughtButton(seed: BoughtSeed) -> impl IntoView {
    let state = use_app_state();
    let store = use_store();
    let open = RwSignal::new(false);
    let price = RwSignal::new(seed.price_text());
    let bought_on = RwSignal::new(state.today.get_untracked().to_string());
    let channel = RwSignal::new(Channel::InStore);
    let received_on = RwSignal::new(String::new());
    let note = RwSignal::new(String::new());
    let error = RwSignal::new(None::<FormError>);
    let first = RwSignal::new(false);
    let saving = RwSignal::new(false);
    let counts_from = seed.counts_from;
    // The tier Settings holds for this store: the form shows it, and the
    // purchase keeps it, since it can lengthen the store's window.
    let store_id = seed.store.clone();
    let tier = Memo::new(move |_| {
        state
            .settings
            .with(|settings| settings.member_tiers.get(&store_id).cloned())
    });
    let seed = StoredValue::new(seed);

    let show = {
        let store = store.clone();
        move |_| {
            open.set(true);
            if home_note_needed() {
                let store = store.clone();
                leptos::task::spawn_local(async move {
                    if let Ok(saved) = store.purchases().await {
                        first.set(saved.is_empty());
                    }
                });
            }
        }
    };
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if saving.get_untracked() {
            return;
        }
        let now = Timestamp::now();
        let input = FormInput {
            price: price.get_untracked(),
            bought_on: bought_on.get_untracked(),
            channel: channel.get_untracked(),
            received_on: received_on.get_untracked(),
            note: note.get_untracked(),
            member_tier: tier.get_untracked(),
        };
        let record = seed.with_value(|seed| build(seed, &input, new_id(now), now));
        let record = match record {
            Ok(record) => record,
            Err(err) => {
                state.announce(err.message.clone());
                error.set(Some(err));
                return;
            }
        };
        error.set(None);
        saving.set(true);
        let store = store.clone();
        let said = saved_words(&input.price);
        leptos::task::spawn_local(async move {
            match store.save_purchase(&record).await {
                Ok(()) => {
                    state.announce(said);
                    state.navigate(&Route::Purchases);
                }
                Err(err) => {
                    saving.set(false);
                    let message = format!("The purchase could not be saved: {err}.");
                    state.announce(message.clone());
                    error.set(Some(FormError {
                        field: Field::Price,
                        message,
                    }));
                }
            }
        });
    };
    let problem = move |field: Field| {
        error.with(|e| {
            e.as_ref()
                .filter(|e| e.field == field)
                .map(|e| e.message.clone())
        })
    };
    view! {
        <section class="card-section bought" aria-labelledby="bought-heading">
            <h2 id="bought-heading">"Record a purchase"</h2>
            <button
                type="button"
                class="bought-open"
                aria-expanded=move || open.get().to_string()
                aria-controls="bought-form"
                hidden=move || open.get()
                on:click=show
            >
                "I bought it"
            </button>
            <form id="bought-form" class="bought-form" hidden=move || !open.get() on:submit=save>
                <p class="bought-home" hidden=move || !first.get()>
                    "Safari can clear a website's saved data after 7 days without a visit. To keep your purchases, tap the Share button, choose Add to Home Screen, and open the app from there."
                </p>
                <div class="bought-field">
                    <label for="bought-price">"Price paid"</label>
                    <input
                        id="bought-price"
                        name="price"
                        type="text"
                        inputmode="decimal"
                        autocomplete="off"
                        aria-describedby="bought-price-error"
                        aria-invalid=move || problem(Field::Price).is_some().to_string()
                        prop:value=move || price.get()
                        on:input=move |ev| price.set(event_target_value(&ev))
                    />
                    <p class="bought-error" id="bought-price-error">
                        {move || problem(Field::Price)}
                    </p>
                </div>
                <div class="bought-field">
                    <label for="bought-date">"Day you bought it"</label>
                    <input
                        id="bought-date"
                        name="bought_on"
                        type="date"
                        aria-describedby="bought-date-error"
                        aria-invalid=move || problem(Field::BoughtOn).is_some().to_string()
                        prop:value=move || bought_on.get()
                        on:input=move |ev| bought_on.set(event_target_value(&ev))
                        on:change=move |ev| bought_on.set(event_target_value(&ev))
                    />
                    <p class="bought-error" id="bought-date-error">
                        {move || problem(Field::BoughtOn)}
                    </p>
                </div>
                <fieldset class="bought-channel">
                    <legend>"Where you bought it"</legend>
                    <label>
                        <input
                            type="radio"
                            name="channel"
                            value="in_store"
                            prop:checked=move || channel.get() == Channel::InStore
                            on:change=move |_| channel.set(Channel::InStore)
                        />
                        "In store"
                    </label>
                    <label>
                        <input
                            type="radio"
                            name="channel"
                            value="online"
                            prop:checked=move || channel.get() == Channel::Online
                            on:change=move |_| channel.set(Channel::Online)
                        />
                        "Online"
                    </label>
                </fieldset>
                {counts_from
                    .map(|from| {
                        view! {
                            <div class="bought-field">
                                <label for="bought-received">{from.label()}</label>
                                <input
                                    id="bought-received"
                                    name="received_on"
                                    type="date"
                                    aria-describedby="bought-received-help bought-received-error"
                                    aria-invalid=move || {
                                        problem(Field::ReceivedOn).is_some().to_string()
                                    }
                                    prop:value=move || received_on.get()
                                    on:input=move |ev| received_on.set(event_target_value(&ev))
                                    on:change=move |ev| received_on.set(event_target_value(&ev))
                                />
                                <p class="bought-help" id="bought-received-help">
                                    "This store counts its days from this day. Until you enter it, the app counts from the day you bought it."
                                </p>
                                <p class="bought-error" id="bought-received-error">
                                    {move || problem(Field::ReceivedOn)}
                                </p>
                            </div>
                        }
                    })}
                <div class="bought-field">
                    <label for="bought-note">"Note (optional)"</label>
                    <textarea
                        id="bought-note"
                        name="note"
                        rows="2"
                        maxlength="500"
                        prop:value=move || note.get()
                        on:input=move |ev| note.set(event_target_value(&ev))
                    ></textarea>
                </div>
                {move || {
                    tier.get()
                        .map(|name| {
                            view! {
                                <p class="bought-help bought-tier">
                                    {format!(
                                        "Your member tier from Settings, {name}, is saved with this purchase.",
                                    )}
                                </p>
                            }
                        })
                }}
                <div class="bought-actions">
                    <button type="submit" class="bought-save" disabled=move || saving.get()>
                        "Save purchase"
                    </button>
                    <button type="button" on:click=move |_| open.set(false)>
                        "Cancel"
                    </button>
                </div>
            </form>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use pms_core::{DealKind, IdentityBasis, InStock, OfferChannel, Seller};

    fn offer(source: SourceId) -> Offer {
        Offer {
            competitor: RetailerId::new("amazon").unwrap(),
            merchant_name: Some("Amazon.com".to_owned()),
            seller: Seller::FirstParty,
            price: Cents(27_999),
            shipping: Some(Cents::ZERO),
            in_stock: InStock::Yes,
            channel: OfferChannel::Online,
            url: Some("https://www.amazon.com/dp/B09XS7JWHH".to_owned()),
            observed_at: Timestamp::UNIX_EPOCH,
            model: Some("WH-1000XM5".to_owned()),
            identity: IdentityBasis::ExactModel,
            deal_flags: vec![DealKind::Clearance],
            source,
        }
    }

    fn seed(source: SourceId) -> BoughtSeed {
        BoughtSeed {
            gtin14: Gtin14::parse("00012345678905").unwrap(),
            product_name: Some("Headphones".to_owned()),
            model: Some("WH-1000XM5".to_owned()),
            store: RetailerId::new("best-buy").unwrap(),
            ask: Some(Cents(26_599)),
            offer: offer(source),
            counts_from: Some(ReceivedOn::Receipt),
        }
    }

    fn input() -> FormInput {
        FormInput {
            price: "265.99".to_owned(),
            bought_on: "2026-12-20".to_owned(),
            channel: Channel::InStore,
            received_on: String::new(),
            note: String::new(),
            member_tier: None,
        }
    }

    fn built(input: &FormInput) -> Result<PurchaseRecord, FormError> {
        build(
            &seed(SourceId::Serper),
            input,
            "42".to_owned(),
            Timestamp::UNIX_EPOCH,
        )
    }

    #[test]
    fn the_price_starts_as_the_cards_ask() {
        assert_eq!(seed(SourceId::Serper).price_text(), "265.99");
        let mut none = seed(SourceId::Serper);
        none.ask = None;
        assert_eq!(none.price_text(), "");
        assert_eq!(plain_amount(Cents(100_000)), "1000.00");
        assert_eq!(plain_amount(Cents(5)), "0.05");
    }

    #[test]
    fn a_filled_form_makes_the_purchase() {
        let record = built(&input()).unwrap();
        assert_eq!(record.id, "42");
        assert_eq!(record.price_paid, Cents(26_599));
        assert_eq!(record.purchased_on, date(2026, 12, 20));
        assert_eq!(record.channel, Channel::InStore);
        assert_eq!(record.received_on, None);
        assert_eq!(record.note, None);
        assert_eq!(record.product_name.as_deref(), Some("Headphones"));
        assert_eq!(record.store.as_str(), "best-buy");
        assert_eq!(record.matched_offer, Some(offer(SourceId::Serper)));
        assert_eq!(record.member_tier, None);
        assert_eq!(record.validate(), Ok(()));
    }

    #[test]
    fn the_purchase_keeps_the_member_tier_the_form_shows() {
        let tier = "My Best Buy Plus or Total".to_owned();
        let record = built(&FormInput {
            member_tier: Some(tier.clone()),
            ..input()
        })
        .unwrap();
        assert_eq!(record.member_tier, Some(tier));
    }

    #[test]
    fn a_purchase_without_a_tier_saves_as_before_and_reads_back() {
        let record = built(&input()).unwrap();
        let json = serde_json::to_value(&record).unwrap();
        assert!(json.get("member_tier").is_none(), "{json}");
        let back: PurchaseRecord = serde_json::from_value(json).unwrap();
        assert_eq!(back, record);

        let tiered = PurchaseRecord {
            member_tier: Some("IKEA Family".to_owned()),
            ..record
        };
        let json = serde_json::to_string(&tiered).unwrap();
        assert!(json.contains(r#""member_tier":"IKEA Family""#), "{json}");
        let back: PurchaseRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, tiered);
    }

    use crate::store::Record as _;

    #[test]
    fn prices_parse_as_cents_and_bad_ones_are_refused() {
        // As the product form reads them: more than 2 decimals round.
        for (text, cents) in [
            ("$1,299.99", 129_999),
            ("12", 1_200),
            (" 0.5 ", 50),
            ("1.999", 200),
            ("12.345", 1_235),
        ] {
            let mut typed = input();
            typed.price = text.to_owned();
            assert_eq!(built(&typed).unwrap().price_paid, Cents(cents), "{text}");
        }
        for text in ["", "abc", "-5", "0", "0.004", "1,2"] {
            let mut typed = input();
            typed.price = text.to_owned();
            let err = built(&typed).unwrap_err();
            assert_eq!(err.field, Field::Price, "{text}");
            assert!(!err.message.is_empty());
        }
        let mut free = input();
        free.price = "0.00".to_owned();
        assert_eq!(
            built(&free).unwrap_err().message,
            "type a price above $0.00"
        );
    }

    #[test]
    fn a_rounded_price_is_said_in_the_product_forms_words() {
        assert_eq!(saved_words("265.99"), "Purchase saved.");
        assert_eq!(
            saved_words("265.999"),
            "Purchase saved. More than 2 decimals: rounded to $266.00."
        );
    }

    #[test]
    fn dates_must_be_real_days() {
        for text in ["", "  ", "12/20/2026", "2026-13-01", "2026-02-30", "soon"] {
            let mut typed = input();
            typed.bought_on = text.to_owned();
            assert_eq!(built(&typed).unwrap_err().field, Field::BoughtOn, "{text}");
        }
        let mut typed = input();
        typed.received_on = "next week".to_owned();
        assert_eq!(built(&typed).unwrap_err().field, Field::ReceivedOn);
    }

    #[test]
    fn a_receipt_day_before_the_purchase_day_is_refused() {
        let mut typed = input();
        typed.received_on = "2026-12-19".to_owned();
        let err = built(&typed).unwrap_err();
        assert_eq!(err.field, Field::ReceivedOn);
        assert_eq!(err.message, "That day is before the day you bought it.");
        typed.received_on = "2026-12-20".to_owned();
        assert_eq!(built(&typed).unwrap().received_on, Some(date(2026, 12, 20)));
        typed.received_on = "2026-12-22".to_owned();
        assert_eq!(built(&typed).unwrap().received_on, Some(date(2026, 12, 22)));
    }

    #[test]
    fn the_note_is_trimmed_and_blank_means_none() {
        let mut typed = input();
        typed.note = "  gift receipt in the car \n".to_owned();
        assert_eq!(
            built(&typed).unwrap().note.as_deref(),
            Some("gift receipt in the car")
        );
        typed.note = " \n ".to_owned();
        assert_eq!(built(&typed).unwrap().note, None);
    }

    #[test]
    fn a_best_buy_offer_keeps_only_the_shoppers_own_record() {
        let kept = built_with(SourceId::BestBuy).matched_offer.unwrap();
        assert_eq!(kept.url, None);
        assert_eq!(kept.merchant_name, None);
        assert_eq!(kept.model, None);
        assert!(kept.deal_flags.is_empty());
        let original = offer(SourceId::BestBuy);
        assert_eq!(kept.competitor, original.competitor);
        assert_eq!(kept.price, original.price);
        assert_eq!(kept.shipping, original.shipping);
        assert_eq!(kept.channel, original.channel);
        assert_eq!(kept.observed_at, original.observed_at);
        assert_eq!(kept.source, SourceId::BestBuy);
    }

    fn built_with(source: SourceId) -> PurchaseRecord {
        build(
            &seed(source),
            &input(),
            "42".to_owned(),
            Timestamp::UNIX_EPOCH,
        )
        .unwrap()
    }

    #[test]
    fn other_sources_keep_their_offer_whole() {
        for source in [SourceId::Serper, SourceId::Typed, SourceId::Keepa] {
            assert_eq!(built_with(source).matched_offer, Some(offer(source)));
        }
    }
}
