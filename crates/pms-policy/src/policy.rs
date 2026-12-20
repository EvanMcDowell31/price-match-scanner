//! The compiled policy of one store (docs/PLAN.md 3.3): the research row's
//! facts plus the overlay's typed rules, as the engine and the card read them.
//!
//! Wherever the research or the overlay says nothing, a field holds its
//! "unstated" value (`Tri::Unknown`, `Identity::Unstated`, …); the engine
//! decides how cautious to be about each.

use jiff::civil::Date;
use pms_core::{Channel, DealKind, ProofForm, RetailerId};
use serde::{Deserialize, Serialize};

/// A yes/no fact the research may leave open (JSON `true`/`false`/`null`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tri {
    Yes,
    No,
    /// Not stated, not found or not applicable.
    #[default]
    Unknown,
}

impl Tri {
    /// `Some(true)` for yes, `Some(false)` for no, `None` when unknown.
    pub fn known(self) -> Option<bool> {
        match self {
            Tri::Yes => Some(true),
            Tri::No => Some(false),
            Tri::Unknown => None,
        }
    }
}

impl From<Option<bool>> for Tri {
    fn from(value: Option<bool>) -> Self {
        match value {
            Some(true) => Tri::Yes,
            Some(false) => Tri::No,
            None => Tri::Unknown,
        }
    }
}

/// Which competitors a rule covers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// One retailer on the policy's list.
    Named(RetailerId),
    /// Any retailer.
    Any,
    /// Any retailer that sells this kind of merchandise in stores a shopper
    /// can walk into (registry `has_stores`) and isn't a wholesale club.
    AnyWithStores,
    /// Competitors qualify, but the policy doesn't name them.
    Unnamed,
    /// The store decides each request.
    CaseByCase,
    /// A maker selling direct to consumers (a brand's own site).
    ManufacturerDirect,
}

impl Target {
    /// True for every target but [`Target::Named`].
    pub fn is_generic(&self) -> bool {
        !matches!(self, Target::Named(_))
    }
}

/// Who may sell the competitor's item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SellerRule {
    /// Sold by the competitor itself ("sold by Amazon, not a Marketplace seller").
    FirstPartyOnly,
    /// Not a marketplace or third-party seller.
    NoMarketplace,
    #[default]
    Unstated,
}

/// Whether the competitor must have the item in stock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockRule {
    Required,
    #[default]
    Unstated,
}

/// How the policy treats a competitor's member-only or club price.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MembershipPrice {
    Accepted,
    Excluded,
    /// Accepted only when shown live in store, never as a screenshot.
    LiveInStoreOnly,
    #[default]
    Unstated,
}

/// What the policy says about one form of proof.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofStance {
    Accepted,
    Refused,
    /// The only form accepted.
    Required,
    #[default]
    Unstated,
}

/// The policy's stance on each form of proof, for one channel or one competitor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofSet {
    pub live_page: ProofStance,
    pub screenshot: ProofStance,
    pub printed_ad: ProofStance,
    pub digital_ad: ProofStance,
    pub printout: ProofStance,
    pub photo: ProofStance,
}

impl ProofSet {
    /// The stance on `form`.
    pub fn stance(&self, form: ProofForm) -> ProofStance {
        match form {
            ProofForm::LivePage => self.live_page,
            ProofForm::Screenshot => self.screenshot,
            ProofForm::PrintedAd => self.printed_ad,
            ProofForm::DigitalAd => self.digital_ad,
            ProofForm::Printout => self.printout,
            ProofForm::Photo => self.photo,
        }
    }

    /// Sets the stance on `form`.
    pub fn set(&mut self, form: ProofForm, stance: ProofStance) {
        let slot = match form {
            ProofForm::LivePage => &mut self.live_page,
            ProofForm::Screenshot => &mut self.screenshot,
            ProofForm::PrintedAd => &mut self.printed_ad,
            ProofForm::DigitalAd => &mut self.digital_ad,
            ProofForm::Printout => &mut self.printout,
            ProofForm::Photo => &mut self.photo,
        };
        *slot = stance;
    }
}

