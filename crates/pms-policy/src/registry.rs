//! The retailer registry (`data/retailers.toml`) and the resolver that turns a
//! competitor or merchant, given by name and domain, into a [`RetailerId`]
//! (docs/PLAN.md 3.5).
//!
//! Everything here except the TOML loader compiles for wasm: the app resolves
//! merchant names from APIs at run time with the registry the compiled table
//! carries. The loader ([`Registry::from_toml`]) needs the `import` feature.

use std::collections::BTreeMap;

use pms_core::RetailerId;
use serde::{Deserialize, Serialize};

/// One store or competitor the app can name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retailer {
    /// For the 51 researched retailers, the research row's own id.
    pub id: RetailerId,
    /// Display name.
    pub name: String,
    /// Lower case, no scheme, no `www.`; the first is primary. Empty for a
    /// store with no site.
    pub domains: Vec<String>,
    /// Other spellings, written naturally; matching normalises both sides.
    pub aliases: Vec<String>,
    /// Sells this kind of merchandise in stores a shopper can walk into.
    /// Amazon is false.
    pub has_stores: bool,
    /// A membership-price club (Costco, Sam's Club, BJ's).
    pub wholesale_club: bool,
    /// Check-live search links, when a format is known.
    #[serde(default)]
    pub search: Option<Search>,
}

/// A retailer's check-live search templates. Each is an `https://` URL on one
/// of the retailer's own domains with exactly one `{q}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    /// Search by text: a model number or a product name.
    pub text: String,
    /// A separate search by UPC, where the site has one.
    #[serde(default)]
    pub upc: Option<String>,
    /// False until the owner has opened the link once on a phone.
    pub verified: bool,
}

/// The registry with its lookup indexes.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    retailers: Vec<Retailer>,
    by_id: BTreeMap<RetailerId, usize>,
    by_domain: BTreeMap<String, usize>,
    by_alias: BTreeMap<String, usize>,
}

impl Registry {
    /// Indexes `retailers`. Where two retailers share an id, a domain or a
    /// normalised alias, the first one keeps it; the importer refuses such
    /// registries before they get here.
    pub fn new(retailers: Vec<Retailer>) -> Self {
        let mut by_id = BTreeMap::new();
        let mut by_domain = BTreeMap::new();
        let mut by_alias = BTreeMap::new();
        for (i, r) in retailers.iter().enumerate() {
            by_id.entry(r.id.clone()).or_insert(i);
            for d in &r.domains {
                if let Some(d) = normalize_domain(d) {
                    by_domain.entry(d).or_insert(i);
                }
            }
            for a in std::iter::once(&r.name).chain(&r.aliases) {
                let key = normalize_name(a);
                if !key.is_empty() {
                    by_alias.entry(key).or_insert(i);
                }
            }
        }
        Self {
            retailers,
            by_id,
            by_domain,
            by_alias,
        }
    }

    /// Every retailer, in the order given to [`Registry::new`].
    pub fn retailers(&self) -> &[Retailer] {
        &self.retailers
    }

    /// The retailer with this id.
    pub fn get(&self, id: &RetailerId) -> Option<&Retailer> {
        self.by_id.get(id).map(|&i| &self.retailers[i])
    }

    /// The retailer that owns `domain` or, failing that, one of its parent
    /// domains (`m.bestbuy.com` → `bestbuy.com`). Accepts a bare host or a URL.
    pub fn by_domain(&self, domain: &str) -> Option<&Retailer> {
        let host = normalize_domain(domain)?;
        let mut candidate = host.as_str();
        loop {
            if let Some(&i) = self.by_domain.get(candidate) {
                return Some(&self.retailers[i]);
            }
            // Stop before the bare top-level domain.
            let (_, parent) = candidate.split_once('.')?;
            if !parent.contains('.') {
                return None;
            }
            candidate = parent;
        }
    }

    /// The retailer whose normalised name or alias equals `name` normalised.
    pub fn by_name(&self, name: &str) -> Option<&Retailer> {
        let key = normalize_name(name);
        self.by_alias.get(&key).map(|&i| &self.retailers[i])
    }

    /// Resolves a competitor or merchant: by domain first (parent domains
    /// too), then by name. A generic entry ("Any retailer") resolves to
    /// nothing here; its scope comes from the retailer's overlay.
    pub fn resolve(&self, name: Option<&str>, domain: Option<&str>) -> Option<RetailerId> {
        domain
            .and_then(|d| self.by_domain(d))
            .or_else(|| name.and_then(|n| self.by_name(n)))
            .map(|r| r.id.clone())
    }
}

