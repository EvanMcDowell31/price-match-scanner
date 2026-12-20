//! Retailer ids, as used by the registry (`data/retailers.toml`), the policy
//! table and offers.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A retailer id such as `best-buy`: lower-case ASCII letters and digits in
/// words joined by single hyphens (`^[a-z0-9]+(-[a-z0-9]+)*$`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RetailerId(String);

/// Why a string is not a retailer id.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a retailer id: {0:?} (want lower-case words joined by single hyphens)")]
pub struct RetailerIdError(pub String);

impl RetailerId {
    /// Checks `s` and makes an id from it.
    pub fn new(s: &str) -> Result<Self, RetailerIdError> {
        let ok = !s.is_empty()
            && s.split('-').all(|word| {
                !word.is_empty()
                    && word
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            });
        if ok {
            Ok(Self(s.to_owned()))
        } else {
            Err(RetailerIdError(s.to_owned()))
        }
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RetailerId {
    type Error = RetailerIdError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::new(&s)
    }
}

impl From<RetailerId> for String {
    fn from(id: RetailerId) -> Self {
        id.0
    }
}

impl std::str::FromStr for RetailerId {
    type Err = RetailerIdError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl fmt::Display for RetailerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_hyphenated_words() {
        for ok in [
            "best-buy",
            "h-e-b",
            "bjs",
            "academy-sports-outdoors",
            "7-eleven",
        ] {
            assert!(RetailerId::new(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn refuses_anything_else() {
        for bad in [
            "", "-x", "x-", "a--b", "Best-Buy", "b&h", "a b", "a_b", "../x",
        ] {
            assert!(RetailerId::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn serde_round_trip_checks() {
        let id: RetailerId = serde_json::from_str("\"home-depot\"").unwrap();
        assert_eq!(id.as_str(), "home-depot");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"home-depot\"");
        assert!(serde_json::from_str::<RetailerId>("\"Home Depot\"").is_err());
    }
}
