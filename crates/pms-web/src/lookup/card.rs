//! The card's offer, read back from the store by its id: the list the id
//! names, the offer in it with the id's hash (or the typed price with its
//! record id), evaluated again with today's clock.

use pms_core::{Product, SourceId};
use pms_policy::{Table, evaluate};

use super::ids::{self, OfferKey};
use super::report::{Clock, context};
use super::{CardData, LookupOptions};
use crate::store::{Store, StoreError};

fn read<T>(result: Result<T, StoreError>) -> Option<T> {
    result
        .map_err(|err| leptos::logging::warn!("The saved offer could not be read: {err}"))
        .ok()
}

/// The card for the offer `key` names, from what `store` holds at
/// `clock.now`. `None` when no store is picked or the offer isn't saved
/// (a list past its time to live may still be read: it is shown, aged).
pub(crate) async fn card_data_in(
    store: &dyn Store,
    table: &Table,
    key: &OfferKey,
    options: &LookupOptions,
    clock: &Clock,
) -> Option<CardData> {
    let at = options.store.clone()?;
    let (offer, proof) = if key.source == SourceId::Typed {
        let typed = read(store.typed_prices(&key.gtin).await)?;
        let record = typed.into_iter().find(|record| record.id == key.part)?;
        (record.offer, record.proof)
    } else {
        let list = read(store.offers_from(&key.gtin, key.source, clock.now).await)??;
        let offer = list
            .record
            .offers
            .into_iter()
            .find(|offer| ids::offer_hash(offer) == key.part)?;
        (offer, options.proof)
    };
    let product = read(store.product(&key.gtin, clock.now).await)
        .flatten()
        .map_or_else(
            || Product::bare(key.gtin.clone()),
            |cached| cached.record.product,
        );
    let verdict = evaluate(
        table,
        &at,
        &offer,
        &product,
        &context(options, clock, proof),
    );
    Some(CardData {
        store: at,
        product,
        offer,
        verdict,
    })
}
