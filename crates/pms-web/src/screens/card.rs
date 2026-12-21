//! The cashier card (T36): one chosen offer with its QR (made on the device),
//! the quote and date, the store's proof rules, and a wake lock where the
//! browser has one (docs/PLAN.md 1.3 step 9).
//!
//! The card is what the shopper shows a cashier: one competitor offer, the
//! price to ask for, and the policy's own words. It never promises a match.
//! `text.rs` builds every string, `qr.rs` picks the QR's URL and draws it,
//! `wake.rs` keeps the screen on.

mod qr;
pub(crate) mod text;
mod wake;

#[cfg(feature = "test-clock")]
mod fixture;

use jiff::civil::Date;
use leptos::prelude::*;
use pms_policy::table;

use crate::lookup::{CardData, card_data};
use crate::route::{OfferId, Route};
use crate::screens::purchases::{BoughtButton, BoughtSeed};
use crate::state::{Settings, use_app_state};
use crate::ui::ScreenHeading;
use crate::verdict::VerdictChip;

use text::{CardText, OwnSite, PolicyWords, QrWords};

/// The shopper's offset from UTC in minutes, east positive.
pub(crate) fn utc_offset_mins() -> i32 {
    #[cfg(target_arch = "wasm32")]
    {
        // JavaScript counts minutes west of UTC, and may give a fraction.
        -(js_sys::Date::new_0().get_timezone_offset().round() as i32)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        0
    }
}

/// The offer for `id`: a seeded one in test-clock builds, else the saved one.
async fn load(id: OfferId, today: Date, settings: Settings) -> Option<CardData> {
    #[cfg(feature = "test-clock")]
    if let Some(data) = fixture::seeded(&id, today) {
        return Some(data);
    }
    card_data(&id, today, &settings).await
}

/// `#/card/<offer-id>`: the card for one offer, once the saved settings and
/// the offer have been read.
#[component]
pub fn CardScreen(offer: OfferId) -> impl IntoView {
    let state = use_app_state();
    let today = state.today.get_untracked();
    let data = LocalResource::new(move || {
        let ready = state.settings_ready.get();
        let settings = state.settings.get_untracked();
        let offer = offer.clone();
        async move {
            if ready {
                Some(load(offer, today, settings).await)
            } else {
                None
            }
        }
    });
    move || {
        data.get().flatten().map(|data| match data {
            Some(data) => view! { <CardView data /> }.into_any(),
            None => view! { <MissingOffer /> }.into_any(),
        })
    }
}

/// What the card says for an offer that isn't saved on this device.
#[component]
fn MissingOffer() -> impl IntoView {
    view! {
        <ScreenHeading>"Cashier card"</ScreenHeading>
        <p>"This offer isn't saved on this device. Scan the item again to find it."</p>
        <p>
            <a class="card-link" href=Route::Scan.href()>
                "Scan an item"
            </a>
        </p>
    }
}

