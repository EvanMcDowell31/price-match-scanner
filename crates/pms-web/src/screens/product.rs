//! The product screen and the typed-price form (T35): "Ask for $X at
//! <store>", the offers with their verdicts and reasons, check-live links,
//! and "Add a price you found" (docs/PLAN.md 1.3 step 8).
//!
//! The screen starts the lookup when it opens and shows its report as it
//! fills in. It leads with the one thing to ask for, then shows why, and
//! never says more than the verdict chip does: "the store decides at the
//! register". `words.rs` decides and words things, `form.rs` holds the
//! forms; this file lays the report out.

mod form;
mod words;

use leptos::prelude::*;
use pms_core::{Gtin14, Product, ProductField, SourceId};
use pms_policy::{SearchKind, table};

use crate::lookup::{
    CheckLive, CodeKind, Identity, Lookup, LookupOptions, Note, OfferLine, Report, SourceState,
    UnknownSeller, remembered_shelf_price,
};
use crate::route::{OfferId, Route};
use crate::screens::card::text::{
    barcode_text, seen_text, seller_text, shipping_text, source_name, stock_text,
};
use crate::screens::card::utc_offset_mins;
use crate::state::{AppState, use_app_state};
use crate::store_picker::store_name;
use crate::ui::ScreenHeading;
use crate::verdict::VerdictChip;

use form::{AddPrice, EditFields, ShelfPrice};
use words::{Lead, lead, lead_basis, lead_text, proof_label, saved_words, typed_by_user};
pub(crate) use words::{parse_price, rounded_note};

/// The name of the store you're at, or what to call it before one is picked.
fn store_label(state: AppState) -> String {
    state.settings.with(|settings| {
        settings.home_store.as_ref().map_or_else(
            || "your store".to_owned(),
            |id| store_name(table(), id).unwrap_or_else(|| id.to_string()),
        )
    })
}

/// The lead's words for the report as it stands. A new item opened offline
/// says why there's nothing, not that nothing may match.
fn lead_words(state: AppState, report: &Report) -> String {
    let pick = report.notes.contains(&Note::PickStore);
    let lead = lead(&report.offers, pick, report.finished);
    match lead {
        Lead::Nothing if report.notes.contains(&Note::NeedsNetwork) => {
            Note::NeedsNetwork.text().to_owned()
        }
        _ => lead_text(&lead, &store_label(state)),
    }
}

/// `#/p/<gtin14>`: one product.
#[component]
pub fn ProductScreen(gtin: Gtin14) -> impl IntoView {
    let state = use_app_state();
    // Back from a card, the shelf price typed here before still counts.
    let at = state
        .settings
        .with_untracked(|settings| settings.home_store.clone());
    let shelf = RwSignal::new(remembered_shelf_price(&gtin, at.as_ref()));
    let options = Signal::derive(move || LookupOptions {
        shelf_price: shelf.get(),
        ..LookupOptions::from_settings(&state.settings.read())
    });
    let lookup = Lookup::start(gtin.clone(), options);
    let report = lookup.report();
    let code = CodeKind::of(&gtin);

    // Say the lead once the lookup has finished; a book or a refused code,
    // which has no lead, says its note.
    Effect::new(move |said: Option<bool>| {
        let finished = report.with(|report| report.finished);
        if finished && said != Some(true) {
            state.announce(report.with(|report| {
                match code {
                    CodeKind::Retail => lead_words(state, report),
                    _ => report
                        .notes
                        .iter()
                        .filter(|note| **note != Note::PickStore)
                        .map(|note| note.text())
                        .collect::<Vec<_>>()
                        .join(" "),
                }
            }));
        }
        finished
    });

    let identity = view! { <IdentitySection gtin=gtin.clone() report lookup code /> };
    // A retail item leads with what to ask for (plan 1.3 step 8), so it
    // shows without scrolling on the smallest phone.
    let body = match code {
        CodeKind::Retail => view! {
            <LeadSection report />
            {identity}
            <ShelfPrice shelf />
            <OffersSection report lookup />
            <UnknownSellers report />
            <CheckLiveSection report />
            <AddPrice gtin=gtin.clone() lookup />
            <SourcesSection report />
        }
        .into_any(),
        CodeKind::Book => view! {
            {identity}
            <NotesSection report />
            <OffersSection report lookup />
            <CheckLiveSection report />
            <AddPrice gtin=gtin.clone() lookup />
        }
        .into_any(),
        CodeKind::Refused(_) => view! {
            {identity}
            <NotesSection report />
        }
        .into_any(),
    };
    view! {
        <ScreenHeading>"Product"</ScreenHeading>
        {body}
    }
}

