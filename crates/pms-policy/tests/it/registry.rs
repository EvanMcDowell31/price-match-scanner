//! The registry loader (`data/retailers.toml`) and what it refuses.

use pms_core::RetailerId;
use pms_policy::Registry;

const ONE: &str = r#"
[[retailer]]
id = "office-depot"
name = "Office Depot/OfficeMax"
domains = ["officedepot.com", "officemax.com"]
aliases = ["Office Depot", "OfficeMax"]
has_stores = true
wholesale_club = false
search = { text = "https://www.officedepot.com/a/search/?q={q}", verified = false }
"#;

fn file(retailers: &str) -> String {
    format!("schema = 1\n{retailers}")
}

/// One more retailer, `extra`, after Office Depot.
fn with(extra: &str) -> String {
    file(&format!("{ONE}\n[[retailer]]\n{extra}"))
}

/// The loader's failures, one per line.
fn refused(text: &str) -> String {
    match Registry::from_toml(text) {
        Ok(_) => panic!("the registry should have been refused:\n{text}"),
        Err(failures) => failures
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn assert_refused(text: &str, part: &str) {
    let failures = refused(text);
    assert!(failures.contains(part), "{part:?} not in:\n{failures}");
}

const PLAIN: &str = "name = \"Plain\"\ndomains = [\"plain.com\"]\naliases = []\nhas_stores = false\nwholesale_club = false\n";

#[test]
fn the_real_registry_loads() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/retailers.toml");
    let registry = Registry::from_toml(&std::fs::read_to_string(path).unwrap())
        .unwrap_or_else(|failures| panic!("{failures:#?}"));
    assert_eq!(registry.retailers().len(), 108);
}

#[test]
fn a_good_file_loads_and_resolves() {
    let registry = Registry::from_toml(&with(&format!(
        "id = \"plain\"\n{PLAIN}search = {{ text = \"https://search.plain.com/s?q={{q}}\", upc = \"https://plain.com/upc/{{q}}\", verified = false }}\n"
    )))
    .unwrap();
    let id = |s: &str| Some(RetailerId::new(s).unwrap());
    assert_eq!(
        registry.resolve(Some("OfficeMax"), None),
        id("office-depot")
    );
    assert_eq!(
        registry.resolve(Some("Office Depot, Inc."), None),
        id("office-depot")
    );
    assert_eq!(
        registry.resolve(None, Some("www.officemax.com")),
        id("office-depot")
    );
    assert_eq!(registry.resolve(None, Some("shop.plain.com")), id("plain"));
    assert_eq!(registry.resolve(Some("plain.com"), None), id("plain"));
}

#[test]
fn two_retailers_sharing_a_domain_are_refused() {
    assert_refused(
        &with(&format!(
            "id = \"plain\"\n{}",
            PLAIN.replace("[\"plain.com\"]", "[\"plain.com\", \"officemax.com\"]")
        )),
        "plain: domains: \"officemax.com\" also belongs to office-depot",
    );
}

#[test]
fn two_retailers_sharing_an_alias_are_refused() {
    assert_refused(
        &with(&format!(
            "id = \"plain\"\n{}",
            PLAIN.replace("aliases = []", "aliases = [\"The Office-Depot Inc\"]")
        )),
        "plain: aliases: \"The Office-Depot Inc\" normalises to \"office depot\", like \"Office Depot\" of office-depot",
    );
}

#[test]
fn ids_and_domains_are_checked() {
    assert_refused(
        &with(&format!("id = \"office-depot\"\n{PLAIN}")),
        "office-depot: id: id appears more than once",
    );
    for bad in [
        "www.plain.com",
        "Plain.com",
        "https://plain.com",
        "plain.com/",
        "plain",
    ] {
        assert_refused(
            &with(&format!(
                "id = \"plain\"\n{}",
                PLAIN.replace("\"plain.com\"", &format!("{bad:?}"))
            )),
            &format!("plain: domains: {bad:?} is not a lower-case host name"),
        );
    }
    assert!(refused(&with(&format!("id = \"Plain\"\n{PLAIN}"))).contains("retailers.toml: -:"));
    assert_refused(
        &file(ONE).replace("schema = 1", "schema = 2"),
        "retailers.toml: schema: schema 2 is not 1",
    );
    assert_refused(
        &with(&format!("id = \"plain\"\n{PLAIN}colour = \"blue\"\n")),
        "unknown field `colour`",
    );
}

#[test]
fn search_templates_are_checked() {
    let template = |text: &str| {
        with(&format!(
            "id = \"plain\"\n{PLAIN}search = {{ text = {text:?}, verified = false }}\n"
        ))
    };
    assert_refused(
        &template("http://plain.com/s?q={q}"),
        "plain: search.text: \"http://plain.com/s?q={q}\" is not an https:// URL",
    );
    assert_refused(
        &template("https://plain.com/s?q="),
        "holds {q} 0 times, not once",
    );
    assert_refused(
        &template("https://plain.com/s?q={q}&r={q}"),
        "holds {q} 2 times, not once",
    );
    assert_refused(
        &template("https://plain.com.evil.example/s?q={q}"),
        "is not on the retailer's own domains [\"plain.com\"]",
    );
    assert_refused(
        &template("https://notplain.com/s?q={q}"),
        "is not on the retailer's own domains",
    );
    assert_refused(
        &template("https://user@plain.com/s?q={q}"),
        "is not an https:// URL",
    );
    assert_refused(
        &with(&format!(
            "id = \"plain\"\n{PLAIN}search = {{ text = \"https://plain.com/s?q={{q}}\", upc = \"https://upc.example/{{q}}\", verified = false }}\n"
        )),
        "plain: search.upc:",
    );
    assert!(Registry::from_toml(&template("https://www.plain.com/s?q={q}")).is_ok());
}
