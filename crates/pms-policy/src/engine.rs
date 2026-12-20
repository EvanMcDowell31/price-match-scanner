//! The policy engine (docs/PLAN.md 4 and 4.1): one offer, one store's
//! compiled policy and the shopper's context give a [`Verdict`], an
//! [`Outcome`] plus the [`Reason`]s behind it in rule order.
//!
//! No clock is read here: `today` and `now` come in [`Ctx`]. The reasons'
//! text is composed here, in plain English, and never says "lowest" or
//! "guaranteed" (FTC 16 CFR 233). The policy's quote and URL are never put
//! into it: the card shows them verbatim on their own. The only verbatim
//! research text in reasons is the Info lines of rule 17.

mod category;
mod reason;
mod text;

use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use pms_core::model::{self, ModelMatch, ModelNumber};
use pms_core::{
    Cents, Channel, DealKind, IdentityBasis, InStock, Offer, OfferChannel, Product, ProofForm,
    RetailerId, Seller, SourceId, looks_like_upc,
};
use serde::{Deserialize, Serialize};

use crate::policy::{
    Blackout, CompetitorRule, Identity, LocalStores, MembershipPrice, Policy, ProofSet,
    ProofStance, SellerRule, Shipping, Status, StockRule, Target, Tri,
};
use crate::registry::normalize_name;
use crate::table::{SearchLink, SearchQuery, Table};

pub use category::Category;
pub use reason::{Outcome, Reason, ReasonCode, STORE_DECIDES, Severity};

/// An offer seen at most this long ago is current (rule 13): 6 hours.
pub const FRESH_SECS: i64 = 6 * 60 * 60;

/// A policy checked more than this many days before today may be out of date
/// (rule 16, docs/PLAN.md 3.6).
pub const STALE_DAYS: i32 = 90;

/// Every form of proof, in [`ProofForm`]'s order.
const PROOF_FORMS: [ProofForm; 6] = [
    ProofForm::LivePage,
    ProofForm::Screenshot,
    ProofForm::PrintedAd,
    ProofForm::DigitalAd,
    ProofForm::Printout,
    ProofForm::Photo,
];

/// What the engine needs besides the offer and the product.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ctx {
    /// The shopper's local date. Blackouts and the policy's age count from it.
    pub today: Date,
    /// The current instant. The offer's age counts from it.
    pub now: Timestamp,
    /// The side of the store the shopper is buying on.
    pub channel: Channel,
    /// What the shopper will show the cashier.
    pub proof: ProofForm,
    /// The shopper's member tier at this store, by the policy's name for it.
    pub member_tier: Option<String>,
    /// The store's price for the item, when the shopper gave it.
    pub shelf_price: Option<Cents>,
    /// The shopper's offset from UTC in minutes (UTC−5 is −300). It puts the
    /// offer's sighting on a local day, for blackouts (rule 11).
    #[serde(default)]
    pub utc_offset_mins: i32,
}

impl Ctx {
    /// The live page as proof, no member tier, no shelf price, UTC.
    pub fn new(today: Date, now: Timestamp, channel: Channel) -> Ctx {
        Ctx {
            today,
            now,
            channel,
            proof: ProofForm::LivePage,
            member_tier: None,
            shelf_price: None,
            utc_offset_mins: 0,
        }
    }

    /// The shopper's local day at `instant`.
    pub fn local_date(&self, instant: Timestamp) -> Date {
        let offset = jiff::tz::Offset::from_seconds(self.utc_offset_mins.saturating_mul(60))
            .unwrap_or(jiff::tz::Offset::UTC);
        offset.to_datetime(instant).date()
    }
}

/// Something the shopper can try instead.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Suggestion {
    /// The store may match its own website: look the item up there. The
    /// links open the store's own search; the app never loads them.
    CheckOwnSite {
        store: RetailerId,
        text: String,
        links: Vec<SearchLink>,
    },
}

/// What the engine concludes about one offer at one store.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    /// Always `Outcome::from_reasons(&reasons)`.
    pub outcome: Outcome,
    /// In rule order (docs/PLAN.md 4.1).
    pub reasons: Vec<Reason>,
    pub suggestions: Vec<Suggestion>,
    /// The price to ask for: the competitor's price, plus its shipping where
    /// the policy counts shipping, less any beat. `None` when the rules
    /// stopped before the price (rule 2, and rule 3's Won't match).
    pub ask: Option<Cents>,
    /// The shelf price less the ask, when the shelf price is known and the
    /// competitor's price is below it.
    pub saving: Option<Cents>,
}

impl Verdict {
    /// The first reason with this code.
    pub fn reason(&self, code: ReasonCode) -> Option<&Reason> {
        self.reasons.iter().find(|r| r.code == code)
    }

    /// True when some reason has this code.
    pub fn has(&self, code: ReasonCode) -> bool {
        self.reason(code).is_some()
    }
}