/// The product: its name, brand, model number and size, with "Edit".
#[component]
fn IdentitySection(
    gtin: Gtin14,
    report: Signal<Report>,
    lookup: Lookup,
    code: CodeKind,
) -> impl IntoView {
    let editing = RwSignal::new(false);
    let barcode = barcode_text(&Product::bare(gtin.clone()));
    let facts = move || {
        report.with(|report| match (&report.identity, code) {
            // Never looked up, nor edited: the notes say what the code is.
            (_, CodeKind::Book | CodeKind::Refused(_)) => {
                view! { <p class="product-barcode">{barcode.clone()}</p> }.into_any()
            }
            (Some(identity), _) => identity_view(identity).into_any(),
            (None, _) => {
                let words = if report.finished {
                    "No source knows this item yet. Use Edit to add its brand and model number."
                } else {
                    "Looking this item up…"
                };
                view! {
                    <p class="product-barcode">{barcode.clone()}</p>
                    <p class="product-note">{words}</p>
                }
                .into_any()
            }
        })
    };
    let edit_gtin = gtin;
    view! {
        <section class="product-identity" aria-labelledby="product-identity-heading">
            <h2 id="product-identity-heading" class="visually-hidden">
                "The product"
            </h2>
            {facts}
            {(code == CodeKind::Retail)
                .then(|| {
                    view! {
                        <button
                            type="button"
                            class="product-edit-button"
                            aria-label="Edit brand, model number and size"
                            aria-expanded=move || editing.get().to_string()
                            on:click=move |_| editing.update(|open| *open = !*open)
                        >
                            "Edit"
                        </button>
                    }
                })}
            <Show when=move || editing.get()>
                {
                    let gtin = edit_gtin.clone();
                    let product = report
                        .with_untracked(|r| r.identity.as_ref().map(|i| i.product.clone()));
                    view! {
                        <EditFields
                            gtin
                            lookup
                            product
                            done=Callback::new(move |()| editing.set(false))
                        />
                    }
                }
            </Show>
        </section>
    }
}

/// One product field, with a mark when the user typed it.
fn field_line(product: &Product, field: ProductField, text: &Option<String>) -> Option<String> {
    let text = text.as_deref().map(str::trim).filter(|t| !t.is_empty())?;
    Some(if typed_by_user(product, field) {
        format!("{text} (your edit)")
    } else {
        text.to_owned()
    })
}

/// The product's facts as the merge has them.
fn identity_view(identity: &Identity) -> impl IntoView + use<> {
    let product = &identity.product;
    let name = field_line(product, ProductField::Name, &product.name);
    let brand = field_line(product, ProductField::Brand, &product.brand);
    let size = field_line(product, ProductField::Size, &product.size);
    let model = field_line(product, ProductField::Model, &product.model);
    let model = match model {
        Some(model) => view! {
            <p class="product-model">
                <span class="product-label">"Model number "</span>
                <strong>{model}</strong>
            </p>
        }
        .into_any(),
        None => view! {
            <p class="product-note">
                "Model number not known. Cashiers check it: add it with Edit if it's on the box."
            </p>
        }
        .into_any(),
    };
    let saved = saved_words(identity.saved);
    let credits = identity.credits.clone();
    view! {
        {name.map(|name| view! { <p class="product-name">{name}</p> })}
        {brand.map(|brand| view! { <p class="product-brand">{brand}</p> })}
        {model}
        {size.map(|size| view! { <p class="product-size">{size}</p> })}
        <p class="product-barcode">{barcode_text(product)}</p>
        {saved.map(|saved| view! { <p class="product-note">{saved}</p> })}
        {credits
            .into_iter()
            .map(|credit| view! { <p class="product-credit">{credit}</p> })
            .collect_view()}
    }
}

