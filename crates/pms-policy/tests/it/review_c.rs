//! T24C, the overlay review of 13 retailers in `home_sporting_grocery.json`
//! (home improvement, sporting goods and pets): one engine test per retailer
//! whose overlay changed or has a rule worth pinning, run against the
//! compiled table.

use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use pms_core::{
    Cents, Channel, DealKind, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product,
    ProofForm, RetailerId, Seller, SourceId,
};
use pms_policy::{Ctx, Outcome, ReasonCode, Verdict, evaluate, table};

use ReasonCode::*;

const TODAY: Date = date(2026, 12, 20);

fn id(s: &str) -> RetailerId {
    RetailerId::new(s).unwrap()
}

fn noon(day: Date) -> Timestamp {
    format!("{day}T12:00:00Z").parse().unwrap()
}

/// A cooler with a brand and a model number.
fn product() -> Product {
    let mut p = Product::bare(Gtin14::parse("00012345678905").unwrap());
    p.name = Some("Tundra 45 Hard Cooler".into());
    p.brand = Some("YETI".into());
    p.model = Some("TUNDRA45".into());
    p.category = Some("Sporting Goods > Outdoor Recreation > Coolers".into());
    p
}

/// Sold by the competitor itself on its website, in stock, $179.99, no
/// shipping, typed 12 minutes ago, the same model number.
fn offer(competitor: &str) -> Offer {
    Offer {
        competitor: id(competitor),
        merchant_name: None,
        seller: Seller::FirstParty,
        price: Cents(17_999),
        shipping: Some(Cents::ZERO),
        in_stock: InStock::Yes,
        channel: OfferChannel::Online,
        url: None,
        observed_at: noon(TODAY) - SignedDuration::from_mins(12),
        model: Some("TUNDRA45".into()),
        identity: IdentityBasis::ExactModel,
        deal_flags: Vec::new(),
        source: SourceId::Typed,
    }
}

/// The same offer as a local store's ad.
fn local_ad(competitor: &str) -> Offer {
    let mut o = offer(competitor);
    o.channel = OfferChannel::LocalAd;
    o
}

/// In store, the live page as proof, shelf $199.99.
fn ctx() -> Ctx {
    let mut c = Ctx::new(TODAY, noon(TODAY), Channel::InStore);
    c.shelf_price = Some(Cents(19_999));
    c
}

/// `ctx()` with another side of the store or another proof.
fn ctx_with(channel: Channel, proof: ProofForm) -> Ctx {
    let mut c = ctx();
    c.channel = channel;
    c.proof = proof;
    c
}

fn eval(store: &str, offer: &Offer, ctx: &Ctx) -> Verdict {
    evaluate(table(), &id(store), offer, &product(), ctx)
}

/// The outcome is `outcome` and every code of `with` is among the reasons.
#[track_caller]
fn expect(v: &Verdict, outcome: Outcome, with: &[ReasonCode]) {
    assert_eq!(v.outcome, outcome, "{:#?}", v.reasons);
    for code in with {
        assert!(v.has(*code), "{code:?} missing from {:#?}", v.reasons);
    }
}

/// The six online competitors are ones it matches "including"; the coupon
/// line bars stacking Home Depot's own coupons; BJ's is a membership-based
/// site, even as a local ad; the 2026 Black Friday sale starts on 5 November.
#[test]
fn home_depot() {
    expect(
        &eval("home-depot", &offer("newegg"), &ctx()),
        Outcome::CheckFirst,
        &[CompetitorListUnpublished],
    );
    expect(
        &eval(
            "home-depot",
            &local_ad("bjs"),
            &ctx_with(Channel::InStore, ProofForm::PrintedAd),
        ),
        Outcome::WontMatch,
        &[NotOnCompetitorList],
    );
    let mut o = offer("walmart");
    o.deal_flags = vec![DealKind::Coupon];
    let v = eval("home-depot", &o, &ctx());
    expect(&v, Outcome::CheckFirst, &[DealUnstated]);
    assert!(!v.has(DealExcluded));
    let mut o = offer("amazon");
    let mut c = ctx();
    for (day, outcome) in [
        (date(2026, 11, 4), Outcome::WillMatch),
        (date(2026, 11, 5), Outcome::WontMatch),
    ] {
        c.today = day;
        c.now = noon(day);
        o.observed_at = c.now - SignedDuration::from_mins(12);
        let v = eval("home-depot", &o, &c);
        assert_eq!(v.outcome, outcome, "{day}: {:#?}", v.reasons);
        assert_eq!(v.has(HolidayBlackout), outcome == Outcome::WontMatch);
    }
}

