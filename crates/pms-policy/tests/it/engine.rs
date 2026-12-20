//! The engine against today's compiled table (docs/PLAN.md 4.3).

use std::collections::BTreeSet;

use jiff::civil::{Date, date};
use jiff::{SignedDuration, Span, Timestamp};
use pms_core::{
    Cents, Channel, DealKind, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product,
    ProofForm, RetailerId, Seller, SourceId,
};
use pms_policy::{
    Blackout, Category, Credit, Ctx, DateRange, MemberTier, Outcome, Policy, ProofStance, Purchase,
    ReasonCode, STORE_DECIDES, Severity, Shipping, Suggestion, Table, Tri, Verdict, blackout_dates,
    evaluate, table, thanksgiving, windows,
};

use ReasonCode::*;

/// The worked example's day (docs/PLAN.md 3.7).
const TODAY: Date = date(2026, 12, 20);

fn id(s: &str) -> RetailerId {
    RetailerId::new(s).unwrap()
}

/// Noon UTC on `day`, the tests' "now".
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

/// The worked example's offer: sold by the competitor itself, in stock,
/// $179.99, typed 12 minutes ago, the same model number.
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

/// In store on the worked example's day, live page, shelf $199.99.
fn ctx() -> Ctx {
    let mut c = Ctx::new(TODAY, noon(TODAY), Channel::InStore);
    c.shelf_price = Some(Cents(19_999));
    c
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

fn codes(v: &Verdict) -> Vec<ReasonCode> {
    v.reasons.iter().map(|r| r.code).collect()
}

/// The outcome is `outcome` and every code of `with` is among the reasons.
#[track_caller]
fn expect(v: &Verdict, outcome: Outcome, with: &[ReasonCode]) {
    assert_eq!(v.outcome, outcome, "{:#?}", v.reasons);
    for code in with {
        assert!(v.has(*code), "{code:?} missing from {:#?}", v.reasons);
    }
}

/// The table with Best Buy's policy edited.
fn edited(edit: impl FnOnce(&mut Policy)) -> Table {
    let t = table();
    let mut policies = t.policies().to_vec();
    let best_buy = policies
        .iter_mut()
        .find(|p| p.id.as_str() == "best-buy")
        .unwrap();
    edit(best_buy);
    Table::new(t.retailers().to_vec(), policies)
}

// ---- Best Buy (its overlay is complete) ----

#[test]
fn bestbuy_amazon_first_party_in_stock() {
    let v = eval("best-buy", &offer("amazon"), &ctx());
    expect(&v, Outcome::WillMatch, &[]);
    assert_eq!(v.ask, Some(Cents(17_999)));
    assert_eq!(v.saving, Some(Cents(2_000)));
}

/// docs/PLAN.md 3.7, one step at a time.
#[test]
fn worked_example_step_by_step() {
    let v = eval("best-buy", &offer("amazon"), &ctx());
    // Matches competitors, in store; Amazon on the list; sold by Amazon; in
    // stock; no deal flags; 12-20 is outside 11-19…11-30: no reason. Identity:
    // the colour line. Freshness: staff check the live price. Proof: the live
    // page is accepted. Price: no reason. Then the conditions for Amazon, the
    // limits and how to ask.
    assert_eq!(
        codes(&v),
        [
            ModelMatched,
            PriceCurrent,
            CompetitorConditions,
            Limits,
            HowToRequest
        ]
    );
    assert!(v.reasons.iter().all(|r| r.severity == Severity::Info));
    let text = |code| v.reason(code).unwrap().text.as_str();
    assert!(text(ModelMatched).contains("colour must match too"));
    assert!(text(PriceCurrent).contains("12 minutes ago"));
    assert!(text(PriceCurrent).contains("staff will check the live price"));
    assert!(
        text(CompetitorConditions)
            .starts_with("For Amazon: sold by Amazon, not a Marketplace seller")
    );
    assert_eq!(
        text(Limits),
        "One price match at the time of purchase, per identical item, per customer"
    );
    // Shipping excluded and no beat: ask the competitor's price.
    assert_eq!(v.ask, Some(Cents(17_999)));
    assert_eq!(v.saving, Some(Cents(2_000)));
    assert_eq!(v.outcome, Outcome::WillMatch);
    assert_eq!(v.outcome.label(), "Will match");
    assert_eq!(STORE_DECIDES, "the store decides at the register");
    assert!(v.suggestions.is_empty());
}

#[test]
fn verdict_words_are_the_three_labels() {
    assert_eq!(Outcome::WillMatch.label(), "Will match");
    assert_eq!(Outcome::CheckFirst.label(), "Check first");
    assert_eq!(Outcome::WontMatch.label(), "Won't match");
}

#[test]
fn bestbuy_amazon_marketplace() {
    let mut o = offer("amazon");
    o.seller = Seller::Marketplace;
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::WontMatch,
        &[MarketplaceSeller],
    );
}

#[test]
fn bestbuy_amazon_seller_unknown() {
    let mut o = offer("amazon");
    o.seller = Seller::Unknown;
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::CheckFirst,
        &[SellerUnconfirmed],
    );
}

#[test]
fn bestbuy_amazon_stock_unknown() {
    let mut o = offer("amazon");
    o.in_stock = InStock::Unknown;
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::CheckFirst,
        &[StockUnconfirmed],
    );
}

#[test]
fn bestbuy_amazon_out_of_stock() {
    let mut o = offer("amazon");
    o.in_stock = InStock::No;
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::WontMatch,
        &[OutOfStock],
    );
}

#[test]
fn bestbuy_newegg_not_listed() {
    expect(
        &eval("best-buy", &offer("newegg"), &ctx()),
        Outcome::WontMatch,
        &[NotOnCompetitorList],
    );
}

#[test]
fn bestbuy_costco_member_price_screenshot() {
    let mut o = offer("costco");
    o.deal_flags = vec![DealKind::MemberPrice];
    let mut c = ctx();
    c.proof = ProofForm::Screenshot;
    expect(
        &eval("best-buy", &o, &c),
        Outcome::WontMatch,
        &[MemberPriceNeedsLiveProof],
    );
}

#[test]
fn bestbuy_costco_member_price_live() {
    let mut o = offer("costco");
    o.deal_flags = vec![DealKind::MemberPrice];
    let v = eval("best-buy", &o, &ctx());
    expect(&v, Outcome::WillMatch, &[MemberPriceLiveInStore]);
    assert!(
        v.reason(MemberPriceLiveInStore)
            .unwrap()
            .text
            .contains("live")
    );
}

