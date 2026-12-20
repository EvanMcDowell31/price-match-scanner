//! T24D, the overlay review of 18 retailers in `home_sporting_grocery.json`
//! (grocery, pharmacy, beauty, crafts, baby, toys and auto parts): one engine
//! test per retailer whose overlay changed or has a rule worth pinning, run
//! against the compiled table.

use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use pms_core::{
    Cents, Channel, DealKind, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product,
    ProofForm, RetailerId, Seller, SourceId,
};
use pms_policy::{
    Adjustment, Credit, Ctx, Outcome, Policy, Purchase, ReasonCode, Verdict, Window, evaluate,
    table, windows,
};

use ReasonCode::*;

const TODAY: Date = date(2026, 12, 20);

fn id(s: &str) -> RetailerId {
    RetailerId::new(s).unwrap()
}

fn noon(day: Date) -> Timestamp {
    format!("{day}T12:00:00Z").parse().unwrap()
}

/// An item of `category`, with a brand and a model number.
fn item(category: &str) -> Product {
    let mut p = Product::bare(Gtin14::parse("00012345678905").unwrap());
    p.name = Some("Test item".into());
    p.brand = Some("Acme".into());
    p.model = Some("AC-100".into());
    p.category = Some(category.into());
    p
}

/// Online, sold by `competitor` itself, in stock, $17.99, seen 12 minutes
/// before noon today, the same model number.
fn offer(competitor: &str) -> Offer {
    Offer {
        competitor: id(competitor),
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

/// The same, as a local store's ad.
fn local_ad(competitor: &str) -> Offer {
    let mut o = offer(competitor);
    o.channel = OfferChannel::LocalAd;
    o
}

/// In store at noon today, live page, shelf $19.99.
fn ctx() -> Ctx {
    let mut c = Ctx::new(TODAY, noon(TODAY), Channel::InStore);
    c.shelf_price = Some(Cents(1_999));
    c
}

/// The same scene on `day`: asked at noon, the price seen 12 minutes before.
fn on(day: Date, competitor: &str) -> (Offer, Ctx) {
    let mut c = ctx();
    c.today = day;
    c.now = noon(day);
    let mut o = offer(competitor);
    o.observed_at = c.now - SignedDuration::from_mins(12);
    (o, c)
}

fn eval(store: &str, product: &Product, offer: &Offer, ctx: &Ctx) -> Verdict {
    evaluate(table(), &id(store), offer, product, ctx)
}

/// The outcome is `outcome` and every code of `with` is among the reasons.
#[track_caller]
fn expect(v: &Verdict, outcome: Outcome, with: &[ReasonCode]) {
    assert_eq!(v.outcome, outcome, "{:#?}", v.reasons);
    for code in with {
        assert!(v.has(*code), "{code:?} missing from {:#?}", v.reasons);
    }
}

fn policy(store: &str) -> &'static Policy {
    table().policy(&id(store)).unwrap()
}

/// The store's own window for a purchase on `day`, received three days later.
fn own_window(store: &str, day: Date) -> Window {
    let purchase = Purchase {
        date: day,
        received: Some(day.checked_add(jiff::Span::new().days(3)).unwrap()),
        member_tier: None,
    };
    windows(policy(store), &purchase).remove(0)
}

// ---- Fred Meyer ----

/// "items advertised from Thanksgiving week through the following week": the
/// calendar weeks of 22 or 23 Nov to 5 or 6 Dec 2026, by whether a week starts
/// on Sunday or Monday. The days both readings cover are refused; the two edge
/// days and the Thursday-before rule's first day are left to the check the
/// unconfirmed status gives.
#[test]
fn fredmeyer_thanksgiving_weeks_2026() {
    let home = item("Home & Kitchen > Small Appliances > Blenders");
    for day in [date(2026, 11, 23), date(2026, 11, 27), date(2026, 12, 5)] {
        let (o, c) = on(day, "amazon");
        let v = eval("fred-meyer", &home, &o, &c);
        expect(&v, Outcome::WontMatch, &[HolidayBlackout]);
    }
    // Seen on Black Friday, asked about today: still refused.
    let mut seen = offer("amazon");
    seen.observed_at = noon(date(2026, 11, 27));
    expect(
        &eval("fred-meyer", &home, &seen, &ctx()),
        Outcome::WontMatch,
        &[HolidayBlackout],
    );
    for day in [date(2026, 11, 19), date(2026, 11, 22), date(2026, 12, 6)] {
        let (o, c) = on(day, "amazon");
        let v = eval("fred-meyer", &home, &o, &c);
        expect(&v, Outcome::CheckFirst, &[PolicyMayBeOutdated]);
        assert!(!v.has(HolidayBlackout), "{day}: {:#?}", v.reasons);
    }
    // The store's own website is not a competitor: rule 11 leaves it alone.
    let (o, c) = on(date(2026, 11, 27), "fred-meyer");
    assert!(!eval("fred-meyer", &home, &o, &c).has(HolidayBlackout));
}

/// "outlet center membership or warehouse stores": the wholesale clubs are
/// refused even as a local store's ad, while another local store's ad for a
/// home item is matched (a check, as the program is unconfirmed). The
/// department rule reaches only the 25 named sites, so a local store's ad
/// for food must still never read "Will match".
#[test]
fn fredmeyer_warehouse_stores_and_local_ads() {
    let home = item("Home & Kitchen > Small Appliances > Blenders");
    let mut c = ctx();
    c.proof = ProofForm::PrintedAd;
    for club in ["costco", "sams-club", "bjs"] {
        let v = eval("fred-meyer", &home, &local_ad(club), &c);
        expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
    }
    let v = eval("fred-meyer", &home, &local_ad("ace-hardware"), &c);
    expect(
        &v,
        Outcome::CheckFirst,
        &[LocalAreaRequired, PolicyMayBeOutdated],
    );
    let food = eval(
        "fred-meyer",
        &item("breakfast cereals"),
        &local_ad("ace-hardware"),
        &c,
    );
    assert_ne!(food.outcome, Outcome::WillMatch, "{:#?}", food.reasons);
}

/// "Own price drop within 30 days: bring the original receipt": the receipt
/// is the document, so the 30 days count from the purchase.
#[test]
fn fredmeyer_window_counts_from_purchase() {
    let w = own_window("fred-meyer", date(2026, 12, 1));
    assert_eq!(w.kind, Adjustment::OwnPriceDrop);
    assert_eq!(w.opens, date(2026, 12, 1));
    assert_eq!(w.closes, Some(date(2026, 12, 31)));
}

// ---- Walgreens ----

/// "Walgreens.com regular price only", and "online sale or promotional
/// offers" are excluded: a price flagged as any sale or promotion is refused.
/// A team member validates the price; screenshots and printouts are refused.
#[test]
fn walgreens_com_regular_price_only() {
    let p = item("Health > Pain Relief");
    expect(
        &eval("walgreens", &p, &offer("walgreens"), &ctx()),
        Outcome::WillMatch,
        &[],
    );
    for kind in [
        DealKind::Clearance,
        DealKind::Coupon,
        DealKind::Bundle,
        DealKind::Rebate,
        DealKind::LimitedTimeEvent,
        DealKind::Rollback,
        DealKind::MemberPrice,
    ] {
        let mut o = offer("walgreens");
        o.deal_flags = vec![kind];
        let v = eval("walgreens", &p, &o, &ctx());
        expect(&v, Outcome::WontMatch, &[DealExcluded]);
    }
    let mut c = ctx();
    c.proof = ProofForm::Screenshot;
    let v = eval("walgreens", &p, &offer("walgreens"), &c);
    expect(&v, Outcome::WontMatch, &[ScreenshotRefused]);
    c.proof = ProofForm::Printout;
    let v = eval("walgreens", &p, &offer("walgreens"), &c);
    expect(&v, Outcome::WontMatch, &[ProofFormatRefused]);
    c = ctx();
    c.channel = Channel::Online;
    let v = eval("walgreens", &p, &offer("walgreens"), &c);
    expect(&v, Outcome::WontMatch, &[ChannelNotAccepted]);
}

// ---- buybuy BABY ----

/// Its own pages conflict and it has no stores: online a check that says the
/// policy is unconfirmed, in store a refusal.
#[test]
fn buybuybaby_pages_conflict() {
    let p = item("Baby > Strollers");
    let mut online = ctx();
    online.channel = Channel::Online;
    let v = eval("buybuy-baby", &p, &offer("amazon"), &online);
    expect(
        &v,
        Outcome::CheckFirst,
        &[PolicyUnclear, PolicyMayBeOutdated],
    );
    let v = eval("buybuy-baby", &p, &offer("amazon"), &ctx());
    expect(&v, Outcome::WontMatch, &[ChannelNotAccepted]);
}

// ---- Advance Auto Parts ----

/// Unnamed direct competitors are a check; Amazon and eBay are refused by
/// name, and so is any marketplace seller ("third-party resellers on Amazon",
/// "Walmart Marketplace"). Local stores' ads count in store.
#[test]
fn advance_unnamed_competitors_no_marketplace() {
    let p = item("Automotive > Batteries");
    let v = eval("advance-auto-parts", &p, &offer("walmart"), &ctx());
    expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
    let mut o = offer("walmart");
    o.seller = Seller::Marketplace;
    let v = eval("advance-auto-parts", &p, &o, &ctx());
    expect(&v, Outcome::WontMatch, &[MarketplaceSeller]);
    o.seller = Seller::Unknown;
    let v = eval("advance-auto-parts", &p, &o, &ctx());
    expect(&v, Outcome::CheckFirst, &[SellerUnconfirmed]);
    // RockAuto is in the registry since T24F, so the words refuse it too.
    for refused in ["amazon", "ebay", "rockauto"] {
        let v = eval("advance-auto-parts", &p, &offer(refused), &ctx());
        expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
    }
    let mut c = ctx();
    c.proof = ProofForm::PrintedAd;
    let v = eval("advance-auto-parts", &p, &local_ad("autozone"), &c);
    expect(&v, Outcome::CheckFirst, &[LocalAreaRequired]);
}

// ---- O'Reilly Auto Parts ----

/// "nearby brick-and-mortar competitors", in its stores: a local store's ad
/// is a check (proof of price in no stated form), and so is a store chain's
/// website; clearance and special orders are refused; local ads don't count
/// on an online order.
#[test]
fn oreilly_nearby_stores_in_store() {
    let p = item("Automotive > Batteries");
    let mut c = ctx();
    c.proof = ProofForm::PrintedAd;
    let v = eval("oreilly-auto-parts", &p, &local_ad("autozone"), &c);
    expect(
        &v,
        Outcome::CheckFirst,
        &[LocalAreaRequired, ProofFormatUnstated],
    );
    let v = eval("oreilly-auto-parts", &p, &offer("autozone"), &ctx());
    expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
    let mut o = local_ad("autozone");
    o.deal_flags = vec![DealKind::SpecialOrder];
    let v = eval("oreilly-auto-parts", &p, &o, &c);
    expect(&v, Outcome::WontMatch, &[DealExcluded]);
    c.channel = Channel::Online;
    let v = eval("oreilly-auto-parts", &p, &local_ad("autozone"), &c);
    expect(&v, Outcome::WontMatch, &[ChannelNotAccepted]);
}

// ---- Michaels ----

/// "for in store purchases we do not match competitors' online or in store
/// prices": in store, competitors are refused and Michaels.com's own price is
/// matched (sold by Michaels, in stock). On a Michaels.com order the ten
/// named sites count, first party and in stock.
#[test]
fn michaels_store_matches_only_its_site() {
    let p = item("Arts & Crafts > Paint");
    let v = eval("michaels", &p, &offer("target"), &ctx());
    expect(&v, Outcome::WontMatch, &[ChannelNotAccepted]);
    let mut site = offer("michaels");
    site.seller = Seller::Marketplace;
    let v = eval("michaels", &p, &site, &ctx());
    expect(&v, Outcome::WontMatch, &[MarketplaceSeller]);
    site.seller = Seller::FirstParty;
    site.in_stock = InStock::Unknown;
    let v = eval("michaels", &p, &site, &ctx());
    expect(&v, Outcome::CheckFirst, &[StockUnconfirmed]);

    let mut online = ctx();
    online.channel = Channel::Online;
    let v = eval("michaels", &p, &offer("target"), &online);
    expect(&v, Outcome::CheckFirst, &[ProofFormatUnstated]);
    assert!(!v.has(ChannelNotAccepted), "{:#?}", v.reasons);
    let mut o = offer("target");
    o.in_stock = InStock::No;
    let v = eval("michaels", &p, &o, &online);
    expect(&v, Outcome::WontMatch, &[OutOfStock]);
    let v = eval("michaels", &p, &offer("amazon"), &online);
    expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
}

// ---- Meijer ----

/// No competitor's price; meijer.com Marketplace items never qualify; a
/// Meijer weekly-ad sale starting within 10 days of the purchase is refunded.
#[test]
fn meijer_own_weekly_ad_only() {
    let p = item("Grocery > Breakfast Cereals");
    let v = eval("meijer", &p, &offer("walmart"), &ctx());
    expect(&v, Outcome::WontMatch, &[StoreDoesNotMatchCompetitors]);
    let mut site = offer("meijer");
    site.seller = Seller::Marketplace;
    let v = eval("meijer", &p, &site, &ctx());
    expect(&v, Outcome::WontMatch, &[MarketplaceSeller]);
    let w = own_window("meijer", date(2026, 12, 1));
    assert_eq!(w.kind, Adjustment::SaleStart);
    assert_eq!(w.closes, Some(date(2026, 12, 11)));
    assert_eq!(w.credit, Credit::Refund);
}

// ---- Toys"R"Us ----

/// ToysRUs.com price drops within 10 days of purchase, refunded; never a
/// competitor's price on ToysRUs.com. The stores are inside Macy's and the
/// words don't reach them, so in store is a check (changed by T24F: it was
/// Won't).
#[test]
fn toysrus_own_price_drops_only() {
    let p = item("Toys > Building Sets");
    let v = eval("toys-r-us", &p, &offer("amazon"), &ctx());
    expect(&v, Outcome::CheckFirst, &[ChannelUnconfirmed]);
    let mut online = ctx();
    online.channel = Channel::Online;
    let v = eval("toys-r-us", &p, &offer("amazon"), &online);
    expect(&v, Outcome::WontMatch, &[StoreDoesNotMatchCompetitors]);
    let w = own_window("toys-r-us", date(2026, 12, 1));
    assert_eq!(w.kind, Adjustment::OwnPriceDrop);
    assert_eq!(w.closes, Some(date(2026, 12, 11)));
    assert_eq!(w.credit, Credit::Refund);
}

// ---- No published statement ----

/// The rows that state no competitor policy have overlays without rules: a
/// competitor's price there is a check, never a will.
#[test]
fn no_statement_is_a_check() {
    let p = item("Grocery > Breakfast Cereals");
    for store in [
        "kroger",
        "publix",
        "h-e-b",
        "albertsons-safeway",
        "aldi",
        "food-lion",
        "cvs",
        "autozone",
    ] {
        let v = eval(store, &p, &offer("walmart"), &ctx());
        assert_eq!(v.outcome, Outcome::CheckFirst, "{store}: {:#?}", v.reasons);
        assert!(v.has(PolicyUnclear), "{store}: {:#?}", v.reasons);
    }
}
