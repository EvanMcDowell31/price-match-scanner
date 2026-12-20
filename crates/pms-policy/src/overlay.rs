//! Overlays (`data/overlay/<id>.toml`, docs/PLAN.md 3.2): the typed rules the
//! engine needs where the research row has prose.
//!
//! Every key but `id` is optional, so a stub holding only `id` is valid.
//! Every rule carries `pins`: exact, case-sensitive pieces of text that must
//! each occur in one string value of the retailer's research row. When the
//! research changes, a pin stops matching, the build fails, and a person
//! re-checks the rule. The one rule without pins is `scope = "named"`.
//!
//! ```toml
//! # Row level. All optional.
//! id = "best-buy"                       # required: the research row's id and the file name
//! scope = "named"                       # or a generic scope, below
//! scope = { rule = "manufacturer_direct", entries = ["Brands on DICK'S Shop All Brands page"], pins = ["…"] }
//!                                       # any | any_with_stores | unnamed | case_by_case | manufacturer_direct;
//!                                       # entries: the list's generic entries, by exact name
//! status = { rule = "unconfirmed", pins = ["…"] }
//! quote_source = { url = "https://…", pins = ["…"] }   # where `quote` comes from, if not policyUrl
//! identity = { rule = "model_required", pins = ["…"] } # or model_or_upc
//! shipping = { rule = "excluded", pins = ["…"] }       # or included
//! beat = { bp = 500, pins = ["…"] }                     # beat competitors by 5%
//! window = { kind = "sale_starts_within", starts_from = "receipt", credit = "store_credit", pins = ["…"] }
//!                                       # kind: after_purchase | sale_starts_within;
//!                                       # starts_from: purchase | receipt | delivery; credit: refund | store_credit
//! exclude_deals = { kinds = ["clearance", "open_box"], pins = ["…"] }   # pms_core::DealKind names
//! exclude_retailers = { retailers = ["ebay.com", "Costco"], pins = ["…"] } # registry ids, domains or names
//! local_ads = { stores = "listed", channels = ["in_store"], pins = ["…"] }
//!                                       # required when the row has localCompetitorAds: true.
//!                                       # stores: any (any local store's ad) | listed (only the
//!                                       # stores the competitor list covers, on their rules) |
//!                                       # unnamed (some local stores, not named: a check).
//!                                       # A listed store's ad keeps its rule's terms; another
//!                                       # store's gets the `*` entry's. Optional: miles = 20
//!                                       # (only stores that close: a check), channels, and
//!                                       # proof = { … } as below, over the rule's proof
//! refuses_competitors = { channels = ["in_store", "online"], pins = ["…"] }
//!                                       # rows with matchesCompetitors: false: the sides the words
//!                                       # refuse on where inStore or online is null. On another
//!                                       # null side the refusal is a check
//! competitor_window = { note = "…", pins = ["…"] }
//!                                       # a note shown with the competitor window, in plain
//!                                       # words (never "lowest" or "guarantee"); with a window
//!                                       # of 0 days the window shows with no close date
//!
//! [own_site]                            # matching the store's own website
//! channels = ["in_store"]               # in_store | online
//! seller = "no_marketplace"             # first_party_only | no_marketplace | unstated
//! stock = "required"                    # required | unstated
//! exclude_deals = ["rollback", "clearance"]
//! proof = { live_page = "accepted", screenshot = "refused" }
//! pins = ["…"]
//!
//! [proof.in_store]                      # also [proof.online]
//! live_page = "accepted"                # accepted | refused | required | unstated, for each of
//! printed_ad = "accepted"               # live_page, screenshot, printed_ad, digital_ad, printout, photo
//! pins = ["…"]
//!
//! [[member_tiers]]
//! name = "My Best Buy Plus or Total"
//! own_window_days = 60                  # and/or beat_bp = 500
//! pins = ["…"]
//!
//! [[blackouts]]
//! kind = "dates"                        # or thanksgiving_thu_before_to_mon_after | black_friday | cyber_monday
//! from = 2026-11-05                     # dates only; a TOML date or a "YYYY-MM-DD" string
//! to = 2026-11-30
//! pins = ["…"]
//!
//! [[competitor]]                        # typed rules for entries of the research list
//! match = "amazon.com"                  # a domain, name or registry id on the list; a generic scope
//!                                       # keyword for the generic rule; "*" for every rule (defaults
//!                                       # the others override); or a list of these
//! channels = ["online"]
//! seller = "first_party_only"
//! stock = "required"
//! categories = ["tv"]                   # names from `Category::ALL` (home_electronics, tv, audio,
//!                                       # computers, phones, cameras, video_games, home, apparel,
//!                                       # grocery); empty or absent: not limited
//! membership_price = "live_in_store_only" # accepted | excluded | live_in_store_only | unstated
//! proof = { screenshot = "accepted" }   # overrides the channel's proof for the forms it names
//! pins = ["…"]
//! ```
//!
//! A stub starts with the line `# stub: typed rules pending`.