/// Runs rules 1 to 17 of docs/PLAN.md 4.1 for `offer` at the store `store`,
/// whose policy comes from `table`.
pub fn evaluate(
    table: &Table,
    store: &RetailerId,
    offer: &Offer,
    product: &Product,
    ctx: &Ctx,
) -> Verdict {
    let Some(policy) = table.policy(store) else {
        let name = table
            .retailer(store)
            .map_or(store.as_str(), |r| r.name.as_str());
        let reasons = vec![Reason::new(
            ReasonCode::NoPolicyFound,
            format!("No researched price match policy for {name}: ask at the register."),
        )];
        return Verdict {
            outcome: Outcome::from_reasons(&reasons),
            reasons,
            suggestions: Vec::new(),
            ask: None,
            saving: None,
        };
    };
    let mut run = Run {
        table,
        policy,
        offer,
        product,
        ctx,
        competitor: competitor_name(table, offer),
        reasons: Vec::new(),
        suggestions: Vec::new(),
        ask: None,
        saving: None,
    };
    if offer.competitor == policy.id {
        run.own_site();
    } else {
        run.competitor();
    }
    run.finish()
}

/// Thanksgiving in `year`: the fourth Thursday of November.
pub fn thanksgiving(year: i16) -> Option<Date> {
    Date::new(year, 11, 1)
        .ok()?
        .nth_weekday_of_month(4, Weekday::Thursday)
        .ok()
}

/// Days from `first` to `last`, both inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DateRange {
    pub first: Date,
    pub last: Date,
}

impl DateRange {
    pub fn contains(&self, date: Date) -> bool {
        self.first <= date && date <= self.last
    }
}

/// The days `blackout` covers in `year`. Thanksgiving week runs from the
/// Thursday before Thanksgiving to the Monday after (19 to 30 Nov 2026); fixed
/// dates apply as given, whatever the year.
pub fn blackout_dates(blackout: &Blackout, year: i16) -> Option<DateRange> {
    let days = |from: i64, to: i64| {
        let tg = thanksgiving(year)?;
        Some(DateRange {
            first: tg.checked_add(jiff::Span::new().days(from)).ok()?,
            last: tg.checked_add(jiff::Span::new().days(to)).ok()?,
        })
    };
    match *blackout {
        Blackout::ThanksgivingThuBeforeToMonAfter => days(-7, 4),
        Blackout::BlackFriday => days(1, 1),
        Blackout::CyberMonday => days(4, 4),
        Blackout::Dates { from, to } => Some(DateRange {
            first: from,
            last: to,
        }),
    }
}

/// The competitor as the card names it: the registry's name, else the
/// merchant as the source gave it, else the id.
fn competitor_name(table: &Table, offer: &Offer) -> String {
    if let Some(r) = table.retailer(&offer.competitor) {
        return r.name.clone();
    }
    offer
        .merchant_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(offer.competitor.as_str())
        .to_owned()
}

