//! Model numbers. Retailers price match "identical model numbers", and a
//! cashier rejects a derivative model, so a region or colour suffix must never
//! compare as the same model (docs/PLAN.md 7.1).

use std::fmt;

/// A model number in comparison form: upper case, letters and digits only.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModelNumber(String);

/// How two model numbers compare.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelMatch {
    /// The same model number once spaces and punctuation are ignored.
    Exact,
    /// One is the other plus trailing characters (a region or colour code).
    /// The suffix of the shorter number is empty.
    DiffersBySuffix {
        a_suffix: String,
        b_suffix: String,
    },
    Different,
}

/// The shortest model number that can be the base of a suffixed one.
const MIN_BASE_LEN: usize = 5;

impl ModelNumber {
    /// Upper-cases, strips spaces, `-`, `/`, `.` and `_`, and keeps only
    /// letters and digits.
    pub fn normalize(raw: &str) -> ModelNumber {
        ModelNumber(
            raw.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_uppercase)
                .collect(),
        )
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ModelNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Compares two model numbers as typed. After normalising, they are `Exact`
/// when equal; `DiffersBySuffix` when one is a strict prefix of the other and
/// the shorter is at least 5 characters; otherwise `Different`. Two empty
/// model numbers are `Different`: nothing was compared.
pub fn compare(a: &str, b: &str) -> ModelMatch {
    let (a, b) = (ModelNumber::normalize(a).0, ModelNumber::normalize(b).0);
    if a.is_empty() || b.is_empty() {
        return ModelMatch::Different;
    }
    if a == b {
        return ModelMatch::Exact;
    }
    if let Some(rest) = b.strip_prefix(&a)
        && a.chars().count() >= MIN_BASE_LEN
    {
        return ModelMatch::DiffersBySuffix {
            a_suffix: String::new(),
            b_suffix: rest.to_owned(),
        };
    }
    if let Some(rest) = a.strip_prefix(&b)
        && b.chars().count() >= MIN_BASE_LEN
    {
        return ModelMatch::DiffersBySuffix {
            a_suffix: rest.to_owned(),
            b_suffix: String::new(),
        };
    }
    ModelMatch::Different
}

/// True for a "model" that is 12 to 14 digits: a UPC copied into the model
/// field (UPCitemdb does this), not a model number.
pub fn looks_like_upc(model: &str) -> bool {
    let n = ModelNumber::normalize(model);
    (12..=14).contains(&n.0.len()) && n.0.bytes().all(|b| b.is_ascii_digit())
}
