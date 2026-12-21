//! The "About" section: the not-affiliated note, each source's data
//! attribution (docs/PLAN.md 5) and the third-party software with its
//! licences, read from `THIRD_PARTY.md` at build time. Nothing here names a
//! licence for this app itself (docs/PLAN.md A10).

use leptos::prelude::*;

/// `THIRD_PARTY.md`, as it was when the app was built.
const THIRD_PARTY: &str = include_str!("../../../../../THIRD_PARTY.md");

/// A Rust crate the app is built from, as `THIRD_PARTY.md` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crate {
    pub name: String,
    pub version: String,
    pub licence: String,
}

/// The rows of the "Rust crates" table in `markdown`: name, then the
/// licence and version the table gives. Rows without those are skipped.
pub fn parse_crates(markdown: &str) -> Vec<Crate> {
    let mut in_section = false;
    let mut crates = Vec::new();
    for line in markdown.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            in_section = heading.trim() == "Rust crates";
            continue;
        }
        if !in_section || !line.trim_start().starts_with('|') {
            continue;
        }
        // | Name | URL | Licence | Version | Use |
        let cells: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        let [name, _url, licence, version, ..] = cells.as_slice() else {
            continue;
        };
        let header = *name == "Name";
        let rule = name.chars().all(|c| matches!(c, '-' | ':' | ' '));
        if header || rule || name.is_empty() || licence.is_empty() {
            continue;
        }
        crates.push(Crate {
            name: (*name).to_owned(),
            version: (*version).to_owned(),
            licence: (*licence).to_owned(),
        });
    }
    crates
}

/// The crates this build lists.
pub fn crates() -> Vec<Crate> {
    parse_crates(THIRD_PARTY)
}

/// One data source's credit line, and where it links.
pub struct Attribution {
    pub text: &'static str,
    pub link: Option<(&'static str, &'static str)>,
}

/// What each source asks us to say (docs/PLAN.md 5, "Attribution").
pub const ATTRIBUTIONS: [Attribution; 8] = [
    Attribution {
        text: "Product data © Open Food Facts contributors, under the Open Database Licence (ODbL).",
        link: Some(("Open Food Facts", "https://world.openfoodfacts.org")),
    },
    Attribution {
        text: "Product data © Open Products Facts contributors, under the Open Database Licence (ODbL).",
        link: Some(("Open Products Facts", "https://world.openproductsfacts.org")),
    },
    Attribution {
        text: "Product data © Open Beauty Facts contributors, under the Open Database Licence (ODbL).",
        link: Some(("Open Beauty Facts", "https://world.openbeautyfacts.org")),
    },
    Attribution {
        text: "Prices: Open Prices (Open Food Facts), under the Open Database Licence (ODbL).",
        link: Some(("Open Prices", "https://prices.openfoodfacts.org")),
    },
    Attribution {
        text: "UPCitemdb.",
        link: Some(("upcitemdb.com", "https://www.upcitemdb.com")),
    },
    Attribution {
        text: "Prices via SearchApi (Google Shopping).",
        link: Some(("searchapi.io", "https://www.searchapi.io")),
    },
    Attribution {
        text: "Prices via Serper.",
        link: Some(("serper.dev", "https://serper.dev")),
    },
    Attribution {
        text: "Data by Keepa.",
        link: Some(("keepa.com", "https://keepa.com")),
    },
];

/// Best Buy asks to be credited in plain view.
pub const BEST_BUY_CREDIT: &str = "Product data and prices from Best Buy.";

/// The licence's text, which the ODbL credit points to.
const ODBL_LINK: (&str, &str) = (
    "Open Database Licence",
    "https://opendatacommons.org/licenses/odbl/1-0/",
);

