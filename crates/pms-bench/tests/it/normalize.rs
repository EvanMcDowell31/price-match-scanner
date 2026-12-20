//! The app's path from pixels to a GTIN-14: decode, then pms-core's normaliser.

use pms_bench::native::{Outcome, testkit_symbology};
use pms_core::gtin::{Symbology, normalize};
use pms_decoder::{DecodeOptions, decode_luma};
use pms_testkit::corpus::{CODES, VARIANTS_PER_CODE};
use pms_testkit::{CorpusS, FrameKind};

/// A testkit code's GTIN-14, worked out here rather than by pms-core: UPC-E
/// expanded to UPC-A, then zeros in front.
fn gtin14(s: pms_testkit::Symbology, digits: &str) -> String {
    let body = match s {
        pms_testkit::Symbology::UpcE => upce_to_upca(digits),
        _ => digits.to_owned(),
    };
    format!("{body:0>14}")
}

/// UPC-E (number system, six digits, check digit) to UPC-A, by the GS1 rule
/// on the last of the six digits.
fn upce_to_upca(e: &str) -> String {
    let d: Vec<char> = e.chars().collect();
    assert_eq!(d.len(), 8, "{e}");
    let (ns, x, check) = (d[0], &d[1..7], d[7]);
    let middle = match x[5] {
        '0'..='2' => format!("{}{}{}0000{}{}{}", x[0], x[1], x[5], x[2], x[3], x[4]),
        '3' => format!("{}{}{}00000{}{}", x[0], x[1], x[2], x[3], x[4]),
        '4' => format!("{}{}{}{}00000{}", x[0], x[1], x[2], x[3], x[4]),
        _ => format!("{}{}{}{}{}0000{}", x[0], x[1], x[2], x[3], x[4], x[5]),
    };
    format!("{ns}{middle}{check}")
}

#[test]
fn upce_expansion_follows_the_gs1_examples() {
    assert_eq!(upce_to_upca("04252614"), "042100005264");
    assert_eq!(upce_to_upca("01234505"), "012000003455");
    assert_eq!(upce_to_upca("01234531"), "012300000451");
    assert_eq!(upce_to_upca("01234548"), "012340000058");
    assert_eq!(upce_to_upca("01234565"), "012345000065");
}

#[test]
fn every_clean_render_decodes_and_normalises_to_its_gtin14() {
    let corpus = CorpusS::new(pms_bench::DEFAULT_SEED);
    assert_eq!(corpus.codes().len(), CODES);
    for (i, code) in corpus.codes().iter().enumerate() {
        let frame = corpus.frame(i * VARIANTS_PER_CODE).unwrap();
        assert_eq!(frame.kind, FrameKind::Clean, "{}", frame.id);
        let (w, h) = frame.image.dimensions();
        let want = gtin14(code.symbology, &code.digits);
        for try_harder in [false, true] {
            let got = decode_luma(w, h, frame.image.as_raw(), DecodeOptions { try_harder })
                .unwrap_or_else(|| panic!("{}: no read", frame.id));
            let symbology: Symbology = got.symbology.as_str().parse().unwrap();
            assert_eq!(symbology, testkit_symbology(code.symbology), "{}", frame.id);
            let gtin = normalize(&got.text, Some(symbology)).unwrap();
            assert_eq!(gtin.as_str(), want, "{} (TryHarder {try_harder})", frame.id);
            // The bench scores frames through the same path.
            match Outcome::of(Some(got)) {
                Outcome::Read(key) => assert_eq!(key.gtin.as_str(), want),
                other => panic!("{}: {other:?}", frame.id),
            }
        }
    }
}
