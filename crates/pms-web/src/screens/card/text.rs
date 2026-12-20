//! What the card says, as plain strings: one function builds every part from
//! the card's data and the policy table, so the words can be tested without a
//! browser. The view in `card.rs` only lays them out.
//!
//! Copy rules: "Ask for", never "You'll get"; never "lowest", "cheapest",
//! "best" or "guaranteed"; the policy's quote is the policy's, verbatim, and
//! when there is none the card shows the policy's URL alone.

use jiff::Timestamp;
use pms_core::{Cents, IdentityBasis, InStock, Offer, Product, Seller, SourceId};
use pms_policy::{Policy, Reason, ReasonCode, SearchKind, Suggestion, Table};

use crate::lookup::CardData;

use super::qr::{self, QrKind, QrTarget};

/// The reasons about proof, which the card gathers under "What to show the
/// cashier".
pub const PROOF_CODES: [ReasonCode; 5] = [
    ReasonCode::ProofNeeded,
    ReasonCode::ScreenshotRefused,
    ReasonCode::ProofFormatRefused,
    ReasonCode::ProofFormatRequired,
    ReasonCode::ProofFormatUnstated,
];

/// A link from a [`Suggestion::CheckOwnSite`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnSiteLink {
    pub label: &'static str,
    pub url: String,
}

/// "Check <store>'s own site", with the engine's words and the store's
/// own search links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnSite {
    pub heading: String,
    pub text: String,
    pub links: Vec<OwnSiteLink>,
}

/// The policy's own words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyWords {
    /// The policy's quote, verbatim. `None` when it has none: the card then
    /// shows the URL alone and writes no quote of its own.
    pub quote: Option<String>,
    /// "Quoted from <where>", when there is a quote.
    pub quoted_from: Option<String>,
    pub url: Option<String>,
    /// Said when the policy page is not on the store's own site.
    pub off_site: Option<String>,
    /// "Policy checked 2026-12-20".
    pub checked: String,
}

/// The QR code's URL and the words about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrWords {
    pub url: String,
    /// What the code opens, in a sentence.
    pub opens: String,
}

/// Every string on the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardText {
    /// "At Best Buy".
    pub at_store: String,
    /// "Ask for $129.99": `None` when the verdict has no price.
    pub ask: Option<String>,
    pub competitor: String,
    pub price: String,
    pub seller: String,
    pub stock: String,
    pub shipping: String,
    /// "Seen 2026-12-19".
    pub seen: String,
    /// "Source: Keepa".
    pub source: String,
    /// The source's credit line, when it asks for one.
    pub attribution: Option<&'static str>,
    pub product_name: Option<String>,
    pub brand: Option<String>,
    /// The model number, which the cashier looks for.
    pub model: Option<String>,
    /// "UPC 012345678905".
    pub barcode: String,
    pub matched_on: String,
    pub policy: PolicyWords,
    /// The proof reasons' own text.
    pub proof: Vec<String>,
    pub own_site: Vec<OwnSite>,
    pub qr: Option<QrWords>,
}

/// The retailer's name as the registry has it, else the id.
fn retailer_name(table: &Table, id: &pms_core::RetailerId) -> String {
    table
        .retailer(id)
        .map_or_else(|| id.to_string(), |r| r.name.clone())
}

/// The competitor as the card names it: the registry's name, else the
/// merchant as the source gave it, else the id.
fn competitor_name(table: &Table, offer: &Offer) -> String {
    if let Some(retailer) = table.retailer(&offer.competitor) {
        return retailer.name.clone();
    }
    offer
        .merchant_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(|| offer.competitor.to_string(), str::to_owned)
}

/// "Ask for $129.99".
pub fn ask_text(ask: Cents) -> String {
    format!("Ask for {ask}")
}

/// Which of the offer's identifiers it matched on.
pub fn matched_on(basis: IdentityBasis) -> &'static str {
    match basis {
        IdentityBasis::ExactModel => "Matched on the model number",
        IdentityBasis::ExactGtin => "Matched on the barcode (UPC); the model number is unconfirmed",
        IdentityBasis::UserAsserted => "You said this is the same item",
        IdentityBasis::Fuzzy => "Matched by its name only",
    }
}

pub fn seller_text(seller: Seller, competitor: &str) -> String {
    match seller {
        Seller::FirstParty => format!("Sold by {competitor} itself"),
        Seller::Marketplace => "Sold by a marketplace seller".to_owned(),
        Seller::Unknown => "Seller not stated".to_owned(),
    }
}

pub fn stock_text(stock: InStock) -> &'static str {
    match stock {
        InStock::Yes => "In stock",
        InStock::No => "Out of stock",
        InStock::Unknown => "Stock not stated",
    }
}

