//! Port of the 68 checks of the reference `gtin_check.py` (GS1 R26.0), the
//! exhaustive sweeps, and the proptest laws.

use std::collections::{HashMap, HashSet};

use pms_core::gtin::{
    Gtin14, GtinClass, GtinError, Lookup, Symbology, check_digit, classify, normalize,
    upce_compress, upce_expand,
};
use proptest::prelude::*;

/// The check digit of an ASCII digit string.
fn cd(data: &str) -> u8 {
    let digits: Vec<u8> = data.bytes().map(|b| b - b'0').collect();
    check_digit(&digits)
}

fn with_check(data: &str) -> String {
    format!("{data}{}", cd(data))
}

fn key(raw: &str, fmt: Option<Symbology>) -> String {
    normalize(raw, fmt)
        .unwrap_or_else(|e| panic!("normalize({raw:?}, {fmt:?}) failed: {e}"))
        .to_string()
}

fn class_of(raw: &str) -> GtinClass {
    let g = Gtin14::parse(raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
    classify(&g)
}

use Symbology::{Ean8, Ean13, UpcA, UpcE};

// ---- 1. check digit: GS1 7.9.1 worked example -------------------------------

#[test]
fn check_digit_gs1_example() {
    assert_eq!(cd("37610425002123456"), 9);
}

// ---- 2. check digits of real codes -------------------------------------------

#[test]
fn check_digits_of_real_codes() {
    for code in [
        "036000291452",  // UPC-A
        "4006381333931", // EAN-13
        "96385074",      // EAN-8
        "9780306406157", // ISBN-13
        "009800895007",  // grocery item from the bench
        "071662000240",  // from the bench
        "195950543698",  // from the bench
        "673419404235",  // from the bench
    ] {
        let (body, last) = code.split_at(code.len() - 1);
        assert_eq!(cd(body), last.as_bytes()[0] - b'0', "{code}");
    }
}

#[test]
fn one_digit_typo_and_adjacent_swap_are_rejected() {
    assert!(matches!(
        Gtin14::parse("00036000291462"),
        Err(GtinError::CheckDigit { .. })
    ));
    assert!(matches!(
        Gtin14::parse("00036000921452"),
        Err(GtinError::CheckDigit { .. })
    ));
}

// ---- 3. UPC-E figures (GS1 5-15 to 5-18) and Table 5-7 ------------------------

#[test]
fn upce_figures() {
    for (gtin12, upce, rule) in [
        ("012345000058", "123455", "2a"),
        ("045670000080", "456784", "2b"),
        ("034000005673", "345670", "2c"),
        ("098400000751", "984753", "2d"),
    ] {
        assert_eq!(
            upce_compress(gtin12).as_deref(),
            Some(upce),
            "encode, rule {rule}"
        );
        assert_eq!(upce_expand(upce).as_deref(), Ok(gtin12), "decode {upce}");
        let eight = format!("0{upce}{}", &gtin12[11..]);
        assert_eq!(upce_expand(&eight).as_deref(), Ok(gtin12), "decode {eight}");
        // 7 digits: number system and symbol characters.
        assert_eq!(upce_expand(&format!("0{upce}")).as_deref(), Ok(gtin12));
    }
}

#[test]
fn not_suppressible() {
    assert_eq!(upce_compress("036000291452"), None);
    // Not a GTIN-12 at all: wrong length, non-digits, bad check digit.
    assert_eq!(upce_compress("12345000058"), None);
    assert_eq!(upce_compress("01234500005x"), None);
    assert_eq!(upce_compress("012345000059"), None);
    // A suppressible shape, but a non-zero number system.
    assert_eq!(upce_compress(&with_check("11234500005")), None);
}

#[test]
fn upce_number_system_one_is_rejected() {
    assert_eq!(
        upce_expand("11234559"),
        Err(GtinError::UpcENumberSystem('1'))
    );
}

#[test]
fn upce_wrong_check_digit_is_rejected() {
    assert_eq!(
        upce_expand("01234550"),
        Err(GtinError::UpcECheckDigit {
            expected: 8,
            found: 0
        })
    );
}

#[test]
fn upce_expand_refuses_bad_shapes() {
    assert_eq!(upce_expand("12345"), Err(GtinError::UpcELength(5)));
    assert_eq!(upce_expand("123456789"), Err(GtinError::UpcELength(9)));
    assert_eq!(upce_expand("12345x"), Err(GtinError::NotDigits));
    assert_eq!(upce_expand(""), Err(GtinError::NotDigits));
}

// ---- 4. exhaustive sweeps ------------------------------------------------------

#[test]
fn every_six_digit_upce_round_trips() {
    let mut gtins = HashSet::new();
    let (mut noncanonical, mut mismatched) = (0, 0);
    let mut first_example = None;
    for n in 0..1_000_000u32 {
        let x = format!("{n:06}");
        let g = upce_expand(&x).expect("every 6-digit string expands");
        let back = upce_compress(&g);
        match back {
            Some(b) if upce_expand(&b).as_deref() == Ok(&g) => {
                if b != x {
                    noncanonical += 1;
                    first_example.get_or_insert((x.clone(), g.clone(), b));
                }
            }
            _ => mismatched += 1,
        }
        gtins.insert(g);
    }
    assert_eq!(gtins.len(), 910_000);
    assert_eq!(noncanonical, 90_000);
    assert_eq!(mismatched, 0);
    assert_eq!(
        first_example,
        Some(("000003".into(), "000000000000".into(), "000000".into()))
    );
}

/// A small deterministic generator (SplitMix64), so no `rand` dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn digits(&mut self, n: usize) -> String {
        (0..n)
            .map(|_| char::from(b'0' + (self.next() % 10) as u8))
            .collect()
    }
}

