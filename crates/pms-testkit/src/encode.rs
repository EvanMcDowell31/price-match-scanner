//! EAN-13, EAN-8, UPC-A and UPC-E as module strings ("1" = bar), straight
//! from the GS1 General Specifications tables. No decoder is involved.

use pms_core::gtin::check_digit;

use crate::error::Error;

/// The four retail symbologies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Symbology {
    Ean13,
    Ean8,
    UpcA,
    UpcE,
}

impl Symbology {
    pub const ALL: [Symbology; 4] = [Self::Ean13, Self::Ean8, Self::UpcA, Self::UpcE];

    /// Digits in the human-readable string, check digit included (UPC-E: the
    /// number system digit, six data digits and the check digit).
    pub fn digit_count(self) -> usize {
        match self {
            Self::Ean13 => 13,
            Self::Ean8 | Self::UpcE => 8,
            Self::UpcA => 12,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ean13 => "ean13",
            Self::Ean8 => "ean8",
            Self::UpcA => "upca",
            Self::UpcE => "upce",
        }
    }

    /// Quiet zones in modules, left and right. GS1 General Specifications:
    /// EAN-13 11 and 7, UPC-A 9 and 9, EAN-8 7 and 7, UPC-E 9 and 7. (For
    /// EAN-13 the left zone is wider because the first digit is printed in it.)
    pub fn quiet_zones(self) -> (u32, u32) {
        match self {
            Self::Ean13 => (11, 7),
            Self::UpcA => (9, 9),
            Self::Ean8 => (7, 7),
            Self::UpcE => (9, 7),
        }
    }
}

// Digit patterns, 7 modules each, index = digit. L ("odd parity") and R are
// complements; G ("even parity") is R reversed. A test checks those relations.
const L: [&str; 10] = [
    "0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011",
    "0110111", "0001011",
];
const G: [&str; 10] = [
    "0100111", "0110011", "0011011", "0100001", "0011101", "0111001", "0000101", "0010001",
    "0001001", "0010111",
];
const R: [&str; 10] = [
    "1110010", "1100110", "1101100", "1000010", "1011100", "1001110", "1010000", "1000100",
    "1001000", "1110100",
];

/// EAN-13: the first digit picks the L/G pattern of the next six digits.
const EAN13_PARITY: [&str; 10] = [
    "LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL",
    "LGGLGL",
];

/// UPC-E with number system 0, by check digit (G = "even"). Number system 1
/// uses the inverse.
const UPCE_PARITY_NS0: [&str; 10] = [
    "GGGLLL", "GGLGLL", "GGLLGL", "GGLLLG", "GLGGLL", "GLLGGL", "GLLLGG", "GLGLGL", "GLGLLG",
    "GLLGLG",
];

const START_END: &str = "101";
const CENTRE: &str = "01010";
const UPCE_END: &str = "010101";

/// An encoded symbol: modules between the outer guards (no quiet zones).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoded {
    pub symbology: Symbology,
    /// The digits as given (UPC-E: eight digits, number system first).
    pub digits: String,
    /// `"101" + … + "101"`; 1 is a bar.
    pub modules: String,
    pub quiet_left: u32,
    pub quiet_right: u32,
}

/// Encodes `digits`, which must be all digits with a valid check digit.
pub fn encode(symbology: Symbology, digits: &str) -> Result<Encoded, Error> {
    encode_inner(symbology, digits, true)
}

/// Like [`encode`] but does not check the check digit, so negative tests can
/// render a code with one wrong digit. Length, digits and (UPC-E) number system
/// are still checked. Never use this for a real code.
pub fn encode_skipping_check_digit_validation(
    symbology: Symbology,
    digits: &str,
) -> Result<Encoded, Error> {
    encode_inner(symbology, digits, false)
}

