//! The pictures on a board or a sheet, of which the engine only knows that they are there.
use super::*;
use crate::canvas::pictures::{self, FRAME, Picture, Print, decode};
use crate::editors::sexpr::{atom, list, num, quote};
use crate::editors::tools::Mirror;
use crate::editors::sexpr::Sexpr;
use base64::Engine;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

/// The pictures of a document, kept so that an edit elsewhere does not read them again.
#[derive(Clone, Default)]
pub(super) struct Pictures {
    /// By everything the document says of one. `None` cannot be read, and so is not shown.
    known: HashMap<u64, Option<Placed>>,
    /// Those there now, in the order they are drawn.
    now: Vec<(u32, Placed)>,
}
#[derive(Clone)]
struct Placed {
    /// What its pixels were made of, which moving and scaling do not change.
    of: u64,
    center: XY,
    angle: f64,
    print: Arc<Print>,
}
/// The largest side of what is kept of one, in pixels.
const MOST: u32 = 2048;

fn mark(what: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    what.hash(&mut h);
    h.finish()
}

impl Placed {
    fn read(n: &Sexpr, known: &HashMap<u64, Option<Placed>>, shade: f64) -> Option<Self> {
        let of = |key: &str| n.get(key).and_then(|v| v.num(0)).filter(|v| v.is_finite());
        let center = [n.get("at")?.num(0)?, n.get("at")?.num(1)?];
        let scale = of("scale").filter(|s| *s > 0. && *s <= 1e4).unwrap_or(1.);
        let angle = of("rotate").unwrap_or(0.);
        let opacity = shade * of("opacity").unwrap_or(1.).clamp(0., 1.);
        let data: String = n.get("data")?.items().iter().skip(1).map(Sexpr::text).collect();
        let key = mark((&data, [angle, opacity].map(f64::to_bits)));
        let same = known.values().flatten().find(|p| p.of == key).map(|p| p.print.clone());
        let print = match same {
            Some(print) => Arc::new(print.scaled(scale, angle)),
            None => {
                let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
                Arc::new(Print::new(decode(&bytes, MOST)?, scale, angle, opacity))
            }
        };
        Some(Self { of: key, center, angle, print })
    }
    /// A point as seen from the middle of the picture, along its own sides.
    fn inside(&self, at: XY) -> XY {
        let (s, c) = self.angle.to_radians().sin_cos();
        let [x, y] = [at[0] - self.center[0], at[1] - self.center[1]];
        [x * c - y * s, x * s + y * c]
    }
    fn corners(&self) -> [XY; 4] {
        let (s, c) = self.angle.to_radians().sin_cos();
        [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| {
            let [x, y] = [x * self.print.mm[0] / 2., y * self.print.mm[1] / 2.];
            [self.center[0] + x * c + y * s, self.center[1] - x * s + y * c]
        })
    }
}

/// KiCad shows a footprint's tracing pictures only in its own editor. The
/// transparent frame contributes to Fit but cannot intercept clicks on pads.
#[derive(Default)]
pub(crate) struct LibraryPictures(HashMap<u64, Option<Placed>>);

impl LibraryPictures {
    pub(crate) fn read(&mut self, cell: Option<&Sexpr>, items: &mut Vec<Item>) -> Vec<Picture> {
        let previous = std::mem::take(&mut self.0);
        let Some(fp) = cell.filter(|n| matches!(n.key(), "footprint" | "module")) else {
            return vec![];
        };
        let mut prints = vec![];
        for image in fp.all("image") {
            let key = mark(image.compact());
            let placed = self.0.entry(key).or_insert_with(|| {
                previous.get(&key).cloned().unwrap_or_else(|| Placed::read(image, &previous, 0.6))
            });
            let Some(p) = placed else { continue };
            let corners = p.corners();
            items.extend((0..4).map(|k| Item {
                id: 0,
                layer: 0,
                color: FRAME,
                shape: Shape::Line(corners[k], corners[(k + 1) % 4], 0.),
            }));
            prints.push(Picture { layer: 0, center: p.center, print: p.print.clone() });
        }
        prints
    }
}