#[test]
fn random_gtin12_to_upce_to_gtin12() {
    let mut rng = Rng(20_261_220);
    let (mut encodable, mut bad) = (0, 0);
    for _ in 0..200_000 {
        let g = with_check(&format!("0{}", rng.digits(10)));
        if let Some(e) = upce_compress(&g) {
            encodable += 1;
            if upce_expand(&e).as_deref() != Ok(&g) {
                bad += 1;
            }
        }
    }
    assert_eq!(bad, 0);
    // Random numbers rarely zero-suppress; the proptest below builds ones that do.
    assert!(encodable < 200_000);
}

// ---- 5. normalising to one key -------------------------------------------------

#[test]
fn normalize_table() {
    for (raw, fmt, want) in [
        ("036000291452", Some(UpcA), "00036000291452"), // UPC-A as most decoders return it
        ("0036000291452", Some(Ean13), "00036000291452"), // the same symbol read as EAN-13
        ("00036000291452", None, "00036000291452"),     // already 14
        ("4006381333931", Some(Ean13), "04006381333931"),
        ("96385074", Some(Ean8), "00000096385074"),
        ("9780306406157", Some(Ean13), "09780306406157"),
        ("012345000058", Some(UpcA), "00012345000058"),
        ("01234558", Some(UpcE), "00012345000058"), // 8-digit UPC-E
        ("123455", Some(UpcE), "00012345000058"),   // 6-digit UPC-E
        ("0012345000058", Some(UpcE), "00012345000058"), // UPC-E already expanded to 13
        ("0036000291452", Some(UpcA), "00036000291452"), // zxing-cpp 3.x with only upc_a asked
        (" 036000291452\n", Some(UpcA), "00036000291452"), // whitespace trimmed
        ("01234558", Some(Ean8), "00000001234558"), // the same 8 digits as EAN-8
    ] {
        assert_eq!(key(raw, fmt), want, "normalize({raw:?}, {fmt:?})");
    }
}

