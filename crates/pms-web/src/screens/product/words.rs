//! What the product screen decides and says, as plain functions: reading a
//! typed price, choosing the lead line, filtering the competitors, building
//! the typed offer. `product.rs` and `form.rs` only lay them out.
//!
//! Copy rules: "Ask for", never "you'll get"; never "lowest", "cheapest",
//! "best" or "guaranteed"; a verdict is the chip's word, never a promise.

use jiff::Timestamp;
use pms_core::{
    Cents, IdentityBasis, InStock, Offer, OfferChannel, ProofForm, RetailerId, Seller, SourceId,
};
use pms_policy::{Outcome, Table, normalize_name};

use crate::lookup::OfferLine;
use crate::store::is_web_url;

/// A typed price, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Price {
    pub cents: Cents,
    /// More than two decimals were typed, so the amount was rounded (half
    /// up) to the cent; the form says so.
    pub rounded: bool,
}

/// Reads a typed price: `$1,299.99`, `12`, `12.5`. More than two decimals
/// round half up to the cent. Goes through integers only, never a float.
///
/// # Errors
/// What to tell the user: junk, a negative, an amount that is nothing
/// (`0`, or `0.004` rounded) or too large.
pub fn parse_price(text: &str) -> Result<Price, String> {
    let text = text.trim();
    let (cents, rounded) = match text.split_once('.') {
        Some((whole, frac)) if frac.len() > 2 && frac.bytes().all(|b| b.is_ascii_digit()) => {
            // Half up needs only the third decimal: 0.005 and above go up.
            let (kept, rest) = frac.split_at(2);
            let up = rest.as_bytes().first().is_some_and(|digit| *digit >= b'5');
            let cents = Cents::parse(&format!("{whole}.{kept}")).map_err(|e| e.to_string())?;
            let cents = if up {
                cents
                    .checked_add(Cents(1))
                    .ok_or_else(|| "that price is too large".to_owned())?
            } else {
                cents
            };
            (cents, true)
        }
        _ => (Cents::parse(text).map_err(|e| e.to_string())?, false),
    };
    if cents <= Cents::ZERO {
        return Err("type a price above $0.00".to_owned());
    }
    Ok(Price { cents, rounded })
}

/// The note under the price field when its amount was rounded.
pub fn rounded_note(price: Cents) -> String {
    format!("More than 2 decimals: rounded to {price}.")
}

/// Reads the optional web address: blank is none.
///
/// # Errors
/// What to tell the user when it isn't a web address.
pub fn parse_url(text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        Ok(None)
    } else if is_web_url(text) {
        Ok(Some(text.to_owned()))
    } else {
        Err("The web address should start with http:// or https:// and have no spaces.".to_owned())
    }
}

/// What the lead line says, before its words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lead<'a> {
    /// No store picked: the picker's prompt.
    PickStore,
    /// Nothing to go on yet, and sources are still answering.
    Looking,
    /// The first "Will match" offer, and the price to ask for.
    Ask { line: &'a OfferLine, ask: Cents },
    /// No "Will match", but a "Check first": the next step is to check it.
    Check { line: &'a OfferLine },
    /// Every source answered and no offer is one the store may match.
    Nothing,
}

/// Picks the lead: the first "Will match" offer that has a price to ask
/// for (the lookup puts the lowest ask first), else the first "Check
/// first", else nothing. With no store there are no verdicts, so the
/// picker's prompt leads.
pub fn lead(offers: &[OfferLine], pick_store: bool, finished: bool) -> Lead<'_> {
    if pick_store {
        return Lead::PickStore;
    }
    let outcome = |line: &OfferLine| line.verdict.as_ref().map(|verdict| verdict.outcome);
    let will = offers.iter().find_map(|line| {
        let verdict = line.verdict.as_ref()?;
        (verdict.outcome == Outcome::WillMatch)
            .then_some(verdict.ask)
            .flatten()
            .map(|ask| Lead::Ask { line, ask })
    });
    if let Some(lead) = will {
        return lead;
    }
    if let Some(line) = offers
        .iter()
        .find(|line| outcome(line) == Some(Outcome::CheckFirst))
    {
        return Lead::Check { line };
    }
    if finished {
        Lead::Nothing
    } else {
        Lead::Looking
    }
}