/// The one thing to do, with its chip and a way to its card.
#[component]
fn LeadSection(report: Signal<Report>) -> impl IntoView {
    let state = use_app_state();
    view! {
        <section class="product-lead" aria-labelledby="product-lead-heading">
            <h2 id="product-lead-heading" class="visually-hidden">
                "What to ask for"
            </h2>
            {move || {
                report
                    .with(|report| {
                        let pick = report.notes.contains(&Note::PickStore);
                        let lead = lead(&report.offers, pick, report.finished);
                        let text = lead_words(state, report);
                        match lead {
                            Lead::Ask { line, .. } => {
                                let basis = lead_basis(line);
                                view! {
                                    <p class="product-lead-text">{text}</p>
                                    <p class="product-note">{basis}</p>
                                    <LeadCard line=line.clone() />
                                }
                                    .into_any()
                            }
                            Lead::Check { line } => {
                                view! {
                                    <p class="product-lead-text">{text}</p>
                                    <LeadCard line=line.clone() />
                                }
                                    .into_any()
                            }
                            _ => view! { <p class="product-lead-text">{text}</p> }.into_any(),
                        }
                    })
            }}
        </section>
    }
}

/// The lead's verdict chip and its button to the card.
#[component]
fn LeadCard(line: OfferLine) -> impl IntoView {
    view! {
        {line.verdict.clone().map(|verdict| view! { <VerdictChip verdict /> })}
        <CardButton line />
    }
}

/// "Open card" for an offer that has a verdict (the card needs a store).
#[component]
fn CardButton(line: OfferLine) -> impl IntoView {
    line.verdict.as_ref().map(|_| {
        let label = format!(
            "Open card: {} at {}",
            line.competitor_name, line.offer.price
        );
        view! {
            <a class="product-button" href=Route::Card(line.id.clone()).href() aria-label=label>
                "Open card"
            </a>
        }
    })
}

/// Every offer in the lookup's order; a price the user typed has "Remove".
#[component]
fn OffersSection(report: Signal<Report>, lookup: Lookup) -> impl IntoView {
    let offers = move || report.with(|report| report.offers.clone());
    let empty = move || report.with(|report| report.offers.is_empty());
    view! {
        <section class="product-section" aria-labelledby="product-offers-heading">
            <h2 id="product-offers-heading">"Prices found"</h2>
            <Show when=empty>
                <p class="product-note">
                    {move || {
                        if report.with(|report| report.finished) {
                            "No prices found for this item yet. Check live prices below, or add one you found."
                        } else {
                            "Looking for prices…"
                        }
                    }}
                </p>
            </Show>
            <ul class="product-offers">
                <For
                    each=offers
                    key=|line| line.id.clone()
                    children=move |line| {
                        // The row follows the report, so a new verdict (a shelf price,
                        // another store) shows without rebuilding the list.
                        let id = line.id.clone();
                        let current = Memo::new(move |_| {
                            report.with(|report| report.offers.iter().find(|l| l.id == id).cloned())
                        });
                        let remove = (line.offer.source == SourceId::Typed)
                            .then(|| {
                                let label = format!(
                                    "Remove your price: {} at {}",
                                    line.competitor_name,
                                    line.offer.price,
                                );
                                view! { <RemoveTyped id=line.id.clone() label lookup /> }
                            });
                        view! {
                            <li class="product-offer">
                                {move || current.get().map(|line| view! { <OfferRow line /> })}
                                {remove}
                            </li>
                        }
                    }
                />
            </ul>
        </section>
    }
}

/// "Remove" under a price the user typed. It asks first, with the focus on
/// keeping the price; once removed, the screen says so.
#[component]
fn RemoveTyped(id: OfferId, label: String, lookup: Lookup) -> impl IntoView {
    let state = use_app_state();
    let asking = RwSignal::new(false);
    let working = RwSignal::new(false);
    let button = NodeRef::<leptos::html::Button>::new();
    let question = format!("product-remove-{}", id.as_str().replace('/', "-"));
    let id = StoredValue::new(id);
    let remove = Callback::new(move |()| {
        if working.get_untracked() {
            return;
        }
        working.set(true);
        let id = id.get_value();
        leptos::task::spawn_local(async move {
            match lookup.remove_typed(id).await {
                Ok(()) => state.announce("Price removed."),
                Err(err) => {
                    working.set(false);
                    asking.set(false);
                    state.notify(format!("The price could not be removed: {err}."));
                }
            }
        });
    });
    let keep = Callback::new(move |()| {
        asking.set(false);
        // Back on "Remove" once it shows again.
        request_animation_frame(move || {
            if let Some(button) = button.get_untracked()
                && let Err(err) = button.focus()
            {
                leptos::logging::error!("focusing the button failed: {err:?}");
            }
        });
    });
    view! {
        <div class="product-remove">
            <button
                type="button"
                node_ref=button
                aria-label=label
                hidden=move || asking.get()
                on:click=move |_| asking.set(true)
            >
                "Remove"
            </button>
            <Show when=move || asking.get()>
                <RemoveQuestion id=question.clone() remove keep working />
            </Show>
        </div>
    }
}