#[test]
fn bestbuy_member_price_elsewhere_is_excluded() {
    let mut o = offer("amazon");
    o.deal_flags = vec![DealKind::MemberPrice];
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::WontMatch,
        &[MemberPriceExcluded],
    );
}

#[test]
fn bestbuy_blackout_2026() {
    for (day, blocked) in [
        (date(2026, 11, 18), false),
        (date(2026, 11, 19), true),
        (date(2026, 11, 30), true),
        (date(2026, 12, 1), false),
    ] {
        let (mut o, mut c) = (offer("amazon"), ctx());
        on(day, &mut o, &mut c);
        let v = eval("best-buy", &o, &c);
        if blocked {
            expect(&v, Outcome::WontMatch, &[HolidayBlackout]);
            assert!(
                v.reason(HolidayBlackout)
                    .unwrap()
                    .text
                    .contains("from 2026-11-19 through 2026-11-30"),
                "{day}"
            );
        } else {
            expect(&v, Outcome::WillMatch, &[]);
        }
    }
}

#[test]
fn the_blackout_spares_the_own_site() {
    let (mut o, mut c) = (offer("best-buy"), ctx());
    on(date(2026, 11, 27), &mut o, &mut c);
    assert!(!eval("best-buy", &o, &c).has(HolidayBlackout));
}

#[test]
fn thanksgiving_and_best_buy_blackout_dates() {
    assert_eq!(thanksgiving(2026), Some(date(2026, 11, 26)));
    assert_eq!(thanksgiving(2027), Some(date(2027, 11, 25)));
    let range = |b: Blackout, y| blackout_dates(&b, y).unwrap();
    assert_eq!(
        range(Blackout::ThanksgivingThuBeforeToMonAfter, 2026),
        DateRange {
            first: date(2026, 11, 19),
            last: date(2026, 11, 30)
        }
    );
    assert_eq!(
        range(Blackout::ThanksgivingThuBeforeToMonAfter, 2027),
        DateRange {
            first: date(2027, 11, 18),
            last: date(2027, 11, 29)
        }
    );
    let one = |d| DateRange { first: d, last: d };
    assert_eq!(range(Blackout::BlackFriday, 2026), one(date(2026, 11, 27)));
    assert_eq!(range(Blackout::CyberMonday, 2026), one(date(2026, 11, 30)));
    let fixed = Blackout::Dates {
        from: date(2026, 11, 5),
        to: date(2026, 11, 30),
    };
    assert_eq!(
        range(fixed, 2031),
        DateRange {
            first: date(2026, 11, 5),
            last: date(2026, 11, 30)
        }
    );
}

#[test]
fn bestbuy_gtin_only_model_unknown() {
    let mut o = offer("amazon");
    o.model = None;
    o.identity = IdentityBasis::ExactGtin;
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::CheckFirst,
        &[ModelNumberUnconfirmed],
    );
}

#[test]
fn microcenter_gtin_only() {
    let mut o = offer("newegg");
    o.model = None;
    o.identity = IdentityBasis::ExactGtin;
    let v = eval("micro-center", &o, &ctx());
    expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
    assert!(!v.has(ModelNumberUnconfirmed));
}

#[test]
fn bestbuy_derivative_model() {
    let mut o = offer("amazon");
    o.model = Some("UN65DU720D".into());
    o.identity = IdentityBasis::ExactGtin;
    let v = eval("best-buy", &o, &ctx());
    expect(&v, Outcome::WontMatch, &[DifferentModel]);
    let text = &v.reason(DifferentModel).unwrap().text;
    assert!(
        text.contains("UN65DU7200 here, UN65DU720D at Amazon"),
        "{text}"
    );
    assert!(text.contains("derivative"), "{text}");
}

#[test]
fn bestbuy_model_suffix_differs() {
    let mut o = offer("amazon");
    o.model = Some("UN65DU7200FXZA".into());
    let v = eval("best-buy", &o, &ctx());
    expect(&v, Outcome::CheckFirst, &[ModelSuffixDiffers]);
    assert_eq!(
        v.reason(ModelSuffixDiffers).unwrap().text,
        "Model numbers differ only by a suffix, often a colour or region code: make sure it's the same item."
    );
}

#[test]
fn matching_model_numbers_count_as_an_exact_model() {
    let mut o = offer("amazon");
    o.model = Some("un65-du7200".into());
    o.identity = IdentityBasis::Fuzzy;
    let v = eval("best-buy", &o, &ctx());
    expect(&v, Outcome::WillMatch, &[ModelMatched]);
}

#[test]
fn fuzzy_and_asserted_identity() {
    let mut o = offer("amazon");
    o.model = None;
    o.identity = IdentityBasis::Fuzzy;
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::CheckFirst,
        &[IdentityUnconfirmed],
    );
    o.identity = IdentityBasis::UserAsserted;
    let v = eval("best-buy", &o, &ctx());
    expect(&v, Outcome::WillMatch, &[IdentityAsserted]);
    assert!(
        v.reason(IdentityAsserted)
            .unwrap()
            .text
            .contains("make sure the model number matches")
    );
}

#[test]
fn bestbuy_deals() {
    let mut o = offer("amazon");
    o.deal_flags = vec![DealKind::OpenBox];
    let v = eval("best-buy", &o, &ctx());
    expect(&v, Outcome::WontMatch, &[DealExcluded]);
    assert_eq!(
        v.reason(DealExcluded).unwrap().text,
        "Best Buy doesn't match open-box prices."
    );
    o.deal_flags = vec![DealKind::Rebate];
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::WontMatch,
        &[DealExcluded],
    );
}

#[test]
fn bestbuy_own_site_marketplace() {
    let mut o = offer("best-buy");
    o.seller = Seller::Marketplace;
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::WontMatch,
        &[MarketplaceSeller],
    );
    let v = eval("best-buy", &offer("best-buy"), &ctx());
    expect(&v, Outcome::WillMatch, &[]);
    assert!(!v.has(CompetitorConditions));
}

/// Local competitors are Qualified Competitors too: Newegg's local ad isn't
/// matched (changed by T24F: it was Will + `LocalAreaRequired`).
#[test]
fn bestbuy_local_ad() {
    let mut o = offer("newegg");
    o.channel = OfferChannel::LocalAd;
    let mut c = ctx();
    c.proof = ProofForm::PrintedAd;
    let v = eval("best-buy", &o, &c);
    expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
}

