//! SVG, as usvg reads it: every shape a path, in pixels of a 96th of an inch.
use super::*;
use usvg::tiny_skia_path::{PathSegment, Point};

const PIXEL: f64 = 25.4 / 96.;

/// A path's parts, and whether each is closed.
type Parts = Vec<(Vec<Bit>, bool)>;

fn parts(path: &usvg::Path) -> Parts {
    let t = path.abs_transform();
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

pub(super) fn read(bytes: &[u8]) -> R<Drawing> {
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).map_err(|e| format!("This SVG cannot be read: {e}"))?;
    let mut out = Drawing { sized: true, ..Drawing::default() };
    group(tree.root(), &mut out);
    // Without fonts the texts are not in the tree at all.
    let words = std::str::from_utf8(bytes).ok().and_then(|t| usvg::roxmltree::Document::parse(t).ok().map(|d| {
        d.descendants().filter(|n| n.has_tag_name(("http://www.w3.org/2000/svg", "text")) && n.descendants().any(|c| c.text().is_some_and(|t| !t.trim().is_empty()))).count()
    }));
    if let Some(n) = words.filter(|n| *n > 0) {
        out.left_out.insert("texts".into(), n);
    }
    Ok(out)
}

fn group(g: &usvg::Group, out: &mut Drawing) {
    for node in g.children() {
        match node {
            usvg::Node::Group(g) => group(g, out),
            usvg::Node::Path(p) => if p.is_visible() { draw(p, out) },
            usvg::Node::Image(_) => *out.left_out.entry("pictures".into()).or_default() += 1,
            usvg::Node::Text(_) => {}
        }
    }
}

fn draw(path: &usvg::Path, out: &mut Drawing) {
    // Black is what a file has that says nothing, so it gets the colour of the editor.
    let colour = |p: &usvg::Paint| match p {
        usvg::Paint::Color(c) if [c.red, c.green, c.blue] != [0; 3] => Some([c.red, c.green, c.blue]),
        _ => None,
    };
    let t = path.abs_transform();
    let grown = (t.sx as f64 * t.sy as f64 - t.kx as f64 * t.ky as f64).abs().sqrt();
    let stroke = path.stroke().filter(|s| s.opacity().get() > 0.);
    let fill = path.fill().filter(|f| f.opacity().get() > 0.);
    let width = stroke.map_or(0., |s| s.width().get() as f64 * grown * PIXEL);
    let line_colour = stroke.and_then(|s| colour(s.paint()));
    let mut put = |shape, filled, width| {
        let fill_colour = fill.filter(|_| filled).and_then(|f| colour(f.paint()));
        out.pieces.push(Piece { shape, width: Some(width), filled, layer: String::new(), line_colour, fill_colour });
    };
    let parts = parts(path);
    if let Some(fill) = fill {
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
        match circle(&bits).filter(|_| closed) {
            Some((c, r)) => put(Shape::Circle(c, r), false, width),
            None => bits.into_iter().for_each(|b| put(Shape::Bit(b), false, width)),
        }
    }
}
