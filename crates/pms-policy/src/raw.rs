//! The research JSON, mirrored as written (`data/research/*.json`, docs/PLAN.md
//! 3.2): one [`Retailer`] per row, with exactly its 21 keys.
//!
//! Parsing is strict. A key that is unknown, missing or repeated is an error
//! (serde_json would otherwise keep the last of two equal keys silently), and
//! so is a value of the wrong JSON type. Checks on the values themselves (ids,
//! dates, URLs, consistency) belong to [`crate::validate`], which collects
//! every failure instead of stopping at the first.
//!
//! Null semantics, from the conventions sections of the research notes:
//! - `null` means not stated, not found, unknown or not applicable.
//! - `onlineCompetitors: []` means the retailer matches but names no sites,
//!   or says it doesn't match; `null` means its matching is unknown.
//! - A window of `0` means no adjustment after purchase (only at the time of
//!   purchase); `null` means not stated.
//! - `excluded` and `requirements` are `null` when the retailer publishes
//!   neither.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};

/// One research row.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Retailer {
    pub id: String,
    pub name: String,
    pub categories: Vec<String>,
    /// `None`: unknown whether the retailer matches competitors.
    #[serde(deserialize_with = "present")]
    pub matches_competitors: Option<bool>,
    /// The store matches its own website's price.
    #[serde(deserialize_with = "present")]
    pub matches_own_online: Option<bool>,
    /// `Some([])`: matches but names no sites, or doesn't match. `None`:
    /// matching unknown.
    #[serde(deserialize_with = "present")]
    pub online_competitors: Option<Vec<Competitor>>,
    /// Any local store's price or ad can qualify, not only a named list.
    #[serde(deserialize_with = "present")]
    pub local_competitor_ads: Option<bool>,
    #[serde(deserialize_with = "present")]
    pub excluded: Option<Vec<String>>,
    #[serde(deserialize_with = "present")]
    pub requirements: Option<Vec<String>>,
    /// Days after purchase; `Some(0)`: none after purchase.
    #[serde(deserialize_with = "present")]
    pub own_price_drop_window_days: Option<i64>,
    /// Days after purchase; `Some(0)`: only at the time of purchase.
    #[serde(deserialize_with = "present")]
    pub competitor_price_drop_window_days: Option<i64>,
    #[serde(deserialize_with = "present")]
    pub limits: Option<String>,
    #[serde(deserialize_with = "present")]
    pub holiday2026: Option<Holiday2026>,
    /// A match of any kind can be asked for on a store purchase.
    #[serde(deserialize_with = "present")]
    pub in_store: Option<bool>,
    /// A match of any kind can be asked for on an online order.
    #[serde(deserialize_with = "present")]
    pub online: Option<bool>,
    #[serde(deserialize_with = "present")]
    pub how_to_request: Option<String>,
    #[serde(deserialize_with = "present")]
    pub policy_url: Option<String>,
    /// `YYYY-MM-DD`, checked by validation.
    #[serde(deserialize_with = "present")]
    pub policy_updated: Option<String>,
    /// `YYYY-MM-DD`, checked by validation.
    pub checked: String,
    /// An exact sentence from the page at `policyUrl`, unless `notes` names
    /// another source.
    #[serde(deserialize_with = "present")]
    pub quote: Option<String>,
    pub notes: String,
}

/// One entry of `onlineCompetitors`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Competitor {
    pub name: String,
    /// `None` for generic entries ("Any retailer") and for named stores whose
    /// domain the research didn't know.
    #[serde(deserialize_with = "present")]
    pub domain: Option<String>,
    #[serde(deserialize_with = "present")]
    pub conditions: Option<String>,
}

/// `holiday2026`: an object with dates, or a free-text note (Home Depot's).
/// `null` is the field's `None`. Untagged: the JSON shape picks the variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holiday2026 {
    Holiday(Holiday),
    Note(String),
}

/// A holiday price-adjustment window. Dates are `YYYY-MM-DD`, checked by
/// validation.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Holiday {
    pub purchase_start: String,
    pub purchase_end: String,
    pub price_drop_through: String,
    /// `None`: no claim deadline published.
    #[serde(deserialize_with = "present")]
    pub claim_by: Option<String>,
    #[serde(deserialize_with = "present")]
    pub competitors_included: Option<bool>,
}

/// The rows of one research file.
///
/// # Errors
/// The first structural problem, with its line and column: invalid JSON, a
/// repeated key anywhere, or a key that is unknown, missing or of the wrong
/// type.
pub fn parse(text: &str) -> Result<Vec<Retailer>, serde_json::Error> {
    serde_json::from_str::<Strict>(text)?;
    serde_json::from_str(text)
}