/// How the policy's competitor list covers the offer (rule 5).
#[derive(Clone, Copy)]
enum Cover<'a> {
    /// In `exclude_retailers`.
    Excluded,
    /// A local store's ad the words take (`local_ad_stores` any, or a listed
    /// store's under unnamed): the store's named rule, else the local-store
    /// rule.
    Local(&'a CompetitorRule),
    /// A local store's ad under `local_ad_stores = unnamed`, the store off
    /// the list: the local-store rule.
    LocalUnnamed(&'a CompetitorRule),
    /// Named, `any`, or `any_with_stores` with stores.
    Listed(&'a CompetitorRule),
    Unpublished(&'a CompetitorRule),
    CaseByCase(&'a CompetitorRule),
    BrandSite(&'a CompetitorRule),
    /// A local ad, and the policy doesn't say whether local ads count.
    LocalUnclear,
    /// Not covered. Holds the policy's first generic rule, whose store sides
    /// still say where the store matches anyone (Kohl's: online only).
    NotListed(Option<&'a CompetitorRule>),
}

impl<'a> Cover<'a> {
    /// The rule whose seller, stock, category and membership terms apply.
    fn rule(self) -> Option<&'a CompetitorRule> {
        match self {
            Cover::Local(r)
            | Cover::LocalUnnamed(r)
            | Cover::Listed(r)
            | Cover::Unpublished(r)
            | Cover::CaseByCase(r)
            | Cover::BrandSite(r) => Some(r),
            Cover::Excluded | Cover::LocalUnclear | Cover::NotListed(_) => None,
        }
    }

    /// The store sides that take this kind of competitor, if any rule says.
    fn channels(self) -> Option<&'a [Channel]> {
        match self {
            Cover::NotListed(generic) => generic.map(|r| r.channels.as_slice()),
            _ => self.rule().map(|r| r.channels.as_slice()),
        }
    }
}

/// One evaluation in progress.
struct Run<'a> {
    table: &'a Table,
    policy: &'a Policy,
    offer: &'a Offer,
    product: &'a Product,
    ctx: &'a Ctx,
    competitor: String,
    reasons: Vec<Reason>,
    suggestions: Vec<Suggestion>,
    ask: Option<Cents>,
    saving: Option<Cents>,
}

impl<'a> Run<'a> {
    fn finish(self) -> Verdict {
        Verdict {
            outcome: Outcome::from_reasons(&self.reasons),
            reasons: self.reasons,
            suggestions: self.suggestions,
            ask: self.ask,
            saving: self.saving,
        }
    }

    fn push(&mut self, code: ReasonCode, text: String) {
        self.reasons.push(Reason::new(code, text));
    }

    fn store(&self) -> &'a str {
        &self.policy.name
    }

    /// Rule 2: the offer is the store's own website.
    fn own_site(&mut self) {
        let p = self.policy;
        let store = self.store();
        let unclear = match p.matches_own_online {
            Tri::No => {
                self.push(
                    ReasonCode::OwnSiteNotMatched,
                    format!("{store} doesn't match the prices on its own website."),
                );
                self.policy_age();
                return;
            }
            Tri::Unknown => {
                self.push(
                    ReasonCode::OwnSiteUnclear,
                    format!(
                        "The policy doesn't say whether {store} matches its own website's prices: ask at the register."
                    ),
                );
                self.no_policy_found();
                true
            }
            Tri::Yes => false,
        };
        if self.store_side(unclear) && !p.own_site.channels.contains(&self.ctx.channel) {
            let on = text::on_channel(self.ctx.channel);
            self.push(
                ReasonCode::ChannelNotAccepted,
                format!("{store} doesn't match its own website's prices {on}."),
            );
        }
        self.seller(p.own_site.seller);
        self.stock(p.own_site.stock);
        let mut excluded = p.exclude_deals.clone();
        excluded.extend(p.own_site.exclude_deals.iter().copied());
        self.deals(&excluded, false);
        self.identity();
        self.freshness();
        self.proof(p.own_site.proof_override.as_ref(), unclear);
        self.price(false);
        self.policy_age();
        self.info(None);
    }

    /// Rules 1 and 3 to 17: a competitor's offer.
    fn competitor(&mut self) {
        let p = self.policy;
        let store = self.store();
        let side = self.ctx.channel;
        if p.matches_competitors == Tri::No && self.refused_on(side) {
            self.push(
                ReasonCode::StoreDoesNotMatchCompetitors,
                format!("{store} doesn't match other stores' prices."),
            );
            if p.matches_own_online != Tri::No {
                self.suggest_own_site();
            }
            self.policy_age();
            return;
        }
        let unclear = p.matches_competitors != Tri::Yes;
        match p.matches_competitors {
            Tri::Unknown => {
                self.push(
                    ReasonCode::PolicyUnclear,
                    format!(
                        "The policy doesn't say whether {store} matches other stores' prices: ask at the register."
                    ),
                );
                self.no_policy_found();
            }
            // Rule 3 on a side the refusal doesn't reach: the row leaves it
            // open (Hobby Lobby's refusal is in its website's terms).
            Tri::No => {
                let on = text::on_channel(side);
                let other = match side {
                    Channel::InStore => Channel::Online,
                    Channel::Online => Channel::InStore,
                };
                let text = if self.refused_on(other) {
                    let there = text::on_channel(other);
                    format!(
                        "{store} doesn't match other stores' prices {there}, and the policy doesn't say whether it does {on}: ask at the register."
                    )
                } else {
                    format!(
                        "The policy doesn't say whether {store} matches other stores' prices {on}: ask at the register."
                    )
                };
                self.push(ReasonCode::ChannelUnconfirmed, text);
                if p.matches_own_online != Tri::No {
                    self.suggest_own_site();
                }
            }
            Tri::Yes => {}
        }
        let side_ok = self.store_side(unclear);
        let cover = self.cover();
        if side_ok {
            self.competitor_side(cover);
        }
        if !unclear {
            self.scope(cover);
        }
        let rule = cover.rule();
        if let Some(rule) = rule {
            self.seller(rule.seller);
            self.stock(rule.stock);
            self.category(rule);
        }
        if self.offer.deal_flags.contains(&DealKind::MemberPrice) {
            self.membership(rule.map_or(MembershipPrice::Unstated, |r| r.membership_price));
        }
        self.deals(&p.exclude_deals, true);
        self.blackouts();
        self.identity();
        self.freshness();
        let local_proof = p.local_ad_proof.as_ref().filter(|_| self.local_ad());
        let proof_override = over(rule.and_then(|r| r.proof_override.as_ref()), local_proof);
        self.proof(proof_override.as_ref(), unclear);
        self.price(true);
        self.policy_age();
        self.info(rule);
    }

    /// Rule 3: under `matches_competitors = no`, whether the refusal reaches
    /// `side`: the row's side field is known, or the overlay types the words
    /// as covering it.
    fn refused_on(&self, side: Channel) -> bool {
        let p = self.policy;
        let field = match side {
            Channel::InStore => p.in_store,
            Channel::Online => p.online,
        };
        field != Tri::Unknown || p.refuses_competitors.contains(&side)
    }

    /// Rule 1's addition: neither a quote nor a policy page was found.
    fn no_policy_found(&mut self) {
        let p = self.policy;
        if p.quote.is_none() && p.policy_url.is_none() {
            let store = self.store();
            self.push(
                ReasonCode::NoPolicyFound,
                format!("No published price match policy was found for {store}."),
            );
        }
    }

    /// Rule 3's suggestion: the store's own search.
    fn suggest_own_site(&mut self) {
        let p = self.policy;
        let store = self.store();
        let text = if p.matches_own_online == Tri::Yes {
            format!("{store} matches its own website's prices: look this item up there.")
        } else {
            format!("{store} may match its own website's prices: look this item up there.")
        };
        let gtin = &self.product.gtin14;
        let query = SearchQuery {
            text: self
                .product
                .model
                .as_deref()
                .or(self.product.name.as_deref()),
            upc: gtin.gtin12().or_else(|| gtin.gtin13()),
        };
        let links = self.table.search_links(&p.id, &query);
        self.suggestions.push(Suggestion::CheckOwnSite {
            store: p.id.clone(),
            text,
            links,
        });
    }

    /// Rule 4, the store's side: `in_store` or `online`. False when it blocked.
    fn store_side(&mut self, quiet: bool) -> bool {
        let p = self.policy;
        let store = self.store();
        let side = match self.ctx.channel {
            Channel::InStore => p.in_store,
            Channel::Online => p.online,
        };
        let on = text::on_channel(self.ctx.channel);
        match side {
            Tri::No => {
                self.push(
                    ReasonCode::ChannelNotAccepted,
                    format!("{store} doesn't price match {on}."),
                );
                false
            }
            Tri::Unknown if !quiet => {
                self.push(
                    ReasonCode::ChannelUnconfirmed,
                    format!("The policy doesn't say whether {store} price matches {on}."),
                );
                true
            }
            Tri::Unknown | Tri::Yes => true,
        }
    }

    /// Rule 4, the competitor's side: the store sides its rule names, and
    /// for a local ad the sides that take local ads.
    fn competitor_side(&mut self, cover: Cover<'a>) {
        let Some(channels) = cover.channels() else {
            return;
        };
        let side = self.ctx.channel;
        if channels.contains(&side)
            && (!self.local_ad() || self.policy.local_ad_channels.contains(&side))
        {
            return;
        }
        let store = self.store();
        let what = text::offer_kind(self.offer.channel);
        let on = text::on_channel(self.ctx.channel);
        let text = format!(
            "{store} doesn't match {what} from {} {on}.",
            self.competitor
        );
        self.push(ReasonCode::ChannelNotAccepted, text);
    }

    /// A local store's ad at a store whose research says local ads qualify.
    fn local_ad(&self) -> bool {
        self.offer.channel == OfferChannel::LocalAd && self.policy.local_ads == Tri::Yes
    }

    /// Rule 5's classification. A local ad goes by `local_ad_stores`: under
    /// `listed` it is resolved like the store's online price.
    fn cover(&self) -> Cover<'a> {
        let p = self.policy;
        let offer = self.offer;
        if p.exclude_retailers.contains(&offer.competitor) {
            return Cover::Excluded;
        }
        let named = p.competitor(&Target::Named(offer.competitor.clone()));
        let local_ad = offer.channel == OfferChannel::LocalAd;
        if self.local_ad() {
            let local = p.local_store_rule.as_ref();
            match (p.local_ad_stores, named) {
                (Some(LocalStores::Listed), _) => {}
                (Some(LocalStores::Any | LocalStores::Unnamed), Some(rule)) => {
                    return Cover::Local(rule);
                }
                (Some(LocalStores::Any), None) => {
                    return local.map_or(Cover::LocalUnclear, Cover::Local);
                }
                (Some(LocalStores::Unnamed), None) => {
                    return local.map_or(Cover::LocalUnclear, Cover::LocalUnnamed);
                }
                (None, _) => return Cover::LocalUnclear,
            }
        }
        if let Some(rule) = named {
            return Cover::Listed(rule);
        }
        for rule in p.competitors.iter().filter(|c| c.target.is_generic()) {
            match rule.target {
                Target::Any => return Cover::Listed(rule),
                Target::AnyWithStores => {
                    if self
                        .table
                        .retailer(&offer.competitor)
                        .is_some_and(|r| r.has_stores && !r.wholesale_club)
                    {
                        return Cover::Listed(rule);
                    }
                }
                Target::Unnamed => return Cover::Unpublished(rule),
                Target::CaseByCase => return Cover::CaseByCase(rule),
                Target::ManufacturerDirect => {
                    if self.brand_site() {
                        return Cover::BrandSite(rule);
                    }
                }
                Target::Named(_) => {}
            }
        }
        if local_ad && p.local_ads == Tri::Unknown {
            return Cover::LocalUnclear;
        }
        Cover::NotListed(p.competitors.iter().find(|c| c.target.is_generic()))
    }

    /// The merchant, normalised, is the product's brand ("YETI" on yeti.com).
    fn brand_site(&self) -> bool {
        let (Some(merchant), Some(brand)) = (&self.offer.merchant_name, &self.product.brand) else {
            return false;
        };
        let brand = normalize_name(brand);
        !brand.is_empty() && normalize_name(merchant) == brand
    }

    /// Rule 5's reasons, then the local-ad distance a covered ad must be
    /// within.
    fn scope(&mut self, cover: Cover<'a>) {
        self.cover_reason(cover);
        if let Some(miles) = self.policy.local_ad_miles
            && self.local_ad()
            && cover.rule().is_some()
        {
            let store = self.store();
            let competitor = &self.competitor;
            self.push(
                ReasonCode::DistanceUnconfirmed,
                format!(
                    "{store} matches a local ad only from a store within {miles} miles of its own: make sure this {competitor} store is that close."
                ),
            );
        }
    }

    fn cover_reason(&mut self, cover: Cover<'a>) {
        let store = self.store();
        let competitor = &self.competitor;
        let (code, text) = match cover {
            Cover::Listed(_) => return,
            Cover::Excluded => (
                ReasonCode::NotOnCompetitorList,
                format!("{store} never matches {competitor}."),
            ),
            Cover::NotListed(_) => (
                ReasonCode::NotOnCompetitorList,
                format!("{competitor} isn't on the list of stores {store} matches."),
            ),
            Cover::Local(_) => (
                ReasonCode::LocalAreaRequired,
                "The ad must be from a store in the local area.".to_owned(),
            ),
            Cover::LocalUnnamed(_) => {
                let text = format!(
                    "{store} matches some local stores' ads but doesn't say which: ask whether {competitor}'s counts."
                );
                self.push(
                    ReasonCode::LocalAreaRequired,
                    "The ad must be from a store in the local area.".to_owned(),
                );
                (ReasonCode::CompetitorListUnpublished, text)
            }
            Cover::LocalUnclear => (
                ReasonCode::LocalAdsUnclear,
                format!("The policy doesn't say whether {store} matches local stores' ads."),
            ),
            Cover::Unpublished(_) => (
                ReasonCode::CompetitorListUnpublished,
                format!(
                    "{store} matches some competitors but doesn't publish which: ask whether {competitor} counts."
                ),
            ),
            Cover::CaseByCase(_) => (
                ReasonCode::CaseByCase,
                format!("{store} decides each price match case by case: ask at the register."),
            ),
            Cover::BrandSite(_) => (
                ReasonCode::BrandSiteUnconfirmed,
                format!(
                    "{store} matches some brands' own websites, listed on a page the app can't read: ask whether {competitor} counts."
                ),
            ),
        };
        self.push(code, text);
    }

    /// Rule 6.
    fn seller(&mut self, rule: SellerRule) {
        let store = self.store();
        let competitor = &self.competitor;
        let (code, text) = match (rule, self.offer.seller) {
            (SellerRule::Unstated, _) | (_, Seller::FirstParty) => return,
            (SellerRule::FirstPartyOnly, Seller::Marketplace) => (
                ReasonCode::MarketplaceSeller,
                format!(
                    "This price is from a marketplace seller, and {store} matches only items sold by {competitor} itself."
                ),
            ),
            (SellerRule::NoMarketplace, Seller::Marketplace) => (
                ReasonCode::MarketplaceSeller,
                format!(
                    "This price is from a marketplace seller, and {store} doesn't match marketplace sellers."
                ),
            ),
            (SellerRule::FirstPartyOnly, Seller::Unknown) => (
                ReasonCode::SellerUnconfirmed,
                format!(
                    "Make sure the item is sold by {competitor} itself: {store} doesn't match marketplace sellers."
                ),
            ),
            (SellerRule::NoMarketplace, Seller::Unknown) => (
                ReasonCode::SellerUnconfirmed,
                format!(
                    "Make sure the item isn't from a marketplace seller: {store} doesn't match them."
                ),
            ),
        };
        self.push(code, text);
    }

    /// Rule 7.
    fn stock(&mut self, rule: StockRule) {
        if rule != StockRule::Required {
            return;
        }
        let store = self.store();
        let competitor = &self.competitor;
        let (code, text) = match self.offer.in_stock {
            InStock::Yes => return,
            InStock::No => (
                ReasonCode::OutOfStock,
                format!(
                    "{competitor} shows the item out of stock, and {store} matches only items in stock."
                ),
            ),
            InStock::Unknown => (
                ReasonCode::StockUnconfirmed,
                format!(
                    "Make sure {competitor} has the item in stock: {store} matches only items in stock."
                ),
            ),
        };
        self.push(code, text);
    }

    /// Rule 8. Blocks only when the product's category text puts it in a
    /// class apart from every class the rule names; when the text names no
    /// class, a broader one, or the rule names one outside the vocabulary,
    /// it asks for a check.
    fn category(&mut self, rule: &CompetitorRule) {
        if rule.categories.is_empty() {
            return;
        }
        let wanted: Vec<Option<Category>> =
            rule.categories.iter().map(|c| category::named(c)).collect();
        let class = self
            .product
            .category
            .as_deref()
            .and_then(Category::classify);
        if let Some(class) = class
            && wanted.iter().flatten().any(|w| class.within(*w))
        {
            return;
        }
        let store = self.store();
        let competitor = &self.competitor;
        let labels: Vec<&str> = rule
            .categories
            .iter()
            .zip(&wanted)
            .map(|(raw, w)| w.map_or(raw.trim(), |c| c.label()))
            .collect();
        let only = text::join_or(&labels);
        let apart = |class: Category| {
            wanted
                .iter()
                .all(|w| w.is_some_and(|w| !w.within(class) && !class.within(w)))
        };
        let (code, text) = match class {
            Some(class) if apart(class) => (
                ReasonCode::CategoryNotCovered,
                format!(
                    "{store} matches {competitor} only for {only}, and this item is listed under {}.",
                    class.label()
                ),
            ),
            _ => (
                ReasonCode::CategoryUnconfirmed,
                format!(
                    "{store} matches {competitor} only for {only}: make sure this item counts."
                ),
            ),
        };
        self.push(code, text);
    }

    /// Rule 9, for an offer flagged as a member price.
    fn membership(&mut self, stance: MembershipPrice) {
        let store = self.store();
        let competitor = &self.competitor;
        let live_in_store =
            self.ctx.channel == Channel::InStore && self.ctx.proof == ProofForm::LivePage;
        let (code, text) = match stance {
            MembershipPrice::Accepted => return,
            MembershipPrice::LiveInStoreOnly if live_in_store => (
                ReasonCode::MemberPriceLiveInStore,
                format!(
                    "Show the member price live on the {competitor} site or app: {store} doesn't take a screenshot of it."
                ),
            ),
            MembershipPrice::LiveInStoreOnly => (
                ReasonCode::MemberPriceNeedsLiveProof,
                format!(
                    "{store} matches a member price from {competitor} only in store, shown live on its site or app, not as a screenshot."
                ),
            ),
            MembershipPrice::Unstated
                if !self.policy.exclude_deals.contains(&DealKind::MemberPrice) =>
            {
                (
                    ReasonCode::MemberPriceUnstated,
                    format!(
                        "The policy doesn't say whether {store} matches member or club prices."
                    ),
                )
            }
            MembershipPrice::Excluded | MembershipPrice::Unstated => (
                ReasonCode::MemberPriceExcluded,
                format!("{store} doesn't match member or club prices."),
            ),
        };
        self.push(code, text);
    }

    /// Rule 10. A flag the offer doesn't set never blocks; one the policy
    /// doesn't mention asks for a check. Member prices go through rule 9 for
    /// competitors (`skip_member`).
    fn deals(&mut self, excluded: &[DealKind], skip_member: bool) {
        let mut flags = self.offer.deal_flags.clone();
        flags.sort_unstable();
        flags.dedup();
        let store = self.store();
        for kind in flags {
            if skip_member && kind == DealKind::MemberPrice {
                continue;
            }
            let word = text::deal(kind);
            if excluded.contains(&kind) {
                self.push(
                    ReasonCode::DealExcluded,
                    format!("{store} doesn't match {word} prices."),
                );
            } else {
                self.push(
                    ReasonCode::DealUnstated,
                    format!("The policy doesn't say whether {store} matches {word} prices."),
                );
            }
        }
    }

    /// Rule 11: an offer seen on a blackout day, or a match asked for on one
    /// (Best Buy doesn't match at all in Thanksgiving week). One reason at
    /// most.
    fn blackouts(&mut self) {
        let today = self.ctx.today;
        let seen = self.ctx.local_date(self.offer.observed_at);
        let store = self.store();
        let policy = self.policy;
        for blackout in &policy.blackouts {
            let inside =
                |day: Date| blackout_dates(blackout, day.year()).filter(|r| r.contains(day));
            let (range, lead) = if let Some(range) = inside(today) {
                (range, String::new())
            } else if let Some(range) = inside(seen) {
                (range, format!("This price was seen on {seen}, and "))
            } else {
                continue;
            };
            let prices = match blackout {
                Blackout::BlackFriday => "Black Friday prices".to_owned(),
                Blackout::CyberMonday => "Cyber Monday prices".to_owned(),
                Blackout::ThanksgivingThuBeforeToMonAfter | Blackout::Dates { .. } => {
                    format!("prices from {} through {}", range.first, range.last)
                }
            };
            self.push(
                ReasonCode::HolidayBlackout,
                format!("{lead}{store} doesn't match competitors' {prices}."),
            );
            return;
        }
    }

    /// Rule 12. Model numbers on both sides decide first; otherwise the
    /// offer's identity basis does. Under `model_or_upc` a barcode match
    /// stands on its own (Micro Center).
    fn identity(&mut self) {
        let identity = self.policy.identity;
        let upc_counts =
            identity == Identity::ModelOrUpc && self.offer.identity == IdentityBasis::ExactGtin;
        let models = (
            usable_model(self.product.model.as_deref()),
            usable_model(self.offer.model.as_deref()),
        );
        let basis = match models {
            (Some(ours), Some(theirs)) if !upc_counts => match model::compare(ours, theirs) {
                ModelMatch::Exact => IdentityBasis::ExactModel,
                ModelMatch::DiffersBySuffix { .. } => {
                    self.push(
                        ReasonCode::ModelSuffixDiffers,
                        "Model numbers differ only by a suffix, often a colour or region code: make sure it's the same item."
                            .to_owned(),
                    );
                    return;
                }
                ModelMatch::Different => {
                    let ours = ModelNumber::normalize(ours);
                    let theirs = ModelNumber::normalize(theirs);
                    let competitor = &self.competitor;
                    let text = format!(
                        "The model numbers differ: {ours} here, {theirs} at {competitor}. Stores sell their own \"derivative\" versions of a model, with model numbers of their own, and don't match them."
                    );
                    self.push(ReasonCode::DifferentModel, text);
                    return;
                }
            },
            _ => self.offer.identity,
        };
        let store = self.store();
        let (code, text) = match basis {
            IdentityBasis::ExactModel => (
                ReasonCode::ModelMatched,
                "The model numbers match. The colour must match too.".to_owned(),
            ),
            IdentityBasis::ExactGtin if identity == Identity::ModelRequired => (
                ReasonCode::ModelNumberUnconfirmed,
                format!(
                    "This offer was found by barcode, and {store} matches by model number: make sure the model numbers match."
                ),
            ),
            IdentityBasis::ExactGtin => return,
            IdentityBasis::Fuzzy => (
                ReasonCode::IdentityUnconfirmed,
                "This offer was matched by its name only: make sure it's the same model."
                    .to_owned(),
            ),
            IdentityBasis::UserAsserted => (
                ReasonCode::IdentityAsserted,
                "You said this is the same item: make sure the model number matches.".to_owned(),
            ),
        };
        self.push(code, text);
    }

    /// Rule 13.
    fn freshness(&mut self) {
        let secs = self
            .ctx
            .now
            .duration_since(self.offer.observed_at)
            .as_secs()
            .max(0);
        let age = text::age(secs);
        if secs <= FRESH_SECS {
            self.push(
                ReasonCode::PriceCurrent,
                format!("This price was seen {age} ago; staff will check the live price."),
            );
        } else {
            self.push(
                ReasonCode::PriceNotCurrent,
                format!(
                    "This price was seen {age} ago: make sure it's still the price before you ask."
                ),
            );
        }
        if self.offer.source == SourceId::OpenPrices {
            self.push(
                ReasonCode::ProofNeeded,
                "This price comes from Open Prices, shoppers' reports that staff can't check: find the ad or page that shows it."
                    .to_owned(),
            );
        }
    }

    /// Rule 14: the shopper's proof against the channel's set and any override.
    fn proof(&mut self, overrides: Option<&ProofSet>, quiet: bool) {
        let p = self.policy;
        let mut set = match self.ctx.channel {
            Channel::InStore => p.proof.in_store,
            Channel::Online => p.proof.online,
        };
        if let Some(overrides) = overrides {
            for form in PROOF_FORMS {
                let stance = overrides.stance(form);
                if stance != ProofStance::Unstated {
                    set.set(form, stance);
                }
            }
        }
        let store = self.store();
        let form = self.ctx.proof;
        let shown = text::proof_form(form);
        let (code, text) = match set.stance(form) {
            ProofStance::Accepted | ProofStance::Required => return,
            ProofStance::Refused if form == ProofForm::Screenshot => (
                ReasonCode::ScreenshotRefused,
                format!("{store} doesn't accept screenshots: show the live page or the ad."),
            ),
            ProofStance::Refused => (
                ReasonCode::ProofFormatRefused,
                format!("{store} doesn't accept {shown} as proof."),
            ),
            ProofStance::Unstated => {
                let required: Vec<&str> = PROOF_FORMS
                    .into_iter()
                    .filter(|f| set.stance(*f) == ProofStance::Required)
                    .map(text::proof_form)
                    .collect();
                if !required.is_empty() {
                    let only = text::join_or(&required);
                    (
                        ReasonCode::ProofFormatRequired,
                        format!("{store} accepts only {only} as proof here."),
                    )
                } else if quiet {
                    return;
                } else {
                    (
                        ReasonCode::ProofFormatUnstated,
                        format!("The policy doesn't say whether {store} accepts {shown} as proof."),
                    )
                }
            }
        };
        self.push(code, text);
    }

    /// Rule 15. Shipping and beats apply to competitors only. A store matches
    /// a price below its own, so the competitor's price (with shipping, before
    /// any beat) is what must be below the shelf price.
    fn price(&mut self, competitor: bool) {
        let p = self.policy;
        let store = self.store();
        let name = self.competitor.clone();
        let mut base = self.offer.price;
        let shipping = self.offer.shipping;
        if competitor && p.shipping == Shipping::Included {
            match shipping {
                Some(shipping) => {
                    let price = base;
                    base = Cents(price.0.saturating_add(shipping.0));
                    if shipping > Cents::ZERO {
                        self.push(
                            ReasonCode::ShippingAdded,
                            format!(
                                "{store} counts shipping: {price} plus {shipping} shipping from {name} makes {base}."
                            ),
                        );
                    }
                }
                None => self.push(
                    ReasonCode::ShippingUnknown,
                    format!(
                        "{store} adds shipping to the competitor's price, and the shipping from {name} is unknown: check it."
                    ),
                ),
            }
        }
        let bp = if competitor { self.beat_bp() } else { 0 };
        let ask = base.minus_bp(bp);
        if bp > 0 {
            let pct = text::percent(bp);
            self.push(
                ReasonCode::BeatsPrice,
                format!(
                    "{store} beats competitors' prices by {pct}: ask for {ask} instead of {base}."
                ),
            );
        }
        self.ask = Some(ask);
        match self.ctx.shelf_price {
            Some(shelf) if base >= shelf => self.push(
                ReasonCode::NotLower,
                format!("The price from {name}, {base}, isn't below the shelf price of {shelf}."),
            ),
            Some(shelf) => self.saving = Some(shelf.saturating_sub(ask)),
            None => self.push(
                ReasonCode::ShelfPriceUnknown,
                format!("Check that {base} is below the shelf price."),
            ),
        }
    }

    /// The policy's beat plus the shopper's tier's, at most 100%.
    fn beat_bp(&self) -> u16 {
        let p = self.policy;
        let tier = self
            .ctx
            .member_tier
            .as_deref()
            .and_then(|name| p.member_tiers.iter().find(|t| t.name == name))
            .and_then(|t| t.beat_bp)
            .unwrap_or(0);
        p.beat_bp.saturating_add(tier).min(10_000)
    }

    /// Rule 16: one Check when the policy was checked over 90 days ago or
    /// may no longer run. A Won't match stays Won't match.
    fn policy_age(&mut self) {
        let p = self.policy;
        let days = p
            .checked
            .until(self.ctx.today)
            .map_or(0, |span| span.get_days());
        let stale = days > STALE_DAYS;
        let unconfirmed = p.status == Status::Unconfirmed;
        let mut lines = Vec::new();
        if stale {
            let checked = p.checked;
            let ago = text::count(i64::from(days), "day");
            lines.push(format!(
                "This policy was last checked on {checked}, {ago} ago, so it may have changed."
            ));
        }
        if unconfirmed {
            let store = self.store();
            lines.push(format!(
                "It isn't confirmed that {store} still runs this policy."
            ));
        }
        if !lines.is_empty() {
            self.push(ReasonCode::PolicyMayBeOutdated, lines.join(" "));
        }
    }

    /// Rule 17: the applied rule's conditions, the limits and how to ask.
    fn info(&mut self, rule: Option<&CompetitorRule>) {
        if let Some(rule) = rule
            && !rule.conditions.is_empty()
        {
            let text = format!("For {}: {}", self.competitor, rule.conditions.join("; "));
            self.push(ReasonCode::CompetitorConditions, text);
        }
        let p = self.policy;
        if let Some(limits) = non_empty(p.limits.as_deref()) {
            self.push(ReasonCode::Limits, limits.to_owned());
        }
        if let Some(how) = non_empty(p.how_to_request.as_deref()) {
            self.push(ReasonCode::HowToRequest, how.to_owned());
        }
    }
}

/// `top`'s stated forms over `base`.
fn over(base: Option<&ProofSet>, top: Option<&ProofSet>) -> Option<ProofSet> {
    let Some(top) = top else {
        return base.copied();
    };
    let mut set = base.copied().unwrap_or_default();
    for form in PROOF_FORMS {
        let stance = top.stance(form);
        if stance != ProofStance::Unstated {
            set.set(form, stance);
        }
    }
    Some(set)
}

fn non_empty(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|t| !t.is_empty())
}

/// A model number worth comparing: not empty once normalised, and not a UPC
/// copied into the model field.
fn usable_model(model: Option<&str>) -> Option<&str> {
    model.filter(|m| !ModelNumber::normalize(m).as_str().is_empty() && !looks_like_upc(m))
}