#[test]
fn stale_offer_3_days() {
    let mut o = offer("amazon");
    o.observed_at = noon(TODAY) - SignedDuration::from_hours(72);
    let v = eval("best-buy", &o, &ctx());
    expect(&v, Outcome::CheckFirst, &[PriceNotCurrent]);
    assert!(
        v.reason(PriceNotCurrent)
            .unwrap()
            .text
            .contains("3 days ago")
    );
}

#[test]
fn fresh_means_six_hours() {
    let mut o = offer("amazon");
    o.observed_at = noon(TODAY) - SignedDuration::from_hours(6);
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::WillMatch,
        &[PriceCurrent],
    );
    o.observed_at -= SignedDuration::from_secs(1);
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::CheckFirst,
        &[PriceNotCurrent],
    );
}

#[test]
fn open_prices_need_proof() {
    let mut o = offer("amazon");
    o.source = SourceId::OpenPrices;
    expect(
        &eval("best-buy", &o, &ctx()),
        Outcome::CheckFirst,
        &[ProofNeeded],
    );
}

#[test]
fn policy_checked_120_days_ago() {
    let (mut o, mut c) = (offer("amazon"), ctx());
    let day = TODAY.checked_add(Span::new().days(120)).unwrap();
    on(day, &mut o, &mut c);
    let v = eval("best-buy", &o, &c);
    expect(&v, Outcome::CheckFirst, &[PolicyMayBeOutdated]);
    assert!(
        v.reason(PolicyMayBeOutdated)
            .unwrap()
            .text
            .contains("last checked on 2026-12-20, 120 days ago")
    );
}

#[test]
fn staleness_starts_after_90_days() {
    for (days, stale) in [(90, false), (91, true)] {
        let (mut o, mut c) = (offer("amazon"), ctx());
        on(
            TODAY.checked_add(Span::new().days(days)).unwrap(),
            &mut o,
            &mut c,
        );
        let v = eval("best-buy", &o, &c);
        assert_eq!(v.has(PolicyMayBeOutdated), stale, "{days} days");
        let want = if stale {
            Outcome::CheckFirst
        } else {
            Outcome::WillMatch
        };
        assert_eq!(v.outcome, want, "{days} days");
    }
    // The cap never lifts a Won't match.
    let (mut o, mut c) = (offer("amazon"), ctx());
    on(
        TODAY.checked_add(Span::new().days(200)).unwrap(),
        &mut o,
        &mut c,
    );
    o.seller = Seller::Marketplace;
    expect(
        &eval("best-buy", &o, &c),
        Outcome::WontMatch,
        &[PolicyMayBeOutdated],
    );
}

#[test]
fn not_lower_than_shelf() {
    let mut o = offer("amazon");
    o.price = Cents(19_999);
    let v = eval("best-buy", &o, &ctx());
    expect(&v, Outcome::WontMatch, &[NotLower]);
    assert_eq!(v.saving, None);
    o.price = Cents(19_998);
    let v = eval("best-buy", &o, &ctx());
    expect(&v, Outcome::WillMatch, &[]);
    assert_eq!(v.saving, Some(Cents(1)));
}

#[test]
fn shelf_price_unknown() {
    let mut c = ctx();
    c.shelf_price = None;
    let v = eval("best-buy", &offer("amazon"), &c);
    expect(&v, Outcome::WillMatch, &[ShelfPriceUnknown]);
    assert_eq!(v.ask, Some(Cents(17_999)));
    assert_eq!(v.saving, None);
}

#[test]
fn bestbuy_screenshot_unstated() {
    let mut c = ctx();
    c.proof = ProofForm::Screenshot;
    expect(
        &eval("best-buy", &offer("amazon"), &c),
        Outcome::CheckFirst,
        &[ProofFormatUnstated],
    );
}

/// Rule 15 with a beat, shipping counted and a member tier's extra beat, on
/// an edited copy of Best Buy's policy (Academy's own test waits for T15).
#[test]
fn beat_shipping_and_tier() {
    let t = edited(|p| {
        p.beat_bp = 500;
        p.shipping = Shipping::Included;
        p.member_tiers.push(MemberTier {
            name: "Gold".into(),
            own_window_days: None,
            beat_bp: Some(500),
        });
    });
    let ev = |o: &Offer, c: &Ctx| evaluate(&t, &id("best-buy"), o, &product(), c);
    let mut o = offer("amazon");
    o.price = Cents(10_000);
    let v = ev(&o, &ctx());
    expect(&v, Outcome::WillMatch, &[BeatsPrice]);
    assert_eq!(v.ask, Some(Cents(9_500)));
    assert_eq!(v.saving, Some(Cents(10_499)));
    o.price = Cents(1_999);
    assert_eq!(ev(&o, &ctx()).ask, Some(Cents(1_899)));
    // Shipping counts before the beat.
    o.price = Cents(10_000);
    o.shipping = Some(Cents(500));
    let v = ev(&o, &ctx());
    expect(&v, Outcome::WillMatch, &[ShippingAdded, BeatsPrice]);
    assert_eq!(v.ask, Some(Cents(9_975)));
    o.shipping = None;
    expect(&ev(&o, &ctx()), Outcome::CheckFirst, &[ShippingUnknown]);
    // The tier's beat adds to the policy's.
    o.shipping = Some(Cents::ZERO);
    let mut c = ctx();
    c.member_tier = Some("Gold".into());
    assert_eq!(ev(&o, &c).ask, Some(Cents(9_000)));
    // The own site gets no beat.
    let mut own = offer("best-buy");
    own.price = Cents(10_000);
    let v = ev(&own, &ctx());
    assert_eq!(v.ask, Some(Cents(10_000)));
    assert!(!v.has(BeatsPrice));
    // A beat never makes an equal price lower than the shelf.
    o.price = Cents(19_999);
    expect(&ev(&o, &ctx()), Outcome::WontMatch, &[NotLower]);
}

#[test]
fn proof_refused_and_required() {
    let t = edited(|p| {
        p.proof.in_store.screenshot = ProofStance::Refused;
        p.proof.in_store.photo = ProofStance::Refused;
        p.proof.in_store.printed_ad = ProofStance::Required;
    });
    let ev = |proof| {
        let mut c = ctx();
        c.proof = proof;
        evaluate(&t, &id("best-buy"), &offer("amazon"), &product(), &c)
    };
    expect(
        &ev(ProofForm::Screenshot),
        Outcome::WontMatch,
        &[ScreenshotRefused],
    );
    expect(
        &ev(ProofForm::Photo),
        Outcome::WontMatch,
        &[ProofFormatRefused],
    );
    let v = ev(ProofForm::DigitalAd);
    expect(&v, Outcome::WontMatch, &[ProofFormatRequired]);
    assert_eq!(
        v.reason(ProofFormatRequired).unwrap().text,
        "Best Buy accepts only a printed ad as proof here."
    );
    expect(&ev(ProofForm::PrintedAd), Outcome::WillMatch, &[]);
}

