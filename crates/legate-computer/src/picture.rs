//! Pictures: sizes, scaling between a screen's own pixels and the agent picture, and JPEG.

use crate::error::{ScreenError, ScreenResult};
use crate::screen::Shot;

/// Longest side of an agent picture. Models read pictures around this size best, and larger
/// ones are scaled down by the model's API anyway, which would break the coordinates.
pub const AGENT_LONG_SIDE: u32 = 1280;
/// JPEG quality for agent pictures.
pub const AGENT_QUALITY: u8 = 75;
/// JPEG quality for the live view.
pub const LIVE_QUALITY: u8 = 60;

/// `(width, height)` scaled down to fit `long_side`, keeping the shape. Never scales up.
pub fn fit(width: u32, height: u32, long_side: u32) -> (u32, u32) {
    let longer = width.max(height);
    if longer <= long_side || longer == 0 {
        return (width.max(1), height.max(1));
    }
    let ratio = f64::from(long_side) / f64::from(longer);
    (
        ((f64::from(width) * ratio).round() as u32).max(1),
        ((f64::from(height) * ratio).round() as u32).max(1),
    )
}

/// Maps agent picture pixels to a screen's own pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// The screen's own size.
    pub real: (u32, u32),
    /// The agent picture's size.
    pub picture: (u32, u32),
}

impl Scale {
    pub fn new(real: (u32, u32), picture: (u32, u32)) -> Self {
        Self { real, picture }
    }

    /// An agent picture point on the screen, clamped inside it.
    pub fn to_real(self, x: f64, y: f64) -> (f64, f64) {
        let sx = f64::from(self.real.0) / f64::from(self.picture.0.max(1));
        let sy = f64::from(self.real.1) / f64::from(self.picture.1.max(1));
        (
            (x * sx).clamp(0.0, f64::from(self.real.0.saturating_sub(1))),
            (y * sy).clamp(0.0, f64::from(self.real.1.saturating_sub(1))),
        )
    }

    /// A screen point in the agent picture.
    pub fn to_picture(self, x: f64, y: f64) -> (f64, f64) {
        let sx = f64::from(self.picture.0) / f64::from(self.real.0.max(1));
        let sy = f64::from(self.picture.1) / f64::from(self.real.1.max(1));
        (x * sx, y * sy)
    }
}

/// Check that a point is inside the agent picture.
pub fn check_point(x: f64, y: f64, size: (u32, u32)) -> ScreenResult<()> {
    if !x.is_finite() || !y.is_finite() {
        return Err(ScreenError::Invalid(
            "coordinates must be numbers".to_string(),
        ));
    }
    if x < 0.0 || y < 0.0 || x > f64::from(size.0) || y > f64::from(size.1) {
        return Err(ScreenError::Invalid(format!(
            "({x:.0}, {y:.0}) is outside the {}x{} screenshot",
            size.0, size.1
        )));
    }
    Ok(())
}

/// Width and height from a JPEG's frame header.
pub fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut at = 2;
    while at + 9 < bytes.len() {
        if bytes[at] != 0xFF {
            at += 1;
            continue;
        }
        let marker = bytes[at + 1];
        if marker == 0xFF {
            at += 1;
            continue;
        }
        if matches!(marker, 0xD8 | 0x01 | 0xD0..=0xD7) {
            at += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        // Start-of-frame markers, except DHT (C4), JPG (C8) and DAC (CC).
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let height = u16::from_be_bytes([bytes[at + 5], bytes[at + 6]]);
            let width = u16::from_be_bytes([bytes[at + 7], bytes[at + 8]]);
            return Some((u32::from(width), u32::from(height)));
        }
        at += 2 + len;
    }
    None
}

/// Width and height from a PNG header.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((width, height))
}

/// A raw 32-bit picture, as screen capture APIs return it.
pub struct Raw<'a> {
    pub width: u32,
    pub height: u32,
    /// Bytes per row.
    pub stride: usize,
    pub pixels: &'a [u8],
    /// `true` for BGRA (Windows), `false` for RGBA.
    pub bgra: bool,
}