/// The lead line's words. `store` is the store you're at.
pub fn lead_text(lead: &Lead<'_>, store: &str) -> String {
    match lead {
        Lead::PickStore => crate::lookup::Note::PickStore.text().to_owned(),
        Lead::Looking => "Looking for prices…".to_owned(),
        Lead::Ask { ask, .. } => format!("Ask for {ask} at {store}"),
        Lead::Check { line } => format!(
            "Check first: {store} may match {}'s price; {}. Open its card to see what to \
             confirm.",
            line.competitor_name,
            pms_policy::STORE_DECIDES
        ),
        Lead::Nothing => format!(
            "No offer here looks like one {store} may match. Check live prices below, or add a \
             price you found."
        ),
    }
}

/// The line under an "Ask for" lead: whose offer it rests on.
pub fn lead_basis(line: &OfferLine) -> String {
    format!(
        "Based on {}'s price of {}.",
        line.competitor_name, line.offer.price
    )
}

/// Where a saved copy came from, in words; `None` for live data.
pub fn saved_words(saved: Option<crate::lookup::Saved>) -> Option<String> {
    saved.map(|saved| {
        let old = if saved.stale {
            ", may be out of date"
        } else {
            ""
        };
        format!("Saved copy from {}{old}", saved.day)
    })
}

/// Whether the user typed this field themselves.
pub fn typed_by_user(product: &pms_core::Product, field: pms_core::ProductField) -> bool {
    product
        .field_sources
        .iter()
        .any(|(f, source)| *f == field && *source == SourceId::Typed)
}

/// A retailer a typed price may be for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Competitor {
    pub id: RetailerId,
    /// The registry's display name.
    pub name: String,
    /// The name, then each alias, through [`normalize_name`].
    keys: Vec<String>,
}

/// The retailers in the policy table, sorted by name as [`normalize_name`]
/// spells it, then by display name.
pub fn competitors(table: &Table) -> Vec<Competitor> {
    let mut list: Vec<Competitor> = table
        .policies()
        .iter()
        .filter_map(|policy| table.retailer(&policy.id))
        .map(|retailer| Competitor {
            id: retailer.id.clone(),
            name: retailer.name.clone(),
            keys: std::iter::once(&retailer.name)
                .chain(&retailer.aliases)
                .map(|name| normalize_name(name))
                .collect(),
        })
        .collect();
    list.sort_by(|a, b| a.keys[0].cmp(&b.keys[0]).then_with(|| a.name.cmp(&b.name)));
    list
}

/// The competitors whose name or an alias contains `query`, both through
/// [`normalize_name`] ("home depot" finds "The Home Depot"). A query that
/// normalises to nothing ("", "the") keeps them all.
pub fn filter_competitors<'a>(list: &'a [Competitor], query: &str) -> Vec<&'a Competitor> {
    let query = normalize_name(query);
    list.iter()
        .filter(|c| query.is_empty() || c.keys.iter().any(|key| key.contains(&query)))
        .collect()
}

/// Who sells it, as the form asks.
pub const SELLERS: [(Seller, &str); 3] = [
    (Seller::FirstParty, "The store itself"),
    (Seller::Marketplace, "A marketplace seller"),
    (Seller::Unknown, "Not sure"),
];

/// Stock, as the form asks.
pub const STOCKS: [(InStock, &str); 3] = [
    (InStock::Yes, "In stock"),
    (InStock::No, "Out of stock"),
    (InStock::Unknown, "Not sure"),
];

/// Where it was seen, as the form asks.
pub const CHANNELS: [(OfferChannel, &str); 2] = [
    (OfferChannel::Online, "On its website or app"),
    (
        OfferChannel::LocalAd,
        "In a local store's ad or on its shelf",
    ),
];

/// How the user will show it.
pub const PROOFS: [(ProofForm, &str); 6] = [
    (
        ProofForm::LivePage,
        "The competitor's page, live on my phone",
    ),
    (ProofForm::Screenshot, "A screenshot of the page"),
    (ProofForm::PrintedAd, "A printed ad"),
    (ProofForm::DigitalAd, "A digital ad or circular on my phone"),
    (ProofForm::Printout, "A printed copy of the web page"),
    (ProofForm::Photo, "A photo of the ad or shelf sign"),
];

