//! GTINs. The type is fixed here so other crates can use it; normalising
//! scans and typed codes, classes and per-source spellings are task T10
//! (docs/PLAN.md 1.3 step 3 and 7.1).

use std::fmt;

use serde::{Deserialize, Serialize};

/// A valid 14-digit GTIN key: 14 ASCII digits whose last digit is the GS1
/// mod-10 check digit of the other 13.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Gtin14(String);

/// Why a code is not a valid GTIN.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GtinError {
    #[error("a GTIN-14 has 14 digits, not {0}")]
    Length(usize),
    #[error("a GTIN holds digits only")]
    NotDigits,
    #[error("check digit is {found}, expected {expected}")]
    CheckDigit { expected: u8, found: u8 },
}

/// The GS1 mod-10 check digit for `body` (the digits before the check digit),
/// counting weights 3, 1, 3… from the right.
pub fn check_digit(body: &[u8]) -> u8 {
    let sum: u32 = body
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| u32::from(*d) * if i.is_multiple_of(2) { 3 } else { 1 })
        .sum();
    // `sum % 10` is below 10, so the cast can't truncate.
    ((10 - sum % 10) % 10) as u8
}

impl Gtin14 {
    /// Checks a 14-digit key.
    pub fn parse(s: &str) -> Result<Self, GtinError> {
        if s.len() != 14 {
            return Err(GtinError::Length(s.len()));
        }
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(GtinError::NotDigits);
        }
        let digits: Vec<u8> = s.bytes().map(|b| b - b'0').collect();
        let (body, last) = digits.split_at(13);
        let expected = check_digit(body);
        let found = last[0];
        if expected != found {
            return Err(GtinError::CheckDigit { expected, found });
        }
        Ok(Self(s.to_owned()))
    }

    /// The 14 digits.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The GTIN-13 spelling (Open Food Facts, Open Prices), when the key
    /// starts with 0. The key is ASCII, so the slices below are on character
    /// boundaries.
    pub fn gtin13(&self) -> Option<&str> {
        self.0.strip_prefix('0')
    }

    /// The 12-digit U.P.C. spelling, when the key starts with 00.
    pub fn gtin12(&self) -> Option<&str> {
        self.0.strip_prefix("00")
    }

    /// The 8-digit spelling, when the key starts with 000000.
    pub fn gtin8(&self) -> Option<&str> {
        self.0.strip_prefix("000000")
    }

    /// Kroger's `productId`: the first 13 digits, without the check digit.
    pub fn kroger_product_id(&self) -> &str {
        &self.0[..13]
    }
}

impl TryFrom<String> for Gtin14 {
    type Error = GtinError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::parse(&s)
    }
}

impl From<Gtin14> for String {
    fn from(g: Gtin14) -> Self {
        g.0
    }
}

impl fmt::Display for Gtin14 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_keys() {
        // Nutella 009800895007 (UPC-A) and GS1's GTIN-13 example 4006381333931.
        assert!(Gtin14::parse("00009800895007").is_ok());
        assert!(Gtin14::parse("04006381333931").is_ok());
        assert_eq!(
            Gtin14::parse("00009800895008"),
            Err(GtinError::CheckDigit {
                expected: 7,
                found: 8
            })
        );
        assert_eq!(Gtin14::parse("9800895007"), Err(GtinError::Length(10)));
        assert_eq!(Gtin14::parse("0000980089500x"), Err(GtinError::NotDigits));
    }

    #[test]
    fn spellings() {
        let upc = Gtin14::parse("00009800895007").unwrap();
        assert_eq!(upc.gtin13(), Some("0009800895007"));
        assert_eq!(upc.gtin12(), Some("009800895007"));
        assert_eq!(upc.gtin8(), None);
        assert_eq!(upc.kroger_product_id(), "0000980089500");
        let ean = Gtin14::parse("04006381333931").unwrap();
        assert_eq!(ean.gtin13(), Some("4006381333931"));
        assert_eq!(ean.gtin12(), None);
        let ean8 = Gtin14::parse("00000096385074").unwrap();
        assert_eq!(ean8.gtin8(), Some("96385074"));
    }
}