/// Crop `region` (`x0, y0, x1, y1` in the raw picture's pixels, or the whole picture), scale it
/// to `out` with an area average, and encode it as a JPEG.
pub fn encode(
    raw: &Raw<'_>,
    region: Option<[u32; 4]>,
    out: (u32, u32),
    quality: u8,
) -> ScreenResult<Shot> {
    let [x0, y0, x1, y1] = region.unwrap_or([0, 0, raw.width, raw.height]);
    let (x1, y1) = (x1.min(raw.width), y1.min(raw.height));
    if x1 <= x0 || y1 <= y0 {
        return Err(ScreenError::Invalid("the region is empty".to_string()));
    }
    if raw.pixels.len() < raw.stride * raw.height as usize {
        return Err(ScreenError::Failed(
            "the captured picture is short".to_string(),
        ));
    }
    let (out_w, out_h) = (out.0.max(1), out.1.max(1));
    let (src_w, src_h) = (f64::from(x1 - x0), f64::from(y1 - y0));
    let mut rgb = vec![0u8; out_w as usize * out_h as usize * 3];
    let (r_at, b_at) = if raw.bgra { (2, 0) } else { (0, 2) };
    for oy in 0..out_h {
        let sy0 = f64::from(y0) + src_h * f64::from(oy) / f64::from(out_h);
        let sy1 = f64::from(y0) + src_h * f64::from(oy + 1) / f64::from(out_h);
        let (ry0, ry1) = (
            sy0.floor() as u32,
            (sy1.ceil() as u32).max(sy0.floor() as u32 + 1).min(y1),
        );
        for ox in 0..out_w {
            let sx0 = f64::from(x0) + src_w * f64::from(ox) / f64::from(out_w);
            let sx1 = f64::from(x0) + src_w * f64::from(ox + 1) / f64::from(out_w);
            let (rx0, rx1) = (
                sx0.floor() as u32,
                (sx1.ceil() as u32).max(sx0.floor() as u32 + 1).min(x1),
            );
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            // Sample at most a 4x4 grid inside the source box: fast, and smooth enough.
            let step_y = ((ry1 - ry0) / 4).max(1);
            let step_x = ((rx1 - rx0) / 4).max(1);
            let mut sy = ry0;
            while sy < ry1 {
                let row = sy as usize * raw.stride;
                let mut sx = rx0;
                while sx < rx1 {
                    let at = row + sx as usize * 4;
                    r += u32::from(raw.pixels[at + r_at]);
                    g += u32::from(raw.pixels[at + 1]);
                    b += u32::from(raw.pixels[at + b_at]);
                    n += 1;
                    sx += step_x;
                }
                sy += step_y;
            }
            let at = (oy as usize * out_w as usize + ox as usize) * 3;
            let n = n.max(1);
            rgb[at] = (r / n) as u8;
            rgb[at + 1] = (g / n) as u8;
            rgb[at + 2] = (b / n) as u8;
        }
    }
    let mut jpeg = Vec::new();
    let encoder = jpeg_encoder::Encoder::new(&mut jpeg, quality);
    encoder
        .encode(
            &rgb,
            out_w as u16,
            out_h as u16,
            jpeg_encoder::ColorType::Rgb,
        )
        .map_err(ScreenError::failed)?;
    Ok(Shot {
        jpeg,
        width: out_w,
        height: out_h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_fit_without_growing() {
        assert_eq!(fit(2560, 1440, 1280), (1280, 720));
        assert_eq!(fit(800, 600, 1280), (800, 600));
        assert_eq!(fit(1080, 1920, 1280), (720, 1280));
    }

    #[test]
    fn agent_points_map_to_the_screen_and_back() {
        let scale = Scale::new((2560, 1440), (1280, 720));
        assert_eq!(scale.to_real(640.0, 360.0), (1280.0, 720.0));
        assert_eq!(scale.to_real(5000.0, -3.0), (2559.0, 0.0));
        assert_eq!(scale.to_picture(1280.0, 720.0), (640.0, 360.0));
        assert!(check_point(10.0, 10.0, (100, 100)).is_ok());
        assert!(check_point(101.0, 10.0, (100, 100)).is_err());
        assert!(check_point(f64::NAN, 10.0, (100, 100)).is_err());
    }

    #[test]
    fn encoding_scales_and_reads_back_its_size() {
        // A 4x2 BGRA picture: left half red, right half blue.
        let mut pixels = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                pixels.extend_from_slice(if x < 2 {
                    &[0, 0, 255, 255]
                } else {
                    &[255, 0, 0, 255]
                });
            }
        }
        let raw = Raw {
            width: 4,
            height: 2,
            stride: 16,
            pixels: &pixels,
            bgra: true,
        };
        let shot = encode(&raw, None, (2, 1), 90).unwrap();
        assert_eq!((shot.width, shot.height), (2, 1));
        assert_eq!(jpeg_size(&shot.jpeg), Some((2, 1)));
        let zoomed = encode(&raw, Some([2, 0, 4, 2]), (8, 8), 90).unwrap();
        assert_eq!(jpeg_size(&zoomed.jpeg), Some((8, 8)));
        assert!(encode(&raw, Some([3, 0, 3, 2]), (8, 8), 90).is_err());
    }

    #[test]
    fn png_headers_give_their_size() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        assert_eq!(png_size(&png), Some((640, 480)));
        assert_eq!(png_size(b"nope"), None);
    }
}
