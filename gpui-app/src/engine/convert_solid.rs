//! What letters, barcodes and ellipses cover, and the outline around anything with a gap
//! (`convert_tool.cpp`, `PCB_TEXT::TransformTextToPolySet`, `PCB_BARCODE::GetBoundingHull`).
use super::super::statistics::{Contour, corner, covers_within, eighths, ended, joined, sides, turned, way};
use super::super::zone_shapes::{Area, combine, covered, place};
use super::super::*;
use super::{Made, made_of, mm_of, nm, width};
use crate::canvas::Shape;
use crate::editors::{corners::Oval, sexpr::Sexpr};
use i_overlay::core::overlay_rule::OverlayRule;

/// How far straight pieces may be off what is round, in mm, as a board has it at first.
const ERROR: f64 = 0.005;
/// What the scene has in place of letters that are cut out of their plate.
const CUT: u32 = 0x10161eff;

pub(super) fn is_text(n: &Sexpr) -> bool {
    matches!(n.key(), "gr_text" | "fp_text" | "property")
}
/// An outline in whole nanometres.
pub(super) fn whole(c: &Contour) -> Vec<XY> {
    c.iter().map(|p| nm(place(*p))).collect()
}
/// An ellipse, or a part of one with both its ends, as straight pieces, in nm. Halved until each is near enough.
pub(super) fn flattened(o: &Oval) -> Vec<XY> {
    let at = |t: f64| nm(o.at(t));
    let (from, to) = match o.part {
        None => (0., 360.),
        Some([a, b]) if (b - a).abs() >= 360. => (a, a + 360.),
        Some([a, b]) => (a, if b < a { b + 360. } else { b }),
    };
    let mut out = vec![at(from)];
    let mut left = vec![(from, at(from), to, at(to), 20)];
    while let Some((a, p, b, q, deep)) = left.pop() {
        let m = (a + b) / 2.;
        let c = at(m);
        let off = (c[0] - (p[0] + q[0]) / 2.).hypot(c[1] - (p[1] + q[1]) / 2.);
        if deep == 0 || off <= ERROR * 1e6 {
            out.push(q);
        } else {
            left.extend([(m, c, b, q, deep - 1), (a, p, m, c, deep - 1)]);
        }
    }
    out.dedup();
    out
}
/// How many corners a whole circle gets.
fn sides_of(r: f64) -> f64 {
    eighths(sides(r, ERROR).max(8.))
}
/// Wider by `gap` with round corners, or narrower when it is less than nothing.
fn grown(areas: Vec<Area>, gap: f64) -> Vec<Area> {
    let r = gap.abs();
    if r < 1e-6 {
        return areas;
    }
    let n = sides_of(r);
    // The round ends lie outside of real ones, so that no gap is too small.
    let r = r / (std::f64::consts::PI / n).cos();
    let edges = areas.iter().flatten().flat_map(|c| (0..c.len()).map(|i| ended(place(c[i]), place(c[(i + 1) % c.len()]), r, n, false)));
    let rim = joined(edges.collect());
    combine(&areas, &rim, if gap > 0. { OverlayRule::Union } else { OverlayRule::Difference })
}
/// The box around these from a view turned by `angle`: left, top, right, bottom.
fn extent<'a>(contours: impl Iterator<Item = &'a Contour>, angle: f64) -> [f64; 4] {
    let back = way(-angle);
    contours.flatten().map(|p| turned(place(*p), back)).fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, [x, y]| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)])
}
fn boxed([l, t, r, b]: [f64; 4], angle: f64) -> Area {
    vec![[[l, t], [r, t], [r, b], [l, b]].map(|p| corner(turned(p, way(angle)))).to_vec()]
}
/// One box around the code and one around the words below it.
fn code_boxes(n: &Sexpr, mut areas: Vec<Area>) -> Vec<Area> {
    let angle = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
    let (Some(at), Some(size)) = (n.xy("at"), n.xy("size")) else { return areas };
    if areas.is_empty() {
        return areas;
    }
    if n.get("knockout").is_some_and(|k| k.arg(0) != "no") {
        let plate = boxed(extent(areas.iter().flatten(), angle), angle);
        areas = combine(&[plate], &areas, OverlayRule::Difference);
    }
    let [x, y] = turned(at, way(-angle));
    let below = y + size[1] / 2.;
    let mut out = vec![boxed([x - size[0] / 2., y - size[1] / 2., x + size[0] / 2., below], angle)];
    let words: Vec<&Contour> = areas.iter().filter_map(|a| a.first()).filter(|c| extent([*c].into_iter(), angle)[1] > below).collect();
    if !words.is_empty() {
        out.push(boxed(extent(words.into_iter(), angle), angle));
    }
    out
}

/// All of these shapes as areas with their holes, those said to be cut out taken away.
pub(crate) fn covered_by<'a>(shapes: impl Iterator<Item = (&'a Shape, bool)>) -> Vec<Area> {
    let (mut on, mut cut) = (vec![], vec![]);
    for (shape, out) in shapes {
        if out { &mut cut } else { &mut on }.extend(covers_within(shape, 0., ERROR));
    }
    let on = joined(on);
    if cut.is_empty() { on } else { combine(&on, &joined(cut), OverlayRule::Difference) }
}
/// What lies around all of these, with this gap in mm.
pub(super) fn hull(items: &[&Sexpr], solid: &dyn Fn(usize) -> R<Vec<Area>>, gap: f64) -> R<Vec<Area>> {
    if !gap.is_finite() || gap.abs() > 1000. {
        return Err("The gap is at most 1000 mm".into());
    }
    let mut all: Vec<Area> = vec![];
    for (i, n) in items.iter().enumerate() {
        all.extend(match n.key() {
            "zone" => covered(n)?,
            // The scene has a curve in fewer pieces.
            "gr_curve" => {
                let (Some(Made::Open(sides)), Some(w)) = (made_of(n)?, width(n)) else { continue };
                joined(sides.iter().map(|s| ended(mm_of(s.a), mm_of(s.b), w / 2., sides_of(w / 2.), true)).collect())
            }
            "barcode" => code_boxes(n, solid(i)?),
            k if k.starts_with("gr_") || matches!(k, "segment" | "arc" | "via" | "pad") || is_text(n) => solid(i)?,
            _ => vec![],
        });
    }
    Ok(grown(combine(&all, &[], OverlayRule::Subject), gap))
}

impl Doc {
    /// All that is drawn of one item as areas with their holes, with the width of its lines.
    pub(super) fn solid(&self, id: u64) -> R<Vec<Area>> {
        let scene = self.scene.as_ref().ok_or("No Blood scene available")?;
        Ok(covered_by(scene.items().iter().filter(|i| i.id == id).map(|i| (&i.shape, i.color == CUT))))
    }
}
