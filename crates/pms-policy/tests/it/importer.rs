//! The importer on the real data, and on the real data with one thing broken.

use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::civil::{Date, date};
use jiff::tz::Offset;
use pms_policy::compile::{self, Sources};
use pms_policy::validate::Failures;
use pms_policy::{Table, Target};

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn sources() -> Sources {
    Sources::read(&data_dir()).unwrap()
}

fn today() -> Date {
    Offset::UTC.to_datetime(Timestamp::now()).date()
}

fn compile(sources: &Sources) -> Result<Table, Failures> {
    compile::compile(sources, today())
}

/// The failures of a build that must fail.
fn failures(sources: &Sources) -> Failures {
    match compile(sources) {
        Ok(_) => panic!("the build should have failed"),
        Err(f) => f,
    }
}

fn assert_mentions(failures: &Failures, parts: &[&str]) {
    assert!(
        failures.mention(parts),
        "no failure mentions {parts:?} in:\n{failures}"
    );
}

/// Replaces `from` with `to` in the research file `file`, inside the row of
/// `id` (general_electronics.json holds one row per line).
fn edit_row(sources: &mut Sources, file: &str, id: &str, from: &str, to: &str) {
    let research = sources
        .research
        .iter_mut()
        .find(|f| f.name == file)
        .unwrap();
    let key = format!("{{\"id\": \"{id}\",");
    let lines: Vec<String> = research
        .text
        .split_inclusive('\n')
        .map(|line| {
            if line.contains(&key) {
                assert!(line.contains(from), "{from:?} is not in the row of {id}");
                line.replacen(from, to, 1)
            } else {
                line.to_owned()
            }
        })
        .collect();
    research.text = lines.concat();
}

fn edit_best_buy(sources: &mut Sources, from: &str, to: &str) {
    edit_row(sources, "general_electronics.json", "best-buy", from, to);
}

/// Replaces the one occurrence of `from` in `text`.
fn replace_once(text: &mut String, from: &str, to: &str) {
    assert_eq!(text.matches(from).count(), 1, "{from:?} must occur once");
    *text = text.replacen(from, to, 1);
}

#[test]
fn the_real_data_imports_cleanly() {
    let table = compile(&sources()).unwrap_or_else(|f| panic!("{f}"));
    assert_eq!(table.policies().len(), 51);
    assert_eq!(table.retailers().len(), 108);
}

#[test]
fn the_committed_table_is_a_fresh_build_and_builds_are_byte_stable() {
    let first = compile::build(&sources(), today()).unwrap();
    let second = compile::build(&sources(), today()).unwrap();
    assert_eq!(first, second);
    let committed = std::fs::read_to_string(data_dir().join("policies.compiled.json")).unwrap();
    assert!(
        committed == first,
        "data/policies.compiled.json is stale: run `cargo xtask policies build`"
    );
    // Reading it back and writing it again gives the same bytes.
    let reread = Table::from_json(&committed).unwrap();
    assert_eq!(compile::to_json(&reread).unwrap(), committed);
    assert!(committed.ends_with("}\n"));
}

#[test]
fn every_competitor_entry_resolves() {
    let s = sources();
    let table = compile(&s).unwrap();
    let mut entries = 0;
    let mut named = 0;
    for file in &s.research {
        for row in pms_policy::raw::parse(&file.text).unwrap() {
            let policy = table
                .policy(&pms_core::RetailerId::new(&row.id).unwrap())
                .unwrap();
            for entry in row.online_competitors.iter().flatten() {
                entries += 1;
                let rule = policy
                    .competitors
                    .iter()
                    .find(|r| r.names.contains(&entry.name))
                    .unwrap_or_else(|| panic!("{}: {:?} has no rule", row.id, entry.name));
                if matches!(rule.target, Target::Named(_)) {
                    named += 1;
                } else {
                    assert!(rule.target.is_generic());
                }
            }
        }
    }
    assert_eq!(entries, 156);
    assert_eq!(named, 149, "7 entries are generic");
}

#[test]
fn a_research_change_under_a_pin_fails() {
    let mut s = sources();
    edit_best_buy(&mut s, "shipping and delivery charges", "delivery charges");
    let f = failures(&s);
    assert_mentions(
        &f,
        &[
            "best-buy",
            "shipping",
            "\"shipping and delivery charges\" does not occur",
        ],
    );
}

