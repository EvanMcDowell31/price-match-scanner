//! Corpus S (plan 7.2 and A6): synthetic, seeded frames for the decoder bench.
//!
//! 125 codes per format (500), each clean and with the 8 degradations
//! (4,500 frames), then 500 clutter frames with no code and 500 clean frames of
//! codes with one wrong check digit. Frames are rendered on demand, so nothing
//! touches the disk unless the caller writes it.

use std::collections::HashSet;

use image::{GrayImage, Luma};

use crate::degrade::{self, Degradation};
use crate::encode::{Symbology, encode, encode_skipping_check_digit_validation};
use crate::error::Error;
use crate::render::{RenderOpts, fill_rect, render};
use pms_core::gtin::check_digit;

use crate::rng::{Rng, mix};

pub const CODES_PER_FORMAT: usize = 125;
pub const CODES: usize = CODES_PER_FORMAT * 4;
/// A clean frame plus the 8 degradations.
pub const VARIANTS_PER_CODE: usize = 1 + Degradation::ALL.len();
pub const POSITIVE_FRAMES: usize = CODES * VARIANTS_PER_CODE;
pub const CLUTTER_FRAMES: usize = 500;
pub const WRONG_DIGIT_FRAMES: usize = CODES;
pub const TOTAL_FRAMES: usize = POSITIVE_FRAMES + CLUTTER_FRAMES + WRONG_DIGIT_FRAMES;

const FRAME_W: u32 = 960;
const FRAME_H: u32 = 360;

/// What a frame is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameKind {
    Clean,
    Degraded(Degradation),
    /// Random bars and text-like marks, no code.
    Clutter,
    /// A clean render of a code whose check digit is wrong.
    WrongCheckDigit,
}

/// What a decoder should do with a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expected {
    /// Read exactly these digits (UPC-E: the 8-digit form).
    Digits(String),
    /// Accept nothing.
    NoAccept,
}

/// One frame and its expected answer.
#[derive(Clone, Debug)]
pub struct Frame {
    /// Stable, human-readable, for example `ean13-4006381333931-blur`.
    pub id: String,
    pub symbology: Option<Symbology>,
    pub kind: FrameKind,
    pub expected: Expected,
    pub module_px: Option<u32>,
    /// 960x360, 8-bit grey.
    pub image: GrayImage,
}

/// One code of the corpus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorpusCode {
    pub symbology: Symbology,
    pub digits: String,
}

/// Corpus S for one seed.
pub struct CorpusS {
    seed: u64,
    codes: Vec<CorpusCode>,
}

impl CorpusS {
    /// Picks the 500 codes (125 per format, no repeats within a format).
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(mix(seed, 0, 0));
        let mut codes = Vec::with_capacity(CODES);
        for symbology in Symbology::ALL {
            let mut seen = HashSet::new();
            while seen.len() < CODES_PER_FORMAT {
                let digits = random_code(symbology, &mut rng);
                if seen.insert(digits.clone()) {
                    codes.push(CorpusCode { symbology, digits });
                }
            }
        }
        Self { seed, codes }
    }

    pub fn codes(&self) -> &[CorpusCode] {
        &self.codes
    }

    /// 5,500: 4,500 with a code, 500 clutter, 500 wrong check digit.
    pub fn len(&self) -> usize {
        TOTAL_FRAMES
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// Renders frame `index` (0..len). Order: for each code, the clean frame
    /// then the 8 degradations; then the clutter; then the wrong-digit frames.
    pub fn frame(&self, index: usize) -> Result<Frame, Error> {
        if index < POSITIVE_FRAMES {
            self.positive(index / VARIANTS_PER_CODE, index % VARIANTS_PER_CODE)
        } else if index < POSITIVE_FRAMES + CLUTTER_FRAMES {
            self.clutter_frame(index - POSITIVE_FRAMES)
        } else if index < TOTAL_FRAMES {
            self.wrong_digit_frame(index - POSITIVE_FRAMES - CLUTTER_FRAMES)
        } else {
            Err(Error::Degenerate("frame index"))
        }
    }

    /// All frames, rendered one at a time.
    pub fn frames(&self) -> impl Iterator<Item = Result<Frame, Error>> + '_ {
        (0..self.len()).map(|i| self.frame(i))
    }

    fn module_px(&self, code: usize) -> u32 {
        Rng::new(mix(self.seed, code as u64, 1)).range(2, 4)
    }

    fn positive(&self, code: usize, variant: usize) -> Result<Frame, Error> {
        let c = &self.codes[code];
        let px = self.module_px(code);
        let clean = render(&encode(c.symbology, &c.digits)?, &RenderOpts::bench(px))?;
        let (kind, image, suffix) = if variant == 0 {
            (FrameKind::Clean, clean, "clean")
        } else {
            let d = Degradation::ALL[variant - 1];
            let seed = mix(self.seed, code as u64, 100 + variant as u64);
            (FrameKind::Degraded(d), d.apply(&clean, px, seed)?, d.name())
        };
        Ok(Frame {
            id: format!("{}-{}-{suffix}", c.symbology.name(), c.digits),
            symbology: Some(c.symbology),
            kind,
            expected: Expected::Digits(c.digits.clone()),
            module_px: Some(px),
            image,
        })
    }

    fn clutter_frame(&self, n: usize) -> Result<Frame, Error> {
        Ok(Frame {
            id: format!("clutter-{n:03}"),
            symbology: None,
            kind: FrameKind::Clutter,
            expected: Expected::NoAccept,
            module_px: None,
            image: clutter(mix(self.seed, n as u64, 2), FRAME_W, FRAME_H),
        })
    }

    fn wrong_digit_frame(&self, n: usize) -> Result<Frame, Error> {
        let c = &self.codes[n];
        let mut rng = Rng::new(mix(self.seed, n as u64, 3));
        let mut digits = c.digits.clone().into_bytes();
        let last = digits.len() - 1;
        let old = digits[last] - b'0';
        digits[last] = b'0' + (old + 1 + rng.below(9) as u8) % 10;
        let wrong = String::from_utf8_lossy(&digits).into_owned();
        let px = self.module_px(n);
        let enc = encode_skipping_check_digit_validation(c.symbology, &wrong)?;
        Ok(Frame {
            id: format!("{}-{wrong}-wrongcheck", c.symbology.name()),
            symbology: Some(c.symbology),
            kind: FrameKind::WrongCheckDigit,
            expected: Expected::NoAccept,
            module_px: Some(px),
            image: render(&enc, &RenderOpts::bench(px))?,
        })
    }
}

