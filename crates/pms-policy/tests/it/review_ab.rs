//! T24AB, the overlay review of the 20 retailers in `general_electronics.json`:
//! one engine test per retailer whose overlay changed or has a rule worth
//! pinning, run against the compiled table.

use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use pms_core::{
    Cents, Channel, DealKind, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product,
    ProofForm, RetailerId, Seller, SourceId,
};
use pms_policy::{Ctx, Outcome, ReasonCode, Verdict, evaluate, table};

use ReasonCode::*;

/// The day the overlays were reviewed.
const TODAY: Date = date(2026, 12, 20);
const BLACK_FRIDAY: Date = date(2026, 11, 27);
const CYBER_MONDAY: Date = date(2026, 11, 30);

fn id(s: &str) -> RetailerId {
    RetailerId::new(s).unwrap()
}

fn noon(day: Date) -> Timestamp {
    format!("{day}T12:00:00Z").parse().unwrap()
}

/// A TV with a model number, a brand and a category.
fn product() -> Product {
    let mut p = Product::bare(Gtin14::parse("00012345678905").unwrap());
    p.name = Some("Samsung 65-inch DU7200 Crystal UHD 4K TV".into());
    p.brand = Some("Samsung".into());
    p.model = Some("UN65DU7200".into());
    p.category = Some("Electronics > TVs".into());
    p
}

/// Sold by the competitor itself, in stock, $179.99 online, typed 12 minutes
/// before noon today, the same model number.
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
        model: Some("UN65DU7200".into()),
        identity: IdentityBasis::ExactModel,
        deal_flags: Vec::new(),
        source: SourceId::Typed,
    }
}

/// A competitor's local ad, otherwise as `offer`.
fn local_ad(competitor: &str) -> Offer {
    let mut o = offer(competitor);
    o.channel = OfferChannel::LocalAd;
    o
}

/// Buying on `side` at noon today, showing `proof`, shelf $199.99.
fn ctx(side: Channel, proof: ProofForm) -> Ctx {
    let mut c = Ctx::new(TODAY, noon(TODAY), side);
    c.proof = proof;
    c.shelf_price = Some(Cents(19_999));
    c
}

fn store(proof: ProofForm) -> Ctx {
    ctx(Channel::InStore, proof)
}

fn online(proof: ProofForm) -> Ctx {
    ctx(Channel::Online, proof)
}

