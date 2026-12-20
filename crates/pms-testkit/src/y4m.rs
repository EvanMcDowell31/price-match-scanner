//! Y4M video for Chromium's fake camera (`--use-file-for-fake-video-capture`):
//! 1280x720, 30 fps, 4:2:0, a barcode on a grey background with slight drift
//! and noise per frame. No ffmpeg.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use image::GrayImage;

use crate::degrade;
use crate::encode::{Encoded, Symbology, encode};
use crate::error::Error;
use crate::render::{RenderOpts, render};
use crate::rng::{Rng, mix};

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;
pub const FRAMES: u32 = 60;
pub const HEADER: &str = "YUV4MPEG2 W1280 H720 F30:1 Ip A1:1 C420jpeg\n";

/// The code each symbology's file shows (the golden codes of the tests).
pub fn default_digits(symbology: Symbology) -> &'static str {
    match symbology {
        Symbology::Ean13 => "4006381333931",
        Symbology::Ean8 => "96385074",
        Symbology::UpcA => "036000291452",
        Symbology::UpcE => "04252614",
    }
}

/// Frame `index` of the fake camera: a label on mid-grey, drifting a few
/// pixels along a slow loop, with per-frame Gaussian noise (sigma 3).
pub fn fake_camera_frame(enc: &Encoded, seed: u64, index: u32) -> Result<GrayImage, Error> {
    let mut rng = Rng::new(seed);
    let (p1, p2) = (
        rng.unit() * std::f64::consts::TAU,
        rng.unit() * std::f64::consts::TAU,
    );
    let t = f64::from(index);
    let dx = (14.0 * (std::f64::consts::TAU * t / 40.0 + p1).sin()).round() as i32;
    let dy = (8.0 * (std::f64::consts::TAU * t / 55.0 + p2).sin()).round() as i32;
    let opts = RenderOpts {
        module_px: 6,
        bar_height: 260,
        canvas: (WIDTH, HEIGHT),
        background: 128,
        offset: (dx, dy),
    };
    let img = render(enc, &opts)?;
    Ok(degrade::noise(&img, 3.0, mix(seed, u64::from(index), 4)))
}

/// Writes `frames` frames of the fake camera for `enc` as Y4M.
pub fn write_fake_camera<W: Write>(
    w: &mut W,
    enc: &Encoded,
    seed: u64,
    frames: u32,
) -> Result<(), Error> {
    write_y4m(w, (0..frames).map(|i| fake_camera_frame(enc, seed, i)))
}

/// Writes 1280x720 grey frames as Y4M (`C420jpeg`): header, then per frame
/// `FRAME\n`, the Y plane, and 128-filled U and V planes at half size.
pub fn write_y4m<W, I>(w: &mut W, frames: I) -> Result<(), Error>
where
    W: Write,
    I: IntoIterator<Item = Result<GrayImage, Error>>,
{
    let chroma = vec![128u8; (WIDTH as usize / 2) * (HEIGHT as usize / 2)];
    w.write_all(HEADER.as_bytes())?;
    for frame in frames {
        let frame = frame?;
        if frame.dimensions() != (WIDTH, HEIGHT) {
            return Err(Error::DoesNotFit {
                needed: (WIDTH, HEIGHT),
                canvas: frame.dimensions(),
            });
        }
        w.write_all(b"FRAME\n")?;
        w.write_all(frame.as_raw())?;
        w.write_all(&chroma)?;
        w.write_all(&chroma)?;
    }
    Ok(())
}

/// Writes one file of `frames` frames at `path`.
pub fn write_fake_camera_file(
    path: &Path,
    enc: &Encoded,
    seed: u64,
    frames: u32,
) -> Result<(), Error> {
    let mut out = BufWriter::new(File::create(path)?);
    write_fake_camera(&mut out, enc, seed, frames)?;
    out.flush()?;
    Ok(())
}

/// Writes `fake-camera-<symbology>.y4m` (60 frames, the default code of each)
/// into `dir`, one file per symbology, and returns the paths.
pub fn write_fake_camera_files(dir: &Path, seed: u64) -> Result<Vec<(Symbology, PathBuf)>, Error> {
    let mut out = Vec::new();
    for s in Symbology::ALL {
        let enc = encode(s, default_digits(s))?;
        let path = dir.join(format!("fake-camera-{}.y4m", s.name()));
        write_fake_camera_file(&path, &enc, seed, FRAMES)?;
        out.push((s, path));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_BYTES: usize = 6 + 1280 * 720 * 3 / 2;

    #[test]
    fn header_and_length() {
        let enc = encode(Symbology::Ean13, default_digits(Symbology::Ean13)).unwrap();
        let mut buf = Vec::new();
        write_fake_camera(&mut buf, &enc, 1, 3).unwrap();
        assert!(buf.starts_with(b"YUV4MPEG2 W1280 H720 F30:1 Ip A1:1 C420jpeg\nFRAME\n"));
        assert_eq!(buf.len(), HEADER.len() + 3 * FRAME_BYTES);
        // Second frame starts where expected; chroma is 128.
        let f2 = HEADER.len() + FRAME_BYTES;
        assert_eq!(&buf[f2..f2 + 6], b"FRAME\n");
        let u = f2 + 6 + 1280 * 720;
        assert!(buf[u..u + 640 * 360 * 2].iter().all(|&b| b == 128));
        // Luma holds grey background and the label.
        assert!(buf[HEADER.len() + 6].abs_diff(128) < 20);
    }

    #[test]
    fn frames_drift_and_differ() {
        let enc = encode(Symbology::UpcE, default_digits(Symbology::UpcE)).unwrap();
        let a = fake_camera_frame(&enc, 5, 0).unwrap();
        let b = fake_camera_frame(&enc, 5, 1).unwrap();
        let again = fake_camera_frame(&enc, 5, 0).unwrap();
        assert!(a == again);
        assert!(a != b);
    }

    #[test]
    fn wrong_size_is_refused() {
        let small = GrayImage::new(10, 10);
        let mut buf = Vec::new();
        assert!(write_y4m(&mut buf, [Ok(small)]).is_err());
    }

    #[test]
    fn file_writer_makes_a_full_length_file() {
        let dir = std::env::temp_dir().join(format!("pms-testkit-y4m-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let enc = encode(Symbology::Ean8, default_digits(Symbology::Ean8)).unwrap();
        let path = dir.join("one.y4m");
        write_fake_camera_file(&path, &enc, 2, 2).unwrap();
        let len = std::fs::metadata(&path).unwrap().len();
        assert_eq!(len as usize, HEADER.len() + 2 * FRAME_BYTES);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn full_clip_length_is_60_frames() {
        assert_eq!(HEADER.len(), 44);
        assert_eq!(FRAME_BYTES, 1_382_406);
        assert_eq!(FRAMES, 60);
    }
}