/// A valid code of `symbology` with random digits. EAN-13 never starts with 0
/// (readers report those as UPC-A), UPC-A avoids the coupon and in-store
/// number systems, UPC-E uses number system 0.
fn random_code(symbology: Symbology, rng: &mut Rng) -> String {
    let digit = |rng: &mut Rng| rng.below(10) as u8;
    let mut body: Vec<u8> = match symbology {
        Symbology::Ean13 => {
            let mut v = vec![rng.range(1, 9) as u8];
            v.extend((0..11).map(|_| digit(rng)));
            v
        }
        Symbology::Ean8 => (0..7).map(|_| digit(rng)).collect(),
        Symbology::UpcA => {
            let mut v = vec![[0u8, 1, 6, 7, 8, 9][rng.below(6) as usize]];
            v.extend((0..10).map(|_| digit(rng)));
            v
        }
        Symbology::UpcE => {
            let mut v = vec![0u8];
            v.extend((0..6).map(|_| digit(rng)));
            // The check digit belongs to the expanded UPC-A.
            let check = check_digit(&upce_expansion(&v));
            v.push(check);
            return v.iter().map(|d| char::from(b'0' + d)).collect();
        }
    };
    body.push(check_digit(&body));
    body.iter().map(|d| char::from(b'0' + d)).collect()
}

/// The 11-digit UPC-A body of `ns` + six UPC-E digits (GS1 expansion table).
fn upce_expansion(d: &[u8]) -> Vec<u8> {
    let [ns, a, b, c, dd, e, f] = [d[0], d[1], d[2], d[3], d[4], d[5], d[6]];
    match f {
        0..=2 => vec![ns, a, b, f, 0, 0, 0, 0, c, dd, e],
        3 => vec![ns, a, b, c, 0, 0, 0, 0, 0, dd, e],
        4 => vec![ns, a, b, c, dd, 0, 0, 0, 0, 0, e],
        _ => vec![ns, a, b, c, dd, e, 0, 0, 0, 0, f],
    }
}