/// Best Buy, edited so Amazon counts only for `categories`.
fn amazon_only_for(categories: &[&str]) -> Table {
    edited(|p| {
        let amazon = p
            .competitors
            .iter_mut()
            .find(|c| c.target == pms_policy::Target::Named(id("amazon")))
            .unwrap();
        amazon.categories = categories.iter().map(|c| (*c).to_owned()).collect();
    })
}

#[test]
fn categories() {
    let t = amazon_only_for(&["tv"]);
    let ev = |category: Option<&str>| {
        let mut p = product();
        p.category = category.map(Into::into);
        evaluate(&t, &id("best-buy"), &offer("amazon"), &p, &ctx())
    };
    for covered in [
        "Electronics > TVs",
        "Electronics > Televisions & Video > Televisions",
        "TV & Home Theater > TVs > All Flat-Screen TVs",
        "TV",
    ] {
        expect(&ev(Some(covered)), Outcome::WillMatch, &[]);
    }
    let v = ev(Some("Home & Kitchen > Small Appliances > Blenders"));
    expect(&v, Outcome::WontMatch, &[CategoryNotCovered]);
    assert_eq!(
        v.reason(CategoryNotCovered).unwrap().text,
        "Best Buy matches Amazon only for TVs, and this item is listed under home goods."
    );
    expect(
        &ev(Some("TV & Home Theater > Sound Bars")),
        Outcome::WontMatch,
        &[CategoryNotCovered],
    );
    // A mount, a projector in the TV department, words the reader can't
    // place, no category at all: never a refusal.
    for unsure in [
        Some("Electronics > TV Accessories > TV Mounts"),
        Some("TV & Home Theater > Projectors"),
        Some("hazelnut spreads"),
        None,
    ] {
        let v = ev(unsure);
        expect(&v, Outcome::CheckFirst, &[CategoryUnconfirmed]);
        assert_eq!(
            v.reason(CategoryUnconfirmed).unwrap().text,
            "Best Buy matches Amazon only for TVs: make sure this item counts.",
            "{unsure:?}"
        );
    }
    // The overlay's spelling may use spaces or the label; a name outside the
    // vocabulary never refuses.
    let p = blender();
    let v = evaluate(
        &amazon_only_for(&["Home electronics", "TVs"]),
        &id("best-buy"),
        &offer("amazon"),
        &p,
        &ctx(),
    );
    expect(&v, Outcome::WontMatch, &[CategoryNotCovered]);
    let v = evaluate(
        &amazon_only_for(&["tv", "jewelry"]),
        &id("best-buy"),
        &offer("amazon"),
        &p,
        &ctx(),
    );
    expect(&v, Outcome::CheckFirst, &[CategoryUnconfirmed]);
    assert_eq!(
        v.reason(CategoryUnconfirmed).unwrap().text,
        "Best Buy matches Amazon only for TVs or jewelry: make sure this item counts."
    );
}

#[test]
fn the_category_vocabulary() {
    let names: Vec<&str> = Category::ALL.iter().map(|c| c.name()).collect();
    assert_eq!(
        names,
        [
            "home_electronics",
            "tv",
            "audio",
            "computers",
            "phones",
            "cameras",
            "video_games",
            "home",
            "apparel",
            "grocery"
        ]
    );
    for c in Category::ALL {
        assert_eq!(Category::from_name(c.name()), Some(c));
        assert_eq!(
            serde_json::to_string(&c).unwrap(),
            format!("\"{}\"", c.name())
        );
        assert!(c.within(c));
        if let Some(parent) = c.parent() {
            assert!(c.within(parent) && !parent.within(c), "{c:?}");
        }
    }
    assert_eq!(Category::from_name("TVs"), None);
    assert_eq!(Category::from_name("home electronics"), None);
    assert!(!Category::Tv.within(Category::Audio));
    assert!(!Category::Home.within(Category::HomeElectronics));
}

/// Paths as Best Buy and UPCitemdb give them, and Open Food Facts' last
/// category.
#[test]
fn categories_from_source_text() {
    use Category::*;
    for (text, class) in [
        ("Electronics > TVs", Some(Tv)),
        ("Electronics > Televisions & Video > Televisions", Some(Tv)),
        ("TV & Home Theater > TVs > All Flat-Screen TVs", Some(Tv)),
        ("TV & Home Theater > Sound Bars", Some(Audio)),
        ("TV & Home Theater > Projectors", Some(HomeElectronics)),
        (
            "Electronics > Televisions & Video > DVD Players",
            Some(HomeElectronics),
        ),
        ("Electronics > TV Accessories > TV Mounts", None),
        ("TV Mounts", None),
        ("Computers & Tablets > Laptops", Some(Computers)),
        (
            "Electronics > Computers > Computer Accessories > Keyboards",
            None,
        ),
        ("Cell Phones > Cell Phone Accessories > Cases", None),
        ("Electronics > Video Game Consoles", Some(VideoGames)),
        ("Gaming Laptops", Some(HomeElectronics)),
        ("Home & Kitchen > Small Appliances > Blenders", Some(Home)),
        (
            "Home & Kitchen > Kitchen & Dining > Coffee, Tea & Espresso > Coffee Makers",
            Some(Home),
        ),
        (
            "Home & Garden > Kitchen & Dining > Kitchen Appliances > Stand Mixers",
            Some(Home),
        ),
        ("Home & Garden > Lawn & Garden > Gardening > Planters", None),
        ("Kitchen TVs", None),
        (
            "Apparel & Accessories > Clothing > Shirts & Tops",
            Some(Apparel),
        ),
        (
            "Clothing, Shoes & Jewelry > Women > Shoes > Sneakers",
            Some(Apparel),
        ),
        ("Apparel & Accessories > Jewelry > Necklaces", None),
        (
            "Food, Beverages & Tobacco > Beverages > Coffee",
            Some(Grocery),
        ),
        ("breakfast cereals", Some(Grocery)),
        ("plant based foods and beverages", Some(Grocery)),
        ("hazelnut spreads", None),
        ("Pet Supplies > Dogs > Food", None),
        ("Toys & Games > Kids' Electronics > Kids' Headphones", None),
        ("Automotive > Car Electronics > Car Audio > Speakers", None),
        (
            "Health & Household > Household Supplies > Paper & Plastic > Paper Towels",
            None,
        ),
        ("Movies & TV > TV > Comedy", None),
        ("Widgets", None),
        ("", None),
    ] {
        assert_eq!(Category::classify(text), class, "{text}");
    }
}

