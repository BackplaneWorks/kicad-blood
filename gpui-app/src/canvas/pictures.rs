//! Pictures placed on a board or a sheet, and what the title block's have in common with them:
//! reading the file, and how big KiCad takes it to be.
use super::{Rect, XY, view::Transform};
use std::sync::Arc;

/// The colour of the frame around a picture, which shows only while that one is selected.
pub(crate) const FRAME: u32 = 0x9ca3_af00;

/// A picture as its file has it, in the byte order GPUI paints.
pub(crate) struct Decoded {
    pub pixels: image::RgbaImage,
    /// Millimetres across and down at KiCad's scale 1.
    pub mm: XY,
}

/// The dots per inch a file asks for (`BITMAP_BASE::updatePPI`).
fn resolution(bytes: &[u8]) -> Option<f64> {
    let word = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let found = if bytes.starts_with(b"\x89PNG") {
        // Chunks follow the signature: length, name, data, checksum.
        let mut at = 8usize;
        loop {
            let (Some(size), Some(name)) = (word(at), bytes.get(at + 4..at + 8)) else { break None };
            match name {
                b"pHYs" if bytes.get(at + 16) == Some(&1) => break word(at + 8).map(|n| f64::from(n) / 100. * 2.54),
                b"pHYs" | b"IDAT" | b"IEND" => break None,
                _ => at = at.saturating_add(size as usize).saturating_add(12),
            }
        }
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff, 0xe0]) && bytes.get(6..11) == Some(b"JFIF\0") {
        let dots = bytes.get(14..16).map(|b| f64::from(u16::from_be_bytes([b[0], b[1]])));
        match bytes.get(13) {
            Some(1) => dots,
            Some(2) => dots.map(|d| d * 2.54),
            _ => None,
        }
    } else {
        None
    };
    found.map(f64::round).filter(|n| *n > 1.)
}

/// Millimetres for each pixel. Without a resolution KiCad takes 300 to the inch.
fn pitch(bytes: &[u8]) -> f64 {
    25.4 / resolution(bytes).unwrap_or(300.)
}
fn reader(bytes: &[u8]) -> Option<image::ImageReader<std::io::Cursor<&[u8]>>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    Some(reader)
}
/// How large a file is at scale 1, which its first bytes tell.
pub(crate) fn size(bytes: &[u8]) -> Option<XY> {
    let (w, h) = reader(bytes)?.into_dimensions().ok()?;
    Some([w, h].map(|n| f64::from(n) * pitch(bytes)))
}
/// The pixels of a file, at most `most` across or down.
pub(crate) fn decode(bytes: &[u8], most: u32) -> Option<Decoded> {
    let raw = reader(bytes)?.decode().ok()?;
    let mm = [raw.width(), raw.height()].map(|n| f64::from(n) * pitch(bytes));
    let raw = if raw.width().max(raw.height()) > most { raw.thumbnail(most, most) } else { raw };
    let mut pixels = raw.into_rgba8();
    pixels.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(Decoded { pixels, mm })
}
/// A PNG that asks for the resolution given.
fn png(picture: &image::DynamicImage, ppi: Option<f64>) -> Option<Vec<u8>> {
    let mut out = vec![];
    picture.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    if let Some(ppi) = ppi {
        let mut chunk = b"pHYs".to_vec();
        let dots = ((ppi / 2.54 * 100.).round() as u32).to_be_bytes();
        chunk.extend([dots, dots].concat());
        chunk.push(1);
        let sum = !chunk.iter().fold(!0u32, |sum, b| {
            (0..8).fold(sum ^ u32::from(*b), |s, _| if s & 1 == 1 { s >> 1 ^ 0xedb8_8320 } else { s >> 1 })
        });
        // The signature and the first chunk are 33 bytes.
        out.splice(33..33, [&9u32.to_be_bytes()[..], &chunk, &sum.to_be_bytes()].concat());
    }
    Some(out)
}
/// The file of the same picture seen in a mirror, left to right or top to bottom. It loses
/// nothing: a JPEG is not written as one again.
pub(crate) fn mirrored(bytes: &[u8], across: bool) -> Option<Vec<u8>> {
    let raw = reader(bytes)?.decode().ok()?;
    png(&if across { raw.fliph() } else { raw.flipv() }, resolution(bytes))
}
/// A file as KiCad can keep it: PNG and JPEG stay what they are, others become PNG.
pub(crate) fn fileable(bytes: &[u8]) -> Option<Vec<u8>> {
    let reader = reader(bytes)?;
    let as_is = matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg));
    let raw = reader.decode().ok()?;
    if as_is { Some(bytes.to_vec()) } else { png(&image::DynamicImage::ImageRgba8(raw.into_rgba8()), None) }
}