/// Proof rules for each side of the store.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    pub in_store: ProofSet,
    pub online: ProofSet,
}

/// What makes the competitor's item "identical".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Identity {
    /// The model number must match (most policies: brand, model, colour).
    ModelRequired,
    /// The same model number or the same UPC (Micro Center).
    ModelOrUpc,
    #[default]
    Unstated,
}

/// Whether the competitor's shipping counts toward its price.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shipping {
    /// The item price alone is matched.
    Excluded,
    /// The competitor's shipping is added to its price (Lowe's).
    Included,
    #[default]
    Unstated,
}

/// What the own-price window measures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    /// A lower price within `days` after the start.
    #[default]
    AfterPurchase,
    /// A sale that starts within `days` after the purchase (Menards).
    SaleStartsWithin,
}

/// The day the own-price window counts from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowStart {
    #[default]
    Purchase,
    /// The day the shopper receives the item (Best Buy).
    Receipt,
    /// The delivery date (B&H).
    Delivery,
}

/// How an own-price adjustment is paid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Credit {
    Refund,
    /// Store credit only (Menards' Merchandise Credit Check).
    StoreCredit,
    #[default]
    Unstated,
}

/// The store's own later price drop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnWindow {
    /// The research's `ownPriceDropWindowDays`: 0 means no adjustment after
    /// purchase; `None` means not stated.
    pub days: Option<u16>,
    pub kind: WindowKind,
    pub starts_from: WindowStart,
    pub credit: Credit,
}

/// A member tier with its own terms.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberTier {
    pub name: String,
    /// Replaces the standard own-price window for members.
    pub own_window_days: Option<u16>,
    /// A further beat on competitor matches, in basis points.
    pub beat_bp: Option<u16>,
}

/// The research's `holiday2026` object: purchases in
/// `purchase_start..=purchase_end` get the holiday window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Holiday {
    pub purchase_start: Date,
    pub purchase_end: Date,
    pub price_drop_through: Date,
    /// `None`: no claim deadline published.
    pub claim_by: Option<Date>,
    pub competitors_included: Tri,
}

/// Dates on which competitor prices are not matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Blackout {
    /// The Thursday before Thanksgiving through the Monday after (Best Buy).
    ThanksgivingThuBeforeToMonAfter,
    /// The day after Thanksgiving.
    BlackFriday,
    /// The Monday after Thanksgiving.
    CyberMonday,
    /// Fixed dates, both inclusive.
    Dates { from: Date, to: Date },
}

/// Which local stores' ads qualify, as the overlay types the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalStores {
    /// Any local store's ad (Lowe's: "from another local retailer").
    Any,
    /// Only the stores the competitor list covers, on their rules' terms
    /// (Best Buy's "Qualified Competitors").
    Listed,
    /// Some local stores, not named: each store off the list is a check
    /// (Home Depot: "a variety of local retailers").
    Unnamed,
}

/// Whether the policy is believed to be still in force.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Confirmed,
    /// The research notes doubt the policy still runs (Bass Pro, Fred Meyer).
    Unconfirmed,
}

/// How one competitor, or one kind of competitor, is matched.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompetitorRule {
    pub target: Target,
    /// The research list's names for this target, verbatim.
    pub names: Vec<String>,
    /// The research list's conditions for this target, verbatim, for the card.
    pub conditions: Vec<String>,
    /// The store sides that accept this competitor.
    pub channels: Vec<Channel>,
    pub seller: SellerRule,
    pub stock: StockRule,
    /// Product categories covered; empty means not limited.
    pub categories: Vec<String>,
    pub membership_price: MembershipPrice,
    /// Overrides the channel's proof set for the forms it states.
    pub proof_override: Option<ProofSet>,
}

/// How the store matches its own website's price.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnSiteRule {
    /// The store sides that match the own site.
    pub channels: Vec<Channel>,
    pub seller: SellerRule,
    pub stock: StockRule,
    pub exclude_deals: Vec<DealKind>,
    pub proof_override: Option<ProofSet>,
}