#[test]
fn a_store_without_a_policy() {
    let v = evaluate(table(), &id("ebay"), &offer("amazon"), &product(), &ctx());
    expect(&v, Outcome::CheckFirst, &[NoPolicyFound]);
    assert_eq!(v.ask, None);
}

// ---- Target, Walmart, Kohl's, BJ's ----

#[test]
fn target_vs_amazon() {
    let v = eval("target", &offer("amazon"), &ctx());
    expect(&v, Outcome::WontMatch, &[StoreDoesNotMatchCompetitors]);
    let [Suggestion::CheckOwnSite { store, text, links }] = v.suggestions.as_slice() else {
        panic!("one suggestion: {:#?}", v.suggestions);
    };
    assert_eq!(store, &id("target"));
    assert!(
        text.contains("Target matches its own website's prices"),
        "{text}"
    );
    assert_eq!(links.len(), 2, "the model and the UPC: {links:#?}");
    assert!(links.iter().all(|l| l.url.starts_with("https://")));
    assert!(links[0].url.contains("UN65DU7200"), "{links:#?}");
    assert!(links[1].url.contains("012345678905"), "{links:#?}");
}

#[test]
fn target_vs_target_com_live() {
    let mut o = offer("target");
    o.price = Cents(18_999);
    expect(&eval("target", &o, &ctx()), Outcome::WillMatch, &[]);
}

#[test]
fn target_vs_target_com_screenshot() {
    let mut c = ctx();
    c.proof = ProofForm::Screenshot;
    expect(
        &eval("target", &offer("target"), &c),
        Outcome::WontMatch,
        &[ScreenshotRefused],
    );
}

#[test]
fn walmart_vs_walmart_com_rollback() {
    let mut o = offer("walmart");
    o.deal_flags = vec![DealKind::Rollback];
    expect(
        &eval("walmart", &o, &ctx()),
        Outcome::WontMatch,
        &[DealExcluded],
    );
}

#[test]
fn walmart_vs_walmart_com_marketplace() {
    let mut o = offer("walmart");
    o.seller = Seller::Marketplace;
    expect(
        &eval("walmart", &o, &ctx()),
        Outcome::WontMatch,
        &[MarketplaceSeller],
    );
}

#[test]
fn walmart_online_orders_are_not_matched() {
    let mut c = ctx();
    c.channel = Channel::Online;
    expect(
        &eval("walmart", &offer("walmart"), &c),
        Outcome::WontMatch,
        &[ChannelNotAccepted],
    );
}

#[test]
fn kohls_store_vs_amazon_online() {
    expect(
        &eval("kohls", &offer("amazon"), &ctx()),
        Outcome::WontMatch,
        &[ChannelNotAccepted],
    );
}

#[test]
fn kohls_store_local_printed_ad() {
    let mut o = offer("jcpenney");
    o.channel = OfferChannel::LocalAd;
    let mut c = ctx();
    c.proof = ProofForm::PrintedAd;
    expect(
        &eval("kohls", &o, &c),
        Outcome::WillMatch,
        &[LocalAreaRequired],
    );
}

#[test]
fn kohls_store_ad_screenshot() {
    let mut o = offer("jcpenney");
    o.channel = OfferChannel::LocalAd;
    let mut c = ctx();
    c.proof = ProofForm::Screenshot;
    expect(
        &eval("kohls", &o, &c),
        Outcome::WontMatch,
        &[ProofFormatRequired],
    );
}

fn blender() -> Product {
    let mut p = product();
    p.name = Some("Countertop blender".into());
    p.category = Some("Home & Kitchen > Small Appliances > Blenders".into());
    p
}

#[test]
fn bjs_tv_amazon() {
    expect(
        &eval("bjs", &offer("amazon"), &ctx()),
        Outcome::WillMatch,
        &[],
    );
}

#[test]
fn bjs_blender() {
    let v = evaluate(table(), &id("bjs"), &offer("amazon"), &blender(), &ctx());
    expect(&v, Outcome::WontMatch, &[CategoryNotCovered]);
}

#[test]
fn bjs_tvs_only() {
    let ev = |category: &str| {
        let mut p = product();
        p.category = Some(category.into());
        evaluate(table(), &id("bjs"), &offer("amazon"), &p, &ctx())
    };
    expect(
        &ev("TV & Home Theater > Sound Bars"),
        Outcome::WontMatch,
        &[CategoryNotCovered],
    );
    expect(
        &ev("Electronics > TV Accessories > TV Mounts"),
        Outcome::CheckFirst,
        &[CategoryUnconfirmed],
    );
}

#[test]
fn bjs_category_unknown() {
    let mut p = product();
    p.category = None;
    let v = evaluate(table(), &id("bjs"), &offer("amazon"), &p, &ctx());
    expect(&v, Outcome::CheckFirst, &[CategoryUnconfirmed]);
}

// ---- Generic lists ----

#[test]
fn officedepot_any_competitor() {
    expect(
        &eval("office-depot", &offer("amazon"), &ctx()),
        Outcome::CheckFirst,
        &[CompetitorListUnpublished],
    );
}

#[test]
fn jcpenney_any_retailer() {
    expect(
        &eval("jcpenney", &offer("kohls"), &ctx()),
        Outcome::CheckFirst,
        &[ProofFormatUnstated],
    );
}

#[test]
fn jcpenney_amazon_marketplace() {
    let mut o = offer("amazon");
    o.seller = Seller::Marketplace;
    expect(
        &eval("jcpenney", &o, &ctx()),
        Outcome::WontMatch,
        &[MarketplaceSeller],
    );
}

#[test]
fn staples_store_vs_grainger() {
    expect(
        &eval("staples", &offer("grainger"), &ctx()),
        Outcome::WontMatch,
        &[ChannelNotAccepted],
    );
}

#[test]
fn staples_store_complete_screenshot() {
    let mut c = ctx();
    c.proof = ProofForm::Screenshot;
    expect(
        &eval("staples", &offer("office-depot"), &c),
        Outcome::CheckFirst,
        &[ProofFormatUnstated],
    );
}

