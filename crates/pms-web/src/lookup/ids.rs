//! Offer ids (the `#/card/<offer-id>` route): `{gtin14}/{source}/{hash}`
//! for an offer in a source's saved price list and `{gtin14}/typed/{id}` for
//! a price the user typed.
//!
//! The store can't look an offer up by id, so the id names its list. The
//! hash is FNV-1a (64-bit, 16 lower-case hex digits) over the offer's
//! competitor, price, link and `observed_at`, never its position, so a
//! refreshed list keeps the ids of the offers that didn't change. GTINs,
//! source names and hex are all URL-safe: nothing is percent-encoded.

use pms_core::{Gtin14, Offer, SourceId};

use crate::route::OfferId;
use crate::store::TypedPriceRecord;

/// Where an offer id points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OfferKey {
    pub gtin: Gtin14,
    pub source: SourceId,
    /// The offer's hash in its source's list or, for a typed price, the
    /// typed price's record id.
    pub part: String,
}

/// Every source, with its name in ids (its serde name, as the store's keys
/// use it).
const SLUGS: [(SourceId, &str); 10] = [
    (SourceId::OpenFoodFacts, "open_food_facts"),
    (SourceId::OpenProductsFacts, "open_products_facts"),
    (SourceId::OpenBeautyFacts, "open_beauty_facts"),
    (SourceId::OpenPrices, "open_prices"),
    (SourceId::UpcItemDb, "upc_item_db"),
    (SourceId::SearchApi, "search_api"),
    (SourceId::Serper, "serper"),
    (SourceId::Keepa, "keepa"),
    (SourceId::BestBuy, "best_buy"),
    (SourceId::Typed, "typed"),
];

/// `source`'s name in ids.
pub(crate) fn slug(source: SourceId) -> &'static str {
    SLUGS
        .iter()
        .find(|(id, _)| *id == source)
        .map_or("typed", |(_, slug)| slug)
}

fn from_slug(slug: &str) -> Option<SourceId> {
    SLUGS
        .iter()
        .find(|(_, name)| *name == slug)
        .map(|(id, _)| *id)
}

/// FNV-1a, 64-bit: stable across releases, unlike std's hasher.
#[derive(Clone, Copy)]
struct Fnv(u64);

