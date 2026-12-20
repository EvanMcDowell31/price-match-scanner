use pms_core::money::{Cents, MoneyError};

fn p(s: &str) -> Result<i64, MoneyError> {
    Cents::parse(s).map(|c| c.0)
}

#[test]
fn parses_what_a_shopper_types() {
    for (text, cents) in [
        ("$1,299.99", 129_999),
        ("1299.9", 129_990),
        ("1,299", 129_900),
        ("  $0.5 ", 50),
        ("12.", 1200),
        (".99", 99),
        ("0", 0),
        ("0.00", 0),
        ("5", 500),
        ("$5", 500),
        ("007.05", 705),
        ("1299", 129_900),
        ("12,345,678.90", 1_234_567_890),
        ("0.05", 5),
        ("\t19.99\n", 1999),
    ] {
        assert_eq!(p(text), Ok(cents), "{text:?}");
    }
}

#[test]
fn refuses_negatives() {
    for text in ["-3", "-$3.00", "$-3", "\u{2212}3.00", "\u{2212}$3"] {
        assert_eq!(p(text), Err(MoneyError::Negative), "{text:?}");
    }
}

#[test]
fn refuses_three_or_more_decimals() {
    for text in ["1.999", "1.500", "0.001", "12.3456"] {
        assert_eq!(p(text), Err(MoneyError::TooManyDecimals), "{text:?}");
    }
}

#[test]
fn refuses_misplaced_commas() {
    for text in [
        "1,29.99", "1299,99", ",299", "1,2345", "1234,567", "1,,299", "1299,", "1.5,0", "1,29",
    ] {
        assert_eq!(p(text), Err(MoneyError::MisplacedComma), "{text:?}");
    }
}

#[test]
fn refuses_letters_and_other_characters() {
    assert_eq!(p("12.99 USD"), Err(MoneyError::BadCharacter(' ')));
    assert_eq!(p("abc"), Err(MoneyError::BadCharacter('a')));
    assert_eq!(p("1O"), Err(MoneyError::BadCharacter('O')));
    assert_eq!(p("12.9x"), Err(MoneyError::BadCharacter('x')));
    assert_eq!(p("€5"), Err(MoneyError::BadCharacter('€')));
    assert_eq!(p("$$5"), Err(MoneyError::BadCharacter('$')));
    assert_eq!(p("1e3"), Err(MoneyError::BadCharacter('e')));
    assert_eq!(p("\u{0663}"), Err(MoneyError::BadCharacter('\u{0663}')));
}

#[test]
fn refuses_empty_and_digitless() {
    assert_eq!(p(""), Err(MoneyError::Empty));
    assert_eq!(p("   "), Err(MoneyError::Empty));
    assert_eq!(p("$"), Err(MoneyError::NoDigits));
    assert_eq!(p("."), Err(MoneyError::NoDigits));
    assert_eq!(p("$."), Err(MoneyError::NoDigits));
    assert_eq!(p("1.2.3"), Err(MoneyError::ManyPoints));
}

#[test]
fn overflow_past_i64_cents() {
    // i64::MAX is 9223372036854775807 cents: 92,233,720,368,547,758.07 dollars.
    assert_eq!(p("92233720368547758.07"), Ok(i64::MAX));
    assert_eq!(p("92,233,720,368,547,758.07"), Ok(i64::MAX));
    assert_eq!(p("92233720368547758.08"), Err(MoneyError::TooLarge));
    assert_eq!(p("92233720368547759"), Err(MoneyError::TooLarge));
    assert_eq!(p("9223372036854775808"), Err(MoneyError::TooLarge));
    assert_eq!(p("99999999999999999999999"), Err(MoneyError::TooLarge));
}

#[test]
fn error_messages_are_plain() {
    assert_eq!(MoneyError::Empty.to_string(), "type a price, like 12.99");
    assert_eq!(
        MoneyError::TooManyDecimals.to_string(),
        "a price has at most 2 digits after the decimal point"
    );
    assert_eq!(
        MoneyError::MisplacedComma.to_string(),
        "commas in a price go between groups of 3 digits, like 1,299.99"
    );
}

#[test]
fn display() {
    for (cents, text) in [
        (129_999, "$1,299.99"),
        (5, "$0.05"),
        (1200, "$12.00"),
        (0, "$0.00"),
        (99, "$0.99"),
        (100_000, "$1,000.00"),
        (99_999, "$999.99"),
        (123_456_789, "$1,234,567.89"),
        (-300, "\u{2212}$3.00"),
        (-5, "\u{2212}$0.05"),
        (-129_999, "\u{2212}$1,299.99"),
        (i64::MAX, "$92,233,720,368,547,758.07"),
        (i64::MIN, "\u{2212}$92,233,720,368,547,758.08"),
    ] {
        assert_eq!(Cents(cents).to_string(), text, "{cents}");
    }
    // The minus sign is U+2212, not a hyphen.
    assert!(!Cents(-300).to_string().contains('-'));
    // Width is honoured, so the app can align a column.
    assert_eq!(format!("{:>8}", Cents(5)), "   $0.05");
}

#[test]
fn display_parses_back() {
    for c in [0, 5, 99, 100, 1999, 129_999, 123_456_789, i64::MAX] {
        assert_eq!(Cents::parse(&Cents(c).to_string()), Ok(Cents(c)));
    }
}