use std::fmt;

use pms_core::{Channel, DealKind};
use serde::Deserialize;
use serde::de::{self, Deserializer, IntoDeserializer, MapAccess, SeqAccess, Visitor};

use crate::policy::{
    Credit, Identity, LocalStores, MembershipPrice, ProofSet, ProofStance, SellerRule, Shipping,
    StockRule, WindowKind, WindowStart,
};

/// One overlay file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    pub id: String,
    pub scope: Option<Scope>,
    pub status: Option<StatusRule>,
    pub quote_source: Option<QuoteSource>,
    pub identity: Option<IdentityRule>,
    pub shipping: Option<ShippingRule>,
    pub beat: Option<Beat>,
    pub window: Option<WindowRule>,
    pub exclude_deals: Option<ExcludeDeals>,
    pub exclude_retailers: Option<ExcludeRetailers>,
    pub local_ads: Option<LocalAds>,
    pub refuses_competitors: Option<RefusesCompetitors>,
    pub competitor_window: Option<CompetitorWindow>,
    pub own_site: Option<OwnSite>,
    #[serde(default)]
    pub proof: ProofRules,
    #[serde(default)]
    pub member_tiers: Vec<MemberTierRule>,
    #[serde(default)]
    pub blackouts: Vec<BlackoutRule>,
    #[serde(default)]
    pub competitor: Vec<CompetitorOverlay>,
}

/// Parses one overlay file.
///
/// # Errors
/// The TOML error, with its line and column: bad TOML, a repeated or unknown
/// key, or a value of the wrong type.
pub fn parse(text: &str) -> Result<Overlay, toml::de::Error> {
    toml::from_str(text)
}

/// The competitor scope keywords.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    /// Only the listed competitors.
    #[default]
    Named,
    Any,
    AnyWithStores,
    Unnamed,
    CaseByCase,
    ManufacturerDirect,
}

impl ScopeKind {
    /// The keyword as written.
    pub fn keyword(self) -> &'static str {
        match self {
            ScopeKind::Named => "named",
            ScopeKind::Any => "any",
            ScopeKind::AnyWithStores => "any_with_stores",
            ScopeKind::Unnamed => "unnamed",
            ScopeKind::CaseByCase => "case_by_case",
            ScopeKind::ManufacturerDirect => "manufacturer_direct",
        }
    }

    /// The generic scope a keyword names (`named` is not one).
    pub fn generic(keyword: &str) -> Option<ScopeKind> {
        [
            ScopeKind::Any,
            ScopeKind::AnyWithStores,
            ScopeKind::Unnamed,
            ScopeKind::CaseByCase,
            ScopeKind::ManufacturerDirect,
        ]
        .into_iter()
        .find(|k| k.keyword() == keyword)
    }
}

/// `scope`: which competitors beyond the named ones qualify. Written as the
/// bare string `"named"` or as a table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    pub rule: ScopeKind,
    /// The research list's generic entries, by exact name.
    pub entries: Vec<String>,
    pub pins: Vec<String>,
}

/// `status`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusRule {
    pub rule: crate::policy::Status,
    pub pins: Vec<String>,
}

/// `quote_source`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteSource {
    pub url: String,
    pub pins: Vec<String>,
}

/// `identity`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityRule {
    pub rule: Identity,
    pub pins: Vec<String>,
}

/// `shipping`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShippingRule {
    pub rule: Shipping,
    pub pins: Vec<String>,
}

/// `beat`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Beat {
    /// Basis points: 500 is 5%.
    pub bp: i64,
    pub pins: Vec<String>,
}

/// `window`: how the own-price window works. Its length is the research's
/// `ownPriceDropWindowDays`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowRule {
    pub kind: Option<WindowKind>,
    pub starts_from: Option<WindowStart>,
    pub credit: Option<Credit>,
    pub pins: Vec<String>,
}

/// `exclude_deals`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExcludeDeals {
    pub kinds: Vec<DealKind>,
    pub pins: Vec<String>,
}