#[test]
fn normalize_rejection_list() {
    use GtinError::*;
    for (raw, fmt, label, want) in [
        (
            "03600029145-2",
            Some(UpcA),
            "non-digit character",
            NotDigits,
        ),
        (
            "01234558",
            None,
            "8 digits without a format",
            AmbiguousEight,
        ),
        (
            "1036000291452",
            Some(UpcA),
            "13-digit UPC-A not starting with 0",
            LeadingZeroRequired(UpcA),
        ),
        (
            "0036000291452",
            Some(UpcE),
            "13-digit value that no UPC-E expands to",
            NotUpcExpansion,
        ),
        (
            "4006381333931",
            Some(UpcA),
            "EAN-13 with a non-zero first digit given as upc_a",
            LeadingZeroRequired(UpcA),
        ),
        (
            "036000291453",
            Some(UpcA),
            "bad check digit",
            CheckDigit {
                expected: 2,
                found: 3,
            },
        ),
        (
            "96385074",
            Some(Ean13),
            "length does not suit format",
            FormatLength { fmt: Ean13, len: 8 },
        ),
    ] {
        assert_eq!(
            normalize(raw, fmt),
            Err(want),
            "{label}: ({raw:?}, {fmt:?})"
        );
    }
}

#[test]
fn normalize_other_refusals() {
    assert_eq!(normalize("", None), Err(GtinError::NotDigits));
    assert_eq!(normalize("  \n", Some(UpcA)), Err(GtinError::NotDigits));
    assert_eq!(normalize("12345", None), Err(GtinError::NotGtinLength(5)));
    assert_eq!(
        normalize("123456789012345", None),
        Err(GtinError::NotGtinLength(15))
    );
    // A 14-digit value fits no symbology.
    assert_eq!(
        normalize("00036000291452", Some(Ean13)),
        Err(GtinError::FormatLength {
            fmt: Ean13,
            len: 14
        })
    );
    // 12-digit upc_e that is a valid GTIN-12 but not an expansion, and a bad check digit.
    assert_eq!(
        normalize("036000291452", Some(UpcE)),
        Err(GtinError::NotUpcExpansion)
    );
    assert!(matches!(
        normalize("012345000059", Some(UpcE)),
        Err(GtinError::CheckDigit { .. })
    ));
    // upc_e symbol digits that expand wrongly.
    assert_eq!(
        normalize("11234559", Some(UpcE)),
        Err(GtinError::UpcENumberSystem('1'))
    );
    // Unicode digits are not digits here.
    assert_eq!(
        normalize("٠٣٦٠٠٠٢٩١٤٥٢", Some(UpcA)),
        Err(GtinError::NotDigits)
    );
}

#[test]
fn refusal_messages_are_plain_english() {
    assert_eq!(
        GtinError::AmbiguousEight.to_string(),
        "8 digits could be EAN-8 or UPC-E: scan it, or type the 12-digit UPC"
    );
    assert_eq!(
        GtinError::FormatLength { fmt: Ean13, len: 8 }.to_string(),
        "8 digits is not a valid EAN-13 number"
    );
    assert_eq!(
        GtinError::LeadingZeroRequired(UpcA).to_string(),
        "a 13-digit UPC-A number must start with 0"
    );
}

#[test]
fn eight_digit_ambiguity_has_two_keys() {
    // '01234558' has a valid EAN-8 check digit, and is also GTIN-12 012345000058 as UPC-E.
    assert_eq!(cd("0123455"), 8);
    assert_eq!(upce_expand("01234558").as_deref(), Ok("012345000058"));
    assert_ne!(key("01234558", Some(Ean8)), key("01234558", Some(UpcE)));
}