impl Retailer {
    /// Every string value of the row: the text overlay pins must occur in.
    pub fn texts(&self) -> Vec<&str> {
        let mut out: Vec<&str> = vec![self.id.as_str(), self.name.as_str()];
        out.extend(self.categories.iter().map(String::as_str));
        for c in self.online_competitors.iter().flatten() {
            out.push(&c.name);
            out.extend(c.domain.as_deref());
            out.extend(c.conditions.as_deref());
        }
        out.extend(self.excluded.iter().flatten().map(String::as_str));
        out.extend(self.requirements.iter().flatten().map(String::as_str));
        out.extend(self.limits.as_deref());
        if let Some(Holiday2026::Note(note)) = &self.holiday2026 {
            out.push(note);
        }
        out.extend(self.how_to_request.as_deref());
        out.extend(self.policy_url.as_deref());
        out.extend(self.quote.as_deref());
        out.push(&self.notes);
        out
    }
}

/// Requires the key to be present even when its type is an `Option`: serde
/// fills a missing `Option` field with `None` unless the field has its own
/// `deserialize_with`.
fn present<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer)
}

impl<'de> Deserialize<'de> for Holiday2026 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HolidayVisitor;
        impl<'de> Visitor<'de> for HolidayVisitor {
            type Value = Holiday2026;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a holiday object, a note or null")
            }
            fn visit_str<E: de::Error>(self, note: &str) -> Result<Holiday2026, E> {
                Ok(Holiday2026::Note(note.to_owned()))
            }
            fn visit_string<E: de::Error>(self, note: String) -> Result<Holiday2026, E> {
                Ok(Holiday2026::Note(note))
            }
            // Written out rather than `#[serde(untagged)]` so a bad key inside
            // the object is reported as such, not as "no variant matched".
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Holiday2026, A::Error> {
                Holiday::deserialize(de::value::MapAccessDeserializer::new(map))
                    .map(Holiday2026::Holiday)
            }
        }
        deserializer.deserialize_any(HolidayVisitor)
    }
}

/// Any JSON value, read only to refuse a key repeated in any object.
struct Strict;

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Strict;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_str<E>(self, _: &str) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_unit<E>(self) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
        while seq.next_element::<Strict>()?.is_some() {}
        Ok(Strict)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
        let mut seen = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                return Err(de::Error::custom(format!("duplicate key {key:?}")));
            }
            map.next_value::<Strict>()?;
        }
        Ok(Strict)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: &str = r#"{"id": "x", "name": "X", "categories": ["c"],
        "matchesCompetitors": null, "matchesOwnOnline": null, "onlineCompetitors": null,
        "localCompetitorAds": null, "excluded": null, "requirements": null,
        "ownPriceDropWindowDays": null, "competitorPriceDropWindowDays": null,
        "limits": null, "holiday2026": HOLIDAY, "inStore": null, "online": null,
        "howToRequest": null, "policyUrl": null, "policyUpdated": null,
        "checked": "2026-12-20", "quote": null, "notes": "n"}"#;

    fn row(holiday: &str) -> String {
        format!("[{}]", ROW.replace("HOLIDAY", holiday))
    }

    #[test]
    fn holiday_is_null_an_object_or_a_note() {
        assert_eq!(parse(&row("null")).unwrap()[0].holiday2026, None);
        let note = parse(&row(r#""No 2026 guarantee""#)).unwrap();
        assert_eq!(
            note[0].holiday2026,
            Some(Holiday2026::Note("No 2026 guarantee".into()))
        );
        let object = parse(&row(
            r#"{"purchaseStart": "2026-11-01", "purchaseEnd": "2026-12-24",
                "priceDropThrough": "2026-12-24", "claimBy": null, "competitorsIncluded": false}"#,
        ))
        .unwrap();
        assert!(matches!(
            object[0].holiday2026,
            Some(Holiday2026::Holiday(_))
        ));
    }

    #[test]
    fn a_bad_key_inside_the_holiday_is_named() {
        let err = parse(&row(
            r#"{"purchaseStart": "2026-11-01", "purchaseEnd": "2026-12-24",
                "priceDropThrough": "2026-12-24", "claimDate": null, "competitorsIncluded": false}"#,
        ))
        .unwrap_err()
        .to_string();
        assert!(err.contains("unknown field `claimDate`"), "{err}");
    }

    #[test]
    fn every_key_must_be_present() {
        let text = row("null").replace(r#""limits": null,"#, "");
        let err = parse(&text).unwrap_err().to_string();
        assert!(err.contains("missing field `limits`"), "{err}");
    }

    #[test]
    fn repeated_keys_are_refused_at_any_depth() {
        let top = row("null").replace(r#""notes": "n""#, r#""notes": "n", "notes": "m""#);
        let err = parse(&top).unwrap_err().to_string();
        assert!(err.contains("duplicate key \"notes\""), "{err}");
        let nested = row(r#"{"a": {"b": 1, "b": 2}}"#);
        let err = parse(&nested).unwrap_err().to_string();
        assert!(err.contains("duplicate key \"b\""), "{err}");
    }
}