impl Default for OwnSiteRule {
    fn default() -> Self {
        Self {
            channels: BOTH_CHANNELS.to_vec(),
            seller: SellerRule::Unstated,
            stock: StockRule::Unstated,
            exclude_deals: Vec::new(),
            proof_override: None,
        }
    }
}

/// Both store sides, the default wherever the overlay doesn't narrow them.
pub const BOTH_CHANNELS: [Channel; 2] = [Channel::InStore, Channel::Online];

/// One store's compiled policy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub id: RetailerId,
    pub name: String,
    pub categories: Vec<String>,
    pub matches_competitors: Tri,
    /// The store matches its own website's price.
    pub matches_own_online: Tri,
    /// Some match can be asked for on a store purchase.
    pub in_store: Tri,
    /// Some match can be asked for on an online order.
    pub online: Tri,
    /// The store sides on which the words behind `matches_competitors = no`
    /// refuse competitors though `in_store` or `online` is unknown (REI: "We
    /// do not price match with competitors."). On another unknown side the
    /// refusal is a check.
    pub refuses_competitors: Vec<Channel>,
    /// One rule per listed competitor, in the research list's order, then the
    /// generic rule (`any`, `unnamed`, …) if the policy has one.
    pub competitors: Vec<CompetitorRule>,
    /// Some local store's price or ad can qualify (the research's
    /// `localCompetitorAds`).
    pub local_ads: Tri,
    /// Which local stores' ads qualify, from the words. `None` unless
    /// `local_ads` is yes.
    pub local_ad_stores: Option<LocalStores>,
    /// Only stores within this many miles of the store qualify (Bass Pro:
    /// 100). The app can't tell the distance, so such an ad is a check.
    pub local_ad_miles: Option<u16>,
    /// The store sides that accept local ads.
    pub local_ad_channels: Vec<Channel>,
    /// Applied over the competitor rule's proof for a local ad.
    pub local_ad_proof: Option<ProofSet>,
    /// The rule for the ad of a local store that isn't on the list, when the
    /// words take such stores (`local_ad_stores` any or unnamed): the terms
    /// the overlay's `*` entry sets for every competitor.
    pub local_store_rule: Option<CompetitorRule>,
    pub own_site: OwnSiteRule,
    /// Never matched, whatever else the policy says (Home Depot: eBay, …).
    pub exclude_retailers: Vec<RetailerId>,
    pub exclude_deals: Vec<DealKind>,
    pub identity: Identity,
    pub proof: Proof,
    pub shipping: Shipping,
    /// Beat the competitor's price by this many basis points (Academy: 500).
    pub beat_bp: u16,
    pub own_window: OwnWindow,
    /// The research's `competitorPriceDropWindowDays`: 0 means only at the
    /// time of purchase; `None` means not stated.
    pub competitor_window_days: Option<u16>,
    /// A note in plain words shown with the competitor window, from the
    /// overlay (Best Buy: its pages disagree on whether that window is 0
    /// days or the return period).
    pub competitor_window_note: Option<String>,
    pub member_tiers: Vec<MemberTier>,
    pub holiday: Option<Holiday>,
    /// The research's holiday note, when it gave text instead of dates.
    pub holiday_note: Option<String>,
    pub blackouts: Vec<Blackout>,
    pub limits: Option<String>,
    pub how_to_request: Option<String>,
    pub policy_url: Option<String>,
    /// The policy URL is not on the store's own domains (an archived or
    /// parent-company copy); the card says so.
    pub policy_url_off_site: bool,
    pub policy_updated: Option<Date>,
    /// The day the research read the policy.
    pub checked: Date,
    pub status: Status,
    pub quote: Option<String>,
    /// Where the quote comes from when it isn't `policy_url`.
    pub quote_source: Option<String>,
    /// The research's requirement lines, verbatim.
    pub requirements: Vec<String>,
    /// The research's exclusion lines, verbatim.
    pub excluded: Vec<String>,
}

impl Policy {
    /// The rule for `target`, if the policy has one.
    pub fn competitor(&self, target: &Target) -> Option<&CompetitorRule> {
        self.competitors.iter().find(|c| &c.target == target)
    }
}
