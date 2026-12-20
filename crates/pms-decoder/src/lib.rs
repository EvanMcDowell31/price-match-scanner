//! The barcode decoder: rxing behind a Web Worker entry point.
//!
//! - **Native (rlib)**, for the bench and tests: [`decode_luma`] reads one
//!   EAN-13, EAN-8, UPC-A or UPC-E from an 8-bit grey frame, and
//!   [`rgba_to_luma`] turns canvas pixels into that grey frame.
//! - **Browser (cdylib, wasm32)**: `start()` is the worker's entry point.
//!   `decoder-worker.js` imports the generated glue and calls it once; it sets
//!   the worker's `onmessage`, then posts [`READY`]. The messages are defined
//!   in [`protocol`].
//!
//! The decoder reports the digits as rxing reads them, with the symbology; the
//! app turns them into a GTIN-14 with `pms_core::gtin::normalize`.

use std::collections::HashSet;

use rxing::common::GlobalHistogramBinarizer;
use rxing::oned::MultiFormatUPCEANReader;
use rxing::{BinaryBitmap, DecodeHints, Luma8Source, Reader};
use wasm_bindgen::prelude::wasm_bindgen;

pub mod protocol;
mod symbology;
#[cfg(target_arch = "wasm32")]
mod worker;

pub use protocol::READY;
pub use symbology::Symbology;
#[cfg(target_arch = "wasm32")]
pub use worker::start;

/// How hard to look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecodeOptions {
    /// rxing's TryHarder: scan every row instead of the 15 around the middle,
    /// and try the frame turned by 90 degrees. Slower; the scan loop sets it on
    /// alternate frames (docs/PLAN.md 2.3).
    pub try_harder: bool,
}

/// A code read from a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    /// The digits as rxing reports them, check digit included: EAN-13 13,
    /// EAN-8 8, UPC-A 12, UPC-E 8 (number system, six digits, check digit).
    pub text: String,
    pub symbology: Symbology,
}

/// The decoder's version, so the page can tell which build its worker runs.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Reads one EAN-13, EAN-8, UPC-A or UPC-E from a `width` x `height` grey
/// frame (`luma`: row-major, one byte per pixel). `None` when there is no
/// code, its check digit is wrong, or `luma` doesn't match the size.
pub fn decode_luma(width: u32, height: u32, luma: &[u8], opts: DecodeOptions) -> Option<Decoded> {
    if width == 0 || height == 0 {
        return None;
    }
    // Refuses a length other than width * height; borrows, never copies.
    let source = Luma8Source::new_with_slice(luma, width, height).ok()?;
    // For rows, rxing's HybridBinarizer is this binarizer (it differs only in
    // the 2D matrix, which 1D readers never ask for), so use it directly.
    let mut bitmap = BinaryBitmap::new(GlobalHistogramBinarizer::new(source));
    let hints = hints(opts.try_harder);
    let result = MultiFormatUPCEANReader::new(&hints)
        .decode_with_hints(&mut bitmap, &hints)
        .ok()?;
    let symbology = Symbology::from_format(*result.getBarcodeFormat())?;
    Some(Decoded {
        text: result.getText().to_owned(),
        symbology,
    })
}

/// The four retail formats, and TryHarder as asked. With both EAN-13 and
/// UPC-A listed, a UPC-A comes back as UPC-A with 12 digits, as in Java ZXing.
fn hints(try_harder: bool) -> DecodeHints {
    DecodeHints {
        PossibleFormats: Some(HashSet::from(Symbology::ALL.map(Symbology::format))),
        TryHarder: Some(try_harder),
        ..DecodeHints::default()
    }
}

/// Canvas pixels (RGBA, 4 bytes each) to grey with integer BT.601 weights:
/// `(77 R + 150 G + 29 B) >> 8`. The weights sum to 256, so white stays 255.
/// Alpha is ignored, and so are trailing bytes short of a whole pixel.
pub fn rgba_to_luma(rgba: &[u8]) -> Vec<u8> {
    let (pixels, _) = rgba.as_chunks::<4>();
    pixels
        .iter()
        .map(|&[r, g, b, _]| {
            let y = 77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b);
            // At most (255 * 256) >> 8 = 255, so the cast can't truncate.
            (y >> 8) as u8
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use rxing::BarcodeFormat;

    use super::*;

    #[test]
    fn version_is_the_crate_version() {
        assert_eq!(version(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn hints_list_exactly_the_four_retail_formats() {
        for try_harder in [false, true] {
            let h = hints(try_harder);
            assert_eq!(h.TryHarder, Some(try_harder));
            let formats = h.PossibleFormats.unwrap();
            let want = HashSet::from([
                BarcodeFormat::EAN_13,
                BarcodeFormat::EAN_8,
                BarcodeFormat::UPC_A,
                BarcodeFormat::UPC_E,
            ]);
            assert_eq!(formats, want);
        }
    }
}
