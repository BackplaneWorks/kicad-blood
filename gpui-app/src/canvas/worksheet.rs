//! Drawing-sheet geometry lives outside the document's item and hit-test lists.
use super::{Item, Scene, Shape, XY, text_width};
use crate::editors::{page_settings::PageSettings, sexpr::Sexpr};
use base64::Engine;
use std::{collections::HashMap, sync::Arc};

#[derive(Debug)]
pub(crate) struct Template {
    root: Sexpr,
    images: HashMap<usize, Arc<Bitmap>>,
}

#[derive(Debug)]
struct Bitmap {
    pixels: Arc<gpui::RenderImage>,
    size: [u32; 2],
    mm: XY,
}

#[derive(Clone, Debug)]
pub(super) struct Logo {
    image: Arc<Bitmap>,
    center: XY,
}

impl Template {
    pub fn new(root: Sexpr) -> Arc<Self> {
        // Repeated symbols and page-only edits share one atlas entry for each logo.
        let images = root
            .items()
            .iter()
            .enumerate()
            .filter(|(_, n)| n.key() == "bitmap")
            .filter_map(|(i, n)| Some((i, Arc::new(Bitmap::decode(n)?))))
            .collect();
        Arc::new(Self { root, images })
    }
}

impl Bitmap {
    fn decode(node: &Sexpr) -> Option<Self> {
        let data: String = node
            .get("data")?
            .items()
            .iter()
            .skip(1)
            .map(Sexpr::text)
            .collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .ok()?;
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(128 << 20);
        reader.limits(limits);
        let raw = reader.decode().ok()?;
        let scale = node.get("scale").and_then(|v| v.num(0)).unwrap_or(1.);
        if !scale.is_finite() || scale <= 0. || scale > 1000. {
            return None;
        }
        let mm = [raw.width(), raw.height()].map(|n| n as f64 * scale * 25.4 / 300.);
        let mut bgra = if raw.width().max(raw.height()) > 1024 {
            raw.thumbnail(1024, 1024)
        } else {
            raw
        }
        .into_rgba8();
        for p in bgra.pixels_mut() {
            p.0.swap(0, 2);
        }
        let size = [bgra.width(), bgra.height()];
        let pixels = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(bgra)]));
        Some(Self { pixels, size, mm })
    }
}

impl Logo {
    fn bounds(&self, t: super::view::Transform) -> super::Rect {
        let [x, y] = t.project(self.center);
        let [w, h] = self.image.mm.map(|d| d * t.scale * 0.5);
        [x - w, y - h, x + w, y + h]
    }
    pub(super) fn paint(
        &self,
        w: &mut gpui::Window,
        t: super::view::Transform,
        frame: super::Rect,
    ) {
        use gpui::{Bounds, point, px, size};
        let [x, y, r, b] = self.bounds(t);
        let [l, u, width, height] = frame;
        if r <= l || b <= u || x >= l + width || y >= u + height {
            return;
        }
        let bounds = Bounds::new(
            point(px(x as f32), px(y as f32)),
            size(px((r - x) as f32), px((b - y) as f32)),
        );
        let _ = w.paint_image(
            bounds,
            Default::default(),
            self.image.pixels.clone(),
            0,
            false,
        );
    }
    pub(super) fn raster(&self, surface: &mut image::RgbImage, t: super::view::Transform) {
        let [l, u, r, b] = self.bounds(t);
        let Some(bytes) = self.image.pixels.as_bytes(0) else {
            return;
        };
        let [w, h] = self.image.size;
        // Sample only the visible rectangle, even at maximum zoom.
        for y in u.round() as u32..(b.round() as u32).min(surface.height()) {
            let row = (((y as f64 + 0.5 - u) * h as f64 / (b - u)) as u32).min(h - 1);
            for x in l.round() as u32..(r.round() as u32).min(surface.width()) {
                let col = (((x as f64 + 0.5 - l) * w as f64 / (r - l)) as u32).min(w - 1);
                let at = ((row * w + col) * 4) as usize;
                let alpha = bytes[at + 3] as u32;
                let pixel = surface.get_pixel_mut(x, y);
                for k in 0..3 {
                    pixel[k] =
                        ((pixel[k] as u32 * (255 - alpha) + bytes[at + 2 - k] as u32 * alpha + 127)
                            / 255) as u8;
                }
            }
        }
    }
}

