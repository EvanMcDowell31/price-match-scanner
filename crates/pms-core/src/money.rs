//! Money as integer cents. Never floats. docs/PLAN.md 5 ("Money").
//!
//! Parsing what a shopper types, showing it back, and the basis-point maths
//! for "beat by 10%" rules.

use std::fmt;
use std::iter::Sum;

use serde::{Deserialize, Serialize};

/// An amount in US cents.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Cents(pub i64);

/// Why typed text is not an amount of money. The messages are shown to the
/// shopper as they are.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MoneyError {
    #[error("type a price, like 12.99")]
    Empty,
    #[error("a price needs at least one digit")]
    NoDigits,
    #[error("a price can't be negative")]
    Negative,
    #[error(
        "a price can't contain {0:?}: use digits, one decimal point and commas between thousands"
    )]
    BadCharacter(char),
    #[error("a price has only one decimal point")]
    ManyPoints,
    #[error("a price has at most 2 digits after the decimal point")]
    TooManyDecimals,
    #[error("commas in a price go between groups of 3 digits, like 1,299.99")]
    MisplacedComma,
    #[error("that price is too large")]
    TooLarge,
}

impl Cents {
    pub const ZERO: Cents = Cents(0);

    /// Parses a typed price: `$1,299.99`, `1299.9`, `1,299`, `  $0.5 `, `12.`,
    /// `.99`. Refuses negatives, 3 or more decimals, commas that aren't
    /// thousands separators, letters, empty text and anything past `i64`
    /// cents. Goes through integers only.
    pub fn parse(text: &str) -> Result<Cents, MoneyError> {
        let t = text.trim();
        if t.is_empty() {
            return Err(MoneyError::Empty);
        }
        let t = t.strip_prefix('$').unwrap_or(t);
        if t.starts_with(['-', '\u{2212}']) {
            return Err(MoneyError::Negative);
        }
        let (whole, frac) = match t.split_once('.') {
            Some((w, f)) => (w, Some(f)),
            None => (t, None),
        };
        if let Some(c) = whole
            .chars()
            .chain(frac.unwrap_or("").chars())
            .find(|c| !c.is_ascii_digit() && *c != ',' && *c != '.')
        {
            return Err(MoneyError::BadCharacter(c));
        }
        if frac.is_some_and(|f| f.contains('.')) {
            return Err(MoneyError::ManyPoints);
        }
        if frac.is_some_and(|f| f.contains(',')) {
            return Err(MoneyError::MisplacedComma);
        }
        let frac = frac.unwrap_or("");
        if frac.len() > 2 {
            return Err(MoneyError::TooManyDecimals);
        }
        let groups: Vec<&str> = whole.split(',').collect();
        let grouped_ok = groups.iter().enumerate().all(|(i, g)| {
            if i == 0 {
                g.len() <= 3 || groups.len() == 1
            } else {
                g.len() == 3
            }
        });
        // A leading empty group (",299") is a misplaced comma, not a missing digit.
        if !grouped_ok || (groups.len() > 1 && groups[0].is_empty()) {
            return Err(MoneyError::MisplacedComma);
        }
        let digits: String = groups.concat();
        if digits.is_empty() && frac.is_empty() {
            return Err(MoneyError::NoDigits);
        }
        let dollars = if digits.is_empty() {
            0
        } else {
            digits.parse::<i64>().map_err(|_| MoneyError::TooLarge)?
        };
        let cents = match frac.len() {
            0 => 0,
            1 => i64::from(frac.as_bytes()[0] - b'0') * 10,
            _ => i64::from(frac.as_bytes()[0] - b'0') * 10 + i64::from(frac.as_bytes()[1] - b'0'),
        };
        dollars
            .checked_mul(100)
            .and_then(|d| d.checked_add(cents))
            .map(Cents)
            .ok_or(MoneyError::TooLarge)
    }

    /// `bp` basis points (hundredths of a percent) of this amount, rounded
    /// half up to the cent: 1000 is 10%. Saturates at the `i64` limits.
    pub fn percent_of(self, bp: u16) -> Cents {
        let scaled = i128::from(self.0) * i128::from(bp) + 5000;
        let rounded = scaled.div_euclid(10_000);
        let clamped = rounded.clamp(i128::from(i64::MIN), i128::from(i64::MAX));
        // Clamped into range above, so the conversion can't fail.
        Cents(i64::try_from(clamped).unwrap_or_default())
    }

    /// This amount less `bp` basis points of itself, the discount rounded half
    /// up: 10000 less 5% is 9500 and 1999 less 5% is 1899.
    pub fn minus_bp(self, bp: u16) -> Cents {
        self.saturating_sub(self.percent_of(bp))
    }

    pub fn checked_add(self, other: Cents) -> Option<Cents> {
        self.0.checked_add(other.0).map(Cents)
    }

    pub fn checked_sub(self, other: Cents) -> Option<Cents> {
        self.0.checked_sub(other.0).map(Cents)
    }

    pub fn saturating_sub(self, other: Cents) -> Cents {
        Cents(self.0.saturating_sub(other.0))
    }
}

/// `$1,299.99`, `$0.05`, `$12.00`; a negative amount (a difference, say) is
/// `−$3.00` with a real minus sign, U+2212.
impl fmt::Display for Cents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let abs = self.0.unsigned_abs();
        let (dollars, cents) = (abs / 100, abs % 100);
        let plain = dollars.to_string();
        let mut grouped = String::with_capacity(plain.len() + plain.len() / 3);
        for (i, c) in plain.chars().enumerate() {
            if i > 0 && (plain.len() - i).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(c);
        }
        let sign = if self.0 < 0 { "\u{2212}" } else { "" };
        f.pad(&format!("{sign}${grouped}.{cents:02}"))
    }
}

/// Sums saturate at the `i64` limits rather than panic.
impl Sum for Cents {
    fn sum<I: Iterator<Item = Cents>>(iter: I) -> Cents {
        iter.fold(Cents::ZERO, |a, b| Cents(a.0.saturating_add(b.0)))
    }
}

impl<'a> Sum<&'a Cents> for Cents {
    fn sum<I: Iterator<Item = &'a Cents>>(iter: I) -> Cents {
        iter.copied().sum()
    }
}
