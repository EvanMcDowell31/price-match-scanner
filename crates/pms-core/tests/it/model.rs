use pms_core::model::{ModelMatch, ModelNumber, compare, looks_like_upc};

fn suffix(a: &str, b: &str) -> ModelMatch {
    ModelMatch::DiffersBySuffix {
        a_suffix: a.into(),
        b_suffix: b.into(),
    }
}

#[test]
fn normalize_table() {
    for (raw, want) in [
        ("UN65DU7200FXZA", "UN65DU7200FXZA"),
        ("un65du7200fxza", "UN65DU7200FXZA"),
        ("KD-55X85K", "KD55X85K"),
        ("KD55X85K/B", "KD55X85KB"),
        (" kd 55 x85k ", "KD55X85K"),
        ("WH-1000XM5.B_US", "WH1000XM5BUS"),
        ("a/b-c d.e_f", "ABCDEF"),
        ("  ", ""),
        ("", ""),
        ("MQ-9 (2024)", "MQ92024"),
    ] {
        assert_eq!(ModelNumber::normalize(raw).as_str(), want, "{raw:?}");
    }
    assert_eq!(ModelNumber::normalize("kd-55").to_string(), "KD55");
}

#[test]
fn exact_ignores_case_and_punctuation() {
    for (a, b) in [
        ("UN65DU7200FXZA", "un65du7200fxza"),
        ("KD-55X85K", "KD55X85K"),
        ("KD 55 X85K", "kd.55.x85k"),
        ("A/B-100", "ab100"),
        ("AB", "ab"), // short models still match when identical
    ] {
        assert_eq!(compare(a, b), ModelMatch::Exact, "{a:?} vs {b:?}");
    }
}

#[test]
fn a_suffix_is_never_exact() {
    // Region suffix.
    assert_eq!(compare("UN65DU7200FXZA", "UN65DU7200"), suffix("FXZA", ""));
    assert_eq!(compare("UN65DU7200", "UN65DU7200FXZA"), suffix("", "FXZA"));
    // Colour suffix, with punctuation and case on both sides.
    assert_eq!(compare("KD-55X85K", "KD55X85K/B"), suffix("", "B"));
    assert_eq!(compare("kd55x85k/b", "KD-55X85K"), suffix("B", ""));
    // Exactly five characters is long enough to be a base.
    assert_eq!(compare("AB123", "AB123X"), suffix("", "X"));
    assert_eq!(compare("AB123", "ab-123-xyz"), suffix("", "XYZ"));
}

#[test]
fn short_prefixes_are_different() {
    // Four characters is too short to call the rest a suffix.
    assert_eq!(compare("AB12", "AB123"), ModelMatch::Different);
    assert_eq!(compare("A1", "A1B2C3D4"), ModelMatch::Different);
    assert_eq!(compare("55", "55X85K"), ModelMatch::Different);
}

#[test]
fn unrelated_models_are_different() {
    for (a, b) in [
        ("UN65DU7200", "UN65DU8000"),
        ("KD55X85K", "KD65X85K"),
        ("WH1000XM4", "WH1000XM5"),
        // A shared prefix that is not a strict prefix of the other.
        ("UN65DU7200FXZA", "UN65DU7200XZA"),
        ("XM5ABC", "ABCXM5"),
    ] {
        assert_eq!(compare(a, b), ModelMatch::Different, "{a:?} vs {b:?}");
    }
}

#[test]
fn nothing_to_compare_is_different() {
    assert_eq!(compare("", ""), ModelMatch::Different);
    assert_eq!(compare("---", " / "), ModelMatch::Different);
    assert_eq!(compare("", "KD55X85K"), ModelMatch::Different);
    assert_eq!(compare("KD55X85K", ""), ModelMatch::Different);
}

#[test]
fn compare_is_symmetric_with_suffixes_swapped() {
    for (a, b) in [
        ("UN65DU7200FXZA", "UN65DU7200"),
        ("KD-55X85K", "KD55X85K/B"),
        ("ABCDE", "ABCDF"),
        ("AB1", "AB1X"),
        ("same-1", "SAME1"),
    ] {
        let swapped = match compare(b, a) {
            ModelMatch::DiffersBySuffix { a_suffix, b_suffix } => ModelMatch::DiffersBySuffix {
                a_suffix: b_suffix,
                b_suffix: a_suffix,
            },
            other => other,
        };
        assert_eq!(compare(a, b), swapped, "{a:?} vs {b:?}");
    }
}

#[test]
fn a_upc_in_the_model_field() {
    for yes in [
        "036000291452",   // 12 digits
        "0036000291452",  // 13
        "00036000291452", // 14
        " 036000291452 ",
        "0 36000 29145 2",
        "036000-291452",
    ] {
        assert!(looks_like_upc(yes), "{yes:?}");
    }
    for no in [
        "",
        "UN65DU7200",
        "03600029145",     // 11 digits
        "000360002914520", // 15 digits
        "03600029145X",    // a letter
        "KD55X85K",
        "123456",
    ] {
        assert!(!looks_like_upc(no), "{no:?}");
    }
}