#[derive(Default, Clone, Debug)]
pub(crate) struct Layout {
    pub template: Option<Arc<Template>>,
    pub project: String,
    pub file: String,
    pub path: String,
    pub page: String,
    pub count: String,
    pub variables: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub(super) struct PageSource {
    layout: std::sync::Arc<Layout>,
    settings: PageSettings,
    instance: String,
}

impl Scene {
    pub(crate) fn draw_page(
        &mut self,
        layout: &std::sync::Arc<Layout>,
        settings: &PageSettings,
        schematic: bool,
    ) {
        layout.draw(self, settings, schematic);
        if schematic {
            self.page_source = Some(std::sync::Arc::new(PageSource {
                layout: layout.clone(),
                settings: settings.clone(),
                instance: String::new(),
            }));
        }
    }

    /// The hierarchy already knows which copy is on screen. A repeated sheet
    /// has only one drawing but its path and printed page number vary.
    pub(crate) fn set_page_instance(
        &mut self,
        hierarchy: &crate::editors::schematic_hierarchy::HierarchyNavState,
    ) {
        let (Some(source), Some(tree), Some(node)) = (
            &mut self.page_source,
            &hierarchy.tree,
            hierarchy.active_node(),
        ) else {
            return;
        };
        let (count, path) = (tree.count().to_string(), tree.name_path(&node.instance_path));
        let shown = &source.layout;
        if source.instance == node.instance_path && (shown.page.as_str(), &shown.count, &shown.path) == (node.printed_page(), &count, &path) {
            return;
        }
        let source = std::sync::Arc::make_mut(source);
        source.instance.clone_from(&node.instance_path);
        let mut layout = (*source.layout).clone();
        layout.page = node.printed_page().to_owned();
        layout.count = count;
        layout.path = path;
        layout.variables.insert("SHEETNAME".into(), node.name.clone());
        source.layout = std::sync::Arc::new(layout.clone());
        let settings = source.settings.clone();
        layout.draw(self, &settings, true);
    }
}

struct Drawing {
    ink: Vec<Item>,
    logos: Vec<Logo>,
    color: u32,
}
impl Drawing {
    fn add(&mut self, shape: Shape) {
        self.ink.push(Item {
            id: 0,
            layer: i32::MIN,
            color: self.color,
            shape,
        });
    }
    fn edge(&mut self, a: XY, b: XY, width: f64, rect: bool) {
        if rect {
            self.add(Shape::Polygon(
                vec![a, [b[0], a[1]], b, [a[0], b[1]]],
                width.max(0.01),
            ));
        } else {
            self.add(Shape::Line(a, b, width));
        }
    }
    fn label(&mut self, p: XY, s: &str, size: f64, align: f64, angle: f64, limit: f64) {
        if s.trim().is_empty() {
            return;
        }
        let len = text_width(s);
        let h = size.min(limit / len.max(0.1));
        let d = len * h * align;
        let (sin, cos) = angle.to_radians().sin_cos();
        self.add(Shape::Text(
            [p[0] + d * cos, p[1] - d * sin],
            s.to_owned(),
            h,
            angle,
        ));
    }