#[test]
fn bh_case_by_case() {
    expect(
        &eval("bh-photo", &offer("amazon"), &ctx()),
        Outcome::CheckFirst,
        &[CaseByCase],
    );
}

/// Macy's, Nordstrom and Newegg have own-site terms, but their policies
/// don't say whether they match their own websites: a check, not a refusal.
/// Newegg has no stores, so its case is an online order.
#[test]
fn own_site_terms_without_a_stance() {
    for (store, side) in [
        ("macys", Channel::InStore),
        ("nordstrom", Channel::InStore),
        ("newegg", Channel::Online),
    ] {
        let mut c = ctx();
        c.channel = side;
        let v = eval(store, &offer(store), &c);
        expect(&v, Outcome::CheckFirst, &[OwnSiteUnclear]);
    }
}

#[test]
fn macys_unknown() {
    let v = eval("macys", &offer("amazon"), &ctx());
    expect(&v, Outcome::CheckFirst, &[PolicyUnclear]);
    assert!(!v.has(NoPolicyFound), "Macy's has a policy page");
    assert!(
        !v.has(NotOnCompetitorList),
        "an unclear policy never blocks a competitor"
    );
}

#[test]
fn gamestop_no_policy() {
    let v = eval("gamestop", &offer("amazon"), &ctx());
    expect(&v, Outcome::CheckFirst, &[PolicyUnclear, NoPolicyFound]);
    assert_eq!(
        v.reason(NoPolicyFound).unwrap().text,
        "No published price match policy was found for GameStop."
    );
}

// ---- Home Depot ----

#[test]
fn homedepot_amazon_screenshot() {
    let mut c = ctx();
    c.proof = ProofForm::Screenshot;
    let v = eval("home-depot", &offer("amazon"), &c);
    expect(&v, Outcome::WillMatch, &[CompetitorConditions]);
    assert!(
        v.reason(CompetitorConditions)
            .unwrap()
            .text
            .contains("must ship to the shopper's location")
    );
}

#[test]
fn homedepot_walmart_screenshot() {
    let mut c = ctx();
    c.proof = ProofForm::Screenshot;
    expect(
        &eval("home-depot", &offer("walmart"), &c),
        Outcome::CheckFirst,
        &[ProofFormatUnstated],
    );
}

#[test]
fn homedepot_costco() {
    expect(
        &eval("home-depot", &offer("costco"), &ctx()),
        Outcome::WontMatch,
        &[NotOnCompetitorList],
    );
}

#[test]
fn homedepot_menards_seller_unknown() {
    let mut o = offer("menards");
    o.seller = Seller::Unknown;
    expect(
        &eval("home-depot", &o, &ctx()),
        Outcome::CheckFirst,
        &[SellerUnconfirmed],
    );
}

#[test]
fn homedepot_black_friday_2026() {
    let (mut o, mut c) = (offer("amazon"), ctx());
    on(date(2026, 11, 20), &mut o, &mut c);
    expect(
        &eval("home-depot", &o, &c),
        Outcome::WontMatch,
        &[HolidayBlackout],
    );
    on(date(2026, 12, 1), &mut o, &mut c);
    expect(&eval("home-depot", &o, &c), Outcome::WillMatch, &[]);
}

/// Staples excludes Black Friday and Cyber Monday offers, not the days: a
/// regular price seen or asked about on either day is still matched.
#[test]
fn staples_black_friday_offers() {
    let (mut o, mut c) = (offer("office-depot"), ctx());
    on(date(2026, 11, 27), &mut o, &mut c);
    let v = eval("staples", &o, &c);
    expect(&v, Outcome::WillMatch, &[]);
    assert!(!v.has(HolidayBlackout));
    c.today = date(2026, 11, 28);
    c.now = noon(c.today);
    let v = eval("staples", &o, &c);
    expect(&v, Outcome::CheckFirst, &[PriceNotCurrent]);
    assert!(!v.has(HolidayBlackout));
    // 22:00 on Black Friday at UTC-5 is the 28th in UTC: the shopper's
    // offset decides the day.
    o.observed_at = "2026-11-28T03:00:00Z".parse().unwrap();
    assert!(!eval("staples", &o, &c).has(HolidayBlackout));
    c.utc_offset_mins = -300;
    assert!(!eval("staples", &o, &c).has(HolidayBlackout));
    on(date(2026, 11, 30), &mut o, &mut c);
    let v = eval("staples", &o, &c);
    expect(&v, Outcome::WillMatch, &[]);
    assert!(!v.has(HolidayBlackout));
    on(date(2026, 12, 1), &mut o, &mut c);
    expect(&eval("staples", &o, &c), Outcome::WillMatch, &[]);
}

/// Changed by T24F: it was Won't match (`OwnSiteNotMatched`). The words
/// refuse homedepot.com's price only "where online and store prices differ
/// on purpose", so the row's matchesOwnOnline is null.
#[test]
fn homedepot_own_site_is_a_check() {
    expect(
        &eval("home-depot", &offer("home-depot"), &ctx()),
        Outcome::CheckFirst,
        &[OwnSiteUnclear],
    );
}

/// Changed by T24F: H-E-B's row had matchesOwnOnline false from words that
/// say its stores "will have no obligation to honor or match such prices",
/// which don't refuse; the row's field is null now.
#[test]
fn heb_own_site_is_a_check() {
    expect(
        &eval("h-e-b", &offer("h-e-b"), &ctx()),
        Outcome::CheckFirst,
        &[OwnSiteUnclear],
    );
}

// ---- Dick's, Academy, Lowe's, Tractor Supply ----

#[test]
fn dicks_screenshot() {
    let mut c = ctx();
    c.proof = ProofForm::Screenshot;
    expect(
        &eval("dicks-sporting-goods", &offer("amazon"), &c),
        Outcome::WontMatch,
        &[ScreenshotRefused],
    );
}

#[test]
fn dicks_live_url_amazon_first_party() {
    expect(
        &eval("dicks-sporting-goods", &offer("amazon"), &ctx()),
        Outcome::WillMatch,
        &[],
    );
}

#[test]
fn dicks_nike_com() {
    expect(
        &eval("dicks-sporting-goods", &offer("nike"), &ctx()),
        Outcome::WillMatch,
        &[],
    );
}

