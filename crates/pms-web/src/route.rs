//! Hash routes (docs/PLAN.md 2.1): `#/scan` (the default), `#/p/<gtin14>`,
//! `#/card/<offer-id>`, `#/purchases` and `#/settings`.
//!
//! Pure: [`Route::parse`] reads `location.hash` and [`Route::href`] writes it.
//! The app listens for `hashchange` (see `app.rs`); screens move with
//! [`crate::state::AppState::navigate`] or a plain `<a href=route.href()>`.
//! An unknown hash shows Scan; a product link whose GTIN fails
//! [`pms_core::normalize`] shows Scan with a notice ([`RouteError::notice`]).

use std::fmt;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use pms_core::{Gtin14, GtinError};
use serde::{Deserialize, Serialize};

/// What an offer id keeps unescaped in a hash: RFC 3986's unreserved
/// characters. Everything else, `/`, `%`, `#` and non-ASCII included, is
/// percent-encoded.
const OFFER_ID: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// One screen of the app, with what it shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Route {
    /// The camera and typed entry (T33). The default.
    #[default]
    Scan,
    /// One product's offers and verdicts (T35).
    Product(Gtin14),
    /// The cashier card for one offer (T36).
    Card(OfferId),
    /// Purchases and their price-adjustment windows (T37).
    Purchases,
    /// Settings (T38).
    Settings,
}

impl Route {
    /// Reads a hash, with or without its `#`: `""`, `#/` and `#/scan` are
    /// Scan, `#/p/<code>` is a product (the code goes through
    /// [`pms_core::normalize`], so 12, 13 or 14 digits work), `#/card/<id>`
    /// a card (the id percent-decoded), and `#/purchases` and `#/settings`
    /// their screens. The leading `/` may be left out.
    ///
    /// # Errors
    /// [`RouteError::Unknown`] for anything else, [`RouteError::BadGtin`]
    /// for a product code that isn't a valid GTIN. Either way the app shows
    /// Scan.
    pub fn parse(hash: &str) -> Result<Route, RouteError> {
        let path = hash.strip_prefix('#').unwrap_or(hash);
        let path = path.strip_prefix('/').unwrap_or(path);
        match path {
            "" | "scan" => return Ok(Route::Scan),
            "purchases" => return Ok(Route::Purchases),
            "settings" => return Ok(Route::Settings),
            _ => {}
        }
        if let Some(code) = path.strip_prefix("p/") {
            let code = percent_decode_str(code)
                .decode_utf8()
                .map_err(|_| RouteError::BadGtin(GtinError::NotDigits))?;
            return pms_core::normalize(&code, None)
                .map(Route::Product)
                .map_err(RouteError::BadGtin);
        }
        if let Some(id) = path.strip_prefix("card/") {
            let id = percent_decode_str(id)
                .decode_utf8()
                .map_err(|_| RouteError::Unknown)?;
            return OfferId::new(id).map(Route::Card).ok_or(RouteError::Unknown);
        }
        Err(RouteError::Unknown)
    }

    /// The route's hash, `#` included: what [`Route::parse`] reads back to
    /// this route. Offer ids are percent-encoded.
    pub fn href(&self) -> String {
        match self {
            Route::Scan => "#/scan".to_owned(),
            Route::Product(gtin) => format!("#/p/{gtin}"),
            Route::Card(offer) => {
                format!("#/card/{}", utf8_percent_encode(offer.as_str(), OFFER_ID))
            }
            Route::Purchases => "#/purchases".to_owned(),
            Route::Settings => "#/settings".to_owned(),
        }
    }

    /// The screen's name. The page title starts with it ("Scan – Price
    /// Match Scanner"), and the e2e tests find each screen by that title.
    pub fn name(&self) -> &'static str {
        match self {
            Route::Scan => "Scan",
            Route::Product(_) => "Product",
            Route::Card(_) => "Cashier card",
            Route::Purchases => "Purchases",
            Route::Settings => "Settings",
        }
    }
}

/// Why a hash names no screen.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RouteError {
    /// No screen has that address.
    #[error("no screen has that address")]
    Unknown,
    /// A product link whose code isn't a valid GTIN.
    #[error("the product link's code is not a valid GTIN: {0}")]
    BadGtin(GtinError),
}

impl RouteError {
    /// What to tell the user, if anything: an unknown address goes to Scan
    /// quietly, a bad product link with this notice.
    pub fn notice(&self) -> Option<String> {
        match self {
            RouteError::Unknown => None,
            RouteError::BadGtin(_) => Some(BAD_PRODUCT_LINK.to_owned()),
        }
    }
}

/// The notice for a product link whose barcode number isn't valid.
pub const BAD_PRODUCT_LINK: &str =
    "That product link has a barcode number that isn't valid. Scan the barcode or type its number.";

/// An offer's id: an opaque, non-empty string that the lookup (T34) makes.
/// Hashes carry it percent-encoded ([`Route::href`]).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct OfferId(String);

impl OfferId {
    /// `None` for an empty id.
    pub fn new(id: impl Into<String>) -> Option<OfferId> {
        let id = id.into();
        (!id.is_empty()).then_some(OfferId(id))
    }

    /// The id as given.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An empty string is not an offer id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("an offer id is never empty")]
pub struct EmptyOfferId;

impl TryFrom<String> for OfferId {
    type Error = EmptyOfferId;
    fn try_from(id: String) -> Result<Self, Self::Error> {
        OfferId::new(id).ok_or(EmptyOfferId)
    }
}

impl From<OfferId> for String {
    fn from(id: OfferId) -> Self {
        id.0
    }
}

impl fmt::Display for OfferId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gtin(digits: &str) -> Gtin14 {
        Gtin14::parse(digits).unwrap()
    }