impl Doc {
    /// Those now in the document. Each also gets a frame, which is what a marquee and Zoom to Fit
    /// go by and what shows that it is selected.
    pub(super) fn read_pictures(&mut self) -> (Vec<Picture>, Vec<(Item, u32)>) {
        let was = std::mem::take(&mut self.pictures);
        let mut next = Pictures::default();
        let (mut all, mut frames) = (vec![], vec![]);
        // KiCad shows them at 60 % on a board, so that copper stands out.
        let shade = if self.kind == KB_DOC_BOARD { 0.6 } else { 1. };
        // Footprint tracing images have scene owners but are visible only in
        // the footprint editor. Do not add hit targets or Fit bounds here.
        for (i, t) in self.items.iter().enumerate().filter(|(_, t)| t.kind == KB_ITEM_IMAGE && t.parent == KB_NONE) {
            let Ok(source) = self.source(*t) else { continue };
            let key = mark(&source);
            let placed = match was.known.get(&key) {
                Some(p) => p.clone(),
                None => sexpr::parse(&source).ok().and_then(|n| Placed::read(&n, &was.known, shade)),
            };
            next.known.insert(key, placed.clone());
            let Some(p) = placed else { continue };
            let corners = p.corners();
            frames.extend((0..4).map(|k| {
                let shape = Shape::Line(corners[k], corners[(k + 1) % 4], 0.);
                (Item { id: self.ids[i], layer: t.layer, color: FRAME, shape }, i as u32)
            }));
            all.push(Picture { layer: t.layer, center: p.center, print: p.print.clone() });
            next.now.push((i as u32, p));
        }
        self.pictures = next;
        (all, frames)
    }
    /// The pictures at a point, the one on top first.
    pub(super) fn pictures_at(&self, at: XY, t: f64) -> impl Iterator<Item = u32> + '_ {
        let on = move |p: &Placed| {
            let [x, y] = p.inside(at);
            x.abs() <= p.print.mm[0] / 2. + t && y.abs() <= p.print.mm[1] / 2. + t
        };
        self.pictures.now.iter().rev().filter(move |(_, p)| on(p)).map(|p| p.0)
    }
}

