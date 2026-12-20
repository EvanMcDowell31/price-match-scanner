//! T24F item 2: rule 3 reads the store side. Where the row says the store
//! doesn't match competitors, a side whose field is null is a check, unless
//! the overlay types the words as refusing there too.

use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use pms_core::{
    Cents, Channel, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product, RetailerId,
    Seller, SourceId,
};
use pms_policy::{Ctx, Outcome, ReasonCode, Verdict, evaluate, table};

use ReasonCode::*;

const TODAY: Date = date(2026, 12, 20);

fn noon(day: Date) -> Timestamp {
    format!("{day}T12:00:00Z").parse().unwrap()
}

fn product() -> Product {
    let mut p = Product::bare(Gtin14::parse("00012345678905").unwrap());
    p.name = Some("Test item".into());
    p.brand = Some("Acme".into());
    p.model = Some("AC-100".into());
    p
}

/// Kohl's online price, sold by Kohl's, in stock, $17.99.
fn offer() -> Offer {
    Offer {
        competitor: RetailerId::new("kohls").unwrap(),
        merchant_name: None,
        seller: Seller::FirstParty,
        price: Cents(1_799),
        shipping: Some(Cents::ZERO),
        in_stock: InStock::Yes,
        channel: OfferChannel::Online,
        url: None,
        observed_at: noon(TODAY) - SignedDuration::from_mins(12),
        model: Some("AC-100".into()),
        identity: IdentityBasis::ExactModel,
        deal_flags: Vec::new(),
        source: SourceId::Typed,
    }
}

fn eval(store: &str, side: Channel) -> Verdict {
    let mut c = Ctx::new(TODAY, noon(TODAY), side);
    c.shelf_price = Some(Cents(1_999));
    evaluate(
        table(),
        &RetailerId::new(store).unwrap(),
        &offer(),
        &product(),
        &c,
    )
}

/// The refusal is in words that cover only the website (online: false,
/// inStore: null): in store is a check. Changed by T24F: each was Won't in
/// store.
#[test]
fn website_only_refusals_are_a_check_in_store() {
    for store in ["hobby-lobby", "toys-r-us", "wayfair"] {
        let v = eval(store, Channel::InStore);
        expect(&v, Outcome::CheckFirst, &[ChannelUnconfirmed]);
        assert!(!v.has(StoreDoesNotMatchCompetitors), "{store}");
        let v = eval(store, Channel::Online);
        expect(&v, Outcome::WontMatch, &[StoreDoesNotMatchCompetitors]);
    }
}

/// Refusals that name no side cover both, as the overlays type them (REI:
/// "We do not price match with competitors."), or the row decides the side.
#[test]
fn general_refusals_stay_wont_on_both_sides() {
    for store in [
        "rei",
        "meijer",
        "ulta-beauty",
        "sams-club",
        "amazon",
        "target",
        "walmart",
        "costco",
        "nordstrom",
        "newegg",
    ] {
        for side in [Channel::InStore, Channel::Online] {
            let v = eval(store, side);
            expect(&v, Outcome::WontMatch, &[StoreDoesNotMatchCompetitors]);
        }
    }
}

/// The outcome is `outcome` and every code of `with` is among the reasons.
#[track_caller]
fn expect(v: &Verdict, outcome: Outcome, with: &[ReasonCode]) {
    assert_eq!(v.outcome, outcome, "{:#?}", v.reasons);
    for code in with {
        assert!(v.has(*code), "{code:?} missing from {:#?}", v.reasons);
    }
}