    fn standard(&mut self, settings: &PageSettings, layout: &Layout) {
        let (w, h) = settings.dimensions_mm();
        let (r, b) = (w - 10., h - 10.);
        for inset in [0., 2.] {
            self.edge([10. + inset; 2], [r - inset, b - inset], 0.15, true);
        }
        for i in 0..128 {
            let tick = 10. + 50. * i as f64;
            for y in [11., b - 1.] {
                if i > 0 && tick < r {
                    self.edge([tick, y - 1.], [tick, y + 1.], 0.15, false);
                }
                if tick + 25. < r {
                    self.label([tick + 25., y], &(i + 1).to_string(), 1.3, 0., 0., 10.);
                }
            }
            for x in [11., r - 1.] {
                if i > 0 && tick < b {
                    self.edge([x - 1., tick], [x + 1., tick], 0.15, false);
                }
                if tick + 25. < b {
                    let name = char::from(b'A' + (i % 26) as u8).to_string();
                    self.label([x, tick + 25.], &name, 1.3, 0., 0., 2.);
                }
            }
        }
        if r < 121. || b < 45. {
            return;
        }
        let a = r - 110.;
        self.edge([a, b - 34.], [r - 2., b - 2.], 0.15, true);
        for dy in [5.5, 8.5, 12.5, 18.5] {
            self.edge([a, b - dy], [r - 2., b - dy], 0.15, false);
        }
        self.edge([r - 90., b - 8.5], [r - 90., b - 5.5], 0.15, false);
        self.edge([r - 26., b - 8.5], [r - 26., b - 2.], 0.15, false);
        for (i, text) in settings.comments.iter().take(4).enumerate() {
            self.label(
                [a + 1., b - 23. - 3. * i as f64],
                &layout.expand(text, settings),
                1.5,
                0.5,
                0.,
                106.,
            );
        }
        for (dy, size, text) in [
            (20., 1.5, settings.company.as_str()),
            (17., 1.5, "Sheet: ${SHEETPATH}"),
            (14.3, 1.5, "File: ${FILENAME}"),
            (10.7, 2., "Title: ${TITLE}"),
            (6.9, 1.5, "Size: ${PAPER}"),
            (4.1, 1.5, "KiCad Blood"),
        ] {
            self.label(
                [a + 1., b - dy],
                &layout.expand(text, settings),
                size,
                0.5,
                0.,
                if dy == 6.9 { 18. } else { 106. },
            );
        }
        self.label(
            [r - 87., b - 6.9],
            &layout.expand("Date: ${ISSUE_DATE}", settings),
            1.5,
            0.5,
            0.,
            60.,
        );
        self.label(
            [r - 24., b - 6.9],
            &layout.expand("Rev: ${REVISION}", settings),
            1.5,
            0.5,
            0.,
            21.,
        );
        self.label(
            [r - 24., b - 4.1],
            &layout.expand("Id: ${#}/${##}", settings),
            1.5,
            0.5,
            0.,
            21.,
        );
    }
}

impl Layout {
    fn expand(&self, text: &str, s: &PageSettings) -> String {
        let mut out = text.to_owned();
        for (key, legacy, value) in [
            ("TITLE", "%T", &s.title),
            ("COMPANY", "%Y", &s.company),
            ("ISSUE_DATE", "%D", &s.date),
            ("REVISION", "%R", &s.rev),
            ("PAPER", "%Z", &s.paper),
            ("FILENAME", "%F", &self.file),
            ("SHEETPATH", "%P", &self.path),
            ("#", "%S", &self.page),
            ("##", "%N", &self.count),
        ] {
            out = out
                .replace(&format!("${{{key}}}"), value)
                .replace(legacy, value);
        }
        for (i, c) in s.comments.iter().enumerate() {
            out = out
                .replace(&format!("${{COMMENT{}}}", i + 1), c)
                .replace(&format!("%C{i}"), c);
        }
        for (k, v) in &self.variables {
            out = out.replace(&format!("${{{k}}}"), v);
        }
        out.replace("${KICAD_VERSION}", "KiCad Blood")
            .replace("%K", "KiCad Blood")
    }

