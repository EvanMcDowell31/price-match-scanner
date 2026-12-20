//! `cargo xtask icons`: draws the app icons into `web/icons/` (docs/PLAN.md 2.6).
//!
//! The mark is drawn in code, with no source image: a price tag with a hole
//! at its point and a check mark cut out of it, in two colours (white on the
//! app's blue). It has no text and no retailer's colours or logo.
//!
//! - no argument writes the PNGs;
//! - `--check` redraws them in memory and fails if a committed file differs.
//!
//! The drawing is plain arithmetic (no trigonometry, no random numbers) and the
//! PNG settings are fixed, so the bytes are the same on every run.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use image::ExtendedColorType;
use image::ImageEncoder as _;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};

const USAGE: &str = "usage: cargo xtask icons [--check]

  (no argument)  draw web/icons/*.png
  --check        redraw them in memory and compare with the committed files
";

/// Where the icons live, from the repo root.
const DIR: &str = "web/icons";

/// The blue behind the mark: the app's light accent colour.
const BLUE: [u8; 3] = [0x0b, 0x57, 0xd0];
const WHITE: [u8; 3] = [0xff, 0xff, 0xff];

/// Samples per pixel, per axis.
const SAMPLES: u32 = 4;

/// How one icon is laid out.
#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    size: u32,
    /// The background: a rounded square, or the whole canvas (maskable and
    /// Apple icons, which the system rounds itself).
    full_bleed: bool,
    /// The mark's scale: the tag spans about 2.0 × `scale` of the canvas.
    scale: f64,
}

/// Every icon. A maskable icon keeps its mark inside the central 80 % (a
/// circle of radius 0.4 of the width), which the tag's farthest corner,
/// 1.13 × `scale` from the centre, respects at 0.34.
const SPECS: [Spec; 6] = [
    Spec {
        name: "icon-192.png",
        size: 192,
        full_bleed: false,
        scale: 0.40,
    },
    Spec {
        name: "icon-512.png",
        size: 512,
        full_bleed: false,
        scale: 0.40,
    },
    Spec {
        name: "maskable-192.png",
        size: 192,
        full_bleed: true,
        scale: 0.34,
    },
    Spec {
        name: "maskable-512.png",
        size: 512,
        full_bleed: true,
        scale: 0.34,
    },
    Spec {
        name: "apple-touch-icon-180.png",
        size: 180,
        full_bleed: true,
        scale: 0.38,
    },
    Spec {
        name: "favicon-32.png",
        size: 32,
        full_bleed: false,
        scale: 0.44,
    },
];

/// Runs the command with the arguments after its name.
pub fn run(args: &[String]) -> ExitCode {
    let root = repo_root();
    let result = match args {
        [] => write(&root),
        [flag] if flag == "--check" => check(&root),
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("xtask icons: {message}");
            ExitCode::FAILURE
        }
    }
}

fn repo_root() -> PathBuf {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.parent().unwrap_or(xtask).to_path_buf()
}

fn write(root: &Path) -> Result<String, String> {
    let dir = root.join(DIR);
    std::fs::create_dir_all(&dir).map_err(|err| format!("creating {DIR}: {err}"))?;
    let mut total = 0;
    for spec in SPECS {
        let png = png(spec)?;
        total += png.len();
        std::fs::write(dir.join(spec.name), &png)
            .map_err(|err| format!("writing {DIR}/{}: {err}", spec.name))?;
    }
    Ok(format!(
        "wrote {} icons to {DIR} ({total} bytes)",
        SPECS.len()
    ))
}

fn check(root: &Path) -> Result<String, String> {
    let mut stale = Vec::new();
    for spec in SPECS {
        let path = root.join(DIR).join(spec.name);
        match std::fs::read(&path) {
            Ok(committed) if committed == png(spec)? => {}
            Ok(_) => stale.push(format!("{DIR}/{} differs from the drawing", spec.name)),
            Err(err) => stale.push(format!("{DIR}/{}: {err}", spec.name)),
        }
    }
    if stale.is_empty() {
        Ok(format!("{DIR} is up to date"))
    } else {
        Err(format!(
            "{}\nrun `cargo xtask icons` and commit the result",
            stale.join("\n")
        ))
    }
}

/// The icon as PNG bytes.
fn png(spec: Spec) -> Result<Vec<u8>, String> {
    let pixels = draw(spec);
    let mut bytes = Vec::new();
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Best, FilterType::Adaptive)
        .write_image(&pixels, spec.size, spec.size, ExtendedColorType::Rgba8)
        .map_err(|err| format!("encoding {}: {err}", spec.name))?;
    Ok(bytes)
}

/// A point in the mark's own frame: the tag is centred on the origin and
/// about 2 wide, y down.
type Point = (f64, f64);

/// The tag before its corners are rounded; the rounding grows it by
/// [`ROUND`] on every side.
const TAG: [Point; 5] = [
    (-0.80, 0.0),
    (-0.30, -0.52),
    (0.85, -0.52),
    (0.85, 0.52),
    (-0.30, 0.52),
];
const ROUND: f64 = 0.13;
/// The string hole, near the tag's point.
const HOLE: (Point, f64) = ((-0.45, 0.0), 0.12);
/// The check mark's stroke, as the points it passes through and its half width.
const CHECK: [Point; 3] = [(-0.05, 0.02), (0.20, 0.27), (0.70, -0.28)];
const CHECK_HALF_WIDTH: f64 = 0.08;

/// What lies at `p` in the mark's frame: the tag's white, or the blue showing
/// through the hole and the check.
fn mark_at(p: Point) -> Option<[u8; 3]> {
    if distance_to_polygon(p, &TAG) > ROUND {
        return None;
    }
    let in_hole = distance(p, HOLE.0) <= HOLE.1;
    let in_check = CHECK
        .windows(2)
        .any(|leg| distance_to_segment(p, leg[0], leg[1]) <= CHECK_HALF_WIDTH);
    Some(if in_hole || in_check { BLUE } else { WHITE })
}

/// Straight RGBA, row by row, antialiased by supersampling.
fn draw(spec: Spec) -> Vec<u8> {
    let size = f64::from(spec.size);
    let step = 1.0 / f64::from(SAMPLES);
    let radius = 0.22;
    let mut out = Vec::with_capacity((spec.size * spec.size * 4) as usize);
    for y in 0..spec.size {
        for x in 0..spec.size {
            // Sums of premultiplied channels over the pixel's samples.
            let mut sum = [0u32; 3];
            let mut covered = 0u32;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let u = (f64::from(x) + (f64::from(sx) + 0.5) * step) / size;
                    let v = (f64::from(y) + (f64::from(sy) + 0.5) * step) / size;
                    let colour = if spec.full_bleed || in_rounded_square(u, v, radius) {
                        let p = ((u - 0.5) / spec.scale, (v - 0.5) / spec.scale);
                        Some(mark_at(p).unwrap_or(BLUE))
                    } else {
                        None
                    };
                    if let Some(rgb) = colour {
                        covered += 1;
                        for (total, channel) in sum.iter_mut().zip(rgb) {
                            *total += u32::from(channel);
                        }
                    }
                }
            }
            if covered == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let samples = SAMPLES * SAMPLES;
            for total in sum {
                out.push(((total + covered / 2) / covered) as u8);
            }
            out.push(((covered * 255 + samples / 2) / samples) as u8);
        }
    }
    out
}

/// Whether (`u`, `v`), in 0..1, lies in the square with corners of `radius`.
fn in_rounded_square(u: f64, v: f64, radius: f64) -> bool {
    let (dx, dy) = (
        (u - 0.5).abs() - (0.5 - radius),
        (v - 0.5).abs() - (0.5 - radius),
    );
    let (outside_x, outside_y) = (dx.max(0.0), dy.max(0.0));
    outside_x * outside_x + outside_y * outside_y <= radius * radius
}

fn distance(a: Point, b: Point) -> f64 {
    ((a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1)).sqrt()
}

fn distance_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let along = ((p.0 - a.0) * abx + (p.1 - a.1) * aby) / (abx * abx + aby * aby);
    let t = along.clamp(0.0, 1.0);
    distance(p, (a.0 + abx * t, a.1 + aby * t))
}

/// The distance from `p` to the convex `polygon`: zero inside it.
fn distance_to_polygon(p: Point, polygon: &[Point]) -> f64 {
    let mut inside = true;
    let mut nearest = f64::MAX;
    for (i, &a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        nearest = nearest.min(distance_to_segment(p, a, b));
        // The polygon runs clockwise on screen, so inside is on the right.
        let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        if cross < 0.0 {
            inside = false;
        }
    }
    if inside { 0.0 } else { nearest }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(name: &str) -> Spec {
        *SPECS.iter().find(|spec| spec.name == name).unwrap()
    }

    fn pixel(pixels: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * size + x) * 4) as usize;
        [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
    }

    #[test]
    fn the_drawing_is_deterministic() {
        for spec in SPECS {
            assert_eq!(png(spec).unwrap(), png(spec).unwrap(), "{}", spec.name);
        }
    }

    #[test]
    fn each_png_decodes_at_its_size() {
        for spec in SPECS {
            let bytes = png(spec).unwrap();
            let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .unwrap()
                .to_rgba8();
            assert_eq!(
                decoded.dimensions(),
                (spec.size, spec.size),
                "{}",
                spec.name
            );
            assert_eq!(decoded.into_raw(), draw(spec), "{}", spec.name);
        }
    }

    #[test]
    fn the_mark_has_two_colours_on_the_blue() {
        let pixels = draw(spec("icon-512.png"));
        let mut colours = std::collections::BTreeSet::new();
        for chunk in pixels.chunks(4) {
            if chunk[3] == 255 && chunk[..3] != BLUE && chunk[..3] != WHITE {
                continue; // an antialiased edge
            }
            colours.insert((chunk[..3].to_vec(), chunk[3]));
        }
        let solid: Vec<_> = colours.iter().filter(|(_, alpha)| *alpha == 255).collect();
        assert_eq!(solid.len(), 2, "{solid:?}");
        // The centre of the tag is white; the string hole is blue.
        let centre = pixel(&pixels, 512, 256 + 100, 256 - 40);
        assert_eq!(centre, [255, 255, 255, 255]);
        let hole = pixel(&pixels, 512, (256.0 - 0.45 * 0.40 * 512.0) as u32, 256);
        assert_eq!(hole, [BLUE[0], BLUE[1], BLUE[2], 255]);
    }

    #[test]
    fn a_maskable_icon_is_full_bleed_with_the_mark_in_the_safe_zone() {
        for name in [
            "maskable-192.png",
            "maskable-512.png",
            "apple-touch-icon-180.png",
        ] {
            let spec = spec(name);
            let pixels = draw(spec);
            for y in 0..spec.size {
                for x in 0..spec.size {
                    assert_eq!(pixel(&pixels, spec.size, x, y)[3], 255, "{name} {x},{y}");
                }
            }
            let corner = pixel(&pixels, spec.size, 0, 0);
            assert_eq!(corner, [BLUE[0], BLUE[1], BLUE[2], 255], "{name}");
        }
        for name in ["maskable-192.png", "maskable-512.png"] {
            let spec = spec(name);
            let pixels = draw(spec);
            let size = f64::from(spec.size);
            for y in 0..spec.size {
                for x in 0..spec.size {
                    if pixel(&pixels, spec.size, x, y)[..3] == BLUE {
                        continue;
                    }
                    let (dx, dy) = (
                        f64::from(x) + 0.5 - size / 2.0,
                        f64::from(y) + 0.5 - size / 2.0,
                    );
                    let from_centre = (dx * dx + dy * dy).sqrt() / size;
                    assert!(
                        from_centre <= 0.4,
                        "{name}: mark at {x},{y} is {from_centre} out"
                    );
                }
            }
        }
    }

    #[test]
    fn a_plain_icon_has_clear_corners() {
        let pixels = draw(spec("icon-192.png"));
        assert_eq!(pixel(&pixels, 192, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixels, 192, 191, 191), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixels, 192, 96, 4)[3], 255);
    }

    #[test]
    fn the_committed_icons_are_up_to_date() {
        let message = check(&repo_root()).unwrap();
        assert_eq!(message, "web/icons is up to date");
    }

    #[test]
    fn check_names_a_stale_file() {
        let dir = std::env::temp_dir().join(format!("xtask-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write(&dir).unwrap();
        assert!(check(&dir).is_ok());
        std::fs::write(dir.join(DIR).join("favicon-32.png"), b"old").unwrap();
        std::fs::remove_file(dir.join(DIR).join("icon-512.png")).unwrap();
        let err = check(&dir).unwrap_err();
        assert!(err.contains("web/icons/favicon-32.png differs"), "{err}");
        assert!(err.contains("web/icons/icon-512.png:"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