/// Normalises a domain for lookup: lower case, without scheme, path, port or a
/// leading `www.`. Returns `None` for anything that isn't a dotted host name of
/// ASCII letters, digits and hyphens.
pub fn normalize_domain(input: &str) -> Option<String> {
    let mut s = input.trim().to_ascii_lowercase();
    if let Some(i) = s.find("://") {
        s.drain(..i + 3);
    }
    if let Some(i) = s.find(['/', '?', '#']) {
        s.truncate(i);
    }
    if let Some(i) = s.rfind('@') {
        s.drain(..=i);
    }
    if let Some(i) = s.find(':') {
        s.truncate(i);
    }
    let host = s.trim_end_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    let valid = host.contains('.')
        && host.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    valid.then(|| host.to_owned())
}

/// Normalises a retailer name for matching (docs/PLAN.md 3.5): lower case;
/// `&` → `and`; `'` and `’` removed; other punctuation turned into spaces; the
/// words `inc`, `llc`, `co` and `the` and a trailing `.com` dropped; spaces
/// collapsed. "Amazon.com, Inc." and "amazon" give the same key.
pub fn normalize_name(input: &str) -> String {
    let mut spaced = String::with_capacity(input.len() + 8);
    for c in input.chars().flat_map(char::to_lowercase) {
        match c {
            '&' => spaced.push_str(" and "),
            '\'' | '\u{2019}' => {}
            c if c.is_alphanumeric() => spaced.push(c),
            _ => spaced.push(' '),
        }
    }
    let mut words: Vec<&str> = spaced
        .split_whitespace()
        .filter(|w| !matches!(*w, "inc" | "llc" | "co" | "the"))
        .collect();
    if words.last() == Some(&"com") {
        words.pop();
    }
    words.join(" ")
}

#[cfg(feature = "import")]
pub use import::RegistryFile;

#[cfg(feature = "import")]
pub(crate) mod import {
    use std::collections::{BTreeMap, BTreeSet};

    use serde::Deserialize;

    use super::{Registry, Retailer, normalize_domain, normalize_name};
    use crate::validate::{Failure, https_host};

    /// The schema `data/retailers.toml` is written in.
    pub const SCHEMA: i64 = 1;