pub fn shipping_text(shipping: Option<Cents>) -> String {
    match shipping {
        None => "Shipping not stated".to_owned(),
        Some(Cents::ZERO) => "Free shipping".to_owned(),
        Some(cost) => format!("Shipping {cost}"),
    }
}

/// The day the offer was seen, in the shopper's own time zone, as
/// "Seen 2026-12-19". `utc_offset_mins` is minutes east of UTC.
pub fn seen_text(observed_at: Timestamp, utc_offset_mins: i32) -> String {
    let offset = jiff::tz::Offset::from_seconds(utc_offset_mins.saturating_mul(60))
        .unwrap_or(jiff::tz::Offset::UTC);
    format!("Seen {}", offset.to_datetime(observed_at).date())
}

/// What a source is called on the card.
pub fn source_name(source: SourceId) -> &'static str {
    match source {
        SourceId::OpenFoodFacts => "Open Food Facts",
        SourceId::OpenProductsFacts => "Open Products Facts",
        SourceId::OpenBeautyFacts => "Open Beauty Facts",
        SourceId::OpenPrices => "Open Prices",
        SourceId::UpcItemDb => "UPCitemdb",
        SourceId::SearchApi => "SearchApi (Google Shopping)",
        SourceId::Serper => "Serper (Google Shopping)",
        SourceId::Keepa => "Keepa",
        SourceId::BestBuy => "Best Buy",
        SourceId::Typed => "typed in by you",
    }
}

/// "UPC 012345678905": the UPC-A when the barcode has one, else the EAN-13
/// ("Barcode"), else all 14 digits.
pub fn barcode_text(product: &Product) -> String {
    let gtin = &product.gtin14;
    if let Some(upc) = gtin.gtin12() {
        format!("UPC {upc}")
    } else if let Some(ean) = gtin.gtin13() {
        format!("Barcode {ean}")
    } else {
        format!("Barcode {}", gtin.as_str())
    }
}

fn policy_words(policy: Option<&Policy>, store: &str) -> Option<PolicyWords> {
    let policy = policy?;
    let url = policy.policy_url.clone();
    let quote = policy
        .quote
        .as_deref()
        .map(str::trim)
        .filter(|quote| !quote.is_empty())
        .map(str::to_owned);
    let quoted_from = quote.is_some().then(|| {
        let from = policy
            .quote_source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(policy.policy_url.as_deref());
        from.map_or_else(
            || "Quoted from the store's policy".to_owned(),
            |from| format!("Quoted from {from}"),
        )
    });
    let off_site = (policy.policy_url_off_site && url.is_some())
        .then(|| format!("This policy page is not on {store}'s own site."));
    Some(PolicyWords {
        quote,
        quoted_from,
        url,
        off_site,
        checked: format!("Policy checked {}", policy.checked),
    })
}

fn own_site(table: &Table, suggestion: &Suggestion) -> OwnSite {
    let Suggestion::CheckOwnSite { store, text, links } = suggestion;
    let links = links
        .iter()
        .filter(|link| link.url.starts_with("https://"))
        .map(|link| OwnSiteLink {
            label: match link.kind {
                SearchKind::Text => "Search by model number or name",
                SearchKind::Upc => "Search by barcode number",
            },
            url: link.url.clone(),
        })
        .collect();
    OwnSite {
        heading: format!("Check {}'s own site", retailer_name(table, store)),
        text: text.clone(),
        links,
    }
}

/// The proof reasons, in rule order.
pub fn proof_reasons(reasons: &[Reason]) -> Vec<&Reason> {
    reasons
        .iter()
        .filter(|r| PROOF_CODES.contains(&r.code))
        .collect()
}

/// What the QR code says it opens.
pub fn qr_words(target: &QrTarget, competitor: &str, product: &Product) -> QrWords {
    let opens = match target.kind {
        QrKind::OfferPage => format!("Opens this offer on {competitor}'s own site."),
        QrKind::SearchModel => format!("Opens {competitor}'s own search for the model number."),
        QrKind::SearchUpc => format!(
            "Opens {competitor}'s own search for the barcode number {}.",
            qr::barcode_digits(product)
        ),
    };
    QrWords {
        url: target.url.clone(),
        opens,
    }
}