#[test]
fn ean8_upce_overlap_is_580_000() {
    let mut both = 0;
    let mut by_p6: HashMap<char, (u32, u32)> = HashMap::new();
    for n in 0..1_000_000u32 {
        let s = with_check(&format!("0{n:06}"));
        let p6 = s.as_bytes()[6] as char;
        let entry = by_p6.entry(p6).or_default();
        entry.0 += 1;
        if upce_expand(&s).is_ok() {
            both += 1;
            entry.1 += 1;
        }
    }
    assert_eq!(both, 580_000);
    for p6 in '0'..='9' {
        let want = match p6 {
            '3' => 0,
            '0' | '1' | '2' | '4' => 20_000,
            _ => 100_000,
        };
        assert_eq!(by_p6[&p6], (100_000, want), "P6 = {p6}");
    }
}

// ---- 6. the forms other systems expect -----------------------------------------

#[test]
fn per_service_spellings() {
    let g = Gtin14::parse("00036000291452").unwrap();
    assert_eq!(g.as_str(), "00036000291452");
    assert_eq!(g.gtin13(), Some("0036000291452"));
    assert_eq!(g.gtin12(), Some("036000291452"));
    assert_eq!(g.gtin8(), None);
    assert_eq!(g.kroger_product_id(), "0003600029145");

    let g = Gtin14::parse("00009800895007").unwrap();
    assert_eq!(g.gtin13(), Some("0009800895007"));
    assert_eq!(g.gtin12(), Some("009800895007"));
    assert_eq!(g.gtin8(), None);
    assert_eq!(g.kroger_product_id(), "0000980089500");

    let g = Gtin14::parse("04006381333931").unwrap();
    assert_eq!(g.gtin13(), Some("4006381333931"));
    assert_eq!(g.gtin12(), None);
    assert_eq!(g.gtin8(), None);
    assert_eq!(g.kroger_product_id(), "0400638133393");

    let g = Gtin14::parse("00000096385074").unwrap();
    assert_eq!(g.gtin13(), Some("0000096385074"));
    assert_eq!(g.gtin12(), Some("000096385074"));
    assert_eq!(g.gtin8(), Some("96385074"));
    assert_eq!(g.kroger_product_id(), "0000009638507");

    let g = Gtin14::parse("00000001234558").unwrap();
    assert_eq!(g.gtin8(), Some("01234558"));
    assert_eq!(g.kroger_product_id(), "0000000123455");

    let g = Gtin14::parse("00012345000058").unwrap();
    assert_eq!(g.gtin13(), Some("0012345000058"));
    assert_eq!(g.gtin12(), Some("012345000058"));
    assert_eq!(g.kroger_product_id(), "0001234500005");

    let g = Gtin14::parse("09780306406157").unwrap();
    assert_eq!(g.gtin13(), Some("9780306406157"));
    assert_eq!(g.kroger_product_id(), "0978030640615");
}

#[test]
fn kroger_example() {
    let k = normalize("011110417008", Some(UpcA)).unwrap();
    assert_eq!(k.kroger_product_id(), "0001111041700");
    assert_eq!(cd("0001111041700"), 8);
}

// ---- 7. classification ---------------------------------------------------------

