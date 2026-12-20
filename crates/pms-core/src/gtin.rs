//! GTINs: the 14-digit key, normalising scans and typed codes into it, UPC-E
//! expansion and compression, and classifying a key (docs/PLAN.md 1.3 step 3
//! and 7.1). The rules follow GS1 General Specifications R26.0, sections 5.2.2.4
//! and 7.9 and Tables 1-4 to 1-9.

use std::fmt;
use std::str::FromStr;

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
    #[error("8 digits could be EAN-8 or UPC-E: scan it, or type the 12-digit UPC")]
    AmbiguousEight,
    #[error("a barcode number has 12, 13 or 14 digits, not {0}")]
    NotGtinLength(usize),
    #[error("{len} digits is not a valid {} number", .fmt.name())]
    FormatLength { fmt: Symbology, len: usize },
    #[error("a 13-digit {} number must start with 0", .0.name())]
    LeadingZeroRequired(Symbology),
    #[error("a UPC-E has 6, 7 or 8 digits, not {0}")]
    UpcELength(usize),
    #[error("UPC-E number system {0} is not valid: it must be 0")]
    UpcENumberSystem(char),
    #[error("UPC-E check digit is {found}, expected {expected}")]
    UpcECheckDigit { expected: u8, found: u8 },
    #[error("that number is not the expanded form of any UPC-E")]
    NotUpcExpansion,
    #[error("{0:?} is not a retail barcode type")]
    UnknownSymbology(String),
}

/// The retail barcode symbologies a scanner reports. The serde and
/// [`FromStr`] spellings are BarcodeDetector's format strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Symbology {
    #[serde(rename = "ean_13")]
    Ean13,
    #[serde(rename = "ean_8")]
    Ean8,
    #[serde(rename = "upc_a")]
    UpcA,
    #[serde(rename = "upc_e")]
    UpcE,
}

impl Symbology {
    /// BarcodeDetector's format string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ean13 => "ean_13",
            Self::Ean8 => "ean_8",
            Self::UpcA => "upc_a",
            Self::UpcE => "upc_e",
        }
    }

    /// The name a shopper knows it by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ean13 => "EAN-13",
            Self::Ean8 => "EAN-8",
            Self::UpcA => "UPC-A",
            Self::UpcE => "UPC-E",
        }
    }

    /// The digit counts a scanner may report for this symbology. UPC-A may
    /// arrive as 13 digits (zxing-cpp 3.x) and UPC-E as 12 or 13 when the
    /// decoder has already expanded it.
    fn lengths(self) -> &'static [usize] {
        match self {
            Self::Ean13 => &[13],
            Self::Ean8 => &[8],
            Self::UpcA => &[12, 13],
            Self::UpcE => &[6, 7, 8, 12, 13],
        }
    }
}

impl fmt::Display for Symbology {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Symbology {
    type Err = GtinError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "ean_13" => Ok(Self::Ean13),
            "ean_8" => Ok(Self::Ean8),
            "upc_a" => Ok(Self::UpcA),
            "upc_e" => Ok(Self::UpcE),
            other => Err(GtinError::UnknownSymbology(other.to_owned())),
        }
    }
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