    /// `data/retailers.toml` as written.
    #[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct RegistryFile {
        pub schema: i64,
        #[serde(default)]
        pub retailer: Vec<Retailer>,
    }

    impl Registry {
        /// Loads `data/retailers.toml` and refuses it, listing every problem,
        /// when the schema is unknown, an id repeats, two retailers share a
        /// domain or a normalised alias, a domain isn't written normalised, or
        /// a search template isn't an `https://` URL with one `{q}` on one of
        /// the retailer's own domains.
        ///
        /// # Errors
        /// Every failure found, or the TOML parse error alone.
        pub fn from_toml(text: &str) -> Result<Registry, Vec<Failure>> {
            let (registry, failures) = load(text);
            match registry {
                Some(registry) if failures.is_empty() => Ok(registry),
                _ => Err(failures),
            }
        }
    }

    /// Loads the registry, keeping what parsed so the importer can go on and
    /// report its own failures alongside these.
    pub(crate) fn load(text: &str) -> (Option<Registry>, Vec<Failure>) {
        let file: RegistryFile = match toml::from_str(text) {
            Ok(file) => file,
            Err(e) => {
                let reason = e.to_string().trim_end().replace('\n', "\n    ");
                return (None, vec![Failure::new("retailers.toml", "-", reason)]);
            }
        };
        let failures = check(&file);
        (Some(Registry::new(file.retailer)), failures)
    }

    fn check(file: &RegistryFile) -> Vec<Failure> {
        let mut failures = Vec::new();
        if file.schema != SCHEMA {
            failures.push(Failure::new(
                "retailers.toml",
                "schema",
                format!("schema {} is not {SCHEMA}", file.schema),
            ));
        }
        let mut ids: BTreeSet<&str> = BTreeSet::new();
        let mut domains: BTreeMap<String, &str> = BTreeMap::new();
        let mut aliases: BTreeMap<String, (&str, &str)> = BTreeMap::new();
        for r in &file.retailer {
            let id = r.id.as_str();
            let mut fail = |field: &str, reason: String| {
                failures.push(Failure::new(id, field, reason));
            };
            if !ids.insert(id) {
                fail("id", "id appears more than once".into());
            }
            if r.name.trim().is_empty() {
                fail("name", "name is empty".into());
            }
            for d in &r.domains {
                if normalize_domain(d).as_deref() != Some(d.as_str()) {
                    fail(
                        "domains",
                        format!("{d:?} is not a lower-case host name without scheme or \"www.\""),
                    );
                    continue;
                }
                match domains.get(d.as_str()) {
                    Some(&other) if other == id => {
                        fail("domains", format!("{d:?} is listed twice"));
                    }
                    Some(&other) => {
                        fail("domains", format!("{d:?} also belongs to {other}"));
                    }
                    None => {
                        domains.insert(d.clone(), id);
                    }
                }
            }
            for a in std::iter::once(&r.name).chain(&r.aliases) {
                let key = normalize_name(a);
                if key.is_empty() {
                    fail("aliases", format!("{a:?} normalises to nothing"));
                    continue;
                }
                match aliases.get(&key) {
                    Some(&(other, other_alias)) if other != id => fail(
                        "aliases",
                        format!("{a:?} normalises to {key:?}, like {other_alias:?} of {other}"),
                    ),
                    Some(_) => {}
                    None => {
                        aliases.insert(key, (id, a.as_str()));
                    }
                }
            }
            if let Some(search) = &r.search {
                check_template(&mut fail, "search.text", &search.text, &r.domains);
                if let Some(upc) = &search.upc {
                    check_template(&mut fail, "search.upc", upc, &r.domains);
                }
            }
        }
        failures
    }

    fn check_template(
        fail: &mut impl FnMut(&str, String),
        field: &str,
        template: &str,
        own: &[String],
    ) {
        let Some(host) = https_host(template) else {
            fail(field, format!("{template:?} is not an https:// URL"));
            return;
        };
        let count = template.matches("{q}").count();
        if count != 1 {
            fail(
                field,
                format!("{template:?} holds {{q}} {count} times, not once"),
            );
        }
        let on_own_domain = normalize_domain(host).is_some_and(|host| {
            own.iter().any(|d| {
                host == *d
                    || host
                        .strip_suffix(d.as_str())
                        .is_some_and(|sub| sub.ends_with('.'))
            })
        });
        if !on_own_domain {
            fail(
                field,
                format!("{template:?} is not on the retailer's own domains {own:?}"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retailer(id: &str, name: &str, domains: &[&str], aliases: &[&str]) -> Retailer {
        Retailer {
            id: RetailerId::new(id).unwrap(),
            name: name.into(),
            domains: domains.iter().map(|d| (*d).into()).collect(),
            aliases: aliases.iter().map(|a| (*a).into()).collect(),
            has_stores: true,
            wholesale_club: false,
            search: None,
        }
    }

    #[test]
    fn names_normalise() {
        for (raw, want) in [
            ("Amazon.com", "amazon"),
            ("Amazon.com, Inc.", "amazon"),
            ("The Home Depot", "home depot"),
            ("B&H Photo Video", "b and h photo video"),
            ("Office Depot/OfficeMax", "office depot officemax"),
            ("Cabela's", "cabelas"),
            ("Kohl\u{2019}s", "kohls"),
            ("Toys\u{201c}R\u{201d}Us", "toys r us"),
            ("Academy Sports + Outdoors", "academy sports outdoors"),
            ("Best Buy Co", "best buy"),
            ("  Big   5 ", "big 5"),
            ("Soccer com", "soccer"),
            ("The Co", ""),
        ] {
            assert_eq!(normalize_name(raw), want, "{raw}");
        }
    }

    #[test]
    fn domains_normalise() {
        for (raw, want) in [
            ("bestbuy.com", Some("bestbuy.com")),
            ("WWW.BestBuy.com", Some("bestbuy.com")),
            ("https://www.bestbuy.com/site/x?y=1", Some("bestbuy.com")),
            ("m.bestbuy.com.", Some("m.bestbuy.com")),
            ("shop.example.com:443", Some("shop.example.com")),
            ("localhost", None),
            ("", None),
            ("bad host.com", None),
            ("-x.com", None),
        ] {
            assert_eq!(normalize_domain(raw).as_deref(), want, "{raw}");
        }
    }

    #[test]
    fn resolves_by_domain_then_parent_then_name() {
        let reg = Registry::new(vec![
            retailer("best-buy", "Best Buy", &["bestbuy.com"], &["BestBuy"]),
            retailer("eastbay", "Eastbay", &[], &["East Bay"]),
        ]);
        let id = |s: &str| Some(RetailerId::new(s).unwrap());
        assert_eq!(reg.resolve(None, Some("m.bestbuy.com")), id("best-buy"));
        assert_eq!(reg.resolve(None, Some("www.bestbuy.com")), id("best-buy"));
        assert_eq!(reg.resolve(Some("BestBuy"), None), id("best-buy"));
        assert_eq!(reg.resolve(Some("East Bay"), None), id("eastbay"));
        // The domain wins; an unknown domain falls back to the name.
        assert_eq!(
            reg.resolve(Some("Eastbay"), Some("bestbuy.com")),
            id("best-buy")
        );
        assert_eq!(
            reg.resolve(Some("Eastbay"), Some("unknown.com")),
            id("eastbay")
        );
        assert_eq!(reg.resolve(Some("Any retailer"), None), None);
        assert_eq!(reg.resolve(None, Some("com")), None);
    }
}