/// The index in [`PROOFS`] of `form`.
pub fn proof_index(form: ProofForm) -> usize {
    PROOFS.iter().position(|(f, _)| *f == form).unwrap_or(0)
}

/// The words for a proof form.
pub fn proof_label(form: ProofForm) -> &'static str {
    PROOFS[proof_index(form)].1
}

/// What the form collected, read and checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub competitor: RetailerId,
    pub competitor_name: String,
    pub price: Cents,
    pub url: Option<String>,
    pub seller: Seller,
    pub in_stock: InStock,
    pub channel: OfferChannel,
    pub proof: ProofForm,
}

impl Entry {
    /// The typed offer: the shopper says it is the same item, saw it
    /// `now`, and the offer's source is "typed in by you".
    pub fn offer(&self, now: Timestamp) -> Offer {
        Offer {
            competitor: self.competitor.clone(),
            merchant_name: Some(self.competitor_name.clone()),
            seller: self.seller,
            price: self.price,
            shipping: None,
            in_stock: self.in_stock,
            channel: self.channel,
            url: self.url.clone(),
            observed_at: now,
            model: None,
            identity: IdentityBasis::UserAsserted,
            deal_flags: Vec::new(),
            source: SourceId::Typed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pms_policy::{Reason, ReasonCode, Verdict, table};

    use crate::route::OfferId;

    fn price(text: &str) -> Result<Price, String> {
        parse_price(text)
    }

    fn cents(price: Result<Price, String>) -> i64 {
        price.map(|p| p.cents.0).unwrap_or(-1)
    }

    #[test]
    fn whole_dollars_and_cents() {
        assert_eq!(cents(price("12")), 1200);
        assert_eq!(cents(price("$12")), 1200);
        assert_eq!(cents(price("12.5")), 1250);
        assert_eq!(cents(price(" $24.99 ")), 2499);
        assert_eq!(cents(price(".99")), 99);
        assert_eq!(cents(price("12.")), 1200);
        assert_eq!(price("12.99").map(|p| p.rounded), Ok(false));
    }

    #[test]
    fn thousands_separators() {
        assert_eq!(cents(price("$1,299.99")), 129_999);
        assert_eq!(cents(price("1,299")), 129_900);
    }

    #[test]
    fn more_than_two_decimals_round_half_up_with_a_note() {
        for (text, want) in [
            ("1.234", 123),
            ("1.235", 124),
            ("1.2349", 123),
            ("1.239", 124),
            ("1.999", 200),
            ("$1,299.994", 129_999),
            ("$1,299.995", 130_000),
            ("0.005", 1),
            ("0.5000000", 50),
        ] {
            let got = price(text);
            assert_eq!(cents(got.clone()), want, "{text}");
            assert_eq!(got.map(|p| p.rounded), Ok(true), "{text}");
        }
        assert_eq!(
            rounded_note(Cents(124)),
            "More than 2 decimals: rounded to $1.24."
        );
    }

    #[test]
    fn junk_zero_and_negatives_are_refused() {
        for text in [
            "",
            "  ",
            "abc",
            "12abc",
            "$",
            ".",
            "-5",
            "1.2.3",
            "1,2",
            "12,50",
            "1e3",
            "0",
            "0.00",
            "0.004",
            "NaN",
            "1.23x",
            "1.2345.6",
            "99999999999999999999",
        ] {
            let got = price(text);
            assert!(got.is_err(), "{text:?} gave {got:?}");
            assert!(!got.unwrap_err().is_empty());
        }
    }

    #[test]
    fn a_web_address_is_optional_and_checked() {
        assert_eq!(parse_url("  "), Ok(None));
        assert_eq!(
            parse_url(" https://shop.example/x "),
            Ok(Some("https://shop.example/x".to_owned()))
        );
        for bad in [
            "shop.example",
            "javascript:alert(1)",
            "https://a b",
            "ftp://x.y",
        ] {
            assert!(parse_url(bad).is_err(), "{bad}");
        }
    }

    fn line(id: &str, name: &str, ask: Option<i64>, outcome: Option<Outcome>) -> OfferLine {
        let offer = Offer {
            competitor: RetailerId::new("amazon").unwrap(),
            merchant_name: None,
            seller: Seller::FirstParty,
            price: Cents(2999),
            shipping: None,
            in_stock: InStock::Yes,
            channel: OfferChannel::Online,
            url: None,
            observed_at: Timestamp::UNIX_EPOCH,
            model: None,
            identity: IdentityBasis::ExactGtin,
            deal_flags: Vec::new(),
            source: SourceId::SearchApi,
        };
        let verdict = outcome.map(|outcome| {
            let code = match outcome {
                Outcome::WillMatch => ReasonCode::ModelMatched,
                Outcome::CheckFirst => ReasonCode::StockUnconfirmed,
                Outcome::WontMatch => ReasonCode::OutOfStock,
            };
            Verdict {
                outcome,
                reasons: vec![Reason::new(code, "why")],
                suggestions: Vec::new(),
                ask: ask.map(Cents),
                saving: None,
            }
        });
        OfferLine {
            id: OfferId::new(id.to_owned()).unwrap(),
            offer,
            competitor_name: name.to_owned(),
            verdict,
            attribution: "",
            saved: None,
            outdated: false,
            typed_proof: None,
        }
    }

    fn lead_id(lead: &Lead<'_>) -> Option<String> {
        match lead {
            Lead::Ask { line, .. } | Lead::Check { line } => Some(line.id.as_str().to_owned()),
            _ => None,
        }
    }

    #[test]
    fn the_lead_is_the_first_will_match() {
        let offers = [
            line("a", "Target", Some(2500), Some(Outcome::WillMatch)),
            line("b", "Walmart", Some(2600), Some(Outcome::WillMatch)),
            line("c", "Lowe's", None, Some(Outcome::CheckFirst)),
        ];
        let got = lead(&offers, false, true);
        assert_eq!(lead_id(&got), Some("a".to_owned()));
        assert!(matches!(
            got,
            Lead::Ask {
                ask: Cents(2500),
                ..
            }
        ));
        assert_eq!(lead_text(&got, "Best Buy"), "Ask for $25.00 at Best Buy");
        assert_eq!(lead_basis(&offers[0]), "Based on Target's price of $29.99.");
    }

    #[test]
    fn with_no_will_match_the_lead_says_to_check_first() {
        let offers = [
            line("c", "Target", None, Some(Outcome::CheckFirst)),
            line("d", "Walmart", None, Some(Outcome::WontMatch)),
        ];
        let got = lead(&offers, false, true);
        assert_eq!(lead_id(&got), Some("c".to_owned()));
        // The verdict word, then the register (plan 4).
        assert_eq!(
            lead_text(&got, "Best Buy"),
            "Check first: Best Buy may match Target's price; the store decides at the \
             register. Open its card to see what to confirm."
        );
    }

    #[test]
    fn a_will_match_with_no_price_to_ask_for_does_not_lead() {
        let offers = [
            line("a", "Target", None, Some(Outcome::WillMatch)),
            line("c", "Walmart", None, Some(Outcome::CheckFirst)),
        ];
        assert_eq!(lead_id(&lead(&offers, false, true)), Some("c".to_owned()));
    }

    #[test]
    fn with_nothing_to_ask_for_the_lead_waits_or_gives_up() {
        let wont = [line("d", "Walmart", None, Some(Outcome::WontMatch))];
        assert_eq!(lead(&wont, false, false), Lead::Looking);
        assert_eq!(lead(&[], false, false), Lead::Looking);
        assert_eq!(lead(&wont, false, true), Lead::Nothing);
        assert_eq!(lead(&[], false, true), Lead::Nothing);
        assert!(lead_text(&Lead::Nothing, "Target").contains("Target may match"));
    }

    #[test]
    fn with_no_store_the_picker_prompt_leads() {
        let offers = [line("e", "Target", None, None)];
        assert_eq!(lead(&offers, true, true), Lead::PickStore);
        assert_eq!(
            lead_text(&Lead::PickStore, ""),
            "Pick the store you're at to see which prices it may match."
        );
    }

    #[test]
    fn no_lead_text_overclaims() {
        let offers = [
            line("a", "Target", Some(2500), Some(Outcome::WillMatch)),
            line("c", "Lowe's", None, Some(Outcome::CheckFirst)),
        ];
        let leads = [
            lead(&offers, false, true),
            lead(&offers[1..], false, true),
            lead(&[], false, true),
            lead(&[], false, false),
            lead(&offers, true, true),
        ];
        for lead in &leads {
            let words = lead_text(lead, "the store").to_lowercase();
            for banned in [
                "lowest",
                "cheapest",
                "best",
                "guarantee",
                "you'll get",
                "will get",
            ] {
                assert!(!words.contains(banned), "{words}");
            }
        }
    }

    fn names<'a>(found: &[&'a Competitor]) -> Vec<&'a str> {
        found.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn the_competitor_list_is_the_policy_tables_retailers() {
        let list = competitors(table());
        assert!(list.len() >= 40, "{}", list.len());
        let amazon = filter_competitors(&list, "amazon");
        assert_eq!(names(&amazon), ["Amazon"]);
        assert_eq!(amazon[0].id.as_str(), "amazon");
    }

