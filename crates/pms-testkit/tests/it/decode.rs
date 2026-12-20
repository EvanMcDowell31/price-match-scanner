//! The renders must decode: rxing (a dev-dependency, never used by the
//! encoder) reads each golden code back to the same digits.

use image::GrayImage;
use pms_testkit::corpus::{CLUTTER_FRAMES, POSITIVE_FRAMES, VARIANTS_PER_CODE};
use pms_testkit::y4m::{default_digits, fake_camera_frame};
use pms_testkit::{CorpusS, Expected, FrameKind, RenderOpts, Symbology, encode, render};
use rxing::BarcodeFormat;

fn read(img: &GrayImage) -> Option<(BarcodeFormat, String)> {
    let r = rxing::helpers::detect_in_luma(img.as_raw().clone(), img.width(), img.height(), None)
        .ok()?;
    Some((*r.getBarcodeFormat(), r.getText().to_owned()))
}

fn format_of(s: Symbology) -> BarcodeFormat {
    match s {
        Symbology::Ean13 => BarcodeFormat::EAN_13,
        Symbology::Ean8 => BarcodeFormat::EAN_8,
        Symbology::UpcA => BarcodeFormat::UPC_A,
        Symbology::UpcE => BarcodeFormat::UPC_E,
    }
}

#[test]
fn golden_codes_decode_at_every_module_width() {
    for s in Symbology::ALL {
        let digits = default_digits(s);
        let enc = encode(s, digits).unwrap();
        for px in 2..=4 {
            let img = render(&enc, &RenderOpts::bench(px)).unwrap();
            assert_eq!(
                read(&img),
                Some((format_of(s), digits.to_owned())),
                "{s:?} at {px} px"
            );
        }
    }
}

#[test]
fn fake_camera_frames_decode() {
    for s in Symbology::ALL {
        let digits = default_digits(s);
        let enc = encode(s, digits).unwrap();
        for i in [0, 17, 59] {
            let img = fake_camera_frame(&enc, 11, i).unwrap();
            assert_eq!(
                read(&img),
                Some((format_of(s), digits.to_owned())),
                "{s:?} frame {i}"
            );
        }
    }
}

#[test]
fn corpus_clean_frames_decode_to_their_digits() {
    let corpus = CorpusS::new(2026);
    // Four codes per format: one from each end and two spread between.
    for fmt in 0..4 {
        for k in [0, 31, 77, 124] {
            let code = fmt * 125 + k;
            let f = corpus.frame(code * VARIANTS_PER_CODE).unwrap();
            assert_eq!(f.kind, FrameKind::Clean);
            let Expected::Digits(want) = &f.expected else {
                panic!("clean frame expects digits");
            };
            let got = read(&f.image).map(|r| r.1);
            assert_eq!(got.as_ref(), Some(want), "{}", f.id);
        }
    }
}

#[test]
fn clutter_and_wrong_check_digit_frames_decode_to_nothing() {
    let corpus = CorpusS::new(2026);
    for n in (0..CLUTTER_FRAMES).step_by(25) {
        let f = corpus.frame(POSITIVE_FRAMES + n).unwrap();
        assert_eq!(read(&f.image), None, "{}", f.id);
    }
    for n in (0..500).step_by(25) {
        let f = corpus.frame(POSITIVE_FRAMES + CLUTTER_FRAMES + n).unwrap();
        assert_eq!(f.kind, FrameKind::WrongCheckDigit);
        assert_eq!(read(&f.image), None, "{}", f.id);
    }
}