impl Fnv {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    fn new() -> Self {
        Self(Self::OFFSET)
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    /// Writes one field and a unit separator, so fields can't run together.
    fn field(&mut self, bytes: &[u8]) {
        self.write(bytes);
        self.write(&[0x1f]);
    }
}

/// The offer's hash: FNV-1a over its competitor, price, link and
/// `observed_at`, as 16 lower-case hex digits.
pub(crate) fn offer_hash(offer: &Offer) -> String {
    let mut fnv = Fnv::new();
    fnv.field(offer.competitor.as_str().as_bytes());
    fnv.field(offer.price.0.to_string().as_bytes());
    match &offer.url {
        Some(url) => {
            fnv.field(b"1");
            fnv.field(url.as_bytes());
        }
        None => fnv.field(b"0"),
    }
    fnv.field(offer.observed_at.as_nanosecond().to_string().as_bytes());
    format!("{:016x}", fnv.0)
}

/// The id of `offer` in `source`'s list for `gtin`.
pub(crate) fn offer_id(gtin: &Gtin14, source: SourceId, offer: &Offer) -> Option<OfferId> {
    OfferId::new(format!(
        "{}/{}/{}",
        gtin.as_str(),
        slug(source),
        offer_hash(offer)
    ))
}

/// The id of the typed price whose record id is `id`.
pub(crate) fn typed_id(gtin: &Gtin14, id: &str) -> Option<OfferId> {
    OfferId::new(format!("{}/{}/{id}", gtin.as_str(), slug(SourceId::Typed)))
}

fn is_hash(text: &str) -> bool {
    text.len() == 16
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A typed price's record id: 1 to 64 of `A–Z a–z 0–9 _ -` (the store's
/// rule).
fn is_record_id(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Reads an offer id. `None` unless it is exactly three parts: a valid
/// GTIN-14, a source's name, and a hash (or, for `typed`, a record id).
pub(crate) fn parse(id: &OfferId) -> Option<OfferKey> {
    let mut parts = id.as_str().split('/');
    let (Some(gtin), Some(source), Some(part), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let gtin = Gtin14::parse(gtin).ok()?;
    let source = from_slug(source)?;
    let valid = match source {
        SourceId::Typed => is_record_id(part),
        _ => is_hash(part),
    };
    valid.then(|| OfferKey {
        gtin,
        source,
        part: part.to_owned(),
    })
}

/// The store key of the typed price `id` names, or `None` unless `id` is
/// a typed price's.
pub(crate) fn typed_key(id: &OfferId) -> Option<String> {
    parse(id)
        .filter(|key| key.source == SourceId::Typed)
        .map(|key| format!("{}{}", TypedPriceRecord::prefix_for(&key.gtin), key.part))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;
    use pms_core::{Cents, IdentityBasis, InStock, OfferChannel, RetailerId, Seller};

    fn fnv(text: &str) -> u64 {
        let mut fnv = Fnv::new();
        fnv.write(text.as_bytes());
        fnv.0
    }

    fn offer(price: i64, url: Option<&str>) -> Offer {
        Offer {
            competitor: RetailerId::new("amazon").unwrap(),
            merchant_name: Some("Amazon.com".to_owned()),
            seller: Seller::Unknown,
            price: Cents(price),
            shipping: None,
            in_stock: InStock::Unknown,
            channel: OfferChannel::Online,
            url: url.map(str::to_owned),
            observed_at: Timestamp::from_second(1_797_000_000).unwrap(),
            model: None,
            identity: IdentityBasis::Fuzzy,
            deal_flags: Vec::new(),
            source: SourceId::SearchApi,
        }
    }

    fn gtin() -> Gtin14 {
        Gtin14::parse("00012345678905").unwrap()
    }

    #[test]
    fn fnv_1a_64_matches_its_reference_vectors() {
        assert_eq!(fnv(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv("foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn slugs_are_the_serde_names() {
        for (source, slug_text) in SLUGS {
            assert_eq!(
                serde_json::to_value(source).unwrap(),
                serde_json::Value::String(slug_text.to_owned())
            );
            assert_eq!(slug(source), slug_text);
            assert_eq!(from_slug(slug_text), Some(source));
        }
    }

    #[test]
    fn the_hash_depends_on_what_the_offer_says_not_where_it_sits() {
        let plain = offer(27_999, Some("https://www.amazon.com/dp/B0"));
        let hash = offer_hash(&plain);
        assert_eq!(hash.len(), 16);
        assert!(is_hash(&hash));
        // Fields outside the hash change nothing.
        let mut other = plain.clone();
        other.merchant_name = None;
        other.in_stock = InStock::Yes;
        assert_eq!(offer_hash(&other), hash);
        // Each hashed field changes it.
        assert_ne!(
            offer_hash(&offer(27_998, Some("https://www.amazon.com/dp/B0"))),
            hash
        );
        assert_ne!(offer_hash(&offer(27_999, None)), hash);
        assert_ne!(
            offer_hash(&offer(27_999, Some(""))),
            offer_hash(&offer(27_999, None))
        );
        let mut later = plain.clone();
        later.observed_at = Timestamp::from_second(1_797_000_001).unwrap();
        assert_ne!(offer_hash(&later), hash);
        let mut elsewhere = plain;
        elsewhere.competitor = RetailerId::new("walmart").unwrap();
        assert_ne!(offer_hash(&elsewhere), hash);
    }

    #[test]
    fn ids_round_trip() {
        let offer = offer(27_999, None);
        let id = offer_id(&gtin(), SourceId::SearchApi, &offer).unwrap();
        assert_eq!(
            id.as_str(),
            format!("00012345678905/search_api/{}", offer_hash(&offer))
        );
        assert_eq!(
            parse(&id),
            Some(OfferKey {
                gtin: gtin(),
                source: SourceId::SearchApi,
                part: offer_hash(&offer),
            })
        );
        let typed = typed_id(&gtin(), "1797000000123").unwrap();
        assert_eq!(typed.as_str(), "00012345678905/typed/1797000000123");
        assert_eq!(
            parse(&typed),
            Some(OfferKey {
                gtin: gtin(),
                source: SourceId::Typed,
                part: "1797000000123".to_owned(),
            })
        );
    }

    #[test]
    fn a_typed_prices_id_gives_its_store_key() {
        let typed = typed_id(&gtin(), "1797000000123").unwrap();
        assert_eq!(
            typed_key(&typed).as_deref(),
            Some("00012345678905/1797000000123")
        );
        let found = offer_id(&gtin(), SourceId::OpenPrices, &offer(999, None)).unwrap();
        assert_eq!(typed_key(&found), None);
    }

    #[test]
    fn ids_that_dont_split_into_three_parts_are_refused() {
        let refused = [
            "test-fixture-card",
            "a/b",
            "00012345678905/search_api",
            "00012345678905/search_api/0123456789abcdef/x",
            "00012345678906/search_api/0123456789abcdef",
            "012345678905/search_api/0123456789abcdef",
            "00012345678905/google/0123456789abcdef",
            "00012345678905/search_api/0123456789ABCDEF",
            "00012345678905/search_api/0123456789abcde",
            "00012345678905/search_api/",
            "00012345678905/typed/",
            "00012345678905/typed/a b",
            "00012345678905/typed/%41",
            "<img src=x onerror=alert(1)>",
        ];
        for text in refused {
            let id = OfferId::new(text).unwrap();
            assert_eq!(parse(&id), None, "{text}");
        }
        let ok = OfferId::new("00012345678905/best_buy/0123456789abcdef").unwrap();
        assert!(parse(&ok).is_some());
    }
}