/// The question "Remove" asks. The focus goes to "Keep it", the safe answer.
#[component]
fn RemoveQuestion(
    /// The question's element id.
    id: String,
    remove: Callback<()>,
    keep: Callback<()>,
    working: RwSignal<bool>,
) -> impl IntoView {
    let no = NodeRef::<leptos::html::Button>::new();
    no.on_load(|button| {
        if let Err(err) = button.focus() {
            leptos::logging::error!("focusing the button failed: {err:?}");
        }
    });
    let labelled = id.clone();
    view! {
        <div class="product-confirm" role="group" aria-labelledby=labelled>
            <p id=id>"Remove this price? Its card goes with it."</p>
            <button type="button" disabled=move || working.get() on:click=move |_| remove.run(())>
                "Yes, remove it"
            </button>
            <button type="button" node_ref=no on:click=move |_| keep.run(())>
                "Keep it"
            </button>
        </div>
    }
}

/// One offer: who, how much, when and from where, its verdict and its card.
#[component]
fn OfferRow(line: OfferLine) -> impl IntoView {
    let offer = &line.offer;
    let who = &line.competitor_name;
    let facts = [
        seller_text(offer.seller, who),
        stock_text(offer.in_stock).to_owned(),
        shipping_text(offer.shipping),
        seen_text(offer.observed_at, utc_offset_mins()),
    ];
    let source = format!("Source: {}", source_name(offer.source));
    let proof = line
        .typed_proof
        .map(|form| format!("You'll show: {}", proof_label(form).to_lowercase()));
    let saved = saved_words(line.saved);
    let outdated = line
        .outdated
        .then_some("UPCitemdb last updated this price more than 30 days ago.");
    view! {
        <p class="product-offer-head">
            <span class="product-competitor">{line.competitor_name.clone()}</span>
            " "
            <span class="product-price">{offer.price.to_string()}</span>
        </p>
        <ul class="product-facts">
            {facts.into_iter().map(|fact| view! { <li>{fact}</li> }).collect_view()}
            <li>{source}</li>
            {proof.map(|proof| view! { <li>{proof}</li> })}
            {saved.map(|saved| view! { <li>{saved}</li> })}
            {outdated.map(|words| view! { <li>{words}</li> })}
        </ul>
        {(!line.attribution.is_empty())
            .then(|| view! { <p class="product-credit">{line.attribution}</p> })}
        {line.verdict.clone().map(|verdict| view! { <VerdictChip verdict /> })}
        <CardButton line=line.clone() />
    }
}

/// Offers from sellers with no policy on file: collapsed, with no verdict.
#[component]
fn UnknownSellers(report: Signal<Report>) -> impl IntoView {
    move || {
        report.with(|report| {
            let sellers = &report.unknown_sellers;
            (!sellers.is_empty()).then(|| {
                let title = format!("Sellers with no policy on file ({})", sellers.len());
                view! {
                    <details class="product-section product-unknown">
                        <summary>{title}</summary>
                        <p class="product-note">
                            "The app has no price-match policy for these sellers, so it gives no verdict."
                        </p>
                        <ul class="product-offers">
                            {sellers
                                .iter()
                                .map(|seller| view! { <UnknownRow seller=seller.clone() /> })
                                .collect_view()}
                        </ul>
                    </details>
                }
            })
        })
    }
}

