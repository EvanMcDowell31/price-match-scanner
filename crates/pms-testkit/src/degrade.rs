//! Image degradations for Corpus S (plan 7.2). Each is a pure function of the
//! image and, where it is random, a seed: the same inputs give the same pixels.

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{ExtendedColorType, GrayImage, ImageFormat, Luma};
use imageproc::filter::gaussian_blur_f32;
use imageproc::geometric_transformations::{
    Border, Interpolation, Projection, rotate_about_center, warp,
};

use crate::error::Error;
use crate::rng::Rng;

/// The eight degradations of Corpus S. Blur and rotation each have two
/// settings from the plan; the seed picks one (so one frame per code per kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Degradation {
    /// Gaussian blur, sigma 1.0 or 1.8.
    Blur,
    /// Gaussian noise, sigma 12.
    Noise,
    /// Contrast cut to 35%.
    LowContrast,
    /// Rotation by +8 or -8 degrees.
    Rotate,
    /// 15% perspective: one horizontal edge shrinks by 15% of the width.
    Perspective,
    /// A bright soft blob.
    Glare,
    /// The code shrunk to 1.6 px per module, then centred on the canvas again.
    Downscale,
    /// JPEG quality 40, decoded again.
    Jpeg,
}

impl Degradation {
    pub const ALL: [Degradation; 8] = [
        Self::Blur,
        Self::Noise,
        Self::LowContrast,
        Self::Rotate,
        Self::Perspective,
        Self::Glare,
        Self::Downscale,
        Self::Jpeg,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Blur => "blur",
            Self::Noise => "noise",
            Self::LowContrast => "contrast",
            Self::Rotate => "rotate",
            Self::Perspective => "perspective",
            Self::Glare => "glare",
            Self::Downscale => "downscale",
            Self::Jpeg => "jpeg",
        }
    }

    /// Applies the degradation. `module_px` is the module width the image was
    /// drawn at (only [`Degradation::Downscale`] needs it, to reach 1.6 px).
    pub fn apply(self, img: &GrayImage, module_px: u32, seed: u64) -> Result<GrayImage, Error> {
        let mut rng = Rng::new(seed);
        match self {
            Self::Blur => Ok(blur(img, if rng.below(2) == 0 { 1.0 } else { 1.8 })),
            Self::Noise => Ok(noise(img, 12.0, seed)),
            Self::LowContrast => Ok(contrast(img, 0.35)),
            Self::Rotate => Ok(rotate(img, if rng.below(2) == 0 { 8.0 } else { -8.0 })),
            Self::Perspective => perspective(img, 0.15, seed),
            Self::Glare => Ok(glare(img, seed)),
            Self::Downscale => Ok(downscale(img, 1.6 / module_px as f32)),
            Self::Jpeg => jpeg(img, 40),
        }
    }
}

/// The colour of the canvas: the top-left pixel.
fn background(img: &GrayImage) -> u8 {
    img.get_pixel(0, 0).0[0]
}

/// Gaussian blur with standard deviation `sigma` pixels.
pub fn blur(img: &GrayImage, sigma: f32) -> GrayImage {
    gaussian_blur_f32(img, sigma)
}