/// What is shown of one picture, turned and faded as its item says.
#[derive(Debug)]
pub(crate) struct Print {
    pixels: Arc<gpui::RenderImage>,
    size: [u32; 2],
    /// Its own width and height at scale 1.
    own: XY,
    /// The same as it is shown, and that of the upright box around it once turned.
    pub mm: XY,
    pub span: XY,
}
impl Print {
    pub fn new(of: Decoded, scale: f64, degrees: f64, opacity: f64) -> Self {
        let own = of.mm;
        let mut pixels = turned(of.pixels, degrees);
        if opacity < 1. {
            pixels.pixels_mut().for_each(|p| p.0[3] = (f64::from(p.0[3]) * opacity.max(0.)).round() as u8);
        }
        let size = [pixels.width(), pixels.height()];
        let pixels = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(pixels)]));
        Self { pixels, size, own, mm: own, span: own }.scaled(scale, degrees)
    }
    /// The same pixels in another size.
    pub fn scaled(&self, scale: f64, degrees: f64) -> Self {
        let mm = self.own.map(|d| d * scale);
        let (s, c) = degrees.to_radians().sin_cos();
        let span = [mm[0] * c.abs() + mm[1] * s.abs(), mm[0] * s.abs() + mm[1] * c.abs()];
        Self { pixels: self.pixels.clone(), size: self.size, own: self.own, mm, span }
    }
}

/// Turned counterclockwise. What a slanted picture does not cover is clear.
fn turned(from: image::RgbaImage, degrees: f64) -> image::RgbaImage {
    use image::imageops::{rotate90, rotate180, rotate270};
    let angle = degrees.rem_euclid(360.);
    match angle {
        a if a == 0. => return from,
        a if a == 90. => return rotate270(&from),
        a if a == 180. => return rotate180(&from),
        a if a == 270. => return rotate90(&from),
        _ => {}
    }
    // Small ones get more pixels, or their slanted edges would be stairs.
    let finer = (1024. / f64::from(from.width().max(from.height()))).clamp(1., 8.).floor();
    let (s, c) = angle.to_radians().sin_cos();
    let [w, h] = [from.width(), from.height()].map(f64::from);
    let [across, down] = [w * c.abs() + h * s.abs(), w * s.abs() + h * c.abs()].map(|v| (v * finer).ceil().max(1.));
    let texel = |x: f64, y: f64| {
        if x < 0. || y < 0. || x >= w || y >= h { [0.; 4] } else { from.get_pixel(x as u32, y as u32).0.map(f64::from) }
    };
    image::RgbaImage::from_fn(across as u32, down as u32, |x, y| {
        let [dx, dy] = [(f64::from(x) + 0.5 - across / 2.) / finer, (f64::from(y) + 0.5 - down / 2.) / finer];
        // Between the middles of four of its pixels, each by how near it is and how much it covers.
        let at = [dx * c - dy * s + w / 2. - 0.5, dx * s + dy * c + h / 2. - 0.5];
        let [i, j] = at.map(f64::floor);
        let [u, v] = [at[0] - i, at[1] - j];
        let (mut sum, mut cover) = ([0.; 3], 0.);
        for (x, y, near) in [(i, j, (1. - u) * (1. - v)), (i + 1., j, u * (1. - v)), (i, j + 1., (1. - u) * v), (i + 1., j + 1., u * v)] {
            let p = texel(x, y);
            cover += near * p[3];
            (0..3).for_each(|k| sum[k] += near * p[3] * p[k]);
        }
        if cover <= 0. {
            return image::Rgba([0; 4]);
        }
        let [r, g, b] = sum.map(|v| (v / cover).round() as u8);
        image::Rgba([r, g, b, cover.round() as u8])
    })
}

/// Takes the pictures that are no longer there out of the graphics memory.
pub(super) fn forget(w: &mut gpui::Window, held: &std::cell::RefCell<Vec<Arc<gpui::RenderImage>>>, now: &[&[Picture]]) {
    let mut held = held.borrow_mut();
    let all = || now.iter().flat_map(|p| p.iter()).map(|p| &p.print.pixels);
    held.retain(|old| {
        let stays = all().any(|p| Arc::ptr_eq(p, old));
        if !stays {
            let _ = w.drop_image(old.clone());
        }
        stays
    });
    for p in all() {
        if !held.iter().any(|h| Arc::ptr_eq(h, p)) {
            held.push(p.clone());
        }
    }
}