#[test]
fn a_tampered_pin_fails() {
    let mut s = sources();
    let overlay = s.overlay_mut("best-buy").unwrap();
    replace_once(
        &mut overlay.text,
        "\"counted from the day you receive the product\"",
        "\"counted from the day you buy the product\"",
    );
    assert_mentions(
        &failures(&s),
        &[
            "best-buy: window: pin \"counted from the day you buy the product\" does not occur in the research row",
        ],
    );
}

#[test]
fn a_rule_without_pins_fails() {
    let mut s = sources();
    // A whole overlay of its own, so the test doesn't hang on the wording of
    // Menards' real file.
    s.overlay_mut("menards").unwrap().text =
        "id = \"menards\"\nwindow = { kind = \"sale_starts_within\", pins = [] }\n".to_owned();
    assert_mentions(&failures(&s), &["menards: window: the rule has no pins"]);
}

#[test]
fn a_category_outside_the_vocabulary_fails() {
    let mut s = sources();
    let overlay = s.overlay_mut("bjs").unwrap();
    assert!(overlay.text.contains("categories = [\"tv\"]"));
    overlay.text = overlay.text.replace(
        "categories = [\"tv\"]",
        "categories = [\"tv\", \"TVs\", \"tv\"]",
    );
    let failures = failures(&s);
    assert_mentions(
        &failures,
        &[
            "bjs",
            "\"TVs\" is not a category name (one of home_electronics, tv,",
        ],
    );
    assert_mentions(&failures, &["bjs", "\"tv\" is repeated"]);
}

#[test]
fn an_unknown_competitor_fails() {
    let mut s = sources();
    edit_best_buy(
        &mut s,
        "{\"name\": \"Abt\", \"domain\": \"abt.com\"",
        "{\"name\": \"Abtronix\", \"domain\": \"abtronix.example\"",
    );
    assert_mentions(
        &failures(&s),
        &["best-buy: onlineCompetitors: \"Abtronix\" (abtronix.example) resolves to no retailer"],
    );
}

#[test]
fn a_generic_entry_needs_its_scope() {
    let mut s = sources();
    let overlay = s.overlay_mut("kohls").unwrap();
    overlay.text = "# stub: typed rules pending\nid = \"kohls\"\n".into();
    assert_mentions(
        &failures(&s),
        &[
            "kohls: onlineCompetitors: \"Direct competitors: non-wholesale retailers",
            "(no domain) resolves to no retailer",
        ],
    );
}

#[test]
fn tractor_supply_needs_a_generic_scope() {
    let mut s = sources();
    s.overlay_mut("tractor-supply").unwrap().text = "id = \"tractor-supply\"\n".into();
    assert_mentions(
        &failures(&s),
        &["tractor-supply: scope: the row matches competitors but lists none"],
    );
}

#[test]
fn an_overlay_rule_for_a_competitor_off_the_list_fails() {
    let mut s = sources();
    s.overlay_mut("best-buy")
        .unwrap()
        .text
        .push_str("\n[[competitor]]\nmatch = \"kohls.com\"\nstock = \"required\"\npins = [\"immediately available\"]\n");
    assert_mentions(
        &failures(&s),
        &[
            "best-buy: competitor[kohls.com]: \"kohls.com\" is not on this retailer's competitor list",
        ],
    );
}

#[test]
fn a_duplicate_json_key_fails() {
    let mut s = sources();
    edit_best_buy(
        &mut s,
        "\"name\": \"Best Buy\",",
        "\"name\": \"Best Buy\", \"name\": \"Best Buy\",",
    );
    assert_mentions(
        &failures(&s),
        &["general_electronics.json", "duplicate key \"name\""],
    );
}

#[test]
fn an_unknown_or_missing_research_key_fails() {
    let mut s = sources();
    edit_best_buy(&mut s, "\"limits\":", "\"limit\":");
    assert_mentions(
        &failures(&s),
        &["general_electronics.json", "unknown field `limit`"],
    );
}

#[test]
fn a_bad_date_fails() {
    let mut s = sources();
    edit_best_buy(
        &mut s,
        "\"checked\": \"2026-12-20\"",
        "\"checked\": \"2026-02-30\"",
    );
    edit_best_buy(
        &mut s,
        "\"policyUpdated\": \"2026-10-30\"",
        "\"policyUpdated\": \"10/30/2026\"",
    );
    let f = failures(&s);
    assert_mentions(
        &f,
        &["best-buy: checked: \"2026-02-30\" is not a date in the calendar"],
    );
    assert_mentions(
        &f,
        &["best-buy: policyUpdated: \"10/30/2026\" is not a YYYY-MM-DD date"],
    );
}