#[test]
fn dicks_brand_site_yeti() {
    let mut p = product();
    p.brand = Some("YETI".into());
    p.name = Some("YETI Rambler 20 oz Tumbler".into());
    p.model = None;
    p.category = Some("Outdoor > Drinkware".into());
    let mut o = offer("yeti");
    o.merchant_name = Some("YETI".into());
    o.model = None;
    o.identity = IdentityBasis::ExactGtin;
    let v = evaluate(table(), &id("dicks-sporting-goods"), &o, &p, &ctx());
    expect(&v, Outcome::CheckFirst, &[BrandSiteUnconfirmed]);
    assert!(
        v.reason(BrandSiteUnconfirmed)
            .unwrap()
            .text
            .contains("YETI")
    );
    // Another merchant on a brand list is off the list.
    o.merchant_name = Some("Some Outlet".into());
    let v = evaluate(table(), &id("dicks-sporting-goods"), &o, &p, &ctx());
    expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
}

#[test]
fn academy_beat_5pct() {
    let mut o = offer("amazon");
    let mut c = ctx();
    c.shelf_price = Some(Cents(12_000));
    o.price = Cents(10_000);
    let v = eval("academy-sports-outdoors", &o, &c);
    expect(&v, Outcome::WillMatch, &[BeatsPrice]);
    assert_eq!(v.ask, Some(Cents(9_500)));
    o.price = Cents(1_999);
    let v = eval("academy-sports-outdoors", &o, &c);
    assert_eq!(v.ask, Some(Cents(1_899)));
}

#[test]
fn lowes_amazon_first_party_shipping_unknown() {
    let mut o = offer("amazon");
    o.shipping = None;
    expect(
        &eval("lowes", &o, &ctx()),
        Outcome::CheckFirst,
        &[ShippingUnknown],
    );
}

#[test]
fn tractorsupply_any_offer() {
    expect(
        &eval("tractor-supply", &offer("amazon"), &ctx()),
        Outcome::CheckFirst,
        &[CompetitorListUnpublished],
    );
}

// ---- Status unconfirmed, unclear policies ----

#[test]
fn fredmeyer_amazon() {
    let v = eval("fred-meyer", &offer("amazon"), &ctx());
    expect(&v, Outcome::CheckFirst, &[PolicyMayBeOutdated]);
    assert!(
        v.reason(PolicyMayBeOutdated)
            .unwrap()
            .text
            .contains("still runs this policy")
    );
}

#[test]
fn fredmeyer_categories() {
    let ev = |category: &str| {
        let mut p = product();
        p.category = Some(category.into());
        evaluate(table(), &id("fred-meyer"), &offer("amazon"), &p, &ctx())
    };
    for covered in [
        "Electronics > TVs",
        "Home & Kitchen > Small Appliances > Blenders",
        "Apparel & Accessories > Clothing > Shirts & Tops",
    ] {
        let v = ev(covered);
        expect(&v, Outcome::CheckFirst, &[PolicyMayBeOutdated]);
        assert!(
            !v.has(CategoryNotCovered) && !v.has(CategoryUnconfirmed),
            "{covered}"
        );
    }
    let v = ev("breakfast cereals");
    expect(&v, Outcome::WontMatch, &[CategoryNotCovered]);
    assert_eq!(
        v.reason(CategoryNotCovered).unwrap().text,
        "Fred Meyer (Kroger) matches Amazon only for home goods, apparel or home electronics, and this item is listed under groceries."
    );
    expect(
        &ev("Apparel & Accessories > Jewelry > Necklaces"),
        Outcome::CheckFirst,
        &[CategoryUnconfirmed],
    );
}

#[test]
fn basspro_walmart() {
    expect(
        &eval("bass-pro-shops-cabelas", &offer("walmart"), &ctx()),
        Outcome::CheckFirst,
        &[PolicyMayBeOutdated],
    );
}

#[test]
fn walgreens_vs_amazon() {
    expect(
        &eval("walgreens", &offer("amazon"), &ctx()),
        Outcome::CheckFirst,
        &[PolicyUnclear],
    );
}

#[test]
fn walgreens_vs_walgreens_com_regular() {
    expect(
        &eval("walgreens", &offer("walgreens"), &ctx()),
        Outcome::WillMatch,
        &[],
    );
}

// ---- Every reason, every text ----

#[test]
fn reason_codes_have_stable_names_and_one_severity() {
    let mut names = BTreeSet::new();
    for code in ReasonCode::ALL {
        let name = serde_json::to_string(&code).unwrap();
        let name = name.trim_matches('"').to_owned();
        assert!(
            name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "{name}"
        );
        assert!(names.insert(name), "{code:?} named twice");
        let reason = pms_policy::Reason::new(code, "x");
        assert_eq!(reason.severity, code.severity());
    }
    assert_eq!(names.len(), ReasonCode::ALL.len());
    assert_eq!(
        serde_json::to_string(&StoreDoesNotMatchCompetitors).unwrap(),
        "\"store_does_not_match_competitors\""
    );
}

#[test]
fn verdicts_round_trip_through_json() {
    let v = eval("target", &offer("amazon"), &ctx());
    let json = serde_json::to_string(&v).unwrap();
    assert!(json.contains("\"outcome\":\"wont_match\""), "{json}");
    assert!(json.contains("\"kind\":\"check_own_site\""), "{json}");
    assert_eq!(serde_json::from_str::<Verdict>(&json).unwrap(), v);
}