/// The bytes of the file inside.
fn file(n: &Sexpr) -> Option<Vec<u8>> {
    let data: String = n.get("data")?.items().iter().skip(1).map(Sexpr::text).collect();
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}
/// In the pieces KiCad writes.
fn data(bytes: &[u8]) -> Sexpr {
    let text = base64::engine::general_purpose::STANDARD.encode(bytes);
    list("data", text.as_bytes().chunks(76).map(|c| quote(std::str::from_utf8(c).unwrap_or_default())))
}
/// A setting where KiCad writes it, or nowhere when it is what KiCad takes anyway.
fn put(n: &mut Sexpr, key: &str, value: f64, usual: f64) {
    n.items_mut().retain(|c| c.key() != key);
    if value == usual {
        return;
    }
    const ORDER: [&str; 6] = ["image", "at", "layer", "rotate", "scale", "opacity"];
    let before = &ORDER[..ORDER.iter().position(|k| *k == key).unwrap_or(ORDER.len())];
    let at = n.items().iter().rposition(|c| before.contains(&c.key())).map_or(1, |i| i + 1).max(1);
    n.items_mut().insert(at, list(key, [num(value)]));
}
fn setting(n: &Sexpr, key: &str, usual: f64) -> f64 {
    n.get(key).and_then(|v| v.num(0)).unwrap_or(usual)
}
/// Within one turn, as KiCad keeps it for pictures.
fn whole_turn(angle: f64) -> f64 {
    ((angle * 1e6).round() / 1e6).rem_euclid(360.)
}
pub(super) fn is(n: &Sexpr) -> bool {
    n.key() == "image"
}
pub(super) fn box_of(n: &Sexpr) -> Option<crate::editors::corners::PictureBox> {
    if !is(n) {
        return None;
    }
    let center = n.xy("at")?;
    let base_mm = file(n).and_then(|f| pictures::size(&f))?;
    let scale = setting(n, "scale", 1.);
    let angle = setting(n, "rotate", 0.);
    Some(crate::editors::corners::PictureBox { center, base_mm, scale, angle })
}
pub(super) fn write_box(n: &mut Sexpr, p: &crate::editors::corners::PictureBox) {
    n.set(list("at", p.center.map(num)));
    put(n, "scale", p.scale, 1.);
}
pub(super) fn properties(n: &Sexpr) -> Vec<(String, String)> {
    if !is(n) {
        return vec![];
    }
    let scale = setting(n, "scale", 1.);
    let mut out = vec![("Scale", scale)];
    if let Some(mm) = file(n).and_then(|f| pictures::size(&f)) {
        out.extend([("Width", mm[0] * scale), ("Height", mm[1] * scale)]);
    }
    out.extend([("Angle", setting(n, "rotate", 0.)), ("Opacity", setting(n, "opacity", 1.))]);
    // As many places as KiCad shows. The file keeps what was typed.
    out.into_iter().map(|(k, v)| (k.into(), num((v * 1e4).round() / 1e4).text())).collect()
}
/// Whether that is a setting of a picture. Its width and height go together.
pub(super) fn set(n: &mut Sexpr, key: &str, value: &str) -> R<bool> {
    if !is(n) || !matches!(key, "Scale" | "Width" | "Height" | "Angle" | "Opacity") {
        return Ok(false);
    }
    let plain = || value.trim().trim_end_matches('°').parse::<f64>().ok().filter(|v| v.is_finite()).ok_or(format!("{value} is not a number"));
    match key {
        "Angle" => put(n, "rotate", whole_turn(plain()?), 0.),
        "Opacity" => {
            let v = plain()?;
            if !(0. ..=1.).contains(&v) {
                return Err("The opacity is between 0 and 1".into());
            }
            put(n, "opacity", v, 1.);
        }
        _ => {
            let mm = file(n).and_then(|f| pictures::size(&f)).ok_or("This picture cannot be read")?;
            let scale = match key {
                "Scale" => plain()?,
                "Width" => board_edits::length(value)? / mm[0],
                _ => board_edits::length(value)? / mm[1],
            };
            if scale <= 0. || mm.iter().any(|d| d * scale > 2000. || d * scale < 1e-3) {
                return Err("The picture would be too large or too small".into());
            }
            put(n, "scale", scale, 1.);
        }
    }
    Ok(true)
}
/// Turned about a point, by any angle.
pub(super) fn turn(n: &mut Sexpr, about: XY, degrees: f64) -> R<()> {
    let at = n.xy("at").ok_or("The picture has no place")?;
    let ((s, c), [x, y]) = (degrees.to_radians().sin_cos(), [at[0] - about[0], at[1] - about[1]]);
    let [x, y] = [about[0] + x * c + y * s, about[1] - x * s + y * c];
    units(x)?;
    units(y)?;
    n.set(list("at", [num(x), num(y)]));
    let angle = whole_turn(setting(n, "rotate", 0.) + degrees);
    put(n, "rotate", angle, 0.);
    Ok(())
}
/// The picture itself mirrored where it is. A reflection turns the other way round.
pub(super) fn mirror(n: &mut Sexpr, how: Mirror) -> R<()> {
    let bytes = file(n).and_then(|f| pictures::mirrored(&f, how == Mirror::Horizontal)).ok_or("This picture cannot be read")?;
    *n.get_mut("data").ok_or("This picture cannot be read")? = data(&bytes);
    let angle = whole_turn(-setting(n, "rotate", 0.));
    put(n, "rotate", angle, 0.);
    Ok(())
}
/// The footprint already moved the centre and swapped the layer. Keep KiCad's
/// pixel order and stored angle, even for a footprint that was already turned.
pub(super) fn flip_in_footprint(n: &mut Sexpr) -> R<()> {
    mirror(n, Mirror::Vertical)?;
    let angle = whole_turn(setting(n, "rotate", 0.) + 180.);
    put(n, "rotate", angle, 0.);
    Ok(())
}
/// A clipboard with a picture from a file, for a board's `layers` or for a sheet.
pub fn clipping(bytes: &[u8], board: Option<(&Sexpr, &str)>) -> R<String> {
    let bytes = pictures::fileable(bytes).ok_or("This is not a picture that can be read")?;
    let at = list("at", [num(0.), num(0.)]);
    Ok(match board {
        Some((layers, layer)) => list("kicad_pcb", [
            list("version", [atom("20260306")]),
            list("generator", [quote("kicad-blood")]),
            layers.clone(),
            list("image", [at, list("layer", [quote(layer)]), data(&bytes), board_edits::fresh()]),
        ]).to_file(),
        None => list("image", [at, board_edits::fresh(), data(&bytes)]).to_file(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_picture_that_only_moved_is_not_read_again() {
        let mut png = vec![];
        let pixels = image::RgbaImage::from_pixel(30, 10, image::Rgba([1, 2, 3, 255]));
        pixels.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png);
        let read = |x: f64, angle: f64, known: &_| {
            let n = format!("(image (at {x} 5) (layer \"F.SilkS\") (rotate {angle}) (scale 2) (data \"{data}\"))");
            Placed::read(&sexpr::parse(&n).unwrap(), known, 1.).unwrap()
        };
        let first = read(10., 90., &HashMap::new());
        let known = HashMap::from([(0, Some(first.clone()))]);
        assert_eq!((read(40., 90., &known).of, read(40., 90., &known).print.mm), (first.of, first.print.mm));
        assert_ne!(read(10., 0., &known).of, first.of);
        // 30 by 10 pixels at 300 to the inch, twice as large and standing.
        let long = 30. * 25.4 / 300.;
        assert!(first.inside([10., 5. - long + 0.01])[0].abs() < first.print.mm[0] / 2.);
        assert!(first.inside([10. + long / 2., 5.])[1].abs() > first.print.mm[1] / 2.);
        assert!(first.corners().iter().all(|c| ((c[1] - 5.).abs() - long).abs() < 1e-9));
    }
    #[test]
    #[ignore = "requires the Blood shared library with footprint image transforms"]
    fn footprint_image_owner_moves_without_painting_on_board() {
        library().unwrap();
        let mut png = vec![];
        image::RgbaImage::new(30, 10).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let payload = data(&png).compact();
        let board = format!(r#"(kicad_pcb (version 20260306) (generator "test")
            (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (37 "F.SilkS" user))
            (footprint "Trace" (layer "F.Cu") (uuid "11111111-1111-4111-8111-111111111111")
                (at 10 20)
                (image (at 13 24) (layer "F.SilkS") (rotate 90) {payload}
                    (uuid "22222222-2222-4222-8222-222222222222")))
            (image (at 5 6) (layer "F.SilkS") {payload}
                (uuid "33333333-3333-4333-8333-333333333333")))"#);
        let mut doc = Doc::default();
        status("open", unsafe { api().kb_doc_open_bytes(board.as_ptr(), board.len(), &mut doc.h) }).unwrap();
        doc.refresh().unwrap();
        let id = doc.ids[doc.items.iter().position(|t| t.kind == KB_ITEM_FOOTPRINT).unwrap()];
        let original = doc.source(doc.get(id).unwrap()).unwrap();
        assert_eq!(doc.items.iter().filter(|t| t.kind == KB_ITEM_IMAGE).count(), 2);
        let scene = doc.scene().unwrap();
        assert_eq!(scene.pictures.len(), 1);
        assert_eq!(scene.pictures[0].center, [5., 6.]);
        assert_eq!(doc.pictures_at([13., 24.], 0.).count(), 0);
        doc.apply("", &Edit::Move { ids: vec![id], delta: [2., -1.] }).unwrap();
        doc.apply("", &Edit::Rotate { ids: vec![id], center: [12., 19.], degrees: 90. }).unwrap();
        let fp = doc.expression(doc.get(id).unwrap()).unwrap();
        let pic = fp.get("image").unwrap();
        assert_eq!(pic.xy("at"), Some([16., 16.]));
        assert_eq!(setting(pic, "rotate", 0.), 180.);
        doc.undo("").unwrap();
        doc.undo("").unwrap();
        assert_eq!(doc.source(doc.get(id).unwrap()).unwrap(), original);
    }

    #[test]
    fn tracing_picture_is_only_in_the_footprint_editor() {
        let mut png = vec![];
        image::RgbaImage::new(30, 10).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut fp = sexpr::parse("(footprint A (image (at 2 3) (rotate 90) (scale 2)))").unwrap();
        fp.get_mut("image").unwrap().set(data(&png));
        let mut cache = LibraryPictures::default();
        let mut frames = vec![];
        let first = cache.read(Some(&fp), &mut frames);
        assert_eq!(first[0].center, [2., 3.]);
        assert_eq!(frames.len(), 4);
        assert!(frames.iter().all(|i| i.id == 0));
        let bounds = crate::canvas::Scene::new(frames).bounds();
        assert!((bounds[3] - bounds[1] - 5.08).abs() < 1e-6);
        let next = cache.read(Some(&fp), &mut vec![]);
        assert!(Arc::ptr_eq(&first[0].print, &next[0].print));
        let board = list("kicad_pcb", [fp]);
        let mut frames = vec![];
        assert!(cache.read(Some(&board), &mut frames).is_empty());
        assert!(frames.is_empty() && cache.0.is_empty());
    }

    #[test]
    fn footprint_picture_uses_board_coordinates() {
        let mut png = vec![];
        let mut pixels = image::RgbaImage::new(3, 2);
        pixels.put_pixel(0, 0, image::Rgba([200, 0, 0, 255]));
        pixels.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut fp = sexpr::parse(r#"(footprint "Test" (layer "F.Cu")
            (transform (translate 20 30) (rotate 30))
            (image (at 25 33) (layer "F.SilkS") (rotate 15) (scale 2) (opacity 0.4)))"#).unwrap();
        fp.get_mut("image").unwrap().set(data(&png));
        board_edits::shift(&mut fp, [2., 1.]);
        board_edits::flip_footprint(&mut fp, 18., 2).unwrap();
        let pic = fp.get("image").unwrap();
        assert_eq!(pic.xy("at"), Some([9., 34.]));
        assert_eq!(pic.get("layer").unwrap().arg(0), "B.SilkS");
        assert_eq!(setting(pic, "rotate", 0.), 165.);
        let raster = |n: &Sexpr| image::load_from_memory(&file(n).unwrap()).unwrap().into_rgba8();
        assert_eq!(raster(pic), image::imageops::flip_vertical(&pixels));
        board_edits::flip_footprint(&mut fp, 18., 2).unwrap();
        let pic = fp.get("image").unwrap();
        assert_eq!(pic.xy("at"), Some([27., 34.]));
        assert_eq!(pic.get("layer").unwrap().arg(0), "F.SilkS");
        assert_eq!(setting(pic, "rotate", 0.), 15.);
        assert_eq!(setting(pic, "scale", 1.), 2.);
        assert_eq!(setting(pic, "opacity", 1.), 0.4);
        assert_eq!(raster(pic), pixels);
    }
    #[test]
    fn pictures_turn_mirror_and_change_size() {
        let mut png = vec![];
        let mut pixels = image::RgbaImage::from_pixel(30, 10, image::Rgba([1, 2, 3, 255]));
        pixels.put_pixel(0, 0, image::Rgba([200, 0, 0, 255]));
        pixels.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let text = clipping(&png, None).unwrap();
        let mut n = sexpr::parse(&text).unwrap();
        let keys = |n: &Sexpr| n.items().iter().skip(1).map(|c| c.key().to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!(keys(&n), "at uuid data");
        assert_eq!(file(&n).unwrap(), png);
        assert!(set(&mut n, "Width", "5.08").unwrap() && set(&mut n, "Opacity", "0.5").unwrap() && set(&mut n, "Angle", "270").unwrap());
        assert_eq!(keys(&n), "at rotate scale opacity uuid data");
        assert_eq!(properties(&n).into_iter().map(|p| p.1).collect::<Vec<_>>(), ["2", "5.08", "1.6933", "270", "0.5"]);
        turn(&mut n, [10., 0.], 90.).unwrap();
        assert_eq!((n.get("at").unwrap().compact(), n.get("rotate").is_none()), ("(at 10 10)".into(), true));
        turn(&mut n, [10., 10.], 30.).unwrap();
        mirror(&mut n, Mirror::Horizontal).unwrap();
        assert_eq!(setting(&n, "rotate", 0.), 330.);
        let back = image::load_from_memory(&file(&n).unwrap()).unwrap().into_rgba8();
        assert_eq!((back.dimensions(), back.get_pixel(29, 0).0[0], back.get_pixel(0, 0).0[0]), ((30, 10), 200, 1));
        assert!(set(&mut n, "Opacity", "2").is_err() && set(&mut n, "Scale", "0").is_err() && !set(&mut n, "X", "0").unwrap());
        assert!(clipping(b"text", None).is_err());
    }
}