/// The same scene on another day: the offer is still 12 minutes old.
fn on(day: Date, offer: &mut Offer, ctx: &mut Ctx) {
    ctx.today = day;
    ctx.now = noon(day);
    offer.observed_at = ctx.now - SignedDuration::from_mins(12);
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

/// Excluded: "pre-owned", "mail-in offers", "Black Friday pricing, special
/// daily or hourly sales".
#[test]
fn bestbuy_excludes_pre_owned_mail_in_and_event_deals() {
    for kind in [DealKind::Used, DealKind::Rebate, DealKind::LimitedTimeEvent] {
        let mut o = offer("amazon");
        o.deal_flags = vec![kind];
        let v = eval("best-buy", &o, &store(ProofForm::LivePage));
        assert_eq!(v.outcome, Outcome::WontMatch, "{kind:?}: {:#?}", v.reasons);
        assert!(v.has(DealExcluded), "{kind:?}: {:#?}", v.reasons);
    }
}

/// The blackout runs through the Monday after Thanksgiving on the shopper's
/// clock: 22:00 on 30 Nov at UTC-5 is 1 Dec in UTC.
#[test]
fn bestbuy_blackout_counts_the_shoppers_local_day() {
    let (mut o, mut c) = (offer("amazon"), store(ProofForm::LivePage));
    on(date(2026, 12, 1), &mut o, &mut c);
    o.observed_at = "2026-12-01T03:00:00Z".parse().unwrap();
    let v = eval("best-buy", &o, &c);
    expect(&v, Outcome::CheckFirst, &[PriceNotCurrent]);
    assert!(!v.has(HolidayBlackout));
    c.utc_offset_mins = -300;
    expect(
        &eval("best-buy", &o, &c),
        Outcome::WontMatch,
        &[HolidayBlackout],
    );
}

/// "Eligible TV: new in box"; BJs.com takes "a current ad or competitor
/// website" by phone or chat, so a local ad counts online as well as in club.
#[test]
fn bjs_new_in_box_and_bjs_com_proof() {
    let mut o = offer("amazon");
    o.deal_flags = vec![DealKind::Used];
    expect(
        &eval("bjs", &o, &store(ProofForm::LivePage)),
        Outcome::WontMatch,
        &[DealExcluded],
    );
    let c = online(ProofForm::LivePage);
    expect(&eval("bjs", &offer("amazon"), &c), Outcome::WillMatch, &[]);
    expect(
        &eval("bjs", &local_ad("target"), &c),
        Outcome::WillMatch,
        &[LocalAreaRequired],
    );
}

/// "complete original advertisement; photocopies and phone versions may be
/// accepted": only the original ad is a firm yes in store.
#[test]
fn jcpenney_store_takes_the_original_ad() {
    let o = offer("kohls");
    expect(
        &eval("jcpenney", &o, &store(ProofForm::PrintedAd)),
        Outcome::WillMatch,
        &[],
    );
    for proof in [ProofForm::LivePage, ProofForm::DigitalAd] {
        let v = eval("jcpenney", &o, &store(proof));
        assert_eq!(v.outcome, Outcome::CheckFirst, "{proof:?}");
        assert!(v.has(ProofFormatUnstated), "{proof:?}: {:#?}", v.reasons);
    }
    // By phone: "valid in an online ad a JCPenney associate can open".
    expect(
        &eval("jcpenney", &o, &online(ProofForm::LivePage)),
        Outcome::WillMatch,
        &[],
    );
}

/// "holiday sale offers including Black Friday and Cyber Monday" are a deal
/// kind, not a blackout; "new" rules out refurbished.
#[test]
fn staples_black_friday_offers_are_a_deal_kind() {
    let (mut o, mut c) = (offer("office-depot"), store(ProofForm::LivePage));
    on(BLACK_FRIDAY, &mut o, &mut c);
    expect(&eval("staples", &o, &c), Outcome::WillMatch, &[]);
    for kind in [DealKind::LimitedTimeEvent, DealKind::Refurbished] {
        o.deal_flags = vec![kind];
        let v = eval("staples", &o, &c);
        assert_eq!(v.outcome, Outcome::WontMatch, "{kind:?}: {:#?}", v.reasons);
        assert!(v.has(DealExcluded), "{kind:?}");
    }
}

/// Staples.com: "screenshots or pictures" are refused, and only Staples
/// stores match a competitor's in-store price.
#[test]
fn staples_com_refuses_pictures_and_local_ads() {
    expect(
        &eval("staples", &offer("office-depot"), &online(ProofForm::Photo)),
        Outcome::WontMatch,
        &[ProofFormatRefused],
    );
    let ad = local_ad("office-depot");
    expect(
        &eval("staples", &ad, &online(ProofForm::PrintedAd)),
        Outcome::WontMatch,
        &[ChannelNotAccepted],
    );
    expect(
        &eval("staples", &ad, &store(ProofForm::PrintedAd)),
        Outcome::WillMatch,
        &[LocalAreaRequired],
    );
}

/// No blackout on Cyber Monday; "new, identical, in stock" rules out used.
#[test]
fn officedepot_cyber_monday_and_new_items() {
    let (mut o, mut c) = (offer("amazon"), store(ProofForm::LivePage));
    on(CYBER_MONDAY, &mut o, &mut c);
    let v = eval("office-depot", &o, &c);
    expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
    assert!(!v.has(HolidayBlackout));
    o.deal_flags = vec![DealKind::Used];
    expect(
        &eval("office-depot", &o, &c),
        Outcome::WontMatch,
        &[DealExcluded],
    );
}

/// "most major retailers": no published list, so a check; matched only "at a
/// Micro Center store", local ads included; no blackout on Black Friday.
#[test]
fn microcenter_unpublished_list_in_store_only() {
    let v = eval(
        "micro-center",
        &offer("newegg"),
        &store(ProofForm::Printout),
    );
    expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
    expect(
        &eval(
            "micro-center",
            &offer("newegg"),
            &online(ProofForm::LivePage),
        ),
        Outcome::WontMatch,
        &[ChannelNotAccepted],
    );
    expect(
        &eval(
            "micro-center",
            &local_ad("best-buy"),
            &online(ProofForm::PrintedAd),
        ),
        Outcome::WontMatch,
        &[ChannelNotAccepted],
    );
    let (mut o, mut c) = (offer("newegg"), store(ProofForm::LivePage));
    on(BLACK_FRIDAY, &mut o, &mut c);
    let v = eval("micro-center", &o, &c);
    expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
    assert!(!v.has(HolidayBlackout));
}

/// Newegg matches no competitor; its event prices are out of its own
/// matches ("FantasTech Sale, Black Friday, Cyber Monday, Doorbusters and
/// Shell Shocker prices"), on any day.
#[test]
fn newegg_event_prices_are_out_of_its_own_matches() {
    let (mut o, mut c) = (offer("amazon"), online(ProofForm::LivePage));
    on(BLACK_FRIDAY, &mut o, &mut c);
    let v = eval("newegg", &o, &c);
    expect(&v, Outcome::WontMatch, &[StoreDoesNotMatchCompetitors]);
    assert!(!v.has(HolidayBlackout));
    let mut own = offer("newegg");
    own.observed_at = o.observed_at;
    expect(
        &eval("newegg", &own, &c),
        Outcome::CheckFirst,
        &[OwnSiteUnclear],
    );
    own.deal_flags = vec![DealKind::LimitedTimeEvent];
    expect(
        &eval("newegg", &own, &c),
        Outcome::WontMatch,
        &[DealExcluded],
    );
}

/// Apple's exclusions are about its own price cuts: no blackout and no event
/// rule reach a competitor's price or its own site.
#[test]
fn apple_has_no_black_friday_rule() {
    let (mut o, mut c) = (offer("best-buy"), store(ProofForm::LivePage));
    on(BLACK_FRIDAY, &mut o, &mut c);
    let v = eval("apple", &o, &c);
    expect(&v, Outcome::CheckFirst, &[PolicyUnclear]);
    assert!(!v.has(HolidayBlackout));
    o.deal_flags = vec![DealKind::LimitedTimeEvent];
    let v = eval("apple", &o, &c);
    assert_eq!(v.outcome, Outcome::CheckFirst, "{:#?}", v.reasons);
    assert!(!v.has(DealExcluded));
    let mut own = offer("apple");
    own.observed_at = o.observed_at;
    own.deal_flags = vec![DealKind::LimitedTimeEvent];
    let v = eval("apple", &own, &c);
    expect(&v, Outcome::CheckFirst, &[OwnSiteUnclear]);
    assert!(!v.has(DealExcluded));
}

/// Kohls.com matches stores with "physical stores and an online presence",
/// "verifiable on its website"; wholesale clubs are out.
#[test]
fn kohls_com_matches_a_store_chains_live_page() {
    let c = online(ProofForm::LivePage);
    expect(
        &eval("kohls", &offer("target"), &c),
        Outcome::WillMatch,
        &[],
    );
    expect(
        &eval("kohls", &offer("costco"), &c),
        Outcome::WontMatch,
        &[NotOnCompetitorList],
    );
}

/// Macy's own site: unclear, so a check; but "items sold and shipped by
/// third-party sellers" and "clearance items" are out.
#[test]
fn macys_own_site() {
    let c = store(ProofForm::LivePage);
    expect(
        &eval("macys", &offer("macys"), &c),
        Outcome::CheckFirst,
        &[OwnSiteUnclear],
    );
    let mut o = offer("macys");
    o.seller = Seller::Marketplace;
    expect(
        &eval("macys", &o, &c),
        Outcome::WontMatch,
        &[MarketplaceSeller],
    );
    let mut o = offer("macys");
    o.deal_flags = vec![DealKind::Clearance];
    expect(&eval("macys", &o, &c), Outcome::WontMatch, &[DealExcluded]);
}

/// Nordstrom's own site: unclear, so a check; "third-party sellers and
/// Nordstrom Marketplace" are out.
#[test]
fn nordstrom_own_site() {
    let c = store(ProofForm::LivePage);
    expect(
        &eval("nordstrom", &offer("nordstrom"), &c),
        Outcome::CheckFirst,
        &[OwnSiteUnclear],
    );
    let mut o = offer("nordstrom");
    o.seller = Seller::Marketplace;
    expect(
        &eval("nordstrom", &o, &c),
        Outcome::WontMatch,
        &[MarketplaceSeller],
    );
}