#[test]
fn policy_updated_after_checked_fails() {
    let mut s = sources();
    edit_best_buy(
        &mut s,
        "\"policyUpdated\": \"2026-10-30\"",
        "\"policyUpdated\": \"2026-12-21\"",
    );
    assert_mentions(
        &failures(&s),
        &["best-buy: policyUpdated: 2026-12-21 is after checked 2026-12-20"],
    );
}

#[test]
fn checked_after_the_build_date_fails() {
    let f = match compile::compile(&sources(), date(2026, 12, 19)) {
        Ok(_) => panic!("rows checked on 2026-12-20 can't build on 2026-12-19"),
        Err(f) => f,
    };
    assert_mentions(
        &f,
        &["best-buy: checked: 2026-12-20 is after the build date 2026-12-19"],
    );
}

#[test]
fn holiday_dates_out_of_order_fail() {
    let mut s = sources();
    edit_best_buy(
        &mut s,
        "\"purchaseEnd\": \"2026-12-31\"",
        "\"purchaseEnd\": \"2026-10-01\"",
    );
    edit_best_buy(
        &mut s,
        "\"claimBy\": \"2027-01-15\"",
        "\"claimBy\": \"2026-09-01\"",
    );
    let f = failures(&s);
    assert_mentions(
        &f,
        &["best-buy: holiday2026: purchaseStart 2026-10-30 is after purchaseEnd 2026-10-01"],
    );
    assert_mentions(
        &f,
        &["best-buy: holiday2026: claimBy 2026-09-01 is before purchaseEnd 2026-10-01"],
    );
}

#[test]
fn a_window_over_365_days_fails() {
    let mut s = sources();
    edit_best_buy(
        &mut s,
        "\"ownPriceDropWindowDays\": 15",
        "\"ownPriceDropWindowDays\": 366",
    );
    assert_mentions(
        &failures(&s),
        &["best-buy: ownPriceDropWindowDays: 366 days is outside 0–365"],
    );
}

#[test]
fn inconsistent_rows_fail() {
    let mut s = sources();
    // Target matches no competitors, so it can list none and take no local ads.
    edit_row(
        &mut s,
        "general_electronics.json",
        "target",
        "\"localCompetitorAds\": false",
        "\"localCompetitorAds\": true",
    );
    edit_best_buy(
        &mut s,
        "\"policyUrl\": \"https://",
        "\"policyUrl\": \"http://",
    );
    let f = failures(&s);
    assert_mentions(
        &f,
        &["target: localCompetitorAds: can't be true when matchesCompetitors is false"],
    );
    assert_mentions(&f, &["best-buy: policyUrl:", "is not an https:// URL"]);
}

#[test]
fn a_non_https_search_template_fails() {
    let mut s = sources();
    replace_once(
        &mut s.registry.text,
        "\"https://www.bestbuy.com/site/searchpage.jsp?st={q}\"",
        "\"http://www.bestbuy.com/site/searchpage.jsp?st={q}\"",
    );
    assert_mentions(
        &failures(&s),
        &[
            "best-buy: search.text: \"http://www.bestbuy.com",
            "is not an https:// URL",
        ],
    );
}

#[test]
fn an_off_domain_search_template_fails() {
    let mut s = sources();
    replace_once(
        &mut s.registry.text,
        "\"https://www.bestbuy.com/site/searchpage.jsp?st={q}\"",
        "\"https://www.bestbuy.com.example.net/site/searchpage.jsp?st={q}\"",
    );
    assert_mentions(
        &failures(&s),
        &[
            "best-buy: search.text:",
            "is not on the retailer's own domains [\"bestbuy.com\"]",
        ],
    );
}

#[test]
fn two_retailers_sharing_a_domain_fail() {
    let mut s = sources();
    replace_once(
        &mut s.registry.text,
        "domains = [\"bestbuy.com\"]",
        "domains = [\"bestbuy.com\", \"amazon.com\"]",
    );
    assert_mentions(&failures(&s), &["\"amazon.com\" also belongs to"]);
}

