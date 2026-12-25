//! SVG, as usvg reads it: every shape a path, in pixels of a 96th of an inch.
use super::*;
use usvg::tiny_skia_path::{PathSegment, Point, Transform};
use std::sync::{Arc, OnceLock};

const PIXEL: f64 = 25.4 / 96.;

/// A path's parts, and whether each is closed.
type Parts = Vec<(Vec<Bit>, bool)>;

fn parts(path: &usvg::Path, t: Transform) -> Parts {
    let mm = |p: Point| {
        let (x, y) = (p.x as f64, p.y as f64);
        [(x * t.sx as f64 + y * t.kx as f64 + t.tx as f64) * PIXEL, (x * t.ky as f64 + y * t.sy as f64 + t.ty as f64) * PIXEL]
    };
    let (mut out, mut now, mut from, mut at): (Parts, Vec<Bit>, XY, XY) = Default::default();
    let mut end = |now: &mut Vec<Bit>, closed| if !now.is_empty() { out.push((std::mem::take(now), closed)) };
    for s in path.data().segments() {
        match s {
            PathSegment::MoveTo(p) => {
                end(&mut now, false);
                (from, at) = (mm(p), mm(p));
            }
            PathSegment::LineTo(p) => {
                now.push(Bit::Line(at, mm(p)));
                at = mm(p);
            }
            PathSegment::QuadTo(c, p) => {
                let (c, p) = (mm(c), mm(p));
                now.push(Bit::Curve([at, mix(at, c, 2. / 3.), mix(p, c, 2. / 3.), p]));
                at = p;
            }
            PathSegment::CubicTo(c, d, p) => {
                now.push(Bit::Curve([at, mm(c), mm(d), mm(p)]));
                at = mm(p);
            }
            PathSegment::Close => {
                if at != from {
                    now.push(Bit::Line(at, from));
                }
                end(&mut now, true);
                at = from;
            }
        }
    }
    end(&mut now, false);
    // A path can come back to its start without saying that it closes.
    out.iter_mut().filter(|(b, _)| b[0].ends()[0] == b[b.len() - 1].ends()[1]).for_each(|p| p.1 = true);
    out
}

/// usvg draws an ellipse as four quarters, each split into equal cubic arcs.
/// Opposite endpoints give two conjugate radii even after a skew or reflection.
/// Verify the handles too, since many other closed paths have the same anchors.
fn ellipse(bits: &[Bit]) -> Option<Shape> {
    let ring = match bits {
        [curves @ .., Bit::Line(..)] => curves,
        _ => bits,
    };
    let n = ring.len();
    if n < 4 || n % 4 != 0 {
        return None;
    }
    let at = |i: usize| ring[i].ends()[0];
    let center = mix(at(0), at(n / 2), 0.5);
    let radius = |i| [at(i)[0] - center[0], at(i)[1] - center[1]];
    let (u, v) = (radius(0), radius(n / 4));
    // The eigenvalues of [u v] [u v]ᵀ are the squared principal radii.
    let xx = u[0] * u[0] + v[0] * v[0];
    let yy = u[1] * u[1] + v[1] * v[1];
    let twice_xy = 2. * (u[0] * u[1] + v[0] * v[1]);
    let long = ((xx + yy + (xx - yy).hypot(twice_xy)) * 0.5).sqrt();
    let short = (u[0] * v[1] - u[1] * v[0]).abs() / long;
    if !short.is_finite() || short < 1e-6 {
        return None;
    }
    let step = std::f64::consts::TAU / n as f64;
    let arm = 4. / 3. * (step / 4.).tan();
    let sample = |i: usize, h: f64| {
        let (s, c) = (i as f64 * step).sin_cos();
        [0, 1].map(|k| center[k] + (c - h * s) * u[k] + (s + h * c) * v[k])
    };
    let tolerance = (long * 1e-5 + 1e-6).min(short * 0.001);
    for (i, b) in ring.iter().enumerate() {
        let Bit::Curve(points) = b else { return None };
        let expected = [sample(i, 0.), sample(i, arm), sample(i + 1, -arm), sample(i + 1, 0.)];
        if points.iter().zip(expected).any(|(&p, q)| far(p, q) > tolerance) {
            return None;
        }
    }
    if long - short <= tolerance {
        return Some(Shape::Circle(center, (long + short) / 2.));
    }
    let turn = (0.5 * twice_xy.atan2(xx - yy).to_degrees()).rem_euclid(180.);
    Some(Shape::Ellipse(Oval { center, long, short, turn, part: None }))
}

/// A circle that was written as four or more curves.
fn circle(ring: &[Bit]) -> Option<(XY, f64)> {
    let mut points = vec![];
    for b in ring {
        let Bit::Curve([a, b, c, d]) = *b else { return None };
        points.push(a);
        points.push(mix(mix(mix(a, b, 0.5), mix(b, c, 0.5), 0.5), mix(mix(b, c, 0.5), mix(c, d, 0.5), 0.5), 0.5));
    }
    if ring.len() < 4 {
        return None;
    }
    let n = points.len() as f64;
    let sum = points.iter().fold([0.; 2], |s, p| [s[0] + p[0], s[1] + p[1]]);
    let c = [sum[0] / n, sum[1] / n];
    let r = points.iter().map(|p| far(*p, c)).sum::<f64>() / n;
    points.iter().all(|p| (far(*p, c) - r).abs() < r * 5e-4 + 1e-5).then_some((c, r))
}