    fn custom(&self, template: &Template, s: &PageSettings, d: &mut Drawing) {
        let root = &template.root;
        let (w, h) = s.dimensions_mm();
        let setup = root.get("setup");
        let val = |n: &Sexpr, k: &str| n.get(k).and_then(|p| p.num(0)).filter(|v| v.is_finite());
        let margin = |key| setup.and_then(|n| val(n, key)).unwrap_or(10.);
        let (l, r, t, b) = (
            margin("left_margin"),
            w - margin("right_margin"),
            margin("top_margin"),
            h - margin("bottom_margin"),
        );
        let stroke = setup.and_then(|n| val(n, "linewidth")).unwrap_or(0.15);
        let size = setup.and_then(|n| val(n, "textsize")).unwrap_or(1.5);
        for (index, n) in root.items().iter().enumerate() {
            let opt = n.get("option").map(|o| o.arg(0)).unwrap_or_default();
            if (opt == "page1only" && self.page != "1") || (opt == "notonpage1" && self.page == "1")
            {
                continue;
            }
            let width = val(n, "linewidth").filter(|v| *v > 0.).unwrap_or(stroke);
            for i in 0..val(n, "repeat").unwrap_or(1.).clamp(1., 1024.) as usize {
                let pos = |key| {
                    let p = n.get(key)?;
                    let x = p.num(0)? + i as f64 * val(n, "incrx").unwrap_or_default();
                    let y = p.num(1)? + i as f64 * val(n, "incry").unwrap_or_default();
                    let at = match p.arg(2).as_str() {
                        "ltcorner" => [l + x, t + y],
                        "rtcorner" => [r - x, t + y],
                        "lbcorner" => [l + x, b - y],
                        _ => [r - x, b - y],
                    };
                    (at.iter().all(|x| x.is_finite())
                        && (i == 0 || (l..=r).contains(&at[0]) && (t..=b).contains(&at[1])))
                    .then_some(at)
                };
                if matches!(n.key(), "rect" | "line") {
                    let (Some(a), Some(z)) = (pos("start"), pos("end")) else {
                        break;
                    };
                    d.edge(a, z, width, n.key() == "rect");
                } else if n.key() == "bitmap" {
                    let (Some(center), Some(image)) = (pos("pos"), template.images.get(&index))
                    else {
                        break;
                    };
                    d.logos.push(Logo {
                        center,
                        image: image.clone(),
                    });
                } else if n.key() == "polygon" {
                    let Some([x, y]) = pos("pos") else { break };
                    let (sin, cos) = (-val(n, "rotate").unwrap_or(0.)).to_radians().sin_cos();
                    for contour in n.all("pts") {
                        let points: Vec<XY> = contour
                            .all("xy")
                            .filter_map(|p| {
                                let (dx, dy) = (p.num(0)?, p.num(1)?);
                                Some([x + cos * dx - sin * dy, y + sin * dx + cos * dy])
                            })
                            .collect();
                        if points.len() >= 3 {
                            d.add(Shape::Polygon(points, 0.));
                        }
                    }
                } else if n.key() == "tbtext" {
                    let Some(at) = pos("pos") else { break };
                    let h = n
                        .at(&["font", "size"])
                        .and_then(|p| p.num(1))
                        .unwrap_or(size);
                    let raw = n.arg(0);
                    let mut label = self.expand(&raw, s);
                    let step =
                        i as i32 * val(n, "incrlabel").unwrap_or(1.).clamp(-1000., 1000.) as i32;
                    if let Ok(v) = label.parse::<i32>() {
                        label = v.saturating_add(step).to_string();
                    } else if label.len() == 1 && label.as_bytes()[0].is_ascii_alphabetic() {
                        label = char::from_u32((label.as_bytes()[0] as i32 + step) as u32)
                            .unwrap_or(' ')
                            .to_string();
                    }
                    let align = match n.get("justify").map(|v| v.arg(0)).as_deref() {
                        Some("right") => -0.5,
                        Some("center") => 0.,
                        _ => 0.5,
                    };
                    let angle = val(n, "rotate").unwrap_or(0.);
                    // Expanded fields can outgrow a title block. Preserve explicit
                    // widths and leave border indices and static artwork alone.
                    let limit = val(n, "maxlen").filter(|v| *v > 0.).unwrap_or_else(|| {
                        if angle == 0. && raw != label && (l + 3. ..r - 3.).contains(&at[0]) {
                            let left = at[0] - l - 2.5;
                            let right = r - at[0] - 2.5;
                            if align > 0. {
                                right
                            } else if align < 0. {
                                left
                            } else {
                                2. * left.min(right)
                            }
                        } else {
                            w
                        }
                    });
                    d.label(at, &label, h, align, angle, limit);
                }
            }
        }
    }