/// Every string for `data`'s card. `utc_offset_mins` is the shopper's offset
/// from UTC, which puts the day the offer was seen on their calendar.
pub fn card_text(table: &Table, data: &CardData, utc_offset_mins: i32) -> CardText {
    let CardData {
        store,
        product,
        offer,
        verdict,
    } = data;
    let store_name = retailer_name(table, store);
    let competitor = competitor_name(table, offer);
    let policy = policy_words(table.policy(store), &store_name).unwrap_or_else(|| PolicyWords {
        quote: None,
        quoted_from: None,
        url: None,
        off_site: None,
        checked: "No researched policy for this store".to_owned(),
    });
    let clean = |text: &Option<String>| {
        text.as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let qr =
        qr::qr_target(table, offer, product).map(|target| qr_words(&target, &competitor, product));
    CardText {
        at_store: format!("At {store_name}"),
        ask: verdict.ask.map(ask_text),
        price: offer.price.to_string(),
        seller: seller_text(offer.seller, &competitor),
        stock: stock_text(offer.in_stock).to_owned(),
        shipping: shipping_text(offer.shipping),
        seen: seen_text(offer.observed_at, utc_offset_mins),
        source: format!("Source: {}", source_name(offer.source)),
        attribution: Some(pms_sources::attribution(offer.source)).filter(|a| !a.is_empty()),
        product_name: clean(&product.name),
        brand: clean(&product.brand),
        model: qr::model_text(product, offer).map(str::to_owned),
        barcode: barcode_text(product),
        matched_on: matched_on(offer.identity).to_owned(),
        policy,
        proof: proof_reasons(&verdict.reasons)
            .into_iter()
            .map(|r| r.text.clone())
            .collect(),
        own_site: verdict
            .suggestions
            .iter()
            .map(|s| own_site(table, s))
            .collect(),
        qr,
        competitor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pms_core::{Channel, Gtin14, RetailerId};
    use pms_policy::{Ctx, Outcome, SearchLink, Verdict, evaluate, table};

    fn id(s: &str) -> RetailerId {
        RetailerId::new(s).unwrap()
    }

    fn data() -> CardData {
        let mut product = Product::bare(Gtin14::parse("00012345678905").unwrap());
        product.name = Some("Wireless headphones".to_owned());
        product.brand = Some("Sony".to_owned());
        product.model = Some("WH-1000XM5".to_owned());
        let offer = Offer {
            competitor: id("amazon"),
            merchant_name: Some("Amazon.com".to_owned()),
            seller: Seller::FirstParty,
            price: Cents(27_999),
            shipping: Some(Cents::ZERO),
            in_stock: InStock::Yes,
            channel: pms_core::OfferChannel::Online,
            url: Some("https://www.amazon.com/dp/B09XS7JWHH?tag=x-20".to_owned()),
            observed_at: "2026-12-19T23:30:00Z".parse().unwrap(),
            model: None,
            identity: IdentityBasis::ExactModel,
            deal_flags: Vec::new(),
            source: SourceId::Keepa,
        };
        let day = jiff::civil::date(2026, 12, 20);
        let ctx = Ctx::new(
            day,
            "2026-12-20T12:00:00Z".parse().unwrap(),
            Channel::InStore,
        );
        let verdict = evaluate(table(), &id("best-buy"), &offer, &product, &ctx);
        CardData {
            store: id("best-buy"),
            product,
            offer,
            verdict,
        }
    }

    #[test]
    fn the_whole_card_in_words() {
        let text = card_text(table(), &data(), 0);
        assert_eq!(text.at_store, "At Best Buy");
        assert_eq!(text.competitor, "Amazon");
        assert_eq!(text.price, "$279.99");
        assert_eq!(text.seller, "Sold by Amazon itself");
        assert_eq!(text.stock, "In stock");
        assert_eq!(text.shipping, "Free shipping");
        assert_eq!(text.seen, "Seen 2026-12-19");
        assert_eq!(text.source, "Source: Keepa");
        assert_eq!(text.attribution, Some("Data by Keepa"));
        assert_eq!(text.model.as_deref(), Some("WH-1000XM5"));
        assert_eq!(text.barcode, "UPC 012345678905");
        assert_eq!(text.matched_on, "Matched on the model number");
        let qr = text.qr.unwrap();
        assert_eq!(qr.url, "https://www.amazon.com/dp/B09XS7JWHH");
        assert_eq!(qr.opens, "Opens this offer on Amazon's own site.");
    }

    #[test]
    fn the_ask_is_the_verdicts_and_absent_when_it_has_none() {
        let mut data = data();
        data.verdict.ask = Some(Cents(26_599));
        let text = card_text(table(), &data, 0);
        assert_eq!(text.ask.as_deref(), Some("Ask for $265.99"));
        data.verdict.ask = None;
        assert_eq!(card_text(table(), &data, 0).ask, None);
        assert_eq!(ask_text(Cents(100_000)), "Ask for $1,000.00");
    }

    #[test]
    fn the_day_seen_follows_the_shoppers_time_zone() {
        let seen: Timestamp = "2026-12-20T02:30:00Z".parse().unwrap();
        assert_eq!(seen_text(seen, 0), "Seen 2026-12-20");
        // UTC-5: still the evening of the 19th.
        assert_eq!(seen_text(seen, -300), "Seen 2026-12-19");
        assert_eq!(seen_text(seen, 14 * 60), "Seen 2026-12-20");
    }

    #[test]
    fn the_policys_own_words_come_verbatim_with_their_date() {
        let policy = table().policy(&id("best-buy")).unwrap();
        let words = policy_words(Some(policy), "Best Buy").unwrap();
        assert_eq!(words.quote.as_deref(), policy.quote.as_deref());
        assert!(words.quote.is_some());
        assert_eq!(words.url, policy.policy_url);
        assert_eq!(words.checked, format!("Policy checked {}", policy.checked));
        assert!(words.quoted_from.unwrap().starts_with("Quoted from "));
        assert_eq!(words.off_site, None);
    }

    #[test]
    fn with_no_quote_the_url_stands_alone() {
        let mut policy = table().policy(&id("best-buy")).unwrap().clone();
        policy.quote = None;
        policy.quote_source = Some("a source".to_owned());
        let words = policy_words(Some(&policy), "Best Buy").unwrap();
        assert_eq!(words.quote, None);
        assert_eq!(words.quoted_from, None);
        assert_eq!(words.url, policy.policy_url);
        // A blank quote is no quote.
        policy.quote = Some("  ".to_owned());
        assert_eq!(policy_words(Some(&policy), "Best Buy").unwrap().quote, None);
    }

    #[test]
    fn a_quote_names_its_source_else_the_policy_url() {
        let mut policy = table().policy(&id("best-buy")).unwrap().clone();
        policy.quote_source = Some("https://archive.example/policy".to_owned());
        let words = policy_words(Some(&policy), "Best Buy").unwrap();
        assert_eq!(
            words.quoted_from.as_deref(),
            Some("Quoted from https://archive.example/policy")
        );
        policy.quote_source = None;
        policy.policy_url = None;
        let words = policy_words(Some(&policy), "Best Buy").unwrap();
        assert_eq!(
            words.quoted_from.as_deref(),
            Some("Quoted from the store's policy")
        );
    }

    #[test]
    fn an_off_site_policy_page_is_said_so() {
        let mut policy = table().policy(&id("best-buy")).unwrap().clone();
        policy.policy_url_off_site = true;
        let words = policy_words(Some(&policy), "Best Buy").unwrap();
        assert_eq!(
            words.off_site.as_deref(),
            Some("This policy page is not on Best Buy's own site.")
        );
    }

    #[test]
    fn a_store_with_no_policy_says_so_and_invents_nothing() {
        let mut data = data();
        data.store = id("not-a-store");
        let text = card_text(table(), &data, 0);
        assert_eq!(text.at_store, "At not-a-store");
        assert_eq!(text.policy.quote, None);
        assert_eq!(text.policy.url, None);
        assert_eq!(text.policy.checked, "No researched policy for this store");
    }

    #[test]
    fn proof_reasons_are_gathered_in_rule_order() {
        let reasons = vec![
            Reason::new(ReasonCode::ModelMatched, "model"),
            Reason::new(ReasonCode::ProofNeeded, "need"),
            Reason::new(ReasonCode::ShippingUnknown, "ship"),
            Reason::new(ReasonCode::ProofFormatRefused, "refused"),
            Reason::new(ReasonCode::ScreenshotRefused, "shot"),
            Reason::new(ReasonCode::ProofFormatRequired, "required"),
            Reason::new(ReasonCode::ProofFormatUnstated, "unstated"),
        ];
        let texts: Vec<&str> = proof_reasons(&reasons)
            .into_iter()
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(texts, ["need", "refused", "shot", "required", "unstated"]);
        for code in ReasonCode::ALL {
            let is_proof = PROOF_CODES.contains(&code);
            let reasons = [Reason::new(code, "x")];
            assert_eq!(
                proof_reasons(&reasons).len(),
                usize::from(is_proof),
                "{code:?}"
            );
        }
    }

    #[test]
    fn an_own_site_suggestion_shows_with_its_links() {
        let mut data = data();
        data.verdict.suggestions = vec![Suggestion::CheckOwnSite {
            store: id("best-buy"),
            text: "Best Buy matches its own website's prices: look this item up there.".to_owned(),
            links: vec![
                SearchLink {
                    kind: SearchKind::Text,
                    url: "https://www.bestbuy.com/site/searchpage.jsp?st=WH-1000XM5".to_owned(),
                    verified: false,
                },
                SearchLink {
                    kind: SearchKind::Upc,
                    url: "https://www.bestbuy.com/site/searchpage.jsp?st=012345678905".to_owned(),
                    verified: false,
                },
                SearchLink {
                    kind: SearchKind::Upc,
                    url: "javascript:alert(1)".to_owned(),
                    verified: false,
                },
            ],
        }];
        let text = card_text(table(), &data, 0);
        assert_eq!(text.own_site.len(), 1);
        let site = &text.own_site[0];
        assert_eq!(site.heading, "Check Best Buy's own site");
        assert!(site.text.starts_with("Best Buy matches"));
        // Only https links become links.
        let labels: Vec<&str> = site.links.iter().map(|l| l.label).collect();
        assert_eq!(
            labels,
            ["Search by model number or name", "Search by barcode number"]
        );
        assert!(site.links.iter().all(|l| l.url.starts_with("https://")));
    }

    #[test]
    fn each_identity_basis_says_what_it_matched_on() {
        assert_eq!(
            matched_on(IdentityBasis::ExactModel),
            "Matched on the model number"
        );
        assert!(matched_on(IdentityBasis::ExactGtin).starts_with("Matched on the barcode"));
        assert_eq!(
            matched_on(IdentityBasis::UserAsserted),
            "You said this is the same item"
        );
        assert_eq!(matched_on(IdentityBasis::Fuzzy), "Matched by its name only");
    }

    #[test]
    fn small_words() {
        assert_eq!(
            seller_text(Seller::Marketplace, "Amazon"),
            "Sold by a marketplace seller"
        );
        assert_eq!(seller_text(Seller::Unknown, "Amazon"), "Seller not stated");
        assert_eq!(stock_text(InStock::No), "Out of stock");
        assert_eq!(stock_text(InStock::Unknown), "Stock not stated");
        assert_eq!(shipping_text(None), "Shipping not stated");
        assert_eq!(shipping_text(Some(Cents(599))), "Shipping $5.99");
        assert_eq!(source_name(SourceId::Typed), "typed in by you");
    }

    #[test]
    fn a_merchant_the_registry_lacks_is_named_as_the_source_gave_it() {
        let mut data = data();
        data.offer.competitor = id("some-shop");
        data.offer.merchant_name = Some("  Some Shop  ".to_owned());
        assert_eq!(card_text(table(), &data, 0).competitor, "Some Shop");
        data.offer.merchant_name = None;
        assert_eq!(card_text(table(), &data, 0).competitor, "some-shop");
    }

    #[test]
    fn a_typed_offer_has_no_credit_line_and_the_barcode_names_its_kind() {
        let mut data = data();
        data.offer.source = SourceId::Typed;
        assert_eq!(card_text(table(), &data, 0).attribution, None);
        // An EAN-13 barcode isn't called a UPC.
        data.product = Product::bare(Gtin14::parse("04006381333931").unwrap());
        assert_eq!(
            card_text(table(), &data, 0).barcode,
            "Barcode 4006381333931"
        );
        assert_eq!(card_text(table(), &data, 0).model, None);
    }

    /// Nothing the card says over-claims (FTC 16 CFR 233): checked on the
    /// strings this file writes, with every outcome.
    #[test]
    fn the_cards_own_words_never_overclaim() {
        let mut data = data();
        let mut said = String::new();
        for outcome in [Outcome::WillMatch, Outcome::CheckFirst, Outcome::WontMatch] {
            data.verdict = Verdict {
                outcome,
                ..data.verdict.clone()
            };
            let text = card_text(table(), &data, 0);
            said.push_str(&format!(
                "{} {} {} {} {} {} {} {} {}\n",
                text.at_store,
                text.ask.unwrap_or_default(),
                text.seller,
                text.stock,
                text.shipping,
                text.seen,
                text.source,
                text.matched_on,
                text.qr.map(|q| q.opens).unwrap_or_default(),
            ));
        }
        for basis in [
            IdentityBasis::ExactGtin,
            IdentityBasis::ExactModel,
            IdentityBasis::UserAsserted,
            IdentityBasis::Fuzzy,
        ] {
            said.push_str(matched_on(basis));
        }
        let said = said.to_lowercase();
        for banned in [
            "lowest",
            "cheapest",
            "best price",
            "guarantee",
            "you'll get",
            "you will get",
        ] {
            assert!(!said.contains(banned), "{banned}: {said}");
        }
    }
}