    #[test]
    fn typing_narrows_the_competitors_through_normalize_name() {
        let list = competitors(table());
        // Case, punctuation and "the" don't matter.
        assert_eq!(names(&filter_competitors(&list, "LOWES")), ["Lowe's"]);
        assert_eq!(names(&filter_competitors(&list, "  lowe's ")), ["Lowe's"]);
        let depot = filter_competitors(&list, "the home depot");
        assert!(
            names(&depot).contains(&"The Home Depot"),
            "{:?}",
            names(&depot)
        );
        // An alias finds its retailer.
        assert!(!filter_competitors(&list, "best buy").is_empty());
        // Nothing normal to match keeps everyone; nonsense keeps no one.
        assert_eq!(filter_competitors(&list, "").len(), list.len());
        assert_eq!(filter_competitors(&list, "the").len(), list.len());
        assert!(filter_competitors(&list, "zzzzqqq").is_empty());
        // Sorted by normalised name.
        let all = names(&filter_competitors(&list, ""));
        assert!(all.iter().position(|n| *n == "Amazon") < all.iter().position(|n| *n == "Walmart"));
    }

    #[test]
    fn saved_copies_say_when_and_whether_they_may_be_old() {
        use crate::lookup::Saved;
        let day = jiff::civil::date(2026, 12, 19);
        let saved = |stale| Saved {
            fetched_at: Timestamp::UNIX_EPOCH,
            day,
            stale,
        };
        assert_eq!(saved_words(None), None);
        assert_eq!(
            saved_words(Some(saved(false))).as_deref(),
            Some("Saved copy from 2026-12-19")
        );
        assert_eq!(
            saved_words(Some(saved(true))).as_deref(),
            Some("Saved copy from 2026-12-19, may be out of date")
        );
    }

