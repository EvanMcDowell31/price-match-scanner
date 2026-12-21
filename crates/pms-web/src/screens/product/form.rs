//! "Add a price you found": the typed-price form, the shelf price field and
//! the "Edit" form for the product's brand, model and size.

use jiff::Timestamp;
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use pms_core::{Cents, Gtin14, Product, ProductField, SourceId};
use pms_policy::table;

use super::words::{
    self, CHANNELS, Competitor, Entry, PROOFS, SELLERS, STOCKS, competitors, filter_competitors,
    parse_price, parse_url, proof_index,
};
use crate::lookup::{Lookup, merge};
use crate::state::{AppState, use_app_state};
use crate::store::{ProductRecord, TypedPriceRecord, new_id, use_store};

/// One labelled control: its label is always visible.
#[component]
fn Field(
    /// The control's `id`.
    id: &'static str,
    label: &'static str,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="product-field">
            <label for=id>{label}</label>
            {children()}
        </div>
    }
}

/// A `<select>` over `choices`, its value the index into them.
#[component]
fn Choice<T: Copy + Send + Sync + 'static>(
    id: &'static str,
    label: &'static str,
    choices: &'static [(T, &'static str)],
    chosen: RwSignal<usize>,
) -> impl IntoView {
    view! {
        <Field id label>
            <select
                id=id
                on:change=move |ev| {
                    if let Ok(index) = event_target_value(&ev).parse::<usize>() {
                        chosen.set(index);
                    }
                }
            >
                {choices
                    .iter()
                    .enumerate()
                    .map(|(index, (_, words))| {
                        view! {
                            <option value=index.to_string() prop:selected=move || chosen.get() == index>
                                {*words}
                            </option>
                        }
                    })
                    .collect_view()}
            </select>
        </Field>
    }
}

/// "Price on the shelf here": what the store charges, so the engine can
/// say whether there's anything to ask for. Blank means not typed.
#[component]
pub fn ShelfPrice(shelf: RwSignal<Option<Cents>>) -> impl IntoView {
    let text = RwSignal::new(
        shelf
            .get_untracked()
            .map(|price| price.to_string())
            .unwrap_or_default(),
    );
    let problem = RwSignal::new(None::<String>);
    view! {
        <section class="product-section" aria-labelledby="product-shelf-heading">
            <h2 id="product-shelf-heading">"Price on the shelf here"</h2>
            <Field id="product-shelf" label="Price on the shelf here (optional)">
                <input
                    id="product-shelf"
                    type="text"
                    inputmode="decimal"
                    autocomplete="off"
                    placeholder="24.99"
                    aria-describedby="product-shelf-note"
                    prop:value=move || text.get()
                    on:input=move |ev| {
                        let typed = event_target_value(&ev);
                        text.set(typed.clone());
                        if typed.trim().is_empty() {
                            shelf.set(None);
                            problem.set(None);
                            return;
                        }
                        match parse_price(&typed) {
                            Ok(price) => {
                                shelf.set(Some(price.cents));
                                problem.set(price.rounded.then(|| words::rounded_note(price.cents)));
                            }
                            Err(why) => {
                                shelf.set(None);
                                problem.set(Some(why));
                            }
                        }
                    }
                />
            </Field>
            <p id="product-shelf-note" class="product-note">
                {move || {
                    problem
                        .get()
                        .unwrap_or_else(|| {
                            "Optional. With it, the verdicts can say whether there's anything to ask for."
                                .to_owned()
                        })
                }}
            </p>
        </section>
    }
}

/// What the form's save did, to show under it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Saved {
    Nothing,
    Ok(String),
    Problem(String),
}

/// Saves a typed price for `gtin`, then has the lookup read it back.
async fn save_price(gtin: Gtin14, entry: Entry, lookup: Lookup) -> Result<(), String> {
    let now = Timestamp::now();
    let record = TypedPriceRecord {
        id: new_id(now),
        gtin14: gtin,
        offer: entry.offer(now),
        proof: entry.proof,
        saved_at: now,
    };
    use_store()
        .put(&record)
        .await
        .map_err(|err| format!("The price could not be saved: {err}"))?;
    lookup.reload_saved();
    Ok(())
}

