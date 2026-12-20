//! `decode_luma` against pms-testkit renders, which never use a decoder.

use std::ops::Range;

use pms_decoder::{DecodeOptions, Decoded, Symbology, decode_luma};
use pms_testkit::corpus::{CLUTTER_FRAMES, CODES, POSITIVE_FRAMES, VARIANTS_PER_CODE};
use pms_testkit::y4m::default_digits;
use pms_testkit::{CorpusS, Expected, FrameKind, RenderOpts, encode, render};

use crate::symbology;

const FAST: DecodeOptions = DecodeOptions { try_harder: false };
const HARD: DecodeOptions = DecodeOptions { try_harder: true };

/// Decodes a testkit image (an `image::GrayImage`).
macro_rules! read {
    ($img:expr, $opts:expr) => {
        decode_luma($img.width(), $img.height(), $img.as_raw(), $opts)
    };
}

/// Turns a grey frame 90 degrees clockwise.
fn rotate90(w: u32, h: u32, px: &[u8]) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![0; w * h];
    for y in 0..h {
        for x in 0..w {
            out[x * h + (h - 1 - y)] = px[y * w + x];
        }
    }
    out
}

/// What rxing reports, pinned: EAN-13 13 digits, EAN-8 8, UPC-A 12 (not the
/// 13-digit EAN-13 form) and UPC-E 8 (not expanded), as Java ZXing does.
#[test]
fn golden_codes_decode_with_the_pinned_digit_counts() {
    for s in pms_testkit::Symbology::ALL {
        let digits = default_digits(s);
        let want_len = match s {
            pms_testkit::Symbology::Ean13 => 13,
            pms_testkit::Symbology::UpcA => 12,
            pms_testkit::Symbology::Ean8 | pms_testkit::Symbology::UpcE => 8,
        };
        let enc = encode(s, digits).unwrap();
        for px in 2..=4 {
            let img = render(&enc, &RenderOpts::bench(px)).unwrap();
            for opts in [FAST, HARD] {
                let got = read!(img, opts).unwrap_or_else(|| panic!("{s:?} at {px} px"));
                assert_eq!(got.text, digits, "{s:?} at {px} px, {opts:?}");
                assert_eq!(got.text.len(), want_len);
                assert_eq!(got.symbology, symbology(s));
            }
        }
    }
}

#[test]
fn every_clean_corpus_frame_decodes_to_its_digits() {
    let corpus = CorpusS::new(2026);
    for code in 0..CODES {
        let f = corpus.frame(code * VARIANTS_PER_CODE).unwrap();
        assert_eq!(f.kind, FrameKind::Clean);
        let Expected::Digits(want) = &f.expected else {
            panic!("{} expects digits", f.id);
        };
        let got = read!(f.image, FAST).unwrap_or_else(|| panic!("{} not read", f.id));
        assert_eq!(&got.text, want, "{}", f.id);
        assert_eq!(Some(got.symbology), f.symbology.map(symbology), "{}", f.id);
    }
}

#[test]
fn clutter_and_wrong_check_digits_decode_to_nothing() {
    let corpus = CorpusS::new(2026);
    let clutter = (0..CLUTTER_FRAMES).step_by(10).map(|n| POSITIVE_FRAMES + n);
    let wrong = (0..CODES)
        .step_by(10)
        .map(|n| POSITIVE_FRAMES + CLUTTER_FRAMES + n);
    for i in clutter.chain(wrong) {
        let f = corpus.frame(i).unwrap();
        assert_eq!(f.expected, Expected::NoAccept);
        for opts in [FAST, HARD] {
            assert_eq!(read!(f.image, opts), None, "{} {opts:?}", f.id);
        }
    }
}

/// A white frame but for `rows`, which repeat the frame's middle row.
fn strip(w: u32, h: u32, px: &[u8], rows: Range<usize>) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let middle = &px[h / 2 * w..(h / 2 + 1) * w];
    let mut out = vec![255; w * h];
    for y in rows {
        out[y * w..(y + 1) * w].copy_from_slice(middle);
    }
    out
}

/// In a 360-row frame, off scans rows 103, 114, ..., 257 and on scans every
/// row from 72 to 287; neither scans the frame turned by 90 degrees.
#[test]
fn try_harder_scans_every_row_of_the_middle_three_fifths() {
    let enc = encode(pms_testkit::Symbology::Ean13, "4006381333931").unwrap();
    let img = render(&enc, &RenderOpts::bench(2)).unwrap();
    let (w, h) = img.dimensions();
    assert_eq!(h, 360);
    let want = Some(Decoded {
        text: "4006381333931".to_owned(),
        symbology: Symbology::Ean13,
    });
    for rows in [104..114, 72..103, 258..288] {
        let px = strip(w, h, img.as_raw(), rows.clone());
        assert_eq!(decode_luma(w, h, &px, FAST), None, "off, rows {rows:?}");
        assert_eq!(decode_luma(w, h, &px, HARD), want, "on, rows {rows:?}");
    }
    for rows in [0..72, 288..360] {
        let px = strip(w, h, img.as_raw(), rows.clone());
        assert_eq!(decode_luma(w, h, &px, HARD), None, "on, rows {rows:?}");
    }
    let turned = rotate90(w, h, img.as_raw());
    assert_eq!(decode_luma(h, w, &turned, FAST), None);
    assert_eq!(decode_luma(h, w, &turned, HARD), None);
}

#[test]
fn sizes_that_do_not_match_are_refused_without_panicking() {
    let enc = encode(pms_testkit::Symbology::Ean8, "96385074").unwrap();
    let img = render(&enc, &RenderOpts::bench(3)).unwrap();
    let (w, h) = img.dimensions();
    let px = img.as_raw();
    for opts in [FAST, HARD] {
        assert!(read!(img, opts).is_some());
        assert_eq!(decode_luma(w, h, &px[1..], opts), None, "short");
        assert_eq!(decode_luma(w - 1, h, px, opts), None, "long");
        assert_eq!(decode_luma(0, h, &[], opts), None);
        assert_eq!(decode_luma(w, 0, &[], opts), None);
        assert_eq!(decode_luma(u32::MAX, u32::MAX, px, opts), None);
        for (w, h) in [(1, 1), (2, 2), (3, 1), (1, 3), (40, 40)] {
            for fill in [0u8, 128, 255] {
                let flat = vec![fill; (w * h) as usize];
                assert_eq!(decode_luma(w, h, &flat, opts), None, "{w}x{h} of {fill}");
            }
        }
    }
}