#[test]
fn overlays_and_rows_must_pair_up() {
    let mut s = sources();
    s.overlays.retain(|f| f.name != "target.toml");
    s.overlays
        .push(compile::SourceFile::new("nobody.toml", "id = \"nobody\"\n"));
    s.overlays.push(compile::SourceFile::new(
        "misnamed.toml",
        "id = \"walmart\"\n",
    ));
    let f = failures(&s);
    assert_mentions(
        &f,
        &["target: overlay: data/overlay/target.toml is missing"],
    );
    assert_mentions(&f, &["nobody: overlay: no research row has this id"]);
    assert_mentions(
        &f,
        &["misnamed: id: overlay misnamed.toml says id = \"walmart\""],
    );
}

#[test]
fn a_bad_overlay_key_is_named() {
    let mut s = sources();
    s.overlay_mut("best-buy")
        .unwrap()
        .text
        .push_str("\nbeat_by = 5\n");
    assert_mentions(
        &failures(&s),
        &["best-buy: -: overlay best-buy.toml:", "beat_by"],
    );
}

#[test]
fn every_failure_is_reported_together() {
    let mut s = sources();
    edit_best_buy(
        &mut s,
        "\"checked\": \"2026-12-20\"",
        "\"checked\": \"2026-13-01\"",
    );
    replace_once(
        &mut s.registry.text,
        "domains = [\"bestbuy.com\"]",
        "domains = [\"BestBuy.com\"]",
    );
    s.overlay_mut("menards").unwrap().text =
        "id = \"menards\"\nbeat = { bp = 0, pins = [\"Menards\"] }\n".into();
    let f = failures(&s);
    assert_mentions(&f, &["best-buy: checked:"]);
    assert_mentions(
        &f,
        &["best-buy: domains: \"BestBuy.com\" is not a lower-case host name"],
    );
    assert_mentions(&f, &["menards: beat: 0 basis points is outside 1–10000"]);
    let text = f.to_string();
    assert!(
        text.starts_with(&format!(
            "the policy table can't be built: {} problems\n",
            f.0.len()
        )),
        "{text}"
    );
}

#[test]
fn local_ads_must_say_whose_and_agree_with_the_row() {
    let mut s = sources();
    replace_once(
        &mut s.overlay_mut("lowes").unwrap().text,
        "local_ads = { stores = \"any\", pins = [\"from another local retailer\"] }\n",
        "",
    );
    replace_once(
        &mut s.overlay_mut("target").unwrap().text,
        "id = \"target\"\n",
        "id = \"target\"\nlocal_ads = { stores = \"any\", pins = [\"Target\"] }\n",
    );
    replace_once(
        &mut s.overlay_mut("fred-meyer").unwrap().text,
        "miles = 20,",
        "miles = 0,",
    );
    let f = failures(&s);
    assert_mentions(
        &f,
        &["lowes: local_ads:", "local_ads.stores must say whose"],
    );
    assert_mentions(&f, &["target: local_ads:", "doesn't say local ads qualify"]);
    assert_mentions(
        &f,
        &["fred-meyer: local_ads.miles: 0 miles is outside 1–1000"],
    );
}

#[test]
fn a_refusal_side_must_be_open_in_a_refusing_row() {
    let mut s = sources();
    replace_once(
        &mut s.overlay_mut("target").unwrap().text,
        "id = \"target\"\n",
        "id = \"target\"\nrefuses_competitors = { channels = [\"online\"], pins = [\"competitors' prices (ended 28 Jul 2025)\"] }\n",
    );
    replace_once(
        &mut s.overlay_mut("best-buy").unwrap().text,
        "id = \"best-buy\"\n",
        "id = \"best-buy\"\nrefuses_competitors = { channels = [\"in_store\"], pins = [\"Qualified Competitors\"] }\n",
    );
    let f = failures(&s);
    assert_mentions(
        &f,
        &[
            "target: refuses_competitors.channels: the research row already decides this side (online: true)",
        ],
    );
    assert_mentions(
        &f,
        &[
            "best-buy: refuses_competitors:",
            "matchesCompetitors: false",
        ],
    );
}

#[test]
fn a_window_note_never_says_lowest() {
    let mut s = sources();
    replace_once(
        &mut s.overlay_mut("best-buy").unwrap().text,
        "you can also ask during the return period",
        "you can also ask for the lowest price during the return period",
    );
    assert_mentions(
        &failures(&s),
        &["best-buy: competitor_window.note: says \"lowest\" or \"guarantee\""],
    );
}