/// FTC 16 CFR 233: no text the engine or the windows compose says "lowest"
/// or "guarantee(d)". The policy's own quote, URL and quote source are
/// verbatim research text the card shows as a quote: they are cut out of a
/// reminder's description before the scan.
#[test]
fn no_text_says_lowest_or_guarantee() {
    let banned = |s: &str| {
        let s = s.to_lowercase();
        s.contains("lowest") || s.contains("guarante")
    };
    // Best Buy, edited so every rule has something to say.
    let kitchen_sink = edited(|p| {
        p.local_ads = Tri::Unknown;
        p.shipping = Shipping::Included;
        p.beat_bp = 250;
        p.proof.in_store.screenshot = ProofStance::Refused;
        p.proof.in_store.photo = ProofStance::Refused;
        p.proof.in_store.printed_ad = ProofStance::Required;
        p.own_window.credit = Credit::StoreCredit;
        p.competitor_window_days = Some(14);
        if let Some(h) = p.holiday.as_mut() {
            h.competitors_included = Tri::Yes;
            h.claim_by = None;
        }
        for c in &mut p.competitors {
            c.categories = vec!["tv".into()];
        }
    });
    let tables = [table(), &kitchen_sink];

    let mut seen = BTreeSet::new();
    let mut texts: Vec<String> = [Outcome::WillMatch, Outcome::CheckFirst, Outcome::WontMatch]
        .iter()
        .map(|o| o.label().to_owned())
        .chain([STORE_DECIDES.to_owned()])
        .collect();

    let mut offers = Vec::new();
    let base = offer("amazon");
    let mut vary = |f: &dyn Fn(&mut Offer)| {
        let mut o = base.clone();
        f(&mut o);
        offers.push(o);
    };
    vary(&|_| {});
    vary(&|o| o.seller = Seller::Marketplace);
    vary(&|o| o.seller = Seller::Unknown);
    vary(&|o| o.in_stock = InStock::No);
    vary(&|o| o.in_stock = InStock::Unknown);
    vary(&|o| o.channel = OfferChannel::LocalAd);
    vary(&|o| {
        o.deal_flags = vec![
            DealKind::Clearance,
            DealKind::Rebate,
            DealKind::MemberPrice,
            DealKind::Used,
            DealKind::LimitedTimeEvent,
        ];
    });
    vary(&|o| o.model = Some("UN65DU720D".into()));
    vary(&|o| o.model = Some("UN65DU7200FXZA".into()));
    for basis in [
        IdentityBasis::ExactGtin,
        IdentityBasis::Fuzzy,
        IdentityBasis::UserAsserted,
    ] {
        vary(&|o| {
            o.model = None;
            o.identity = basis;
        });
    }
    vary(&|o| o.observed_at -= SignedDuration::from_hours(80));
    vary(&|o| o.source = SourceId::OpenPrices);
    vary(&|o| o.shipping = None);
    vary(&|o| o.shipping = Some(Cents(599)));
    vary(&|o| o.price = Cents(25_000));
    vary(&|o| o.merchant_name = Some("Samsung".into()));

    let mut ctxs = Vec::new();
    for proof in [
        ProofForm::LivePage,
        ProofForm::Screenshot,
        ProofForm::PrintedAd,
        ProofForm::DigitalAd,
        ProofForm::Printout,
        ProofForm::Photo,
    ] {
        let mut c = ctx();
        c.proof = proof;
        ctxs.push(c);
    }
    let mut c = ctx();
    c.channel = Channel::Online;
    ctxs.push(c);
    let mut c = ctx();
    c.shelf_price = None;
    ctxs.push(c);
    for day in [date(2026, 11, 20), date(2026, 11, 27), date(2027, 6, 1)] {
        let mut c = ctx();
        c.today = day;
        c.now = noon(day);
        ctxs.push(c);
    }
    let mut c = ctx();
    c.member_tier = Some("My Best Buy Plus or Total".into());
    ctxs.push(c);

    let mut products = vec![product(), blender()];
    let mut p = product();
    p.category = None;
    products.push(p);

    for t in tables {
        for policy in t.policies() {
            let mut competitors: Vec<RetailerId> =
                ["amazon", "newegg", "costco", "samsung", "walmart"]
                    .into_iter()
                    .map(id)
                    .collect();
            competitors.push(policy.id.clone());
            competitors.extend(
                policy
                    .competitors
                    .iter()
                    .filter_map(|c| match &c.target {
                        pms_policy::Target::Named(r) => Some(r.clone()),
                        _ => None,
                    })
                    .take(2),
            );
            for competitor in &competitors {
                for (i, o) in offers.iter().enumerate() {
                    let mut o = o.clone();
                    o.competitor = competitor.clone();
                    // One change at a time, but every context for the base
                    // offer and for the one with deal flags (member prices
                    // depend on the proof and the store side).
                    let sweep = i == 0 || !o.deal_flags.is_empty();
                    for c in ctxs.iter().take(if sweep { ctxs.len() } else { 1 }) {
                        // The same age on the context's day.
                        let mut o = o.clone();
                        o.observed_at = c.now - noon(TODAY).duration_since(o.observed_at);
                        let products: &[Product] = if c == &ctxs[0] {
                            &products
                        } else {
                            &products[..1]
                        };
                        for p in products {
                            let v = evaluate(t, &policy.id, &o, p, c);
                            assert_eq!(v.outcome, Outcome::from_reasons(&v.reasons));
                            for r in &v.reasons {
                                seen.insert(r.code);
                                texts.push(r.text.clone());
                            }
                            for Suggestion::CheckOwnSite { text, .. } in &v.suggestions {
                                texts.push(text.clone());
                            }
                        }
                    }
                }
            }
            for day in [
                date(2026, 10, 29),
                date(2026, 11, 15),
                date(2026, 12, 24),
                date(2026, 12, 28),
                date(2027, 1, 5),
            ] {
                for received in [None, Some(day.checked_add(Span::new().days(3)).unwrap())] {
                    let tiers = std::iter::once(None)
                        .chain(policy.member_tiers.iter().map(|t| Some(t.name.clone())));
                    for member_tier in tiers {
                        let purchase = Purchase {
                            date: day,
                            received,
                            member_tier,
                        };
                        for w in windows(policy, &purchase) {
                            texts.push(w.summary());
                            texts.extend(w.notes.iter().cloned());
                            if let Some(r) = w.reminder("p1") {
                                let mut description = r.description.clone();
                                for verbatim in
                                    [&policy.quote, &policy.quote_source, &policy.policy_url]
                                        .into_iter()
                                        .flatten()
                                {
                                    description = description.replace(verbatim.as_str(), "");
                                }
                                texts.push(description);
                                texts.push(r.summary);
                            }
                        }
                    }
                }
            }
        }
    }

    // A price seen in Best Buy's blackout, asked about after it.
    let (mut o, mut c) = (offer("amazon"), ctx());
    on(date(2026, 12, 1), &mut o, &mut c);
    o.observed_at = noon(date(2026, 11, 28));
    let v = eval("best-buy", &o, &c);
    assert!(v.has(HolidayBlackout));
    texts.extend(v.reasons.into_iter().map(|r| r.text));

    let hits: Vec<&String> = texts.iter().filter(|t| banned(t)).collect();
    assert!(hits.is_empty(), "banned words in: {hits:#?}");
    let missing: Vec<ReasonCode> = ReasonCode::ALL
        .into_iter()
        .filter(|c| !seen.contains(c))
        .collect();
    assert!(
        missing.is_empty(),
        "never produced, so never scanned: {missing:?}"
    );
}