#[component]
fn UnknownRow(seller: UnknownSeller) -> impl IntoView {
    let offer = &seller.offer;
    let name = offer
        .merchant_name
        .as_deref()
        .or(offer.merchant_domain.as_deref())
        .unwrap_or("Unknown seller")
        .to_owned();
    let facts = [
        stock_text(offer.in_stock).to_owned(),
        shipping_text(offer.shipping),
        seen_text(offer.observed_at, utc_offset_mins()),
        format!("Source: {}", source_name(offer.source)),
    ];
    view! {
        <li class="product-offer">
            <p class="product-offer-head">
                <span class="product-competitor">{name}</span>
                " "
                <span class="product-price">{offer.price.to_string()}</span>
            </p>
            <ul class="product-facts">
                {facts.into_iter().map(|fact| view! { <li>{fact}</li> }).collect_view()}
                {saved_words(seller.saved).map(|saved| view! { <li>{saved}</li> })}
            </ul>
            {(!seller.attribution.is_empty())
                .then(|| view! { <p class="product-credit">{seller.attribution}</p> })}
        </li>
    }
}

/// The search link a competitor's button opens: by model number or name,
/// else by barcode number. Only secure links.
fn check_link(check: &CheckLive) -> Option<(String, &'static str)> {
    [SearchKind::Text, SearchKind::Upc]
        .into_iter()
        .find_map(|kind| {
            check
                .links
                .iter()
                .find(|link| link.kind == kind && link.url.starts_with("https://"))
                .map(|link| {
                    let by = match kind {
                        SearchKind::Text => "model number or name",
                        SearchKind::Upc => "barcode number",
                    };
                    (link.url.clone(), by)
                })
        })
}

/// A button per store that opens its own search in the user's browser.
#[component]
fn CheckLiveSection(report: Signal<Report>) -> impl IntoView {
    move || {
        report.with(|report| {
            let rows: Vec<_> = report
                .check_live
                .iter()
                .filter_map(|check| check_link(check).map(|link| (check, link)))
                .map(|(check, (url, by))| {
                    let label =
                        format!("Check {}: search by {by}, opens in your browser", check.name);
                    view! {
                        <li>
                            <a
                                class="product-button"
                                href=url
                                target="_blank"
                                rel="noopener noreferrer"
                                aria-label=label
                            >
                                {format!("Check {}", check.name)}
                            </a>
                            {check
                                .own_site
                                .then(|| {
                                    view! { <span class="product-note">"The store you're at"</span> }
                                })}
                        </li>
                    }
                })
                .collect();
            (!rows.is_empty())
                .then(|| {
                    view! {
                        <section class="product-section" aria-labelledby="product-live-heading">
                            <h2 id="product-live-heading">"Check live prices"</h2>
                            <p class="product-note">
                                "Each button opens that store's own search in your browser. This app doesn't load it."
                            </p>
                            <ul class="product-live">{rows}</ul>
                        </section>
                    }
                })
        })
    }
}

/// What the lookup says about the item as a whole: a book, a code never
/// looked up, offline with nothing saved.
#[component]
fn NotesSection(report: Signal<Report>) -> impl IntoView {
    move || {
        report.with(|report| {
            report
                .notes
                .iter()
                .filter(|note| **note != Note::PickStore)
                .map(|note| view! { <p class="product-note">{note.text()}</p> })
                .collect_view()
        })
    }
}

/// One quiet line per source, with the credit for what it gave.
#[component]
fn SourcesSection(report: Signal<Report>) -> impl IntoView {
    view! {
        <section class="product-section" aria-labelledby="product-sources-heading">
            <h2 id="product-sources-heading">"Where this came from"</h2>
            <NotesSection report />
            <ul class="product-sources">
                {move || {
                    report
                        .with(|report| {
                            report
                                .sources
                                .iter()
                                .map(|source| {
                                    let line = format!(
                                        "{}: {}", source.name, source.state.words()
                                    );
                                    let found = matches!(source.state, SourceState::Found { .. });
                                    let credit = (found && !source.attribution.is_empty())
                                        .then_some(source.attribution);
                                    let saved = saved_words(source.saved);
                                    view! {
                                        <li>
                                            <span class="product-source">{line}</span>
                                            {saved
                                                .map(|saved| {
                                                    view! {
                                                        <span class="product-note">{format!(" ({saved})")}</span>
                                                    }
                                                })}
                                            {source
                                                .notes
                                                .iter()
                                                .map(|note| {
                                                    view! {
                                                        <span class="product-note">{format!(" {note}")}</span>
                                                    }
                                                })
                                                .collect_view()}
                                            {credit
                                                .map(|credit| {
                                                    view! { <span class="product-credit">{credit}</span> }
                                                })}
                                        </li>
                                    }
                                })
                                .collect_view()
                        })
                }}
            </ul>
        </section>
    }
}
