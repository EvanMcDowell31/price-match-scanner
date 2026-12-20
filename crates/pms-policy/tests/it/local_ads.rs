//! T24F item 1: a local store's ad is resolved against the stores the words
//! cover (`local_ads.stores`), and the terms every competitor gets reach it.
//! One test per retailer whose row has `localCompetitorAds: true`.

use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use pms_core::{
    Cents, Channel, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product, ProofForm,
    RetailerId, Seller, SourceId,
};
use pms_policy::{Ctx, LocalStores, Outcome, ReasonCode, Verdict, evaluate, table};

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

fn tv() -> Product {
    item("Electronics > TVs")
}

fn blender() -> Product {
    item("Home & Kitchen > Small Appliances > Blenders")
}

/// `competitor`'s local ad: sold by it, in stock, $179.99, seen 12 minutes
/// before noon today, the same model number.
fn ad(competitor: &str) -> Offer {
    Offer {
        competitor: id(competitor),
        merchant_name: None,
        seller: Seller::FirstParty,
        price: Cents(17_999),
        shipping: Some(Cents::ZERO),
        in_stock: InStock::Yes,
        channel: OfferChannel::LocalAd,
        url: None,
        observed_at: noon(TODAY) - SignedDuration::from_mins(12),
        model: Some("AC-100".into()),
        identity: IdentityBasis::ExactModel,
        deal_flags: Vec::new(),
        source: SourceId::Typed,
    }
}

/// The same ad, out of stock.
fn out_of_stock(competitor: &str) -> Offer {
    let mut o = ad(competitor);
    o.in_stock = InStock::No;
    o
}

/// In store at noon today with the printed ad, shelf $199.99.
fn store() -> Ctx {
    let mut c = Ctx::new(TODAY, noon(TODAY), Channel::InStore);
    c.proof = ProofForm::PrintedAd;
    c.shelf_price = Some(Cents(19_999));
    c
}