/// The "About" section.
#[component]
pub fn About() -> impl IntoView {
    let credits = ATTRIBUTIONS
        .iter()
        .map(|credit| {
            let link = credit.link.map(|(label, href)| {
                view! {
                    " "
                    <a href=href target="_blank" rel="noopener noreferrer">
                        {label}
                    </a>
                }
            });
            view! {
                <li>
                    {credit.text}
                    {link}
                </li>
            }
        })
        .collect_view();
    let packages = crates()
        .into_iter()
        .map(|krate| {
            view! {
                <li>{format!("{} {}: {}", krate.name, krate.version, krate.licence)}</li>
            }
        })
        .collect_view();
    view! {
        <section class="settings-section" aria-labelledby="about-title">
            <h2 id="about-title">"About"</h2>
            <p>"Not affiliated with any retailer. The store decides every price match at the register."</p>
            <p>
                "This app helps you ask for a price match. It doesn't promise one, and policies change, so check the store's own words."
            </p>
            <h3>"Where the data comes from"</h3>
            <p class="credit-strong">{BEST_BUY_CREDIT}</p>
            <ul class="credits">
                {credits} <li>
                    "The ODbL's terms are at "
                    <a href=ODBL_LINK.1 target="_blank" rel="noopener noreferrer">
                        {ODBL_LINK.0}
                    </a> "."
                </li>
            </ul>
            <h3>"Software this app is built from"</h3>
            <details>
                <summary>{format!("Show the {} packages and their licences", crates().len())}</summary>
                <ul class="packages">{packages}</ul>
            </details>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_read_row_by_row() {
        let markdown = "# Third-party\n\n## Rust crates\n\nprose | with a pipe\n\n| Name | URL | Licence | Version | Use |\n| --- | --- | --- | --- | --- |\n| axum | https://crates.io/crates/axum | MIT | 0.8.9 | server |\n| rustls | https://crates.io/crates/rustls | Apache-2.0 OR ISC OR MIT | 0.23.48 | TLS |\n\n## Data sources\n\n| Name | URL | Licence | Status | Use |\n| --- | --- | --- | --- | --- |\n| Open Prices | https://prices | ODbL 1.0 | planned | prices |\n";
        assert_eq!(
            parse_crates(markdown),
            [
                Crate {
                    name: "axum".to_owned(),
                    version: "0.8.9".to_owned(),
                    licence: "MIT".to_owned()
                },
                Crate {
                    name: "rustls".to_owned(),
                    version: "0.23.48".to_owned(),
                    licence: "Apache-2.0 OR ISC OR MIT".to_owned()
                },
            ]
        );
    }

    #[test]
    fn short_rows_and_other_sections_are_skipped() {
        assert!(parse_crates("").is_empty());
        assert!(parse_crates("## Rust crates\n| only | two |\n|  |  | MIT | 1 |\n").is_empty());
        assert!(parse_crates("## Data sources\n| a | b | MIT | 1 | c |\n").is_empty());
    }

    #[test]
    fn this_builds_list_is_the_real_one() {
        let crates = crates();
        assert!(crates.len() >= 30, "{}", crates.len());
        let find = |name: &str| crates.iter().find(|krate| krate.name == name);
        let leptos = find("leptos").unwrap();
        assert_eq!(leptos.licence, "MIT");
        assert!(!leptos.version.is_empty());
        assert_eq!(find("rustls").unwrap().licence, "Apache-2.0 OR ISC OR MIT");
        // The header and the rule under it are not crates.
        assert!(find("Name").is_none());
        assert!(crates.iter().all(|krate| !krate.name.starts_with('-')));
        assert!(crates.iter().all(|krate| !krate.licence.is_empty()));
    }

    #[test]
    fn every_source_is_credited_and_best_buy_stands_out() {
        let all: String = ATTRIBUTIONS.iter().map(|credit| credit.text).collect();
        for name in [
            "Open Food Facts",
            "Open Products Facts",
            "Open Beauty Facts",
            "Open Prices",
            "UPCitemdb",
            "SearchApi",
            "Serper",
            "Keepa",
        ] {
            assert!(all.contains(name), "{name}");
        }
        assert!(all.matches("ODbL").count() >= 4);
        assert_eq!(BEST_BUY_CREDIT, "Product data and prices from Best Buy.");
        for credit in &ATTRIBUTIONS {
            if let Some((_, href)) = credit.link {
                assert!(href.starts_with("https://"), "{href}");
            }
        }
    }
}