    #[test]
    fn the_typed_offer_is_the_shoppers_own() {
        let entry = Entry {
            competitor: RetailerId::new("amazon").unwrap(),
            competitor_name: "Amazon".to_owned(),
            price: Cents(2499),
            url: Some("https://www.amazon.com/dp/B000TEST".to_owned()),
            seller: Seller::Marketplace,
            in_stock: InStock::Unknown,
            channel: OfferChannel::LocalAd,
            proof: ProofForm::PrintedAd,
        };
        let now = Timestamp::UNIX_EPOCH;
        let offer = entry.offer(now);
        assert_eq!(offer.source, SourceId::Typed);
        assert_eq!(offer.identity, IdentityBasis::UserAsserted);
        assert_eq!(offer.price, Cents(2499));
        assert_eq!(offer.seller, Seller::Marketplace);
        assert_eq!(offer.channel, OfferChannel::LocalAd);
        assert_eq!(offer.shipping, None);
        assert_eq!(offer.observed_at, now);
        assert_eq!(offer.merchant_name.as_deref(), Some("Amazon"));
    }

    #[test]
    fn every_choice_has_words_and_the_two_channels_are_named_as_asked() {
        assert_eq!(CHANNELS[0].1, "On its website or app");
        assert_eq!(CHANNELS[1].1, "In a local store's ad or on its shelf");
        assert_eq!(CHANNELS[0].0, OfferChannel::Online);
        assert_eq!(CHANNELS[1].0, OfferChannel::LocalAd);
        for form in [
            ProofForm::LivePage,
            ProofForm::Screenshot,
            ProofForm::PrintedAd,
            ProofForm::DigitalAd,
            ProofForm::Printout,
            ProofForm::Photo,
        ] {
            assert_eq!(PROOFS[proof_index(form)].0, form);
            assert!(!proof_label(form).is_empty());
        }
    }
}