/// Adds zero-mean Gaussian noise (standard deviation `sigma` grey levels).
pub fn noise(img: &GrayImage, sigma: f64, seed: u64) -> GrayImage {
    let mut rng = Rng::new(seed);
    let mut out = img.clone();
    let mut spare: Option<f64> = None;
    for p in out.pixels_mut() {
        let g = spare.take().unwrap_or_else(|| {
            let (a, b) = rng.gaussian_pair();
            spare = Some(b);
            a
        });
        p.0[0] = (f64::from(p.0[0]) + g * sigma).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// Scales contrast about mid-grey: `128 + (v - 128) * factor`.
pub fn contrast(img: &GrayImage, factor: f32) -> GrayImage {
    let mut out = img.clone();
    for p in out.pixels_mut() {
        let v = 128.0 + (f32::from(p.0[0]) - 128.0) * factor;
        p.0[0] = v.round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// Rotates clockwise by `degrees` about the centre, same size, background fill.
pub fn rotate(img: &GrayImage, degrees: f32) -> GrayImage {
    rotate_about_center(
        img,
        degrees.to_radians(),
        Interpolation::Bilinear,
        Border::Constant(Luma([background(img)])),
    )
}

/// Perspective: the top or bottom edge (the seed picks) shrinks by
/// `amount` of the width, centred; the other edge stays.
pub fn perspective(img: &GrayImage, amount: f32, seed: u64) -> Result<GrayImage, Error> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let inset = w * amount / 2.0;
    let from = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let to = if Rng::new(seed).below(2) == 0 {
        [(inset, 0.0), (w - inset, 0.0), (w, h), (0.0, h)]
    } else {
        [(0.0, 0.0), (w, 0.0), (w - inset, h), (inset, h)]
    };
    let projection =
        Projection::from_control_points(from, to).ok_or(Error::Degenerate("projection"))?;
    Ok(warp(
        img,
        projection,
        Interpolation::Bilinear,
        Border::Constant(Luma([background(img)])),
    ))
}

/// A soft white blob (peak 80% towards white, Gaussian falloff, radius about
/// a quarter of the height) at a seeded spot in the middle band of the frame.
pub fn glare(img: &GrayImage, seed: u64) -> GrayImage {
    let mut rng = Rng::new(seed);
    let (w, h) = (img.width() as f64, img.height() as f64);
    let cx = w * (0.3 + 0.4 * rng.unit());
    let cy = h * (0.35 + 0.3 * rng.unit());
    let sigma = h / 8.0;
    let mut out = img.clone();
    for (x, y, p) in out.enumerate_pixels_mut() {
        let dx = f64::from(x) - cx;
        let dy = f64::from(y) - cy;
        let a = 0.8 * (-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp();
        let v = f64::from(p.0[0]);
        p.0[0] = (v + (255.0 - v) * a).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// Scales the whole frame by `scale` (below 1) with a triangle filter, then
/// puts it back, centred, on a canvas of the original size.
pub fn downscale(img: &GrayImage, scale: f32) -> GrayImage {
    let (w, h) = img.dimensions();
    let nw = ((w as f32 * scale).round() as u32).clamp(1, w);
    let nh = ((h as f32 * scale).round() as u32).clamp(1, h);
    let small = imageops::resize(img, nw, nh, FilterType::Triangle);
    let mut out = GrayImage::from_pixel(w, h, Luma([background(img)]));
    imageops::replace(
        &mut out,
        &small,
        i64::from((w - nw) / 2),
        i64::from((h - nh) / 2),
    );
    out
}

/// Encodes as JPEG at `quality` (1-100) and decodes again.
pub fn jpeg(img: &GrayImage, quality: u8) -> Result<GrayImage, Error> {
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, quality).encode(
        img.as_raw(),
        img.width(),
        img.height(),
        ExtendedColorType::L8,
    )?;
    Ok(image::load_from_memory_with_format(&buf, ImageFormat::Jpeg)?.to_luma8())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::{Symbology, encode};
    use crate::render::{RenderOpts, render};

    fn sample() -> GrayImage {
        let e = encode(Symbology::Ean13, "4006381333931").unwrap();
        render(&e, &RenderOpts::bench(3)).unwrap()
    }

    fn mean(img: &GrayImage) -> f64 {
        img.pixels().map(|p| f64::from(p.0[0])).sum::<f64>() / img.pixels().len() as f64
    }

    #[test]
    fn deterministic_for_a_seed_and_different_across_seeds() {
        let img = sample();
        for d in Degradation::ALL {
            let a = d.apply(&img, 3, 7).unwrap();
            let b = d.apply(&img, 3, 7).unwrap();
            assert!(a == b, "{} is deterministic", d.name());
            assert_eq!(a.dimensions(), (960, 360), "{}", d.name());
            assert!(a != img, "{} changes the image", d.name());
        }
        for d in [Degradation::Noise, Degradation::Glare] {
            assert!(d.apply(&img, 3, 1).unwrap() != d.apply(&img, 3, 2).unwrap());
        }
    }

    #[test]
    fn seed_picks_both_blur_and_rotation_settings() {
        let img = sample();
        let blurs: Vec<_> = (0..16)
            .map(|s| Degradation::Blur.apply(&img, 3, s).unwrap())
            .collect();
        assert!(blurs.contains(&blur(&img, 1.0)));
        assert!(blurs.contains(&blur(&img, 1.8)));
        let rots: Vec<_> = (0..16)
            .map(|s| Degradation::Rotate.apply(&img, 3, s).unwrap())
            .collect();
        assert!(rots.contains(&rotate(&img, 8.0)));
        assert!(rots.contains(&rotate(&img, -8.0)));
    }

    #[test]
    fn contrast_cut_to_35_percent() {
        let out = contrast(&sample(), 0.35);
        let (lo, hi) = out
            .pixels()
            .fold((255u8, 0u8), |(lo, hi), p| (lo.min(p.0[0]), hi.max(p.0[0])));
        // 0 -> 128 - 44.8 = 83, 255 -> 128 + 44.45 = 172.
        assert_eq!((lo, hi), (83, 172));
    }

    #[test]
    fn noise_has_the_requested_sigma() {
        let flat = GrayImage::from_pixel(400, 300, Luma([128]));
        let out = noise(&flat, 12.0, 3);
        let m = mean(&out);
        let var = out
            .pixels()
            .map(|p| (f64::from(p.0[0]) - m).powi(2))
            .sum::<f64>()
            / out.pixels().len() as f64;
        assert!((var.sqrt() - 12.0).abs() < 0.5, "sigma {}", var.sqrt());
        assert!((m - 128.0).abs() < 0.5);
    }

    #[test]
    fn blur_softens_edges() {
        let img = sample();
        let out = blur(&img, 1.8);
        let grey = out.pixels().filter(|p| (40..215).contains(&p.0[0])).count();
        let hard = img.pixels().filter(|p| (40..215).contains(&p.0[0])).count();
        assert_eq!(hard, 0);
        assert!(grey > 500);
    }

    #[test]
    fn glare_only_brightens() {
        let img = sample();
        let out = glare(&img, 5);
        assert!(
            img.pixels()
                .zip(out.pixels())
                .all(|(a, b)| b.0[0] >= a.0[0])
        );
        assert!(mean(&out) > mean(&img));
    }

    #[test]
    fn downscale_reaches_1_6_px_per_module() {
        let img = sample();
        let out = downscale(&img, 1.6 / 3.0);
        // The label is 113 modules * 3 px wide; at 1.6 px it is ~181 px.
        let dark_cols: Vec<u32> = (0..out.width())
            .filter(|&x| out.get_pixel(x, 180).0[0] < 128)
            .collect();
        let first = *dark_cols.first().unwrap();
        let last = *dark_cols.last().unwrap();
        let span = f64::from(last - first + 1);
        // Bars run from the first to the last bar: 95 modules.
        assert!((span - 95.0 * 1.6).abs() < 4.0, "span {span}");
    }

    #[test]
    fn perspective_shrinks_one_edge() {
        let img = sample();
        let outs: Vec<_> = (0..8)
            .map(|s| perspective(&img, 0.15, s).unwrap())
            .collect();
        assert!(outs.iter().any(|o| *o != outs[0]), "seed picks the edge");
        assert!(outs.iter().all(|o| *o != img));
    }

    #[test]
    fn jpeg_is_lossy_but_close() {
        let img = sample();
        let out = jpeg(&img, 40).unwrap();
        assert!(out != img);
        let diff: u64 = img
            .pixels()
            .zip(out.pixels())
            .map(|(a, b)| u64::from(a.0[0].abs_diff(b.0[0])))
            .sum();
        assert!((diff as f64 / img.pixels().len() as f64) < 10.0);
    }
}