// Discover fonts once, on the first text span. SVGs made of paths and
// the editor startup path do not need to scan the system font directories.
fn fonts() -> &'static Arc<usvg::fontdb::Database> {
    use usvg::fontdb::{Database, Family, Query};
    static FONTS: OnceLock<Arc<Database>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        // fontdb's default generic family names may not be installed. usvg
        // also uses the serif family when the SVG asks for a missing font.
        let choose = |generic, names: &[&str]| {
            let query = |family| db.query(&Query { families: &[family], ..Default::default() });
            if query(generic).is_some() { return None; }
            names.iter().find(|name| query(Family::Name(name)).is_some()).map(|name| name.to_string())
        };
        let serif = choose(Family::Serif, &["Noto Serif", "DejaVu Serif", "Liberation Serif", "Times", "Arial", "Noto Sans"]);
        let sans = choose(Family::SansSerif, &["Noto Sans", "DejaVu Sans", "Liberation Sans", "Helvetica", "Arial"]);
        let mono = choose(Family::Monospace, &["DejaVu Sans Mono", "Liberation Mono", "Menlo", "Consolas"]);
        if let Some(name) = serif { db.set_serif_family(name); }
        if let Some(name) = sans { db.set_sans_serif_family(name); }
        if let Some(name) = mono { db.set_monospace_family(name); }
        Arc::new(db)
    })
}

/// The fonts of this computer, each once.
pub(in super::super) fn font_names() -> Vec<String> {
    let names: std::collections::BTreeSet<String> = fonts().faces().filter_map(|f| Some(f.families.first()?.0.clone())).filter(|n| !n.starts_with('.')).collect();
    names.into_iter().collect()
}

pub(super) fn read(bytes: &[u8]) -> R<Drawing> {
    let select = usvg::FontResolver::default_font_selector();
    let missing = std::sync::atomic::AtomicBool::new(false);
    let mut options = usvg::Options::default();
    options.font_resolver.select_font = Box::new(|font, db| {
        if db.is_empty() { *db = Arc::clone(fonts()); }
        let found = select(font, db);
        if found.is_none() { missing.store(true, std::sync::atomic::Ordering::Relaxed); }
        found
    });
    let tree = usvg::Tree::from_data(bytes, &options).map_err(|e| format!("This SVG cannot be read: {e}"))?;
    let mut out = Drawing { sized: true, ..Drawing::default() };
    group(tree.root(), Transform::identity(), &mut out);
    if missing.load(std::sync::atomic::Ordering::Relaxed) {
        out.left_out.insert("text without a usable font".into(), 1);
    }
    Ok(out)
}

// usvg flattens text to paths in the local space of the text node. Walk
// relative transforms for both kinds of paths so ancestors apply exactly once.
fn group(g: &usvg::Group, parent: Transform, out: &mut Drawing) {
    // KiCad puts invisible searchable text beside its stroked lettering.
    if g.opacity().get() == 0. { return; }
    let transform = parent.pre_concat(g.transform());
    for node in g.children() {
        match node {
            usvg::Node::Group(g) => group(g, transform, out),
            usvg::Node::Path(p) => if p.is_visible() { draw(p, transform, out) },
            usvg::Node::Image(_) => *out.left_out.entry("pictures".into()).or_default() += 1,
            usvg::Node::Text(text) => group(text.flattened(), transform, out),
        }
    }
}

fn draw(path: &usvg::Path, t: Transform, out: &mut Drawing) {
    // Black is what a file has that says nothing, so it gets the colour of the editor.
    let colour = |p: &usvg::Paint| match p {
        usvg::Paint::Color(c) if [c.red, c.green, c.blue] != [0; 3] => Some([c.red, c.green, c.blue]),
        _ => None,
    };
    let grown = (t.sx as f64 * t.sy as f64 - t.kx as f64 * t.ky as f64).abs().sqrt();
    let stroke = path.stroke().filter(|s| s.opacity().get() > 0.);
    let fill = path.fill().filter(|f| f.opacity().get() > 0.);
    let width = stroke.map_or(0., |s| s.width().get() as f64 * grown * PIXEL);
    let line_colour = stroke.and_then(|s| colour(s.paint()));
    let mut put = |shape, filled, width| {
        let fill_colour = fill.filter(|_| filled).and_then(|f| colour(f.paint()));
        out.pieces.push(Piece { shape, width: Some(width), filled, layer: String::new(), line_colour, fill_colour });
    };
    let parts = parts(path, t);
    if let Some(fill) = fill {
        if let [(ring, true)] = &parts[..] && let Some(shape) = ellipse(ring) {
            return put(shape, true, width);
        }
        if let [(ring, _)] = &parts[..] && let Some((c, r)) = circle(ring) {
            return put(Shape::Circle(c, r), true, width);
        }
        // KiCad's areas are closed, so an open line round one is a line of its own.
        let whole = parts.iter().all(|p| p.1);
        let rings = parts.iter().map(|p| p.0.clone()).collect();
        put(Shape::Area(rings, fill.rule() == usvg::FillRule::EvenOdd), true, if whole { width } else { 0. });
        if whole {
            return;
        }
    }
    if stroke.is_none() {
        return;
    }
    for (bits, closed) in parts {
        if closed && let Some(shape) = ellipse(&bits) {
            put(shape, false, width);
            continue;
        }
        match circle(&bits).filter(|_| closed) {
            Some((c, r)) => put(Shape::Circle(c, r), false, width),
            None if closed => put(Shape::Outline(bits), false, width),
            None => bits.into_iter().for_each(|b| put(Shape::Bit(b), false, width)),
        }
    }
}