fn encode_inner(symbology: Symbology, digits: &str, verify: bool) -> Result<Encoded, Error> {
    if digits.len() != symbology.digit_count() {
        return Err(Error::Length {
            symbology,
            found: digits.len(),
        });
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::NotDigits);
    }
    let d: Vec<u8> = digits.bytes().map(|b| b - b'0').collect();
    let last = d[d.len() - 1];

    let check_body: Vec<u8> = match symbology {
        Symbology::UpcE => {
            if d[0] > 1 {
                return Err(Error::NumberSystem(d[0]));
            }
            upce_to_upca_body(&d)
        }
        _ => d[..d.len() - 1].to_vec(),
    };
    if verify {
        let expected = check_digit(&check_body);
        if expected != last {
            return Err(Error::CheckDigit {
                expected,
                found: last,
            });
        }
    }

    let mut m = String::from(START_END);
    match symbology {
        Symbology::Ean13 => {
            push_with_parity(&mut m, &d[1..7], EAN13_PARITY[usize::from(d[0])]);
            m.push_str(CENTRE);
            push_with_parity(&mut m, &d[7..13], "RRRRRR");
        }
        // UPC-A is EAN-13 with a leading 0: that 0 is L-coded, so the six left
        // digits are the first six digits, all L.
        Symbology::UpcA => {
            push_with_parity(&mut m, &d[0..6], "LLLLLL");
            m.push_str(CENTRE);
            push_with_parity(&mut m, &d[6..12], "RRRRRR");
        }
        Symbology::Ean8 => {
            push_with_parity(&mut m, &d[0..4], "LLLL");
            m.push_str(CENTRE);
            push_with_parity(&mut m, &d[4..8], "RRRR");
        }
        Symbology::UpcE => {
            let base = UPCE_PARITY_NS0[usize::from(last)];
            let pattern: String = if d[0] == 0 {
                base.to_owned()
            } else {
                base.chars()
                    .map(|c| if c == 'G' { 'L' } else { 'G' })
                    .collect()
            };
            push_with_parity(&mut m, &d[1..7], &pattern);
        }
    }
    match symbology {
        Symbology::UpcE => m.push_str(UPCE_END),
        _ => m.push_str(START_END),
    }

    let (quiet_left, quiet_right) = symbology.quiet_zones();
    Ok(Encoded {
        symbology,
        digits: digits.to_owned(),
        modules: m,
        quiet_left,
        quiet_right,
    })
}

fn push_with_parity(out: &mut String, digits: &[u8], pattern: &str) {
    for (dig, p) in digits.iter().zip(pattern.chars()) {
        let i = usize::from(*dig);
        out.push_str(match p {
            'L' => L[i],
            'G' => G[i],
            _ => R[i],
        });
    }
}

