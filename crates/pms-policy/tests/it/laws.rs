//! The engine's two laws (docs/PLAN.md 4.3): the verdict is the same for any
//! order of reasons, and lowering the offer's price never turns Will match
//! into Won't match. 256 cases unless `PROPTEST_CASES` is set.

use jiff::civil::{Date, date};
use jiff::{SignedDuration, Span, Timestamp};
use pms_core::{
    Cents, Channel, DealKind, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product,
    ProofForm, Seller, SourceId,
};
use pms_policy::{Ctx, Outcome, Reason, ReasonCode, Verdict, evaluate, table};
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::select;

fn config() -> ProptestConfig {
    if std::env::var_os("PROPTEST_CASES").is_some() {
        ProptestConfig::default()
    } else {
        ProptestConfig::with_cases(256)
    }
}

const FIRST_DAY: Date = date(2026, 10, 1);

/// One offer at one store, everything but the price.
#[derive(Clone, Debug)]
struct Scene {
    store: usize,
    competitor: usize,
    seller: Seller,
    in_stock: InStock,
    channel: OfferChannel,
    identity: IdentityBasis,
    model: Option<&'static str>,
    deals: Vec<DealKind>,
    shipping: Option<i64>,
    age_mins: i64,
    open_prices: bool,
    side: Channel,
    proof: ProofForm,
    shelf: Option<i64>,
    day: i64,
    tier: bool,
}

impl Scene {
    fn evaluate(&self, price: Cents) -> Verdict {
        let t = table();
        let policy = &t.policies()[self.store];
        let today = FIRST_DAY.checked_add(Span::new().days(self.day)).unwrap();
        let now: Timestamp = format!("{today}T12:00:00Z").parse().unwrap();
        let offer = Offer {
            competitor: t.retailers()[self.competitor].id.clone(),
            merchant_name: Some("Samsung".into()),
            seller: self.seller,
            price,
            shipping: self.shipping.map(Cents),
            in_stock: self.in_stock,
            channel: self.channel,
            url: None,
            observed_at: now - SignedDuration::from_mins(self.age_mins),
            model: self.model.map(Into::into),
            identity: self.identity,
            deal_flags: self.deals.clone(),
            source: if self.open_prices {
                SourceId::OpenPrices
            } else {
                SourceId::Typed
            },
        };
        let mut product = Product::bare(Gtin14::parse("00012345678905").unwrap());
        product.brand = Some("Samsung".into());
        product.model = Some("UN65DU7200".into());
        product.category = Some("Electronics > TVs".into());
        let ctx = Ctx {
            today,
            now,
            channel: self.side,
            proof: self.proof,
            member_tier: self
                .tier
                .then(|| policy.member_tiers.first().map(|t| t.name.clone()))
                .flatten(),
            shelf_price: self.shelf.map(Cents),
            utc_offset_mins: 0,
        };
        evaluate(t, &policy.id, &offer, &product, &ctx)
    }
}

fn scene() -> impl Strategy<Value = Scene> {
    let t = table();
    let offer = (
        0..t.policies().len(),
        0..t.retailers().len(),
        select(vec![
            Seller::FirstParty,
            Seller::Marketplace,
            Seller::Unknown,
        ]),
        select(vec![InStock::Yes, InStock::No, InStock::Unknown]),
        select(vec![OfferChannel::Online, OfferChannel::LocalAd]),
        select(vec![
            IdentityBasis::ExactGtin,
            IdentityBasis::ExactModel,
            IdentityBasis::UserAsserted,
            IdentityBasis::Fuzzy,
        ]),
        select(vec![
            None,
            Some("UN65DU7200"),
            Some("UN65DU7200FXZA"),
            Some("UN65DU720D"),
        ]),
    );
    let more = (
        vec(
            select(vec![
                DealKind::Clearance,
                DealKind::OpenBox,
                DealKind::Coupon,
                DealKind::Rebate,
                DealKind::Rollback,
                DealKind::MemberPrice,
            ]),
            0..3,
        ),
        proptest::option::of(0i64..5_000),
        0i64..(5 * 24 * 60),
        any::<bool>(),
    );
    let shopper = (
        select(vec![Channel::InStore, Channel::Online]),
        select(vec![
            ProofForm::LivePage,
            ProofForm::Screenshot,
            ProofForm::PrintedAd,
            ProofForm::Photo,
        ]),
        proptest::option::of(1i64..5_000_000),
        0i64..400,
        any::<bool>(),
    );
    (offer, more, shopper).prop_map(
        |(
            (store, competitor, seller, in_stock, channel, identity, model),
            (deals, shipping, age_mins, open_prices),
            (side, proof, shelf, day, tier),
        )| Scene {
            store,
            competitor,
            seller,
            in_stock,
            channel,
            identity,
            model,
            deals,
            shipping,
            age_mins,
            open_prices,
            side,
            proof,
            shelf,
            day,
            tier,
        },
    )
}

proptest! {
    #![proptest_config(config())]

    /// Any order of the same reasons gives the same outcome, for reasons the
    /// engine gave and for any mix of codes.
    #[test]
    fn the_verdict_ignores_the_order_of_reasons(
        s in scene(),
        price in 0i64..5_000_000,
        order in Just((0..64).collect::<Vec<usize>>()).prop_shuffle(),
        codes in vec(select(ReasonCode::ALL.to_vec()), 0..24),
        codes_order in Just((0..24).collect::<Vec<usize>>()).prop_shuffle(),
    ) {
        let v = s.evaluate(Cents(price));
        prop_assert_eq!(v.outcome, Outcome::from_reasons(&v.reasons));
        let shuffled: Vec<Reason> = order
            .iter()
            .filter_map(|&i| v.reasons.get(i).cloned())
            .collect();
        prop_assert_eq!(shuffled.len(), v.reasons.len());
        prop_assert_eq!(Outcome::from_reasons(&shuffled), v.outcome);

        let made: Vec<Reason> = codes.iter().map(|&c| Reason::new(c, format!("{c:?}"))).collect();
        let remade: Vec<Reason> = codes_order
            .iter()
            .filter_map(|&i| made.get(i).cloned())
            .collect();
        prop_assert_eq!(Outcome::from_reasons(&remade), Outcome::from_reasons(&made));
    }

    /// A lower price never makes the verdict worse, so never turns Will
    /// match into Won't match.
    #[test]
    fn a_lower_price_never_turns_will_into_wont(
        s in scene(),
        high in 0i64..5_000_000,
        cut in 0i64..5_000_000,
    ) {
        let low = high - cut.min(high);
        let at_high = s.evaluate(Cents(high));
        let at_low = s.evaluate(Cents(low));
        prop_assert!(
            !(at_high.outcome == Outcome::WillMatch && at_low.outcome == Outcome::WontMatch),
            "{:#?} became {:#?}", at_high, at_low
        );
        prop_assert!(at_low.outcome <= at_high.outcome, "{:#?} became {:#?}", at_high, at_low);
    }
}
