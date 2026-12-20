use std::fmt;

use crate::encode::Symbology;

/// Everything this crate can refuse or fail at.
#[derive(Debug)]
pub enum Error {
    /// The digit string has the wrong length for the symbology.
    Length { symbology: Symbology, found: usize },
    /// A character other than 0-9.
    NotDigits,
    /// The last digit is not the GS1 check digit of the others.
    CheckDigit { expected: u8, found: u8 },
    /// UPC-E carries number system 0 or 1 only.
    NumberSystem(u8),
    /// The symbol (with quiet zones) does not fit the canvas.
    DoesNotFit {
        needed: (u32, u32),
        canvas: (u32, u32),
    },
    /// A degradation could not be built (for example a degenerate projection).
    Degenerate(&'static str),
    /// The `image` crate failed (JPEG round trip).
    Image(String),
    /// Writing a Y4M file failed.
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Length { symbology, found } => write!(
                f,
                "{} needs {} digits, got {found}",
                symbology.name(),
                symbology.digit_count()
            ),
            Self::NotDigits => f.write_str("a barcode holds digits only"),
            Self::CheckDigit { expected, found } => {
                write!(f, "check digit is {found}, expected {expected}")
            }
            Self::NumberSystem(n) => write!(f, "UPC-E number system {n} is not 0 or 1"),
            Self::DoesNotFit { needed, canvas } => write!(
                f,
                "symbol needs {}x{} px, canvas is {}x{}",
                needed.0, needed.1, canvas.0, canvas.1
            ),
            Self::Degenerate(what) => write!(f, "degenerate {what}"),
            Self::Image(e) => write!(f, "image error: {e}"),
            Self::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<image::ImageError> for Error {
    fn from(e: image::ImageError) -> Self {
        Self::Image(e.to_string())
    }
}