fn online() -> Ctx {
    let mut c = store();
    c.channel = Channel::Online;
    c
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

/// Every row with `localCompetitorAds: true` says whose ads, and only those.
#[test]
fn every_local_ad_row_says_whose() {
    let typed = [
        ("academy-sports-outdoors", LocalStores::Any),
        ("advance-auto-parts", LocalStores::Unnamed),
        ("bass-pro-shops-cabelas", LocalStores::Any),
        ("best-buy", LocalStores::Listed),
        ("bjs", LocalStores::Listed),
        ("fred-meyer", LocalStores::Any),
        ("home-depot", LocalStores::Unnamed),
        ("jcpenney", LocalStores::Listed),
        ("kohls", LocalStores::Any),
        ("lowes", LocalStores::Any),
        ("micro-center", LocalStores::Listed),
        ("office-depot", LocalStores::Listed),
        ("oreilly-auto-parts", LocalStores::Unnamed),
        ("petsmart", LocalStores::Unnamed),
        ("staples", LocalStores::Listed),
    ];
    for p in table().policies() {
        let want = typed
            .iter()
            .find(|(store, _)| *store == p.id.as_str())
            .map(|(_, stores)| *stores);
        assert_eq!(p.local_ad_stores, want, "{}", p.id);
        assert_eq!(
            p.local_ads.known() == Some(true),
            want.is_some(),
            "{}",
            p.id
        );
    }
}

/// "key online and local competitors ("Qualified Competitors")": Newegg's
/// local ad was a Will; it isn't on the list.
#[test]
fn bestbuy_local_ads_only_from_qualified_competitors() {
    let v = eval("best-buy", &tv(), &ad("newegg"), &store());
    expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
    let v = eval("best-buy", &tv(), &ad("target"), &store());
    expect(&v, Outcome::WillMatch, &[]);
    assert!(!v.has(LocalAreaRequired));
    // The terms every Qualified Competitor gets: in stock.
    let v = eval("best-buy", &tv(), &out_of_stock("target"), &store());
    expect(&v, Outcome::WontMatch, &[OutOfStock]);
}

/// "TV price for Eligible TVs sold by Eligible Competitors": Kohl's local ad
/// for a blender was a Will.
#[test]
fn bjs_local_ads_only_eligible_competitors_tvs() {
    let v = eval("bjs", &blender(), &ad("kohls"), &store());
    expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
    let v = eval("bjs", &blender(), &ad("target"), &store());
    expect(&v, Outcome::WontMatch, &[CategoryNotCovered]);
    expect(
        &eval("bjs", &tv(), &ad("target"), &store()),
        Outcome::WillMatch,
        &[],
    );
}

/// "Kohl's stores may match a competitor's in-store price": any store's
/// printed local ad, in store only.
#[test]
fn kohls_any_competitors_printed_ad_in_store() {
    let v = eval("kohls", &blender(), &ad("bed-bath-and-beyond"), &store());
    expect(&v, Outcome::WillMatch, &[LocalAreaRequired]);
    let v = eval("kohls", &blender(), &ad("jcpenney"), &online());
    expect(&v, Outcome::WontMatch, &[ChannelNotAccepted]);
}

/// "any retailer’s in-store and online prices": a local ad goes through the
/// list's `any` rule, with the terms every competitor gets.
#[test]
fn jcpenney_any_retailers_ad_on_its_terms() {
    let v = eval("jcpenney", &blender(), &ad("kohls"), &store());
    expect(&v, Outcome::WillMatch, &[]);
    assert!(!v.has(LocalAreaRequired));
    let v = eval("jcpenney", &blender(), &out_of_stock("kohls"), &store());
    expect(&v, Outcome::WontMatch, &[OutOfStock]);
}

/// "an In-Store Qualifying Competitor": Kohl's out-of-stock ad was a Will;
/// a listed store's ad must be in stock; a competitor matched on Staples.com
/// only never counts as a local ad.
#[test]
fn staples_local_ads_only_from_in_store_qualifying_competitors() {
    let v = eval("staples", &blender(), &out_of_stock("kohls"), &store());
    expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
    let v = eval(
        "staples",
        &blender(),
        &out_of_stock("office-depot"),
        &store(),
    );
    expect(&v, Outcome::WontMatch, &[OutOfStock]);
    let v = eval("staples", &blender(), &ad("grainger"), &store());
    expect(&v, Outcome::WontMatch, &[ChannelNotAccepted]);
    let v = eval("staples", &blender(), &ad("fedex-office"), &store());
    expect(&v, Outcome::WillMatch, &[]);
}

/// "one of the Competitors", unnamed: Amazon's ad was a Will.
#[test]
fn officedepot_local_ad_is_a_check() {
    let v = eval("office-depot", &blender(), &ad("amazon"), &store());
    expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
}

/// "most major retailers", unnamed: Amazon's ad in store was a Will.
#[test]
fn microcenter_local_ad_is_a_check() {
    let mut c = store();
    c.proof = ProofForm::Printout;
    let v = eval("micro-center", &tv(), &ad("amazon"), &c);
    expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
}

/// "a variety of local retailers": a listed competitor's ad counts on its
/// rule; another store's is a check; the excluded clubs never count.
#[test]
fn homedepot_some_local_retailers() {
    let v = eval("home-depot", &blender(), &ad("menards"), &store());
    expect(&v, Outcome::WillMatch, &[LocalAreaRequired]);
    let v = eval("home-depot", &blender(), &ad("ace-hardware"), &store());
    expect(
        &v,
        Outcome::CheckFirst,
        &[LocalAreaRequired, CompetitorListUnpublished],
    );
    let v = eval(
        "home-depot",
        &blender(),
        &out_of_stock("ace-hardware"),
        &store(),
    );
    expect(&v, Outcome::WontMatch, &[OutOfStock]);
    let v = eval("home-depot", &blender(), &ad("costco"), &store());
    expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
}

/// "from another local retailer", on the terms every competitor gets.
#[test]
fn lowes_any_local_retailer_on_its_terms() {
    let v = eval("lowes", &blender(), &ad("ace-hardware"), &store());
    expect(&v, Outcome::WillMatch, &[LocalAreaRequired]);
    let v = eval("lowes", &blender(), &out_of_stock("ace-hardware"), &store());
    expect(&v, Outcome::WontMatch, &[OutOfStock]);
}

/// "within 100 miles of your local Bass Pro Shops or Cabela's store": the
/// app can't tell, so never a Will, listed store or not.
#[test]
fn basspro_local_ads_within_100_miles_are_a_check() {
    let store_id = "bass-pro-shops-cabelas";
    for competitor in ["academy-sports-outdoors", "big-5"] {
        let v = eval(store_id, &blender(), &ad(competitor), &store());
        expect(
            &v,
            Outcome::CheckFirst,
            &[LocalAreaRequired, DistanceUnconfirmed],
        );
    }
    let v = eval(store_id, &blender(), &ad("costco"), &store());
    expect(&v, Outcome::WontMatch, &[NotOnCompetitorList]);
}

/// "local competitor store within 20 miles": a check; the department rule
/// reaches local ads, so food is refused.
#[test]
fn fredmeyer_local_ads_within_20_miles_and_departments() {
    let v = eval("fred-meyer", &blender(), &ad("ace-hardware"), &store());
    expect(&v, Outcome::CheckFirst, &[DistanceUnconfirmed]);
    let cereal = item("Grocery > Breakfast Cereals");
    let v = eval("fred-meyer", &cereal, &ad("ace-hardware"), &store());
    expect(&v, Outcome::WontMatch, &[CategoryNotCovered]);
}

/// Competitors are kinds of store ("pet specialty, grocery, pharmacy or
/// big-box retail", never "closeout or discount outlets"): a check, on the
/// terms every competitor gets.
#[test]
fn petsmart_local_ads_are_a_check() {
    let v = eval(
        "petsmart",
        &item("Pet Supplies > Dog Food"),
        &ad("petco"),
        &store(),
    );
    expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
    let v = eval(
        "petsmart",
        &item("Pet Supplies > Dog Food"),
        &out_of_stock("petco"),
        &store(),
    );
    expect(&v, Outcome::WontMatch, &[OutOfStock]);
}

/// "most of its direct competitors": a check; "nearby brick-and-mortar
/// competitors": a check.
#[test]
fn auto_parts_local_ads_are_a_check() {
    let battery = item("Automotive > Batteries");
    for store_id in ["advance-auto-parts", "oreilly-auto-parts"] {
        let v = eval(store_id, &battery, &ad("autozone"), &store());
        expect(&v, Outcome::CheckFirst, &[CompetitorListUnpublished]);
    }
}
