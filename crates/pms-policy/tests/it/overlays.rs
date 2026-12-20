//! The overlay files in `data/overlay/` parse and are named by their ids.

use std::path::Path;

use pms_policy::overlay;

#[test]
fn every_overlay_file_parses_and_names_its_id() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/overlay");
    let mut files = 0;
    let mut stubs = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let parsed = overlay::parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(format!("{}.toml", parsed.id), name);
        if text.contains("# stub: typed rules pending") {
            stubs.push(name);
        }
        files += 1;
    }
    assert_eq!(files, 51);
    // Every overlay has had its typed rules written (T15).
    assert!(stubs.is_empty(), "overlays still stubs: {stubs:?}");
}

#[test]
fn best_buy_has_the_worked_example_rules() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/overlay");
    let o = overlay::parse(&std::fs::read_to_string(dir.join("best-buy.toml")).unwrap()).unwrap();
    assert_eq!(o.scope.unwrap().rule, overlay::ScopeKind::Named);
    assert!(o.identity.is_some() && o.shipping.is_some() && o.window.is_some());
    assert_eq!(o.member_tiers.len(), 1);
    assert_eq!(o.blackouts.len(), 1);
    assert!(o.proof.in_store.is_some());
    let matches: Vec<&str> = o
        .competitor
        .iter()
        .flat_map(|c| c.matches.0.iter().map(String::as_str))
        .collect();
    assert!(matches.contains(&"amazon.com") && matches.contains(&"costco.com"));
}