/// The 11-digit UPC-A body (number system + 10 digits) a UPC-E expands to,
/// by the last of its six data digits. `d` is the 8-digit UPC-E.
fn upce_to_upca_body(d: &[u8]) -> Vec<u8> {
    let ns = d[0];
    let [a, b, c, dd, e, f] = [d[1], d[2], d[3], d[4], d[5], d[6]];
    match f {
        0..=2 => vec![ns, a, b, f, 0, 0, 0, 0, c, dd, e],
        3 => vec![ns, a, b, c, 0, 0, 0, 0, 0, dd, e],
        4 => vec![ns, a, b, c, dd, 0, 0, 0, 0, 0, e],
        _ => vec![ns, a, b, c, dd, e, 0, 0, 0, 0, f],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Golden module strings, written by hand from the GS1 tables, one piece per
    // guard or digit so each can be checked against the table by eye.

    #[test]
    fn ean13_4006381333931() {
        // First digit 4 -> LGLLGG. Left 0 0 6 3 8 1 = L0 G0 L6 L3 G8 G1.
        // Right 3 3 3 9 3 1 = R3 R3 R3 R9 R3 R1.
        let want = concat!(
            "101", "0001101", "0100111", "0101111", "0111101", "0001001", "0110011", "01010",
            "1000010", "1000010", "1000010", "1110100", "1000010", "1100110", "101",
        );
        assert_eq!(
            encode(Symbology::Ean13, "4006381333931").unwrap().modules,
            want
        );
    }

    #[test]
    fn upca_036000291452() {
        // Left 0 3 6 0 0 0 = L; right 2 9 1 4 5 2 = R.
        let want = concat!(
            "101", "0001101", "0111101", "0101111", "0001101", "0001101", "0001101", "01010",
            "1101100", "1110100", "1100110", "1011100", "1001110", "1101100", "101",
        );
        assert_eq!(
            encode(Symbology::UpcA, "036000291452").unwrap().modules,
            want
        );
    }

    #[test]
    fn ean8_96385074() {
        // Left 9 6 3 8 = L; right 5 0 7 4 = R.
        let want = concat!(
            "101", "0001011", "0101111", "0111101", "0110111", "01010", "1001110", "1110010",
            "1000100", "1011100", "101",
        );
        assert_eq!(encode(Symbology::Ean8, "96385074").unwrap().modules, want);
    }

    #[test]
    fn upce_04252614() {
        // Number system 0, check digit 4 -> EOEEOO = G L G G L L over 4 2 5 2 6 1.
        let want = concat!(
            "101", "0011101", "0010011", "0111001", "0011011", "0101111", "0011001", "010101",
        );
        assert_eq!(encode(Symbology::UpcE, "04252614").unwrap().modules, want);
    }

    #[test]
    fn upce_number_system_1_inverts_parity() {
        // 1 + 234567 + check: find the check digit that encodes, then compare
        // with the ns-0 table inverted (hand-written G/L swap).
        let e = (0..10)
            .find_map(|c| encode(Symbology::UpcE, &format!("1234567{c}")).ok())
            .unwrap();
        let last = usize::from(e.digits.as_bytes()[7] - b'0');
        let inverted: String = UPCE_PARITY_NS0[last]
            .chars()
            .map(|c| if c == 'G' { 'L' } else { 'G' })
            .collect();
        let six: Vec<u8> = e.digits.bytes().skip(1).take(6).map(|b| b - b'0').collect();
        let mut want = String::from("101");
        push_with_parity(&mut want, &six, &inverted);
        want.push_str("010101");
        assert_eq!(e.modules, want);
    }

    #[test]
    fn table_relations() {
        for i in 0..10 {
            let comp: String = L[i]
                .chars()
                .map(|c| if c == '0' { '1' } else { '0' })
                .collect();
            assert_eq!(R[i], comp, "R{i} is L{i} complemented");
            let rev: String = R[i].chars().rev().collect();
            assert_eq!(G[i], rev, "G{i} is R{i} reversed");
            assert_eq!(L[i].len(), 7);
        }
    }

    #[test]
    fn module_counts_and_guards() {
        for (s, digits, n) in [
            (Symbology::Ean13, "4006381333931", 95),
            (Symbology::UpcA, "036000291452", 95),
            (Symbology::Ean8, "96385074", 67),
            (Symbology::UpcE, "04252614", 51),
        ] {
            let e = encode(s, digits).unwrap();
            assert_eq!(e.modules.len(), n, "{s:?}");
            assert!(e.modules.starts_with("101"));
        }
    }

    #[test]
    fn refuses_bad_input() {
        assert!(matches!(
            encode(Symbology::Ean13, "4006381333932"),
            Err(Error::CheckDigit {
                expected: 1,
                found: 2
            })
        ));
        assert!(matches!(
            encode(Symbology::Ean13, "400638133393"),
            Err(Error::Length { found: 12, .. })
        ));
        assert!(matches!(
            encode(Symbology::Ean8, "9638507x"),
            Err(Error::NotDigits)
        ));
        assert!(matches!(
            encode(Symbology::UpcA, "036000291453"),
            Err(Error::CheckDigit { .. })
        ));
        assert!(matches!(
            encode(Symbology::UpcE, "04252615"),
            Err(Error::CheckDigit { .. })
        ));
        assert!(matches!(
            encode(Symbology::UpcE, "24252614"),
            Err(Error::NumberSystem(2))
        ));
    }

    #[test]
    fn skipping_validation_encodes_the_bad_digit() {
        let bad =
            encode_skipping_check_digit_validation(Symbology::Ean13, "4006381333932").unwrap();
        let good = encode(Symbology::Ean13, "4006381333931").unwrap();
        assert_ne!(bad.modules, good.modules);
        assert_eq!(bad.modules.len(), 95);
        assert!(encode_skipping_check_digit_validation(Symbology::Ean13, "40063813339").is_err());
    }

    #[test]
    fn upce_expansion_covers_all_endings() {
        // Digits are 0 + abcdef + check; the expansion's check digit must
        // agree for every ending class.
        for f in 0..10u8 {
            let body = [0, 1, 2, 3, 4, 5, f];
            let mut d = body.to_vec();
            let exp = upce_to_upca_body(&[body[0], 1, 2, 3, 4, 5, f, 0]);
            assert_eq!(exp.len(), 11);
            d.push(check_digit(&exp));
            let s: String = d.iter().map(|x| char::from(b'0' + x)).collect();
            assert!(encode(Symbology::UpcE, &s).is_ok(), "{s}");
        }
    }
}