/// Only Amazon is named, but online retailers' prices go to chat or phone
/// for validation; marketplace sellers, warehouse clubs and group or
/// loyalty discounts are out; Lowe's coupon line is about its own coupons.
#[test]
fn lowes() {
    expect(
        &eval("lowes", &offer("walmart"), &ctx()),
        Outcome::CheckFirst,
        &[CompetitorListUnpublished],
    );
    let mut o = offer("walmart");
    o.seller = Seller::Marketplace;
    expect(
        &eval("lowes", &o, &ctx()),
        Outcome::WontMatch,
        &[MarketplaceSeller],
    );
    let mut o = offer("amazon");
    o.deal_flags = vec![DealKind::Coupon];
    let v = eval("lowes", &o, &ctx());
    expect(&v, Outcome::CheckFirst, &[DealUnstated]);
    assert!(!v.has(DealExcluded));
    let c = ctx_with(Channel::InStore, ProofForm::PrintedAd);
    expect(
        &eval("lowes", &local_ad("costco"), &c),
        Outcome::WontMatch,
        &[NotOnCompetitorList],
    );
    let mut o = local_ad("menards");
    expect(
        &eval("lowes", &o, &c),
        Outcome::WillMatch,
        &[LocalAreaRequired],
    );
    o.deal_flags = vec![DealKind::MemberPrice];
    expect(
        &eval("lowes", &o, &c),
        Outcome::WontMatch,
        &[MemberPriceExcluded],
    );
}

/// eBay is all marketplace sellers.
#[test]
fn tractor_supply() {
    expect(
        &eval("tractor-supply", &offer("ebay"), &ctx()),
        Outcome::WontMatch,
        &[NotOnCompetitorList],
    );
}

/// Online requests share a link to the site or a digital ad; the original
/// print ad is named for the store only.
#[test]
fn dicks() {
    let amazon = |channel, proof| {
        eval(
            "dicks-sporting-goods",
            &offer("amazon"),
            &ctx_with(channel, proof),
        )
    };
    let v = amazon(Channel::Online, ProofForm::DigitalAd);
    expect(&v, Outcome::WillMatch, &[]);
    let v = amazon(Channel::Online, ProofForm::PrintedAd);
    expect(&v, Outcome::CheckFirst, &[ProofFormatUnstated]);
    let v = amazon(Channel::InStore, ProofForm::PrintedAd);
    expect(&v, Outcome::WillMatch, &[]);
}

/// A local printed ad counts for Academy.com orders too (sent by email or
/// mail); prices that need a club membership are out, warehouse clubs
/// included.
#[test]
fn academy() {
    let store = "academy-sports-outdoors";
    let mut o = local_ad("big-5");
    let v = eval(store, &o, &ctx_with(Channel::Online, ProofForm::PrintedAd));
    expect(&v, Outcome::WillMatch, &[LocalAreaRequired, BeatsPrice]);
    assert!(!v.has(ChannelNotAccepted));
    assert_eq!(v.ask, Some(Cents(17_099)));
    let c = ctx_with(Channel::InStore, ProofForm::PrintedAd);
    expect(
        &eval(store, &local_ad("costco"), &c),
        Outcome::WontMatch,
        &[NotOnCompetitorList],
    );
    o.deal_flags = vec![DealKind::MemberPrice];
    expect(
        &eval(store, &o, &c),
        Outcome::WontMatch,
        &[MemberPriceExcluded],
    );
}

/// Membership clubs are out, even as a local ad; a CLUB member asks for a
/// further 5% off a match. The policy may be stale.
#[test]
fn bass_pro() {
    let store = "bass-pro-shops-cabelas";
    expect(
        &eval(
            store,
            &local_ad("costco"),
            &ctx_with(Channel::InStore, ProofForm::PrintedAd),
        ),
        Outcome::WontMatch,
        &[NotOnCompetitorList],
    );
    let mut o = offer("walmart");
    o.price = Cents(10_000);
    let mut c = ctx();
    c.member_tier = Some("Bass Pro Shops CLUB member".into());
    let v = eval(store, &o, &c);
    expect(&v, Outcome::CheckFirst, &[PolicyMayBeOutdated]);
    assert_eq!(v.ask, Some(Cents(9_500)));
}

/// Competitors are kinds of store, not names: ask whether one counts.
/// Marketplaces are out.
#[test]
fn petsmart() {
    expect(
        &eval("petsmart", &offer("chewy"), &ctx()),
        Outcome::CheckFirst,
        &[CompetitorListUnpublished],
    );
    // Temu is in the registry since T24F: "marketplaces (e.g., eBay,
    // Amazon Marketplace, Walmart Marketplace, Temu)".
    for refused in ["ebay", "temu"] {
        expect(
            &eval("petsmart", &offer(refused), &ctx()),
            Outcome::WontMatch,
            &[NotOnCompetitorList],
        );
    }
    let mut o = offer("walmart");
    o.seller = Seller::Marketplace;
    expect(
        &eval("petsmart", &o, &ctx()),
        Outcome::WontMatch,
        &[MarketplaceSeller],
    );
}

/// The current policy is unknown: the 2024 quote may be stale.
#[test]
fn petco() {
    expect(
        &eval("petco", &offer("chewy"), &ctx()),
        Outcome::CheckFirst,
        &[PolicyUnclear, PolicyMayBeOutdated],
    );
}