#[test]
fn classification_table() {
    // Each key is a 13-digit body plus its computed check digit.
    let table: Vec<(&str, String, GtinClass)> = vec![
        (
            "UPC-A 036000291452",
            key("036000291452", Some(UpcA)),
            GtinClass::Gtin12 { prefix5: false },
        ),
        (
            "variable measure, 2 + 10 digits",
            with_check("0021234500199"),
            GtinClass::Rcn12Region,
        ),
        (
            "in-store, 4 + 10 digits",
            with_check("0040011223344"),
            GtinClass::Rcn12Company,
        ),
        (
            "U.P.C. prefix 5",
            with_check("0051234567890"),
            GtinClass::Gtin12 { prefix5: true },
        ),
        (
            "U.P.C. prefix 3 (drugs)",
            with_check("0031234567890"),
            GtinClass::Gtin12Drug,
        ),
        (
            "EAN-13 prefix 21 (RCN region)",
            with_check("0211234567890"),
            GtinClass::Rcn13 { prefix: 21 },
        ),
        (
            "ISBN 9780306406157",
            key("9780306406157", Some(Ean13)),
            GtinClass::IsbnIsmn,
        ),
        ("ISMN 979", with_check("0979123456789"), GtinClass::IsbnIsmn),
        (
            "ISSN prefix 977",
            with_check("0977123456700"),
            GtinClass::Issn,
        ),
        (
            "coupon prefix 99",
            with_check("0991234567890"),
            GtinClass::Coupon { prefix: 99 },
        ),
        (
            "coupon prefix 981",
            with_check("0981123456789"),
            GtinClass::Coupon { prefix: 981 },
        ),
        (
            "coupon prefix 983",
            with_check("0983123456789"),
            GtinClass::Coupon { prefix: 983 },
        ),
        (
            "refund receipt 980",
            with_check("0980123456789"),
            GtinClass::RefundReceipt,
        ),
        (
            "reserved 984",
            with_check("0984123456789"),
            GtinClass::ReservedPrefix { prefix: 984 },
        ),
        ("demo 952", with_check("0952123456789"), GtinClass::Demo13),
        (
            "legacy 951",
            with_check("0951123456789"),
            GtinClass::LegacyGid,
        ),
        (
            "plain EAN-13",
            key("4006381333931", Some(Ean13)),
            GtinClass::Gtin13,
        ),
        (
            "EAN-8 96385074",
            key("96385074", Some(Ean8)),
            GtinClass::Gtin8,
        ),
        (
            "EAN-8 prefix 2xx (RCN-8)",
            with_check("0000002001234"),
            GtinClass::Rcn8 { prefix: 200 },
        ),
        (
            "EAN-8 prefix 0xx (RCN-8)",
            with_check("0000000003456"),
            GtinClass::Rcn8 { prefix: 0 },
        ),
        (
            "EAN-8 demo 952",
            with_check("0000009521234"),
            GtinClass::Demo8,
        ),
        (
            "EAN-8 reserved 977",
            with_check("0000009771234"),
            GtinClass::ReservedGtin8 { prefix: 977 },
        ),
        (
            "GTIN-14 indicator 1",
            with_check("1003600029145"),
            GtinClass::CasePack { indicator: 1 },
        ),
        (
            "GTIN-14 indicator 9",
            with_check("9003600029145"),
            GtinClass::CasePack { indicator: 9 },
        ),
    ];
    for (label, k, want) in table {
        assert_eq!(k.len(), 14, "{label}");
        assert_eq!(class_of(&k), want, "{label}: {k}");
    }
}

/// The reference's boundaries, on the numbers either side of each range.
#[test]
fn classification_boundaries() {
    let c13 = |prefix: &str| class_of(&with_check(&format!("0{prefix}123456789")));
    assert_eq!(c13("199"), GtinClass::Gtin13);
    assert_eq!(c13("200"), GtinClass::Rcn13 { prefix: 20 });
    assert_eq!(c13("299"), GtinClass::Rcn13 { prefix: 29 });
    assert_eq!(c13("300"), GtinClass::Gtin13);
    assert_eq!(c13("976"), GtinClass::Gtin13);
    assert_eq!(c13("980"), GtinClass::RefundReceipt);
    assert_eq!(c13("982"), GtinClass::Coupon { prefix: 982 });
    assert_eq!(c13("989"), GtinClass::ReservedPrefix { prefix: 989 });
    assert_eq!(c13("990"), GtinClass::Coupon { prefix: 99 });
    assert_eq!(c13("999"), GtinClass::Coupon { prefix: 99 });
    let c8 = |prefix: &str| class_of(&with_check(&format!("000000{prefix}1234")));
    assert_eq!(c8("099"), GtinClass::Rcn8 { prefix: 99 });
    assert_eq!(c8("100"), GtinClass::Gtin8);
    assert_eq!(c8("199"), GtinClass::Gtin8);
    assert_eq!(c8("299"), GtinClass::Rcn8 { prefix: 299 });
    assert_eq!(c8("300"), GtinClass::Gtin8);
    assert_eq!(c8("951"), GtinClass::Gtin8);
    assert_eq!(c8("976"), GtinClass::Gtin8);
    assert_eq!(c8("999"), GtinClass::ReservedGtin8 { prefix: 999 });
}

