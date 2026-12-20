//! The compiled table (`data/policies.compiled.json`, docs/PLAN.md 3.3): every
//! policy and the registry, embedded in the binary and parsed once.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use pms_core::RetailerId;
use serde::{Deserialize, Serialize};

use crate::policy::Policy;
use crate::registry::{Registry, Retailer};

/// The table's schema; `data/policies.compiled.json` says which it uses.
pub const SCHEMA: u32 = 1;

/// The compiled table, as `cargo xtask policies build` wrote it.
static EMBEDDED: &str = include_str!("../../../data/policies.compiled.json");

static TABLE: LazyLock<Result<Table, TableError>> = LazyLock::new(|| Table::from_json(EMBEDDED));

/// The embedded table, parsed on first use.
///
/// # Errors
/// Only if the embedded file is broken, which `cargo xtask policies --check`
/// and this crate's tests rule out.
pub fn try_table() -> Result<&'static Table, &'static TableError> {
    TABLE.as_ref()
}

/// The embedded table, parsed on first use. Should the embedded file ever fail
/// to parse, this is an empty table and [`try_table`] says why.
pub fn table() -> &'static Table {
    static EMPTY: LazyLock<Table> = LazyLock::new(Table::default);
    match TABLE.as_ref() {
        Ok(table) => table,
        Err(_) => &EMPTY,
    }
}

/// Why a compiled table could not be read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TableError {
    #[error("the policy table is not valid JSON for this version: {0}")]
    Json(String),
    #[error("the policy table has schema {0}, this build reads schema {SCHEMA}")]
    Schema(u32),
}

/// The table as stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TableData {
    pub schema: u32,
    pub retailers: Vec<Retailer>,
    pub policies: Vec<Policy>,
}

/// The table as written, borrowed.
#[cfg(feature = "import")]
#[derive(Serialize)]
pub(crate) struct TableDataRef<'a> {
    pub schema: u32,
    pub retailers: &'a [Retailer],
    pub policies: &'a [Policy],
}

/// Every policy plus the registry, with lookups by id, domain and name.
#[derive(Clone, Debug, Default)]
pub struct Table {
    registry: Registry,
    policies: Vec<Policy>,
    by_id: BTreeMap<RetailerId, usize>,
}

impl Table {
    /// Indexes `retailers` and `policies` as given.
    pub fn new(retailers: Vec<Retailer>, policies: Vec<Policy>) -> Self {
        let mut by_id = BTreeMap::new();
        for (i, p) in policies.iter().enumerate() {
            by_id.entry(p.id.clone()).or_insert(i);
        }
        Self {
            registry: Registry::new(retailers),
            policies,
            by_id,
        }
    }

    /// Parses a compiled table.
    ///
    /// # Errors
    /// [`TableError`] when the JSON doesn't fit this version's types or schema.
    pub fn from_json(text: &str) -> Result<Self, TableError> {
        let data: TableData =
            serde_json::from_str(text).map_err(|e| TableError::Json(e.to_string()))?;
        if data.schema != SCHEMA {
            return Err(TableError::Schema(data.schema));
        }
        Ok(Self::new(data.retailers, data.policies))
    }

    #[cfg(feature = "import")]
    pub(crate) fn data(&self) -> TableDataRef<'_> {
        TableDataRef {
            schema: SCHEMA,
            retailers: self.registry.retailers(),
            policies: &self.policies,
        }
    }

    /// The policy of the store with this id, if it was researched.
    pub fn policy(&self, id: &RetailerId) -> Option<&Policy> {
        self.by_id.get(id).map(|&i| &self.policies[i])
    }

    /// The registry entry with this id.
    pub fn retailer(&self, id: &RetailerId) -> Option<&Retailer> {
        self.registry.get(id)
    }

    /// Every policy, sorted by id.
    pub fn policies(&self) -> &[Policy] {
        &self.policies
    }

    /// Every registry entry, sorted by id.
    pub fn retailers(&self) -> &[Retailer] {
        self.registry.retailers()
    }

    /// The registry with its resolver.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Resolves a merchant named by a source (Google Shopping's seller,
    /// UPCitemdb's merchant and domain, Open Prices' brand): by domain first,
    /// then by name. `None` when the registry doesn't know it.
    pub fn resolve_merchant(&self, name: Option<&str>, domain: Option<&str>) -> Option<RetailerId> {
        self.registry.resolve(name, domain)
    }

    /// Check-live links for retailer `id`: one searching `query.text` and one
    /// searching `query.upc` (with the site's UPC search if it has one, else
    /// its text search). Empty when the retailer has no search template.
    pub fn search_links(&self, id: &RetailerId, query: &SearchQuery<'_>) -> Vec<SearchLink> {
        let Some(search) = self.retailer(id).and_then(|r| r.search.as_ref()) else {
            return Vec::new();
        };
        let mut links = Vec::new();
        if let Some(text) = usable(query.text) {
            links.push(SearchLink {
                kind: SearchKind::Text,
                url: fill(&search.text, text),
                verified: search.verified,
            });
        }
        if let Some(upc) = usable(query.upc) {
            let template = search.upc.as_deref().unwrap_or(&search.text);
            links.push(SearchLink {
                kind: SearchKind::Upc,
                url: fill(template, upc),
                verified: search.verified,
            });
        }
        links
    }
}