/// True when `code` (ASCII digits, at least 2) ends in its own check digit.
fn verify_check(code: &[u8]) -> Result<(), GtinError> {
    let digits: Vec<u8> = code.iter().map(|b| b - b'0').collect();
    let (body, last) = digits.split_at(digits.len() - 1);
    let expected = check_digit(body);
    let found = last[0];
    if expected == found {
        Ok(())
    } else {
        Err(GtinError::CheckDigit { expected, found })
    }
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn ascii_string(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Expands a UPC-E (6, 7 or 8 digits) to its GTIN-12 (GS1 Table 5-7).
///
/// 6 digits are the symbol characters alone (number system 0 implied); 7 add
/// the number system; 8 add the check digit too, which must match the
/// expanded GTIN-12's. GS1 says the number system SHALL be 0.
pub fn upce_expand(upce: &str) -> Result<String, GtinError> {
    if !all_digits(upce) {
        return Err(GtinError::NotDigits);
    }
    let b = upce.as_bytes();
    let (ns, x, chk) = match b.len() {
        6 => (b'0', &b[..6], None),
        7 => (b[0], &b[1..7], None),
        8 => (b[0], &b[1..7], Some(b[7] - b'0')),
        n => return Err(GtinError::UpcELength(n)),
    };
    if ns != b'0' {
        return Err(GtinError::UpcENumberSystem(char::from(ns)));
    }
    let (x1, x2, x3, x4, x5, p6) = (x[0], x[1], x[2], x[3], x[4], x[5]);
    let z = b'0';
    let body = match p6 {
        b'0'..=b'2' => [z, x1, x2, p6, z, z, z, z, x3, x4, x5],
        b'3' => [z, x1, x2, x3, z, z, z, z, z, x4, x5],
        b'4' => [z, x1, x2, x3, x4, z, z, z, z, z, x5],
        _ => [z, x1, x2, x3, x4, x5, z, z, z, z, p6],
    };
    let digits: Vec<u8> = body.iter().map(|b| b - b'0').collect();
    let expected = check_digit(&digits);
    if let Some(found) = chk
        && found != expected
    {
        return Err(GtinError::UpcECheckDigit { expected, found });
    }
    let mut out = ascii_string(&body);
    out.push(char::from(b'0' + expected));
    Ok(out)
}

/// Zero-suppresses a GTIN-12 to its 6-digit UPC-E symbol characters (GS1
/// 5.2.2.4.1, rules 2a to 2d). `None` when the number can't be suppressed, or
/// isn't a valid GTIN-12 at all.
pub fn upce_compress(gtin12: &str) -> Option<String> {
    let b = gtin12.as_bytes();
    if b.len() != 12 || !all_digits(gtin12) || verify_check(b).is_err() {
        return None;
    }
    // d(n) is GS1's 1-based digit D_n.
    let d = |n: usize| b[n - 1];
    let zeros = |from: usize, to: usize| (from..=to).all(|n| d(n) == b'0');
    if d(1) != b'0' {
        return None;
    }
    let out = if (b'5'..=b'9').contains(&d(11)) && zeros(7, 10) && d(6) != b'0' {
        [d(2), d(3), d(4), d(5), d(6), d(11)] // rule 2a
    } else if zeros(6, 10) && d(5) != b'0' {
        [d(2), d(3), d(4), d(5), d(11), b'4'] // rule 2b
    } else if (b'0'..=b'2').contains(&d(4)) && zeros(5, 8) {
        [d(2), d(3), d(9), d(10), d(11), d(4)] // rule 2c
    } else if (b'3'..=b'9').contains(&d(4)) && zeros(5, 9) {
        [d(2), d(3), d(4), d(10), d(11), b'3'] // rule 2d
    } else {
        return None;
    };
    Some(ascii_string(&out))
}

/// Scanner output or typed digits to the GTIN-14 key.
///
/// `fmt` is the symbology the scanner reported, or `None` for typed codes,
/// URLs and lookup results. In order:
/// 1. Surrounding whitespace is trimmed; anything left must be digits.
/// 2. The length must suit the symbology: EAN-13 13; UPC-A 12, or 13 with a
///    leading 0; EAN-8 8; UPC-E 6, 7 or 8 symbol digits, or 12 or 13 when
///    the decoder already expanded it (13 needs a leading 0). With no symbology,
///    8 digits are refused as ambiguous and 12, 13 or 14 are accepted.
/// 3. UPC-E symbol digits are expanded to a GTIN-12; an already expanded
///    UPC-E value must be a GTIN-12 that zero-suppression can produce.
/// 4. The mod-10 check digit must be right.
/// 5. The code is left-padded with zeros to 14 digits.
pub fn normalize(raw: &str, fmt: Option<Symbology>) -> Result<Gtin14, GtinError> {
    let s = raw.trim();
    if !all_digits(s) {
        return Err(GtinError::NotDigits);
    }
    let len = s.len();
    let mut code = s.to_owned();
    match fmt {
        Some(f) => {
            if !f.lengths().contains(&len) {
                return Err(GtinError::FormatLength { fmt: f, len });
            }
            if matches!(f, Symbology::UpcA | Symbology::UpcE) && len == 13 && !s.starts_with('0') {
                return Err(GtinError::LeadingZeroRequired(f));
            }
            if f == Symbology::UpcE {
                if len <= 8 {
                    code = upce_expand(s)?;
                } else {
                    verify_check(s.as_bytes())?;
                    if upce_compress(&s[len - 12..]).is_none() {
                        return Err(GtinError::NotUpcExpansion);
                    }
                }
            }
        }
        None => match len {
            8 => return Err(GtinError::AmbiguousEight),
            12..=14 => {}
            n => return Err(GtinError::NotGtinLength(n)),
        },
    }
    Gtin14::parse(&format!("{code:0>14}"))
}

/// What kind of number a key is, by GS1 Tables 1-4, 1-5 and 1-6 (R26.0).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GtinClass {
    /// GTIN-14 with indicator 1 to 9: a case or pack, not a consumer unit.
    CasePack {
        indicator: u8,
    },
    /// Restricted circulation 8-digit code (GS1-8 prefix 0 to 99, 200 to 299).
    Rcn8 {
        prefix: u16,
    },
    /// GS1-8 prefix 952: example numbers.
    Demo8,
    /// GS1-8 prefix 977 or higher.
    ReservedGtin8 {
        prefix: u16,
    },
    Gtin8,
    /// U.P.C. prefix 000000. A key that starts like this is already caught as
    /// `Rcn8`, as in the reference, so [`classify`] never returns it.
    RcnInCompany,
    /// U.P.C. prefix 2: variable measure and other region codes.
    Rcn12Region,
    /// U.P.C. prefix 4: a retailer's own in-store code.
    Rcn12Company,
    /// U.P.C. prefix 3, aligned with FDA labeler codes: drugs.
    Gtin12Drug,
    /// An ordinary GTIN-12. `prefix5` is set for U.P.C. prefix 5, where the
    /// GS1 tables disagree (1-6 says reserved, 1-4 says company prefixes are
    /// issued): it is treated as a GTIN-12 and the flag kept.
    Gtin12 {
        prefix5: bool,
    },
    /// GS1 prefix 20 to 29: variable measure and other region codes.
    Rcn13 {
        prefix: u8,
    },
    /// GS1 prefix 977.
    Issn,
    /// GS1 prefix 978 or 979.
    IsbnIsmn,
    /// GS1 prefix 980.
    RefundReceipt,
    /// GS1 prefix 981 to 983, or 99.
    Coupon {
        prefix: u16,
    },
    /// GS1 prefix 984 to 989.
    ReservedPrefix {
        prefix: u16,
    },
    /// GS1 prefix 952: example numbers.
    Demo13,
    /// GS1 prefix 951: the legacy EPC GID range.
    LegacyGid,
    Gtin13,
}

/// What the app does with a class of code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lookup {
    /// Look the product up and compare prices.
    Retail,
    /// A book or periodical: no price lookup, check-live links only.
    BookOnly,
    /// Don't look it up; show this message.
    Refuse(&'static str),
}

impl GtinClass {
    /// Whether to look the code up, treat it as a book, or refuse it.
    pub fn lookup(&self) -> Lookup {
        match self {
            Self::Gtin8 | Self::Gtin12 { .. } | Self::Gtin12Drug | Self::Gtin13 => Lookup::Retail,
            Self::Issn | Self::IsbnIsmn => Lookup::BookOnly,
            Self::CasePack { .. } => Lookup::Refuse(
                "This is a case or multi-pack code, not a single item. Scan the single item's barcode.",
            ),
            Self::Rcn8 { .. }
            | Self::RcnInCompany
            | Self::Rcn12Region
            | Self::Rcn12Company
            | Self::Rcn13 { .. } => Lookup::Refuse(
                "This is a store's own or by-weight code. It means something only in that store, so it can't be price matched.",
            ),
            Self::Coupon { .. } => Lookup::Refuse("This is a coupon, not a product."),
            Self::RefundReceipt => Lookup::Refuse("This is a refund receipt, not a product."),
            Self::Demo8 | Self::Demo13 => {
                Lookup::Refuse("This is a sample barcode, not a product.")
            }
            Self::ReservedGtin8 { .. } | Self::ReservedPrefix { .. } | Self::LegacyGid => {
                Lookup::Refuse("This barcode range isn't used for retail products.")
            }
        }
    }
}

/// Classifies a key. Port of the reference `classify`, branch for branch.
pub fn classify(gtin: &Gtin14) -> GtinClass {
    let k = gtin.as_str();
    let num = |from: usize, to: usize| -> u16 {
        k[from..to]
            .bytes()
            .fold(0, |acc, b| acc * 10 + u16::from(b - b'0'))
    };
    if !k.starts_with('0') {
        return GtinClass::CasePack {
            indicator: k.as_bytes()[0] - b'0',
        };
    }
    if k.starts_with("000000") {
        let p = num(6, 9);
        return match p {
            0..=99 | 200..=299 => GtinClass::Rcn8 { prefix: p },
            952 => GtinClass::Demo8,
            977.. => GtinClass::ReservedGtin8 { prefix: p },
            _ => GtinClass::Gtin8,
        };
    }
    let g13 = &k[1..];
    if let Some(upc) = g13.strip_prefix('0') {
        if upc.starts_with("000000") {
            return GtinClass::RcnInCompany;
        }
        return match upc.as_bytes()[0] {
            b'2' => GtinClass::Rcn12Region,
            b'4' => GtinClass::Rcn12Company,
            b'5' => GtinClass::Gtin12 { prefix5: true },
            b'3' => GtinClass::Gtin12Drug,
            _ => GtinClass::Gtin12 { prefix5: false },
        };
    }
    let p2 = num(1, 3);
    let p3 = num(1, 4);
    match p3 {
        _ if (20..=29).contains(&p2) => GtinClass::Rcn13 { prefix: p2 as u8 },
        977 => GtinClass::Issn,
        978 | 979 => GtinClass::IsbnIsmn,
        980 => GtinClass::RefundReceipt,
        981..=983 => GtinClass::Coupon { prefix: p3 },
        984..=989 => GtinClass::ReservedPrefix { prefix: p3 },
        _ if p2 == 99 => GtinClass::Coupon { prefix: 99 },
        952 => GtinClass::Demo13,
        951 => GtinClass::LegacyGid,
        _ => GtinClass::Gtin13,
    }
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