#[test]
fn what_to_do_with_each_class() {
    let lookup = |k: &str| class_of(k).lookup();
    let retail = [
        key("036000291452", Some(UpcA)),
        key("4006381333931", Some(Ean13)),
        key("96385074", Some(Ean8)),
        with_check("0031234567890"), // drug
        with_check("0051234567890"), // prefix 5, flagged but looked up
    ];
    for k in retail {
        assert_eq!(lookup(&k), Lookup::Retail, "{k}");
    }
    for k in [
        key("9780306406157", Some(Ean13)),
        with_check("0977123456700"),
    ] {
        assert_eq!(lookup(&k), Lookup::BookOnly, "{k}");
    }
    let refused = [
        with_check("1003600029145"), // case pack
        with_check("0000002001234"), // RCN-8
        with_check("0021234500199"), // RCN-12 prefix 2
        with_check("0040011223344"), // RCN-12 prefix 4
        with_check("0021123456789"), // RCN-13
        with_check("0991234567890"), // coupon 99
        with_check("0981123456789"), // coupon
        with_check("0980123456789"), // refund receipt
        with_check("0952123456789"), // demo
        with_check("0951123456789"), // legacy
        with_check("0984123456789"), // reserved
        with_check("0000009771234"), // reserved GTIN-8
    ];
    for k in refused {
        match lookup(&k) {
            Lookup::Refuse(msg) => assert!(!msg.is_empty(), "{k}"),
            other => panic!("{k}: expected a refusal, got {other:?}"),
        }
    }
}

// ---- 8. worked examples --------------------------------------------------------

#[test]
fn weighted_sum_example() {
    // 3·5 + 1·4 + 3·1 + 1·9 + 3·2 + 1·0 + 3·0 + 1·0 + 3·6 + 1·3 + 3·0 = 58, so the digit is 2.
    assert_eq!(cd("03600029145"), 2);
}

#[test]
fn worked_upce_examples_with_the_template_filled_by_hand() {
    for (upce, gtin12) in [
        ("123455", "012345000058"),
        ("456784", "045670000080"),
        ("345670", "034000005673"),
        ("984753", "098400000751"),
    ] {
        let u: Vec<char> = upce.chars().collect();
        let s = |i: usize| u[i];
        let body: String = match u[5] {
            '0' | '1' | '2' => format!("0{}{}{}0000{}{}{}", s(0), s(1), s(5), s(2), s(3), s(4)),
            '3' => format!("0{}{}{}00000{}{}", s(0), s(1), s(2), s(3), s(4)),
            '4' => format!("0{}{}{}{}00000{}", s(0), s(1), s(2), s(3), s(4)),
            _ => format!("0{}{}{}{}{}0000{}", s(0), s(1), s(2), s(3), s(4), s(5)),
        };
        assert_eq!(with_check(&body), gtin12, "template for {upce}");
        assert_eq!(upce_expand(upce).as_deref(), Ok(gtin12));
        assert_eq!(key(gtin12, Some(UpcA)), format!("00{gtin12}"));
    }
}

#[test]
fn upce_000003_and_000000_share_a_gtin12() {
    assert_eq!(upce_expand("000000").as_deref(), Ok("000000000000"));
    assert_eq!(upce_expand("000003").as_deref(), Ok("000000000000"));
    assert_eq!(upce_expand("000004").as_deref(), Ok("000000000000"));
    assert_eq!(upce_expand("000005").as_deref(), Ok("000000000055"));
}