    fn offer(id: &str) -> OfferId {
        OfferId::new(id).unwrap()
    }

    #[test]
    fn every_form_parses() {
        for hash in ["", "#", "#/", "#/scan", "/scan", "scan", "#scan"] {
            assert_eq!(Route::parse(hash), Ok(Route::Scan), "{hash:?}");
        }
        assert_eq!(Route::parse("#/purchases"), Ok(Route::Purchases));
        assert_eq!(Route::parse("#/settings"), Ok(Route::Settings));
        assert_eq!(
            Route::parse("#/p/00012345678905"),
            Ok(Route::Product(gtin("00012345678905")))
        );
        assert_eq!(
            Route::parse("#/card/off-1"),
            Ok(Route::Card(offer("off-1")))
        );
    }

    #[test]
    fn product_codes_are_normalised() {
        // UPC-A, EAN-13 and GTIN-14 spellings of one key.
        for code in [
            "012345678905",
            "0012345678905",
            "00012345678905",
            "%30%30012345678905",
        ] {
            assert_eq!(
                Route::parse(&format!("#/p/{code}")),
                Ok(Route::Product(gtin("00012345678905"))),
                "{code}"
            );
        }
        assert_eq!(
            Route::parse("#/p/4006381333931"),
            Ok(Route::Product(gtin("04006381333931")))
        );
    }

    #[test]
    fn bad_gtins_are_refused_with_a_notice() {
        let cases = [
            ("#/p/", GtinError::NotDigits),
            ("#/p/123", GtinError::NotGtinLength(3)),
            ("#/p/12345670", GtinError::AmbiguousEight),
            ("#/p/abc", GtinError::NotDigits),
            ("#/p/00012345678905/x", GtinError::NotDigits),
            ("#/p/%FF", GtinError::NotDigits),
            ("#/p/0001234567890123", GtinError::NotGtinLength(16)),
            (
                "#/p/00012345678906",
                GtinError::CheckDigit {
                    expected: 5,
                    found: 6,
                },
            ),
        ];
        for (hash, err) in cases {
            let refused = Route::parse(hash).unwrap_err();
            assert_eq!(refused, RouteError::BadGtin(err), "{hash}");
            assert_eq!(refused.notice().as_deref(), Some(BAD_PRODUCT_LINK));
        }
    }

    #[test]
    fn unknown_hashes_go_quietly() {
        for hash in [
            "#/nope",
            "#/SCAN",
            "#/scan/",
            "#/purchases/x",
            "#//scan",
            "#/p",
            "#/card",
            "#/card/",
            "#/card/%FF",
            "#/settings?x=1",
        ] {
            let refused = Route::parse(hash).unwrap_err();
            assert_eq!(refused, RouteError::Unknown, "{hash}");
            assert_eq!(refused.notice(), None);
        }
    }

    #[test]
    fn hrefs() {
        assert_eq!(Route::Scan.href(), "#/scan");
        assert_eq!(Route::Purchases.href(), "#/purchases");
        assert_eq!(Route::Settings.href(), "#/settings");
        assert_eq!(
            Route::Product(gtin("00012345678905")).href(),
            "#/p/00012345678905"
        );
        assert_eq!(
            Route::Card(offer("serper-3_a.b~c")).href(),
            "#/card/serper-3_a.b~c"
        );
    }

    #[test]
    fn offer_ids_are_escaped() {
        assert_eq!(
            Route::Card(offer("a/b c%?#é+&=<\"'>")).href(),
            "#/card/a%2Fb%20c%25%3F%23%C3%A9%2B%26%3D%3C%22%27%3E"
        );
        // A typed id with a raw slash still reads, and is escaped back.
        assert_eq!(Route::parse("#/card/a/b"), Ok(Route::Card(offer("a/b"))));
    }

    #[test]
    fn routes_round_trip() {
        let mut routes = vec![
            Route::Scan,
            Route::Purchases,
            Route::Settings,
            Route::Product(gtin("00012345678905")),
            Route::Product(gtin("04006381333931")),
        ];
        for id in [
            "x",
            "0",
            "open-prices:00012345678905:2026-12-20",
            "a/b/c",
            "%",
            "%25",
            "#/scan",
            " leading and trailing ",
            "<img src=x onerror=alert(1)>",
            "ünïcödé ✓",
            "tab\there",
            "+",
        ] {
            routes.push(Route::Card(offer(id)));
        }
        for route in routes {
            let href = route.href();
            assert!(href.is_ascii(), "{href}");
            assert!(
                !href[1..].contains(['#', ' ', '"', '<', '>', '?']),
                "{href}"
            );
            assert_eq!(Route::parse(&href), Ok(route.clone()), "{href}");
            // Without the '#', as some callers might pass it.
            assert_eq!(Route::parse(&href[1..]), Ok(route), "{href}");
        }
    }

    #[test]
    fn names() {
        assert_eq!(Route::default(), Route::Scan);
        assert_eq!(Route::Scan.name(), "Scan");
        assert_eq!(Route::Product(gtin("00012345678905")).name(), "Product");
        assert_eq!(Route::Card(offer("x")).name(), "Cashier card");
        assert_eq!(Route::Purchases.name(), "Purchases");
        assert_eq!(Route::Settings.name(), "Settings");
    }

    #[test]
    fn offer_ids_are_never_empty() {
        assert_eq!(OfferId::new(""), None);
        assert_eq!(offer("a").as_str(), "a");
        assert_eq!(offer("a").to_string(), "a");
        let id: OfferId = serde_json::from_str("\"k-1\"").unwrap();
        assert_eq!(id, offer("k-1"));
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"k-1\"");
        assert!(serde_json::from_str::<OfferId>("\"\"").is_err());
    }
}