/// `exclude_retailers`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExcludeRetailers {
    /// Registry ids, domains or names.
    pub retailers: Vec<String>,
    pub pins: Vec<String>,
}

/// `local_ads`: whose local ads qualify, and where. Required when the row
/// has `localCompetitorAds: true`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAds {
    pub stores: LocalStores,
    /// Only stores within this many miles qualify.
    pub miles: Option<i64>,
    pub channels: Option<Vec<Channel>>,
    pub proof: Option<ProofSetRule>,
    pub pins: Vec<String>,
}

/// `refuses_competitors`: where the row has `matchesCompetitors: false`, the
/// store sides its words refuse on though the row's side field is null.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefusesCompetitors {
    pub channels: Vec<Channel>,
    pub pins: Vec<String>,
}

/// `competitor_window`: a note shown with the competitor window.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompetitorWindow {
    pub note: String,
    pub pins: Vec<String>,
}

/// `[own_site]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnSite {
    pub channels: Option<Vec<Channel>>,
    pub seller: Option<SellerRule>,
    pub stock: Option<StockRule>,
    pub exclude_deals: Option<Vec<DealKind>>,
    pub proof: Option<ProofSetRule>,
    pub pins: Vec<String>,
}

/// `[proof]`: one proof set per store side.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofRules {
    pub in_store: Option<ProofSetRule>,
    pub online: Option<ProofSetRule>,
}

/// A proof set. Forms left out are unstated. Inside `[own_site]`,
/// `[[competitor]]` and `local_ads` the parent's pins cover it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofSetRule {
    pub live_page: Option<ProofStance>,
    pub screenshot: Option<ProofStance>,
    pub printed_ad: Option<ProofStance>,
    pub digital_ad: Option<ProofStance>,
    pub printout: Option<ProofStance>,
    pub photo: Option<ProofStance>,
    #[serde(default)]
    pub pins: Vec<String>,
}

impl ProofSetRule {
    /// The compiled set.
    pub fn to_set(&self) -> ProofSet {
        ProofSet {
            live_page: self.live_page.unwrap_or_default(),
            screenshot: self.screenshot.unwrap_or_default(),
            printed_ad: self.printed_ad.unwrap_or_default(),
            digital_ad: self.digital_ad.unwrap_or_default(),
            printout: self.printout.unwrap_or_default(),
            photo: self.photo.unwrap_or_default(),
        }
    }
}

/// `[[member_tiers]]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberTierRule {
    pub name: String,
    pub own_window_days: Option<i64>,
    pub beat_bp: Option<i64>,
    pub pins: Vec<String>,
}

/// Blackout kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlackoutKind {
    ThanksgivingThuBeforeToMonAfter,
    BlackFriday,
    CyberMonday,
    Dates,
}

/// `[[blackouts]]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlackoutRule {
    pub kind: BlackoutKind,
    pub from: Option<DateText>,
    pub to: Option<DateText>,
    pub pins: Vec<String>,
}

/// `[[competitor]]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompetitorOverlay {
    #[serde(rename = "match")]
    pub matches: Matches,
    pub channels: Option<Vec<Channel>>,
    pub seller: Option<SellerRule>,
    pub stock: Option<StockRule>,
    pub categories: Option<Vec<String>>,
    pub membership_price: Option<MembershipPrice>,
    pub proof: Option<ProofSetRule>,
    pub pins: Vec<String>,
}

/// `match`: one reference or a list of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matches(pub Vec<String>);

/// A date as written in TOML: a local date or a `"YYYY-MM-DD"` string. Kept as
/// text; validation parses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DateText(pub String);

impl<'de> Deserialize<'de> for Scope {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ScopeVisitor;
        impl<'de> Visitor<'de> for ScopeVisitor {
            type Value = Scope;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("\"named\" or a table with rule, entries and pins")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Scope, E> {
                let rule = ScopeKind::deserialize(s.into_deserializer())?;
                Ok(Scope {
                    rule,
                    ..Scope::default()
                })
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Scope, A::Error> {
                ScopeTable::deserialize(de::value::MapAccessDeserializer::new(map)).map(|t| Scope {
                    rule: t.rule,
                    entries: t.entries,
                    pins: t.pins,
                })
            }
        }
        deserializer.deserialize_any(ScopeVisitor)
    }
}