// ---- Symbology -----------------------------------------------------------------

#[test]
fn symbology_names_match_barcode_detector() {
    for (s, name) in [
        (Ean13, "ean_13"),
        (Ean8, "ean_8"),
        (UpcA, "upc_a"),
        (UpcE, "upc_e"),
    ] {
        assert_eq!(serde_json::to_string(&s).unwrap(), format!("\"{name}\""));
        assert_eq!(
            serde_json::from_str::<Symbology>(&format!("\"{name}\"")).unwrap(),
            s
        );
        assert_eq!(name.parse::<Symbology>(), Ok(s));
        assert_eq!(s.to_string(), name);
    }
    assert_eq!(
        "code_128".parse::<Symbology>(),
        Err(GtinError::UnknownSymbology("code_128".into()))
    );
    assert!(serde_json::from_str::<Symbology>("\"qr_code\"").is_err());
}

// ---- proptest laws -------------------------------------------------------------

/// A valid code with its symbology: (digits, format to scan it with).
fn valid_code() -> impl Strategy<Value = (String, Option<Symbology>)> {
    prop_oneof![
        proptest::collection::vec(0u8..10, 7).prop_map(|d| (d, Some(Ean8))),
        proptest::collection::vec(0u8..10, 11).prop_map(|d| (d, Some(UpcA))),
        proptest::collection::vec(0u8..10, 12).prop_map(|d| (d, Some(Ean13))),
        proptest::collection::vec(0u8..10, 12).prop_map(|d| (d, None)),
        proptest::collection::vec(0u8..10, 13).prop_map(|d| (d, None)),
    ]
    .prop_map(|(body, fmt)| {
        let digits: String = body.iter().map(|d| char::from(b'0' + d)).collect();
        (with_check(&digits), fmt)
    })
}

proptest! {
    #[test]
    fn normalize_is_idempotent((code, fmt) in valid_code(), pad in 0usize..3) {
        let raw = format!("{}{code}{}", " ".repeat(pad), "\n".repeat(pad));
        let k = normalize(&raw, fmt).unwrap();
        prop_assert_eq!(normalize(k.as_str(), None), Ok(k.clone()));
        prop_assert_eq!(normalize(&k.to_string(), None), Ok(k));
    }

    #[test]
    fn idempotent_for_any_input(raw in "[0-9 ]{0,16}", fmt in prop::option::of(0usize..4)) {
        let fmt = fmt.map(|i| [Ean13, Ean8, UpcA, UpcE][i]);
        if let Ok(k) = normalize(&raw, fmt) {
            prop_assert_eq!(normalize(k.as_str(), None), Ok(k));
        }
    }

    #[test]
    fn any_single_digit_change_is_refused(
        (code, fmt) in valid_code(),
        pos in 0usize..14,
        bump in 1u8..10,
    ) {
        let pos = pos % code.len();
        let mut bytes = code.clone().into_bytes();
        bytes[pos] = b'0' + (bytes[pos] - b'0' + bump) % 10;
        let changed = String::from_utf8(bytes).unwrap();
        prop_assert!(changed != code);
        prop_assert!(normalize(&changed, fmt).is_err(), "{code} -> {changed}");
    }

    #[test]
    fn gtin12_to_upce_to_gtin12_round_trips(x in "[0-9]{6}", rest in "[0-9]{11}") {
        // Built from a UPC-E string, so it always zero-suppresses.
        let g = upce_expand(&x).unwrap();
        let e = upce_compress(&g).expect("an expanded UPC-E compresses");
        prop_assert_eq!(upce_expand(&e), Ok(g));
        // Arbitrary GTIN-12s round-trip wherever they compress.
        let any = with_check(&format!("0{}", &rest[..10]));
        if let Some(e) = upce_compress(&any) {
            prop_assert_eq!(upce_expand(&e), Ok(any));
        }
    }
}