/// A picture where it stands.
#[derive(Clone, Debug)]
pub(crate) struct Picture {
    pub layer: i32,
    pub center: XY,
    pub print: Arc<Print>,
}
impl Picture {
    fn bounds(&self, t: Transform) -> Rect {
        let [x, y] = t.project(self.center);
        let [w, h] = self.print.span.map(|d| d * t.scale * 0.5);
        [x - w, y - h, x + w, y + h]
    }
    pub(super) fn paint(&self, w: &mut gpui::Window, t: Transform, frame: Rect) {
        use gpui::{Bounds, point, px, size};
        let [x, y, r, b] = self.bounds(t);
        let [l, u, width, height] = frame;
        if r <= l || b <= u || x >= l + width || y >= u + height {
            return;
        }
        let bounds = Bounds::new(point(px(x as f32), px(y as f32)), size(px((r - x) as f32), px((b - y) as f32)));
        let _ = w.paint_image(bounds, Default::default(), self.print.pixels.clone(), 0, false);
    }
    pub(super) fn raster(&self, surface: &mut image::RgbImage, t: Transform) {
        let [l, u, r, b] = self.bounds(t);
        let Some(bytes) = self.print.pixels.as_bytes(0) else { return };
        let [w, h] = self.print.size;
        // Sample only the visible rectangle, even at maximum zoom.
        for y in u.round() as u32..(b.round() as u32).min(surface.height()) {
            let row = (((y as f64 + 0.5 - u) * h as f64 / (b - u)) as u32).min(h - 1);
            for x in l.round() as u32..(r.round() as u32).min(surface.width()) {
                let col = (((x as f64 + 0.5 - l) * w as f64 / (r - l)) as u32).min(w - 1);
                let at = ((row * w + col) * 4) as usize;
                let alpha = u32::from(bytes[at + 3]);
                let pixel = surface.get_pixel_mut(x, y);
                for k in 0..3 {
                    pixel[k] = ((u32::from(pixel[k]) * (255 - alpha) + u32::from(bytes[at + 2 - k]) * alpha + 127) / 255) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn sample(size: [u32; 2], ppi: Option<f64>) -> Vec<u8> {
        let pixels = image::RgbaImage::from_fn(size[0], size[1], |x, y| image::Rgba([(x + y * size[0]) as u8, 0, 200, 255]));
        png(&pixels.into(), ppi).unwrap()
    }
    #[test]
    fn a_picture_is_as_big_as_its_file_asks() {
        for (ppi, taken) in [(Some(127.), 127.), (None, 300.), (Some(96.), 96.)] {
            let file = sample([4, 2], ppi);
            let mm = [4. * 25.4 / taken, 2. * 25.4 / taken];
            assert!((0..2).all(|k| (decode(&file, 64).unwrap().mm[k] - mm[k]).abs() < 1e-9), "{ppi:?}");
            assert_eq!(size(&file), size(&mirrored(&file, true).unwrap()));
        }
        let bmp = image::load_from_memory(&sample([4, 2], None)).unwrap();
        let mut file = vec![];
        if bmp.write_to(&mut std::io::Cursor::new(&mut file), image::ImageFormat::Bmp).is_ok() {
            assert!(fileable(&file).unwrap().starts_with(b"\x89PNG"));
        }
        // A smaller print of a big one keeps its size on the board.
        let d = decode(&sample([100, 50], None), 10).unwrap();
        assert_eq!((d.pixels.width(), d.pixels.height()), (10, 5));
        assert!((d.mm[0] - 100. * 25.4 / 300.).abs() < 1e-9);
        assert!(decode(b"not a picture", 10).is_none());
    }
    #[test]
    fn turning_is_counterclockwise() {
        let d = || decode(&sample([3, 1], None), 64).unwrap();
        // The right end of the row comes to the top.
        let up = turned(d().pixels, 90.);
        assert_eq!((up.width(), up.height(), up.get_pixel(0, 0).0[2], up.get_pixel(0, 2).0[2]), (1, 3, 2, 0));
        let slanted = Print::new(d(), 2., 45., 0.5);
        assert!((slanted.span[0] - slanted.span[1]).abs() < 1e-9 && slanted.span[0] < slanted.mm[0]);
        let bent = turned(d().pixels, 45.);
        let (w, h) = bent.dimensions();
        assert_eq!((bent.get_pixel(w / 2, h / 2).0[2], bent.get_pixel(0, 0).0[3]), (1, 0));
    }
}