/// The table form of [`Scope`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopeTable {
    rule: ScopeKind,
    #[serde(default)]
    entries: Vec<String>,
    #[serde(default)]
    pins: Vec<String>,
}

impl<'de> Deserialize<'de> for Matches {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MatchVisitor;
        impl<'de> Visitor<'de> for MatchVisitor {
            type Value = Matches;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a competitor reference or a list of them")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Matches, E> {
                Ok(Matches(vec![s.to_owned()]))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Matches, A::Error> {
                let mut all = Vec::new();
                while let Some(s) = seq.next_element::<String>()? {
                    all.push(s);
                }
                Ok(Matches(all))
            }
        }
        deserializer.deserialize_any(MatchVisitor)
    }
}

impl<'de> Deserialize<'de> for DateText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct DateVisitor;
        impl<'de> Visitor<'de> for DateVisitor {
            type Value = DateText;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a date, as YYYY-MM-DD")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<DateText, E> {
                Ok(DateText(s.to_owned()))
            }
            // The toml crate hands a TOML date over as a one-entry map whose
            // value is the date's text.
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<DateText, A::Error> {
                let Some((_, text)) = map.next_entry::<de::IgnoredAny, String>()? else {
                    return Err(de::Error::custom("expected a date"));
                };
                if map.next_key::<de::IgnoredAny>()?.is_some() {
                    return Err(de::Error::custom("expected a date, not a table"));
                }
                Ok(DateText(text))
            }
        }
        deserializer.deserialize_any(DateVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stub_is_valid() {
        let o = parse("# stub: typed rules pending\nid = \"target\"\n").unwrap();
        assert_eq!(o.id, "target");
        assert_eq!(o.scope, None);
        assert!(o.competitor.is_empty());
    }

    #[test]
    fn scope_is_a_word_or_a_table() {
        let named = parse("id = \"x\"\nscope = \"named\"\n").unwrap();
        assert_eq!(named.scope.unwrap().rule, ScopeKind::Named);
        let table = parse(
            "id = \"x\"\nscope = { rule = \"any\", entries = [\"Any retailer\"], pins = [\"p\"] }\n",
        )
        .unwrap()
        .scope
        .unwrap();
        assert_eq!(table.rule, ScopeKind::Any);
        assert_eq!(table.entries, ["Any retailer"]);
        assert!(parse("id = \"x\"\nscope = \"some\"\n").is_err());
        assert!(parse("id = \"x\"\nscope = { rule = \"any\", pin = [] }\n").is_err());
    }

    #[test]
    fn dates_may_be_toml_dates_or_strings() {
        let o = parse(
            "id = \"x\"\n[[blackouts]]\nkind = \"dates\"\nfrom = 2026-11-05\nto = \"2026-11-30\"\npins = [\"p\"]\n",
        )
        .unwrap();
        assert_eq!(o.blackouts[0].from, Some(DateText("2026-11-05".into())));
        assert_eq!(o.blackouts[0].to, Some(DateText("2026-11-30".into())));
    }

    #[test]
    fn match_is_one_or_many() {
        let o = parse(
            "id = \"x\"\n[[competitor]]\nmatch = \"amazon.com\"\npins = [\"p\"]\n[[competitor]]\nmatch = [\"a.com\", \"b.com\"]\npins = [\"p\"]\n",
        )
        .unwrap();
        assert_eq!(o.competitor[0].matches.0, ["amazon.com"]);
        assert_eq!(o.competitor[1].matches.0, ["a.com", "b.com"]);
    }

    #[test]
    fn local_ads_say_whose() {
        let o = parse("id = \"x\"\nlocal_ads = { stores = \"any\", miles = 20, pins = [\"p\"] }\n")
            .unwrap();
        let ads = o.local_ads.unwrap();
        assert_eq!(ads.stores, LocalStores::Any);
        assert_eq!(ads.miles, Some(20));
        assert!(parse("id = \"x\"\nlocal_ads = { pins = [\"p\"] }\n").is_err());
        assert!(parse("id = \"x\"\nlocal_ads = { stores = \"some\", pins = [\"p\"] }\n").is_err());
    }

    #[test]
    fn unknown_and_repeated_keys_are_refused() {
        assert!(parse("id = \"x\"\nscop = \"named\"\n").is_err());
        assert!(parse("id = \"x\"\nid = \"y\"\n").is_err());
        assert!(
            parse("id = \"x\"\n[[competitor]]\nmatch = \"a.com\"\nseler = \"x\"\npins = []\n")
                .is_err()
        );
    }
}