/// A frame with no barcode: patches of random vertical bars (irregular widths,
/// no guards or digit patterns), rows of text-like marks, and light noise.
pub fn clutter(seed: u64, w: u32, h: u32) -> GrayImage {
    let mut rng = Rng::new(seed);
    let bg = rng.range(190, 255) as u8;
    let mut img = GrayImage::from_pixel(w, h, Luma([bg]));

    for _ in 0..rng.range(2, 5) {
        let (pw, ph) = (rng.range(100, 500), rng.range(60, 220));
        let px0 = i64::from(rng.range(0, w - pw));
        let py0 = i64::from(rng.range(0, h - ph));
        let mut x = 0;
        let mut dark = rng.below(2) == 0;
        while x < pw {
            let bw = rng.range(1, 9).min(pw - x);
            if dark {
                fill_rect(
                    &mut img,
                    px0 + i64::from(x),
                    py0,
                    bw,
                    ph,
                    rng.range(0, 70) as u8,
                );
            }
            x += bw;
            dark = !dark;
        }
    }

    for _ in 0..rng.range(3, 8) {
        let gh = rng.range(8, 22);
        let gw = gh / 2 + 1;
        let y = i64::from(rng.range(0, h - gh));
        let mut x = i64::from(rng.range(0, w / 2));
        for _ in 0..rng.range(8, 30) {
            let ink = rng.range(0, 90) as u8;
            // Two or three strokes per glyph: vertical, horizontal, vertical.
            let t = (gh / 6).max(1);
            if rng.below(3) > 0 {
                fill_rect(&mut img, x, y, t, gh, ink);
            }
            if rng.below(2) == 0 {
                fill_rect(&mut img, x, y + i64::from(rng.range(0, gh - t)), gw, t, ink);
            }
            if rng.below(3) > 0 {
                fill_rect(&mut img, x + i64::from(gw - t), y, t, gh, ink);
            }
            x += i64::from(gw + 3);
        }
    }
    degrade::noise(&img, 8.0, seed ^ 0x5EED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_match_the_plan() {
        assert_eq!(CODES, 500);
        assert_eq!(POSITIVE_FRAMES, 4_500);
        assert_eq!(TOTAL_FRAMES, 5_500);
    }

    #[test]
    fn codes_are_valid_unique_and_stable() {
        let a = CorpusS::new(42);
        let b = CorpusS::new(42);
        assert_eq!(a.codes(), b.codes());
        assert_ne!(a.codes(), CorpusS::new(43).codes());
        for sym in Symbology::ALL {
            let of: Vec<_> = a.codes().iter().filter(|c| c.symbology == sym).collect();
            assert_eq!(of.len(), 125, "{sym:?}");
            let uniq: HashSet<_> = of.iter().map(|c| &c.digits).collect();
            assert_eq!(uniq.len(), 125);
            for c in of {
                assert!(encode(sym, &c.digits).is_ok(), "{}", c.digits);
            }
        }
        assert!(
            a.codes()
                .iter()
                .filter(|c| c.symbology == Symbology::Ean13)
                .all(|c| !c.digits.starts_with('0'))
        );
    }

    #[test]
    fn frames_have_the_expected_shape() {
        let c = CorpusS::new(1);
        // Code 0, its 9 variants.
        let kinds: Vec<_> = (0..9).map(|i| c.frame(i).unwrap().kind).collect();
        assert_eq!(kinds[0], FrameKind::Clean);
        for (k, d) in kinds[1..].iter().zip(Degradation::ALL) {
            assert_eq!(*k, FrameKind::Degraded(d));
        }
        let f = c.frame(3).unwrap();
        assert_eq!(f.image.dimensions(), (960, 360));
        assert_eq!(f.expected, Expected::Digits(c.codes()[0].digits.clone()));
        // Frames are reproducible.
        assert!(f.image == c.frame(3).unwrap().image);
        assert!(f.image == CorpusS::new(1).frame(3).unwrap().image);

        let clutter = c.frame(POSITIVE_FRAMES).unwrap();
        assert_eq!(clutter.kind, FrameKind::Clutter);
        assert_eq!(clutter.expected, Expected::NoAccept);
        assert!(clutter.symbology.is_none());
        assert_eq!(clutter.image.dimensions(), (960, 360));

        let wrong = c.frame(POSITIVE_FRAMES + CLUTTER_FRAMES + 130).unwrap();
        assert_eq!(wrong.kind, FrameKind::WrongCheckDigit);
        assert_eq!(wrong.expected, Expected::NoAccept);
        let sym = wrong.symbology.unwrap();
        let src = &c.codes()[130].digits;
        assert_eq!(sym, c.codes()[130].symbology);
        // Exactly one digit differs from the real code, and it is the last.
        let wrong_digits = wrong.id.split('-').nth(1).unwrap();
        assert_ne!(wrong_digits, src);
        assert_eq!(wrong_digits[..src.len() - 1], src[..src.len() - 1]);
        assert!(encode(sym, wrong_digits).is_err());

        assert!(c.frame(TOTAL_FRAMES).is_err());
    }

    #[test]
    fn clean_frames_use_2_to_4_px_modules() {
        let c = CorpusS::new(9);
        let mut seen = HashSet::new();
        for code in 0..40 {
            let px = c
                .frame(code * VARIANTS_PER_CODE)
                .unwrap()
                .module_px
                .unwrap();
            assert!((2..=4).contains(&px));
            seen.insert(px);
        }
        assert_eq!(seen.len(), 3);
    }
}
