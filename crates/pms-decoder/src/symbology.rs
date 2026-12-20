//! The four retail symbologies the decoder reads.
//!
//! This mirrors `pms_core::gtin::Symbology`: the same variants, the same
//! strings, and the same `as_str`, `Display` and `FromStr`. pms-decoder can't
//! use that type yet because it doesn't depend on pms-core, and adding the
//! dependency changes Cargo.lock. Once the dependency exists,
//! `pub use pms_core::gtin::Symbology;` replaces this file.

use std::fmt;
use std::str::FromStr;

use rxing::BarcodeFormat;

/// A retail barcode symbology. [`Symbology::as_str`] gives BarcodeDetector's
/// format string, which is also what the worker protocol sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Symbology {
    Ean13,
    Ean8,
    UpcA,
    UpcE,
}

impl Symbology {
    pub(crate) const ALL: [Symbology; 4] = [Self::Ean13, Self::Ean8, Self::UpcA, Self::UpcE];

    /// BarcodeDetector's format string: `ean_13`, `ean_8`, `upc_a`, `upc_e`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ean13 => "ean_13",
            Self::Ean8 => "ean_8",
            Self::UpcA => "upc_a",
            Self::UpcE => "upc_e",
        }
    }

    pub(crate) fn format(self) -> BarcodeFormat {
        match self {
            Self::Ean13 => BarcodeFormat::EAN_13,
            Self::Ean8 => BarcodeFormat::EAN_8,
            Self::UpcA => BarcodeFormat::UPC_A,
            Self::UpcE => BarcodeFormat::UPC_E,
        }
    }

    pub(crate) fn from_format(f: BarcodeFormat) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.format() == f)
    }
}

impl fmt::Display for Symbology {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A format string that isn't one of the four.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownSymbology(pub String);

impl fmt::Display for UnknownSymbology {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is not a retail barcode type", self.0)
    }
}

impl std::error::Error for UnknownSymbology {}

impl FromStr for Symbology {
    type Err = UnknownSymbology;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|f| f.as_str() == s)
            .ok_or_else(|| UnknownSymbology(s.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_round_trip_and_match_barcode_detector() {
        let names: Vec<_> = Symbology::ALL.iter().map(|s| s.to_string()).collect();
        assert_eq!(names, ["ean_13", "ean_8", "upc_a", "upc_e"]);
        for s in Symbology::ALL {
            assert_eq!(s.as_str().parse(), Ok(s));
            assert_eq!(Symbology::from_format(s.format()), Some(s));
        }
        assert_eq!(
            "qr_code".parse::<Symbology>(),
            Err(UnknownSymbology("qr_code".into()))
        );
        assert_eq!(Symbology::from_format(BarcodeFormat::QR_CODE), None);
    }
}
