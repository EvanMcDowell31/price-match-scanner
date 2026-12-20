//! Module string -> 8-bit grey image: black bars on a white label (quiet
//! zones included) centred on a canvas.

use image::{GrayImage, Luma};

use crate::encode::Encoded;
use crate::error::Error;

/// How to draw a symbol.
#[derive(Clone, Copy, Debug)]
pub struct RenderOpts {
    /// Pixels per module (the bench uses 2 to 4).
    pub module_px: u32,
    /// Bar height in pixels.
    pub bar_height: u32,
    /// Canvas width and height.
    pub canvas: (u32, u32),
    /// Grey level around the white label.
    pub background: u8,
    /// Shift of the label from the centre, in pixels.
    pub offset: (i32, i32),
}

impl RenderOpts {
    /// The bench's 960x360 white canvas.
    pub fn bench(module_px: u32) -> Self {
        Self {
            module_px,
            bar_height: 180,
            canvas: (960, 360),
            background: 255,
            offset: (0, 0),
        }
    }
}

/// Draws `enc`: label (quiet zones plus bars) white, bars 0, canvas
/// `opts.background`, label centred then shifted by `opts.offset`.
pub fn render(enc: &Encoded, opts: &RenderOpts) -> Result<GrayImage, Error> {
    let px = opts.module_px;
    let pad = px * 4;
    let label_w = (enc.quiet_left + enc.modules.len() as u32 + enc.quiet_right) * px;
    let label_h = opts.bar_height + 2 * pad;
    let (cw, ch) = opts.canvas;
    if label_w > cw || label_h > ch {
        return Err(Error::DoesNotFit {
            needed: (label_w, label_h),
            canvas: opts.canvas,
        });
    }
    let x0 = i64::from((cw - label_w) / 2) + i64::from(opts.offset.0);
    let y0 = i64::from((ch - label_h) / 2) + i64::from(opts.offset.1);

    let mut img = GrayImage::from_pixel(cw, ch, Luma([opts.background]));
    fill_rect(&mut img, x0, y0, label_w, label_h, 255);
    let bars_x = x0 + i64::from(enc.quiet_left * px);
    for (i, m) in enc.modules.bytes().enumerate() {
        if m == b'1' {
            fill_rect(
                &mut img,
                bars_x + (i as i64) * i64::from(px),
                y0 + i64::from(pad),
                px,
                opts.bar_height,
                0,
            );
        }
    }
    Ok(img)
}

/// Fills a rectangle, clipped to the image.
pub(crate) fn fill_rect(img: &mut GrayImage, x: i64, y: i64, w: u32, h: u32, v: u8) {
    let (iw, ih) = (i64::from(img.width()), i64::from(img.height()));
    let x1 = (x + i64::from(w)).min(iw);
    let y1 = (y + i64::from(h)).min(ih);
    for yy in y.max(0)..y1 {
        for xx in x.max(0)..x1 {
            img.put_pixel(xx as u32, yy as u32, Luma([v]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::{Symbology, encode};

    #[test]
    fn bars_land_on_module_boundaries_and_label_is_centred() {
        let e = encode(Symbology::Ean8, "96385074").unwrap();
        let img = render(&e, &RenderOpts::bench(3)).unwrap();
        assert_eq!(img.dimensions(), (960, 360));
        let label_w = (7 + 67 + 7) * 3;
        let x0 = (960 - label_w) / 2;
        let y = 180;
        // Quiet zone is white, the first module (a bar) is black.
        assert_eq!(img.get_pixel(x0 + 6 * 3 + 2, y).0[0], 255);
        let bar0 = x0 + 7 * 3;
        for dx in 0..3 {
            assert_eq!(img.get_pixel(bar0 + dx, y).0[0], 0);
        }
        // Module 1 is a space.
        assert_eq!(img.get_pixel(bar0 + 3, y).0[0], 255);
        // Corner of the canvas stays background.
        assert_eq!(img.get_pixel(0, 0).0[0], 255);
    }

    #[test]
    fn grey_background_and_offset() {
        let e = encode(Symbology::Ean8, "96385074").unwrap();
        let mut o = RenderOpts::bench(3);
        o.background = 120;
        o.offset = (10, -5);
        let img = render(&e, &o).unwrap();
        assert_eq!(img.get_pixel(0, 0).0[0], 120);
        let x0 = (960 - 81 * 3) / 2 + 10;
        assert_eq!(img.get_pixel(x0 + 7 * 3, 180 - 5).0[0], 0);
    }

    #[test]
    fn too_wide_is_refused() {
        let e = encode(Symbology::Ean13, "4006381333931").unwrap();
        assert!(matches!(
            render(&e, &RenderOpts::bench(9)),
            Err(Error::DoesNotFit { .. })
        ));
    }
}