#[test]
fn percent_rounds_half_up() {
    // 1000 bp is 10%: 5 cents is 0.5, rounds up to 1; 4 cents is 0.4, to 0.
    assert_eq!(Cents(5).percent_of(1000), Cents(1));
    assert_eq!(Cents(4).percent_of(1000), Cents(0));
    assert_eq!(Cents(14).percent_of(1000), Cents(1));
    assert_eq!(Cents(15).percent_of(1000), Cents(2));
    assert_eq!(Cents(25).percent_of(1000), Cents(3));
    assert_eq!(Cents(10_000).percent_of(500), Cents(500));
    assert_eq!(Cents(1999).percent_of(500), Cents(100)); // 99.95 rounds up
    // .5 exactly, from basis points: 1 cent at 50% is half a cent.
    assert_eq!(Cents(1).percent_of(5000), Cents(1));
    assert_eq!(Cents(1).percent_of(4999), Cents(0));
    assert_eq!(Cents(3).percent_of(5000), Cents(2));
    assert_eq!(Cents(100).percent_of(0), Cents(0));
    assert_eq!(Cents(12_345).percent_of(10_000), Cents(12_345));
    assert_eq!(Cents(100).percent_of(u16::MAX), Cents(655));
    // Negative amounts round the same way, toward +infinity at the half.
    assert_eq!(Cents(-5).percent_of(1000), Cents(0));
    assert_eq!(Cents(-6).percent_of(1000), Cents(-1));
    assert_eq!(Cents(-15).percent_of(1000), Cents(-1));
}

#[test]
fn percent_saturates_at_the_limits() {
    assert_eq!(Cents(i64::MAX).percent_of(u16::MAX), Cents(i64::MAX));
    assert_eq!(Cents(i64::MIN).percent_of(u16::MAX), Cents(i64::MIN));
    assert_eq!(Cents(i64::MAX).percent_of(10_000), Cents(i64::MAX));
    assert_eq!(Cents(i64::MAX).percent_of(0), Cents(0));
}

#[test]
fn minus_bp_matches_the_plan_table() {
    // docs/PLAN.md 4.3: 10000 -> 9500 and 1999 -> 1899 at 5%.
    assert_eq!(Cents(10_000).minus_bp(500), Cents(9500));
    assert_eq!(Cents(1999).minus_bp(500), Cents(1899));
    assert_eq!(Cents(17_999).minus_bp(0), Cents(17_999));
    // The discount rounds half up, so the price rounds half down.
    assert_eq!(Cents(105).minus_bp(1000), Cents(94));
    assert_eq!(Cents(104).minus_bp(1000), Cents(94));
    assert_eq!(Cents(100).minus_bp(10_000), Cents(0));
    assert_eq!(
        Cents(i64::MIN).minus_bp(1000),
        Cents(-8_301_034_833_169_298_227)
    );
}

#[test]
fn checked_and_saturating_arithmetic() {
    assert_eq!(Cents(2).checked_add(Cents(3)), Some(Cents(5)));
    assert_eq!(Cents(i64::MAX).checked_add(Cents(1)), None);
    assert_eq!(Cents(i64::MIN).checked_add(Cents(-1)), None);
    assert_eq!(Cents(2).checked_sub(Cents(3)), Some(Cents(-1)));
    assert_eq!(Cents(i64::MIN).checked_sub(Cents(1)), None);
    assert_eq!(Cents(i64::MAX).checked_sub(Cents(-1)), None);
    assert_eq!(Cents(2).saturating_sub(Cents(3)), Cents(-1));
    assert_eq!(Cents(i64::MIN).saturating_sub(Cents(1)), Cents(i64::MIN));
    assert_eq!(Cents(i64::MAX).saturating_sub(Cents(-1)), Cents(i64::MAX));
}

#[test]
fn sum_and_order() {
    let v = [Cents(100), Cents(250), Cents(5)];
    assert_eq!(v.iter().sum::<Cents>(), Cents(355));
    assert_eq!(v.into_iter().sum::<Cents>(), Cents(355));
    assert_eq!(Vec::<Cents>::new().into_iter().sum::<Cents>(), Cents::ZERO);
    assert_eq!(
        [Cents(i64::MAX), Cents(1)].into_iter().sum::<Cents>(),
        Cents(i64::MAX)
    );
    assert_eq!(
        [Cents(i64::MIN), Cents(-1)].into_iter().sum::<Cents>(),
        Cents(i64::MIN)
    );
    let mut s = vec![Cents(300), Cents(-5), Cents(0)];
    s.sort();
    assert_eq!(s, [Cents(-5), Cents(0), Cents(300)]);
    assert_eq!(s.iter().max(), Some(&Cents(300)));
}

mod laws {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn display_then_parse_is_identity(c in 0i64..=i64::MAX) {
            prop_assert_eq!(Cents::parse(&Cents(c).to_string()), Ok(Cents(c)));
        }

        #[test]
        fn percent_of_matches_integer_formula(c in 0i64..1_000_000_000, bp in 0u16..=u16::MAX) {
            let want = (i128::from(c) * i128::from(bp) + 5000) / 10_000;
            prop_assert_eq!(i128::from(Cents(c).percent_of(bp).0), want);
        }

        #[test]
        fn parse_never_panics(s in "\\PC{0,24}") {
            let _ = Cents::parse(&s);
        }
    }
}