/// "Add a price you found": a competitor, a price and how it will be shown.
/// Saved as a typed price, which the report then lists with a verdict.
#[component]
pub fn AddPrice(gtin: Gtin14, lookup: Lookup) -> impl IntoView {
    let state = use_app_state();
    let list = StoredValue::new(competitors(table()));
    let filter = RwSignal::new(String::new());
    let competitor = RwSignal::new(String::new());
    let price_in = RwSignal::new(String::new());
    let url_in = RwSignal::new(String::new());
    let seller = RwSignal::new(0_usize);
    let stock = RwSignal::new(0_usize);
    let channel = RwSignal::new(0_usize);
    let proof = RwSignal::new(proof_index(state.settings.get_untracked().proof));
    let saved = RwSignal::new(Saved::Nothing);
    let busy = RwSignal::new(false);
    // The shopper's default proof arrives with the saved settings.
    Effect::new(move |_| {
        if state.settings_ready.get() {
            proof.set(proof_index(state.settings.get_untracked().proof));
        }
    });

    let matches = move || {
        let query = filter.get();
        list.with_value(|list| {
            filter_competitors(list, &query)
                .into_iter()
                .map(|c| (c.id.to_string(), c.name.clone()))
                .collect::<Vec<_>>()
        })
    };
    // Typing narrows the list and picks the first match, so a typed "amazon"
    // is already chosen.
    let narrow = move |typed: String| {
        filter.set(typed);
        competitor.set(
            matches()
                .first()
                .map(|(id, _)| id.clone())
                .unwrap_or_default(),
        );
    };
    narrow(String::new());

    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        let problem = |why: &str| {
            saved.set(Saved::Problem(why.to_owned()));
            state.announce(why);
        };
        let id = competitor.get_untracked();
        let Some(chosen) = list.with_value(|list| {
            list.iter()
                .find(|c: &&Competitor| c.id.as_str() == id)
                .cloned()
        }) else {
            return problem(
                "Pick the competitor first: type its name, then choose it from the list.",
            );
        };
        let price = match parse_price(&price_in.get_untracked()) {
            Ok(price) => price,
            Err(why) => return problem(&format!("Price: {why}.")),
        };
        let url = match parse_url(&url_in.get_untracked()) {
            Ok(url) => url,
            Err(why) => return problem(&why),
        };
        let entry = Entry {
            competitor: chosen.id.clone(),
            competitor_name: chosen.name.clone(),
            price: price.cents,
            url,
            seller: SELLERS[seller.get_untracked()].0,
            in_stock: STOCKS[stock.get_untracked()].0,
            channel: CHANNELS[channel.get_untracked()].0,
            proof: PROOFS[proof.get_untracked()].0,
        };
        let rounded = price.rounded.then(|| words::rounded_note(price.cents));
        busy.set(true);
        let gtin = gtin.clone();
        leptos::task::spawn_local(async move {
            let name = entry.competitor_name.clone();
            let amount = entry.price;
            match save_price(gtin, entry, lookup).await {
                Ok(()) => {
                    let said = format!(
                        "Added {amount} at {name}. Its verdict is in the list above.{}",
                        rounded.map(|note| format!(" {note}")).unwrap_or_default()
                    );
                    state.announce(said.clone());
                    saved.set(Saved::Ok(said));
                    price_in.set(String::new());
                    url_in.set(String::new());
                }
                Err(why) => {
                    state.announce(why.clone());
                    saved.set(Saved::Problem(why));
                }
            }
            busy.set(false);
        });
    };

    view! {
        <section class="product-section" aria-labelledby="product-add-heading">
            <h2 id="product-add-heading">"Add a price you found"</h2>
            <p class="product-note">
                "Found a price at another store? Add it to see whether the store you're at may match it."
            </p>
            <form class="product-form" on:submit=submit novalidate>
                <Field id="product-competitor-filter" label="Competitor: type to narrow the list">
                    <input
                        id="product-competitor-filter"
                        type="text"
                        autocomplete="off"
                        prop:value=move || filter.get()
                        on:input=move |ev| narrow(event_target_value(&ev))
                    />
                </Field>
                <Field id="product-competitor" label="Competitor">
                    <select
                        id="product-competitor"
                        on:change=move |ev| competitor.set(event_target_value(&ev))
                    >
                        {move || {
                            let rows = matches();
                            if rows.is_empty() {
                                view! { <option value="">"No store matches"</option> }.into_any()
                            } else {
                                rows.into_iter()
                                    .map(|(id, name)| {
                                        let same = id.clone();
                                        view! {
                                            <option
                                                value=id
                                                prop:selected=move || competitor.get() == same
                                            >
                                                {name}
                                            </option>
                                        }
                                    })
                                    .collect_view()
                                    .into_any()
                            }
                        }}
                    </select>
                </Field>
                <Field id="product-price" label="Price">
                    <input
                        id="product-price"
                        type="text"
                        inputmode="decimal"
                        autocomplete="off"
                        placeholder="24.99"
                        prop:value=move || price_in.get()
                        on:input=move |ev| price_in.set(event_target_value(&ev))
                    />
                </Field>
                <Field id="product-url" label="Web address of the offer (optional)">
                    <input
                        id="product-url"
                        type="text"
                        inputmode="url"
                        autocomplete="off"
                        prop:value=move || url_in.get()
                        on:input=move |ev| url_in.set(event_target_value(&ev))
                    />
                </Field>
                <Choice id="product-seller" label="Sold by" choices=&SELLERS chosen=seller />
                <Choice id="product-stock" label="Stock" choices=&STOCKS chosen=stock />
                <Choice id="product-channel" label="Where you saw it" choices=&CHANNELS chosen=channel />
                {move || {
                    (CHANNELS[channel.get()].0 == pms_core::OfferChannel::LocalAd)
                        .then(|| {
                            view! {
                                <p class="product-note">
                                    "A local ad goes by the store's local-ad rules, so its verdict may say to check first."
                                </p>
                            }
                        })
                }}
                <Choice id="product-proof" label="How you'll show it" choices=&PROOFS chosen=proof />
                <button type="submit" class="product-primary" prop:disabled=move || busy.get()>
                    "Add this price"
                </button>
                {move || match saved.get() {
                    Saved::Nothing => None,
                    Saved::Ok(text) => Some(view! { <p class="product-saved">{text}</p> }.into_any()),
                    Saved::Problem(text) => {
                        Some(view! { <p class="product-error">{text}</p> }.into_any())
                    }
                }}
            </form>
        </section>
    }
}