#[component]
fn CardView(data: CardData) -> impl IntoView {
    wake::hold();
    on_cleanup(wake::release);
    let words = text::card_text(table(), &data, utc_offset_mins());
    let bought = BoughtSeed::from_card(&data, table());
    let CardText {
        at_store,
        ask,
        competitor,
        price,
        seller,
        stock,
        shipping,
        seen,
        source,
        attribution,
        product_name,
        brand,
        model,
        barcode,
        matched_on,
        policy,
        proof,
        own_site,
        qr,
    } = words;
    let proof = (!proof.is_empty()).then(|| {
        view! {
            <section class="card-section" aria-labelledby="card-proof-heading">
                <h2 id="card-proof-heading">"What to show the cashier"</h2>
                <ul class="card-list">
                    {proof.into_iter().map(|text| view! { <li>{text}</li> }).collect_view()}
                </ul>
            </section>
        }
    });
    let model = model.map_or_else(
        || view! { <p class="card-model-missing">"Model number not known"</p> }.into_any(),
        |model| {
            view! {
                <p class="card-label">"Model number"</p>
                <p class="card-model">{model}</p>
            }
            .into_any()
        },
    );
    view! {
        <ScreenHeading>"Cashier card"</ScreenHeading>
        <article class="card">
            <p class="card-store">{at_store}</p>
            {ask.map(|ask| view! { <p class="card-ask">{ask}</p> })}
            // Before the verdict's longer text, so the model number and the
            // verdict's word both show without scrolling on a small phone.
            <section class="card-section card-model-section">{model}</section>
            <VerdictChip verdict=data.verdict />

            <section class="card-section" aria-labelledby="card-offer-heading">
                <h2 id="card-offer-heading">{format!("The offer at {competitor}")}</h2>
                <p class="card-price">{price}</p>
                <ul class="card-list">
                    <li>{seller}</li>
                    <li>{stock}</li>
                    <li>{shipping}</li>
                    <li>{seen}</li>
                    <li>{source}</li>
                </ul>
                {attribution.map(|credit| view! { <p class="card-credit">{credit}</p> })}
            </section>

            <section class="card-section" aria-labelledby="card-item-heading">
                <h2 id="card-item-heading">"The item"</h2>
                {product_name.map(|name| view! { <p class="card-name">{name}</p> })}
                {brand.map(|brand| view! { <p>{brand}</p> })}
                <p class="card-barcode">{barcode}</p>
                <p>{matched_on}</p>
            </section>

            <PolicySection store_policy=policy />
            {proof}
            {own_site.into_iter().map(|site| view! { <OwnSiteSection site /> }).collect_view()}
            <QrSection qr />

            <BoughtButton seed=bought />
        </article>
    }
}

/// The policy's own words, verbatim, with where they come from and when
/// they were checked.
#[component]
fn PolicySection(store_policy: PolicyWords) -> impl IntoView {
    let PolicyWords {
        quote,
        quoted_from,
        url,
        off_site,
        checked,
    } = store_policy;
    view! {
        <section class="card-section" aria-labelledby="card-policy-heading">
            <h2 id="card-policy-heading">"The store's policy"</h2>
            {quote.map(|quote| view! { <blockquote class="card-quote">{quote}</blockquote> })}
            {quoted_from.map(|from| view! { <p class="card-credit">{from}</p> })}
            {url.map(|url| view! { <p class="card-policy-url">{url}</p> })}
            {off_site.map(|note| view! { <p>{note}</p> })}
            <p class="card-checked">{checked}</p>
        </section>
    }
}

/// "Check <store>'s own site": the engine's words and the store's own
/// search links, which open in the shopper's browser.
#[component]
fn OwnSiteSection(site: OwnSite) -> impl IntoView {
    let OwnSite {
        heading,
        text,
        links,
    } = site;
    view! {
        <section class="card-section">
            <h2>{heading}</h2>
            <p>{text}</p>
            <ul class="card-links">
                {links
                    .into_iter()
                    .map(|link| {
                        view! {
                            <li>
                                <a
                                    class="card-link"
                                    href=link.url
                                    target="_blank"
                                    rel="noopener noreferrer"
                                >
                                    {link.label}
                                </a>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        </section>
    }
}

/// The QR code, drawn as an SVG, with its URL in text under it.
#[component]
fn QrSection(qr: Option<QrWords>) -> impl IntoView {
    let Some(QrWords { url, opens }) = qr else {
        return view! {
            <section class="card-section" aria-labelledby="card-qr-heading">
                <h2 id="card-qr-heading">"QR code"</h2>
                <p>"No web address to show for this offer."</p>
            </section>
        }
        .into_any();
    };
    let picture = qr::qr_image(&url).map(|image| {
        let size = image.size;
        view! {
            <svg
                class="card-qr"
                viewBox=format!("0 0 {size} {size}")
                role="img"
                aria-label=format!("QR code for {url}")
                shape-rendering="crispEdges"
            >
                <rect width=size height=size fill="#ffffff" />
                <path d=image.path fill="#000000" />
            </svg>
        }
    });
    view! {
        <section class="card-section" aria-labelledby="card-qr-heading">
            <h2 id="card-qr-heading">"QR code"</h2>
            {picture}
            <p class="card-qr-url">{url.clone()}</p>
            <p>{opens}</p>
        </section>
    }
    .into_any()
}
