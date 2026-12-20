//! `rgba_to_luma`: integer BT.601 weights, alpha ignored.

use pms_decoder::{DecodeOptions, Symbology, decode_luma, rgba_to_luma};
use pms_testkit::{RenderOpts, encode, render};

#[test]
fn weights_are_77_150_29_over_256() {
    let px = [
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [10, 200, 30, 255],
        [128, 128, 128, 255],
    ];
    let rgba: Vec<u8> = px.concat();
    // 255 * 77 >> 8 = 76, 255 * 150 >> 8 = 149, 255 * 29 >> 8 = 28;
    // (770 + 30000 + 870) >> 8 = 123.
    assert_eq!(rgba_to_luma(&rgba), [0, 255, 76, 149, 28, 123, 128]);
}

#[test]
fn grey_stays_the_same_grey() {
    let rgba: Vec<u8> = (0..=255u8).flat_map(|v| [v, v, v, 255]).collect();
    let want: Vec<u8> = (0..=255u8).collect();
    assert_eq!(rgba_to_luma(&rgba), want);
}

#[test]
fn alpha_and_trailing_bytes_are_ignored() {
    assert_eq!(rgba_to_luma(&[90, 90, 90, 0, 90, 90, 90, 255]), [90, 90]);
    assert_eq!(rgba_to_luma(&[200, 200, 200, 255, 1, 2, 3]), [200]);
    assert_eq!(rgba_to_luma(&[1, 2, 3]), Vec::<u8>::new());
    assert_eq!(rgba_to_luma(&[]), Vec::<u8>::new());
}

/// A canvas frame of a coloured label (dark blue bars on pale yellow) goes
/// through luma and decodes like the grey render.
#[test]
fn a_coloured_rgba_frame_decodes() {
    let enc = encode(pms_testkit::Symbology::UpcA, "036000291452").unwrap();
    let grey = render(&enc, &RenderOpts::bench(3)).unwrap();
    let rgba: Vec<u8> = grey
        .as_raw()
        .iter()
        .flat_map(|&v| {
            if v < 128 {
                [20, 30, 110, 255]
            } else {
                [250, 240, 180, 255]
            }
        })
        .collect();
    let luma = rgba_to_luma(&rgba);
    assert_eq!(luma.len(), grey.as_raw().len());
    let got = decode_luma(grey.width(), grey.height(), &luma, DecodeOptions::default()).unwrap();
    assert_eq!(
        (got.text.as_str(), got.symbology),
        ("036000291452", Symbology::UpcA)
    );
}