/// The product with the three corrected fields typed in: each non-blank
/// value is the user's (`SourceId::Typed`) and wins over every source; a
/// blank one takes the user's value back out. Other fields stay as they
/// were.
pub fn corrected(mut product: Product, brand: &str, model: &str, size: &str) -> Product {
    for (field, text) in [
        (ProductField::Brand, brand),
        (ProductField::Model, model),
        (ProductField::Size, size),
    ] {
        let text = text.trim();
        let slot = match field {
            ProductField::Brand => &mut product.brand,
            ProductField::Model => &mut product.model,
            _ => &mut product.size,
        };
        let was_typed = product
            .field_sources
            .iter()
            .any(|(f, source)| *f == field && *source == SourceId::Typed);
        if text.is_empty() {
            // Blank takes back the user's own value; a source's stays.
            if was_typed {
                *slot = None;
                product.field_sources.retain(|(f, _)| *f != field);
            }
        } else if slot.as_deref() != Some(text) || was_typed {
            // Only a change makes it the user's: saving what a source said
            // leaves it that source's.
            *slot = Some(text.to_owned());
            product.field_sources.retain(|(f, _)| *f != field);
            product.field_sources.push((field, SourceId::Typed));
        }
    }
    product
}

/// The saved `record` with the three corrected fields typed in
/// ([`corrected`]). What a source said under a typed field is kept, and
/// shows again once the user clears theirs.
fn with_fields(mut record: ProductRecord, brand: &str, model: &str, size: &str) -> ProductRecord {
    let typed = corrected(record.product.clone(), brand, model, size);
    (record.product, record.covered) = merge::retyped(&record.product, &record.covered, &typed);
    record
}

/// Saves the corrected fields into the saved product, which the lookup then
/// reads back.
async fn save_fields(
    gtin: Gtin14,
    brand: String,
    model: String,
    size: String,
    lookup: Lookup,
) -> Result<(), String> {
    let store = use_store();
    let now = Timestamp::now();
    let saved = store
        .product(&gtin, now)
        .await
        .map_err(|err| format!("The saved product could not be read: {err}"))?;
    let record = match saved {
        Some(cached) => with_fields(cached.record, &brand, &model, &size),
        None => ProductRecord::new(
            corrected(Product::bare(gtin), &brand, &model, &size),
            now,
            Vec::new(),
        ),
    };
    store
        .put(&record)
        .await
        .map_err(|err| format!("Your changes could not be saved: {err}"))?;
    lookup.reload_saved();
    Ok(())
}