/// What a check-live link searches for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery<'a> {
    /// A model number or product name.
    pub text: Option<&'a str>,
    /// A UPC or other GTIN, as the shopper's barcode gives it.
    pub upc: Option<&'a str>,
}

/// Which search a link runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Text,
    Upc,
}

/// A link that opens a retailer's own search in the shopper's browser. The
/// app never loads it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SearchLink {
    pub kind: SearchKind,
    pub url: String,
    /// False until the owner has opened this retailer's template once.
    pub verified: bool,
}

/// Everything but the unreserved characters of RFC 3986, so the query fills
/// a path segment (`/s/{q}`) and a query value (`?st={q}`) alike: space →
/// `%20`, never `+`; `/` → `%2F`; `+`, `?`, `#`, `&`, `=` and `%` encoded too.
const QUERY: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn fill(template: &str, query: &str) -> String {
    let encoded = utf8_percent_encode(query, QUERY).to_string();
    template.replacen("{q}", &encoded, 1)
}

/// The trimmed query, unless it is blank or a dot segment (`.` or `..`),
/// which a browser would resolve away in a path template.
fn usable(s: Option<&str>) -> Option<&str> {
    s.map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Search;

    fn table() -> Table {
        let retailer = |id: &str, upc: Option<&str>| Retailer {
            id: RetailerId::new(id).unwrap(),
            name: id.into(),
            domains: vec![format!("{id}.com")],
            aliases: vec![],
            has_stores: true,
            wholesale_club: false,
            search: Some(Search {
                text: format!("https://www.{id}.com/s?q={{q}}&x=1"),
                upc: upc.map(str::to_owned),
                verified: false,
            }),
        };
        Table::new(
            vec![
                retailer("plain", None),
                retailer("withupc", Some("https://www.withupc.com/upc/{q}")),
            ],
            vec![],
        )
    }

    #[test]
    fn links_percent_encode_the_query() {
        let t = table();
        let id = RetailerId::new("plain").unwrap();
        let links = t.search_links(
            &id,
            &SearchQuery {
                text: Some(" UN65DU7200 & 65\" TV/x+y "),
                upc: None,
            },
        );
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].kind, SearchKind::Text);
        assert_eq!(
            links[0].url,
            "https://www.plain.com/s?q=UN65DU7200%20%26%2065%22%20TV%2Fx%2By&x=1"
        );
        assert!(!links[0].verified);
    }

    #[test]
    fn upc_uses_the_upc_template_or_falls_back_to_text() {
        let t = table();
        let q = SearchQuery {
            text: Some("caf\u{e9}"),
            upc: Some("012345678905"),
        };
        let plain = t.search_links(&RetailerId::new("plain").unwrap(), &q);
        assert_eq!(plain[0].url, "https://www.plain.com/s?q=caf%C3%A9&x=1");
        assert_eq!(plain[1].kind, SearchKind::Upc);
        assert_eq!(plain[1].url, "https://www.plain.com/s?q=012345678905&x=1");
        let upc = t.search_links(&RetailerId::new("withupc").unwrap(), &q);
        assert_eq!(upc[1].url, "https://www.withupc.com/upc/012345678905");
        let none = t.search_links(
            &RetailerId::new("nobody").unwrap(),
            &SearchQuery {
                text: Some("x"),
                upc: None,
            },
        );
        assert!(none.is_empty());
        let blank = t.search_links(
            &RetailerId::new("plain").unwrap(),
            &SearchQuery {
                text: Some("  "),
                upc: None,
            },
        );
        assert!(blank.is_empty());
        for dots in [".", " .. "] {
            let q = SearchQuery {
                text: Some(dots),
                upc: Some(dots),
            };
            assert!(
                t.search_links(&RetailerId::new("plain").unwrap(), &q)
                    .is_empty()
            );
        }
    }

    #[test]
    fn schema_is_checked() {
        let err = Table::from_json(r#"{"schema": 2, "retailers": [], "policies": []}"#);
        assert_eq!(err.unwrap_err(), TableError::Schema(2));
    }
}