    pub(crate) fn draw(&self, scene: &mut Scene, settings: &PageSettings, schematic: bool) {
        let (w, h) = settings.dimensions_mm();
        if !w.is_finite() || !h.is_finite() || w <= 24. || h <= 24. {
            return;
        }
        let mut d = Drawing {
            ink: Vec::new(),
            logos: Vec::new(),
            color: if schematic { 0xc38578ff } else { 0x8899acff },
        };
        if let Some(template) = &self.template {
            self.custom(template, settings, &mut d);
        }
        if d.ink.is_empty() && d.logos.is_empty() {
            d.standard(settings, self);
        }
        scene.worksheet = d.ink.into();
        scene.logos = d.logos.into();
        scene.paper = schematic.then_some([0., 0., w, h]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr::parse;
    #[test]
    #[ignore = "KB_TEST_BOARD and page-aware engine"]
    fn worksheet_follows_header_edit_and_undo() {
        use crate::engine::Document;
        let path = std::path::PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
        let mut doc = Document::open(&path).unwrap();
        let before = doc.scene().unwrap().worksheet;
        assert!(!before.is_empty());
        let header = parse(r#"(title_block (title "Changed Ω"))"#).unwrap();
        doc.put_sections("Page settings", &[header]).unwrap();
        let after = doc.scene().unwrap().worksheet;
        assert!(
            after
                .iter()
                .any(|i| matches!(&i.shape, Shape::Text(_,s,_,_) if s.contains("Changed Ω")))
        );
        doc.undo().unwrap();
        assert!(doc.scene().unwrap().worksheet == before);
    }

    /// Exercise the same embedded-file decoder, template cache and capture
    /// used by the editor. No unpacked worksheet is needed beside the project.
    #[test]
    #[ignore = "KB_TEST_FCC project stem and a Blood library with DecodeWorksheet"]
    fn embedded_worksheet_on_board_and_schematic() {
        use crate::engine::Document;
        let stem = std::path::PathBuf::from(std::env::var_os("KB_TEST_FCC").unwrap());
        for ext in ["kicad_pcb", "kicad_sch"] {
            let mut doc = Document::open(&stem.with_extension(ext)).unwrap();
            let scene = doc.scene().unwrap();
            assert_eq!(scene.logos.len(), 1, "{ext} should have the embedded logo");
            assert!(scene.worksheet.iter().any(|item| {
                matches!(&item.shape, Shape::Text(_, text, _, _) if text.starts_with("FOR: ") && !text.contains("${COMMENT1}"))
            }));
            let camera = (scene.logos[0].center, 10.);
            let capture = |scene| crate::canvas::capture_png(scene, camera, 256, 192).unwrap();
            let mut without_logo = scene.clone();
            without_logo.logos = Arc::default();
            assert!(
                capture(&scene) != capture(&without_logo),
                "missing logo in {ext} capture"
            );
            let header = parse(r#"(title_block (title "Test"))"#).unwrap();
            doc.put_sections("Page settings", &[header]).unwrap();
            let changed = doc.scene().unwrap();
            assert!(Arc::ptr_eq(&scene.logos[0].image, &changed.logos[0].image));
            doc.undo().unwrap();
            assert!(capture(&scene) == capture(&doc.scene().unwrap()));
        }
    }

    #[test]
    fn expanded_revision_fits_inside_the_frame() {
        let layout = Layout {
            template: Some(Template::new(
                parse(r#"(kicad_wks (tbtext "Rev: %R" (pos 24 6)))"#).unwrap(),
            )),
            ..Layout::default()
        };
        let mut scene = Scene::default();
        let settings = PageSettings {
            rev: ">>REVISION<<".into(),
            ..PageSettings::default()
        };
        layout.draw(&mut scene, &settings, true);
        let Shape::Text([x, _], text, height, _) = &scene.worksheet[0].shape else {
            panic!()
        };
        assert_eq!(text, "Rev: >>REVISION<<");
        let half = text_width(text) * height / 2.;
        assert!((x - half - 263.).abs() < 1e-6);
        assert!(x + half <= 284.5 + 1e-6);
    }

    #[test]
    fn custom_artwork_rotates_and_blends_in_capture() {
        use image::ImageEncoder;
        let mut data = vec![];
        image::codecs::png::PngEncoder::new(&mut data)
            .write_image(
                &[255, 0, 0, 255, 0, 255, 0, 0],
                2,
                1,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
        let template = parse(&format!(
            r#"(kicad_wks
            (bitmap (pos 10 10 ltcorner) (data "{encoded}"))
            (polygon (pos 20 20 ltcorner) (rotate 90) (pts (xy 0 0) (xy 5 0) (xy 0 5))))"#
        ))
        .unwrap();
        let layout = Layout {
            template: Some(Template::new(template)),
            ..Layout::default()
        };
        let mut scene = Scene::default();
        layout.draw(&mut scene, &PageSettings::default(), true);
        assert_eq!(scene.logos.len(), 1);
        assert!(
            matches!(&scene.worksheet[0].shape,Shape::Polygon(points,_) if points[1]==[30.,25.])
        );
        let png = crate::canvas::capture_png(&scene, ([20., 20.], 100.), 40, 20).unwrap();
        let pixels = image::load_from_memory(&png).unwrap().into_rgb8();
        assert_eq!(pixels.get_pixel(16, 10).0, [255, 0, 0]);
        assert_eq!(pixels.get_pixel(24, 10).0, [16, 22, 30]);
    }

    #[test]
    #[ignore = "KB_TEST_WKS path and KB_TEST_PNG output"]
    fn worksheet_logo_capture() {
        let src = std::fs::read_to_string(std::env::var_os("KB_TEST_WKS").unwrap()).unwrap();
        let layout = Layout {
            template: Some(Template::new(parse(&src).unwrap())),
            ..Layout::default()
        };
        let mut scene = Scene::default();
        layout.draw(&mut scene, &PageSettings::default(), true);
        assert!(!scene.logos.is_empty());
        let png = crate::canvas::capture_png(&scene, ([232., 180.], 12.), 1440, 540).unwrap();
        std::fs::write(std::env::var_os("KB_TEST_PNG").unwrap(), png).unwrap();
    }

    #[test]
    fn title_only_update_keeps_document_items_and_changes_paper() {
        let mut scene = Scene::default();
        let mut settings = PageSettings::default();
        let layout = Layout::default();
        layout.draw(&mut scene, &settings, true);
        assert_eq!(scene.bounds(), [0., 0., 297., 210.]);
        let mut next = Scene::default();
        settings.portrait = true;
        settings.title = "Ω • Power".into();
        layout.draw(&mut next, &settings, true);
        scene.refresh_from(next);
        assert!(scene.items().is_empty());
        assert_eq!(scene.bounds(), [0., 0., 210., 297.]);
        assert!(
            scene
                .worksheet
                .iter()
                .any(|i| matches!(&i.shape, Shape::Text(_,s,_,_) if s.contains("Ω • Power")))
        );
    }
    #[test]
    fn custom_sheet_repeats_and_anchors_do_not_change_board_fit() {
        let layout = Layout {
            template: Some(Template::new(
                parse(
                    r#"(kicad_wks
                (line (start 1 2 ltcorner) (end 1 0 ltcorner) (repeat 50) (incrx 50))
                (tbtext "${TITLE} %R" (pos 10 5) (justify center)))"#,
                )
                .unwrap(),
            )),
            ..Layout::default()
        };
        let mut scene = Scene::default();
        let before = scene.bounds();
        let settings = PageSettings {
            title: "Power".into(),
            rev: "A".into(),
            ..PageSettings::default()
        };
        layout.draw(&mut scene, &settings, false);
        assert_eq!(scene.bounds(), before);
        assert_eq!(scene.worksheet.len(), 7);
        assert!(
            matches!(&scene.worksheet[6].shape, Shape::Text([277.,195.],s,_,_) if s=="Power A")
        );
    }
}