/// The "Edit" form: brand, model number and size, which the user's own
/// words replace wherever a source said otherwise.
#[component]
pub fn EditFields(
    gtin: Gtin14,
    lookup: Lookup,
    /// What the fields start with.
    product: Option<Product>,
    /// Closes the form.
    done: Callback<()>,
) -> impl IntoView {
    let state: AppState = use_app_state();
    let start = |pick: fn(&Product) -> &Option<String>| {
        product
            .as_ref()
            .and_then(|p| pick(p).clone())
            .unwrap_or_default()
    };
    let brand = RwSignal::new(start(|p| &p.brand));
    let model = RwSignal::new(start(|p| &p.model));
    let size = RwSignal::new(start(|p| &p.size));
    let problem = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let (gtin, brand, model, size) = (
            gtin.clone(),
            brand.get_untracked(),
            model.get_untracked(),
            size.get_untracked(),
        );
        leptos::task::spawn_local(async move {
            match save_fields(gtin, brand, model, size, lookup).await {
                Ok(()) => {
                    state.announce("Saved your changes to this product.");
                    done.run(());
                }
                Err(why) => {
                    state.announce(why.clone());
                    problem.set(Some(why));
                }
            }
            busy.set(false);
        });
    };
    view! {
        <form class="product-form product-edit" on:submit=submit novalidate>
            <Field id="product-edit-brand" label="Brand">
                <input
                    id="product-edit-brand"
                    type="text"
                    autocomplete="off"
                    prop:value=move || brand.get()
                    on:input=move |ev| brand.set(event_target_value(&ev))
                />
            </Field>
            <Field id="product-edit-model" label="Model number">
                <input
                    id="product-edit-model"
                    type="text"
                    autocomplete="off"
                    prop:value=move || model.get()
                    on:input=move |ev| model.set(event_target_value(&ev))
                />
            </Field>
            <Field id="product-edit-size" label="Size">
                <input
                    id="product-edit-size"
                    type="text"
                    autocomplete="off"
                    prop:value=move || size.get()
                    on:input=move |ev| size.set(event_target_value(&ev))
                />
            </Field>
            <div class="product-actions">
                <button type="submit" class="product-primary" prop:disabled=move || busy.get()>
                    "Save changes"
                </button>
                <button type="button" on:click=move |_| done.run(())>
                    "Cancel"
                </button>
            </div>
            {move || problem.get().map(|text| view! { <p class="product-error">{text}</p> })}
        </form>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn product() -> Product {
        let mut product = Product::bare(Gtin14::parse("00012345678905").unwrap());
        product.name = Some("Gadget".to_owned());
        product.brand = Some("Acme".to_owned());
        product.model = Some("OLD-1".to_owned());
        product.field_sources = vec![
            (ProductField::Name, SourceId::OpenFoodFacts),
            (ProductField::Brand, SourceId::OpenFoodFacts),
            (ProductField::Model, SourceId::UpcItemDb),
        ];
        product
    }

    #[test]
    fn a_corrected_field_is_the_users_and_the_rest_stays() {
        let got = corrected(product(), "Acme", " EX-100 ", "12 oz");
        assert_eq!(got.model.as_deref(), Some("EX-100"));
        assert_eq!(got.size.as_deref(), Some("12 oz"));
        assert_eq!(got.brand.as_deref(), Some("Acme"));
        assert_eq!(got.name.as_deref(), Some("Gadget"));
        let typed = |field| got.field_sources.contains(&(field, SourceId::Typed));
        assert!(typed(ProductField::Model) && typed(ProductField::Size));
        // One source entry per field, so the merge never sees two.
        for field in [ProductField::Brand, ProductField::Model, ProductField::Size] {
            let n = got
                .field_sources
                .iter()
                .filter(|(f, _)| *f == field)
                .count();
            assert_eq!(n, 1, "{field:?}");
        }
        assert!(
            got.field_sources
                .contains(&(ProductField::Name, SourceId::OpenFoodFacts))
        );
    }

    #[test]
    fn a_blank_takes_back_only_what_the_user_typed() {
        // The source's own brand and model stay when the user types nothing.
        let same = corrected(product(), "", "", "");
        assert_eq!(same, product());
        // What the user typed goes when the box is cleared.
        let typed = corrected(product(), "Acme", "EX-100", "");
        let cleared = corrected(typed, "Acme", "", "");
        assert_eq!(cleared.model, None);
        assert!(
            !cleared
                .field_sources
                .iter()
                .any(|(f, _)| *f == ProductField::Model)
        );
    }

    #[test]
    fn clearing_a_typed_brand_brings_back_the_sources() {
        let saved = ProductRecord::new(
            product(),
            Timestamp::UNIX_EPOCH,
            vec![SourceId::OpenFoodFacts],
        );
        let typed = with_fields(saved, "Mine", "", "");
        assert_eq!(typed.product.brand.as_deref(), Some("Mine"));
        // Read back as a reload reads it.
        let json = serde_json::to_string(&typed).unwrap();
        let read: ProductRecord = serde_json::from_str(&json).unwrap();
        let cleared = with_fields(read, "", "", "");
        // Open Food Facts' brand, at once and with no request.
        assert_eq!(cleared.product, product());
        assert_eq!(cleared, with_fields(cleared.clone(), "", "", ""));
    }
}
