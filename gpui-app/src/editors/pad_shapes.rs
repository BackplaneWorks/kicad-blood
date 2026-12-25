//! Pads with a shape of their own, as KiCad makes them (`PAD_TOOL::explodePad`, `PAD::Recombine`):
//! a pad comes apart into drawings on its copper layer, and drawings that lie on a pad become part of it.
use super::{
    footprint_editor::{is_filled, pad_copper},
    library::{Pen, spin, stroke_width, transform, uuid},
    sexpr::{Sexpr, atom, list, num, quote},
};
use crate::{canvas::{Shape, XY}, engine::statistics::overlap};

/// How far a line may be from the rounding it stands for, in mm.
const ROUGH: f64 = 0.005;

/// What tells this pad from the others while items come and go.
pub fn identity(pad: &Sexpr) -> Option<String> {
    pad.get("uuid").or_else(|| pad.get("tstamp")).map(|u| u.arg(0)).filter(|u| !u.is_empty())
}
/// The layer that its shape is drawn on: copper, or for an opening in paste or mask that one, where
/// KiCad takes copper too.
pub fn layer(pad: &Sexpr) -> &'static str {
    let on = |names: &[&str]| pad.get("layers").is_some_and(|l| l.items()[1..].iter().any(|l| names.contains(&l.text().as_str())));
    if on(&["F.Cu", "*.Cu", "F&B.Cu"]) {
        return "F.Cu";
    }
    ["B.Cu", "F.Paste", "B.Paste", "F.Mask", "B.Mask"].into_iter().find(|l| on(&[l])).unwrap_or("F.Cu")
}
/// Where the shape of a pad has its middle, and how the pad is turned.
fn place(pad: &Sexpr) -> Option<(XY, f64)> {
    let at = pad.xy("at")?;
    let angle = pad.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
    let [x, y] = pad.get("drill").and_then(|d| d.xy("offset")).unwrap_or_default();
    Some((spin([at[0] + x, at[1] + y], at, angle), angle))
}
fn find<'a>(cell: &'a mut Sexpr, pad: &str) -> Result<&'a mut Sexpr, String> {
    cell.items_mut().iter_mut().find(|n| n.key() == "pad" && identity(n).as_deref() == Some(pad)).ok_or_else(|| "The pad is gone".into())
}
/// A rectangle at an angle is not one any more: its corners as a polygon.
pub(super) fn turned(n: &mut Sexpr, prefix: &str, angle: f64) {
    if n.key() != format!("{prefix}rect") || (angle / 90.).fract() == 0. {
        return;
    }
    let (Some([x, y]), Some([r, b])) = (n.xy("start"), n.xy("end")) else { return };
    let radius = n.get("radius").and_then(|r| r.num(0)).unwrap_or(0.);
    let (c, half) = ([(x + r) / 2., (y + b) / 2.], [(r - x).abs() / 2., (b - y).abs() / 2.]);
    let pts = corners(half, radius, [0.; 4]).into_iter().map(|p| list("xy", [c[0] + p[0], c[1] + p[1]].map(num)));
    let pts = list("pts", pts);
    let items = n.items_mut();
    items.retain(|i| !matches!(i.key(), "start" | "end" | "radius"));
    items[0] = atom(&format!("{prefix}poly"));
    items.insert(1, pts);
}
/// Around a rectangle about 0,0, from the top left: each corner cut by `cuts`, or else round.
fn corners([w, h]: XY, radius: f64, cuts: [f64; 4]) -> Vec<XY> {
    let radius = radius.min(w).min(h);
    let step = if radius > ROUGH { 2. * (1. - ROUGH / radius).acos() } else { 2. };
    let n = (std::f64::consts::FRAC_PI_2 / step).ceil().max(1.);
    let mut out = vec![];
    for (i, cut) in cuts.into_iter().enumerate() {
        // Clockwise as seen, the way in and out of each corner.
        let (sx, sy) = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)][i];
        let corner = |back: XY| [sx * (w - back[0]), sy * (h - back[1])];
        if cut > 0. {
            let ends = [corner([0., cut]), corner([cut, 0.])];
            out.extend(if i % 2 == 0 { ends } else { [ends[1], ends[0]] });
        } else if radius > 0. {
            out.extend((0..=n as usize).map(|k| {
                let t = std::f64::consts::FRAC_PI_2 * k as f64 / n;
                let t = if i % 2 == 0 { t } else { std::f64::consts::FRAC_PI_2 - t };
                corner([radius * (1. - t.cos()), radius * (1. - t.sin())])
            }));
        } else {
            out.push(corner([0.; 2]));
        }
    }
    out.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6);
    out
}
/// The outline of a pad that is neither round nor a rectangle, about the middle of its shape.
fn outline(pad: &Sexpr) -> Option<Vec<XY>> {
    let size = pad.xy("size")?;
    let [w, h] = size.map(|v| v / 2.);
    let least = size[0].min(size[1]);
    let ratio = |k: &str, d: f64| pad.get(k).and_then(|r| r.num(0)).unwrap_or(d) * least;
    Some(match pad.arg(2).as_str() {
        "oval" => corners([w, h], least / 2., [0.; 4]),
        "roundrect" => {
            let cut = |name: &str| pad.get("chamfer").is_some_and(|c| c.items()[1..].iter().any(|c| c.text() == name));
            let k = ratio("chamfer_ratio", 0.);
            corners([w, h], ratio("roundrect_rratio", 0.25), ["top_left", "top_right", "bottom_right", "bottom_left"].map(|n| if cut(n) { k } else { 0. }))
        }
        "trapezoid" => {
            let [dy, dx] = pad.xy("rect_delta").unwrap_or_default().map(|v| v / 2.);
            vec![[-w - dx, h + dy], [-w + dx, -h - dy], [w - dx, -h + dy], [w + dx, h - dy]]
        }
        _ => return None,
    })
}
fn off_side(p: XY, a: XY, b: XY) -> f64 {
    let (x, y) = (b[0] - a[0], b[1] - a[1]);
    let t = (((p[0] - a[0]) * x + (p[1] - a[1]) * y) / (x * x + y * y).max(1e-18)).clamp(0., 1.);
    (p[0] - a[0] - t * x).hypot(p[1] - a[1] - t * y)
}
/// Before `uuid` and what KiCad writes after the shapes of a pad.
fn insert(pad: &mut Sexpr, n: Sexpr) {
    let later = ["teardrops", "tenting", "covering", "plugging", "filling", "capping", "uuid", "tstamp"];
    let at = pad.items().iter().skip(3).position(|i| later.contains(&i.key())).map_or(pad.items().len(), |i| i + 3);
    pad.items_mut().insert(at, n);
}
/// A pad that can take shapes: one with none of them yet keeps its form as the anchor or as the first shape.
fn into_custom(pad: &mut Sexpr) -> Result<(), String> {
    let shape = pad.arg(2);
    if shape != "custom" {
        let mut first = None;
        let anchor = match shape.as_str() {
            "circle" | "rect" => shape.clone(),
            _ => {
                let v = outline(pad).ok_or_else(|| format!("A {shape} pad cannot take shapes"))?;
                let r = (0..v.len()).map(|i| off_side([0.; 2], v[i], v[(i + 1) % v.len()])).fold(f64::MAX, f64::min);
                pad.set(list("size", [2. * r; 2].map(num)));
                first = Some(list("gr_poly", [list("pts", v.into_iter().map(|p| list("xy", p.map(num)))), list("width", [num(0.)]), list("fill", [atom("yes")])]));
                "circle".into()
            }
        };
        pad.items_mut()[3] = atom("custom");
        pad.items_mut().retain(|n| !matches!(n.key(), "roundrect_rratio" | "chamfer_ratio" | "chamfer" | "rect_delta" | "options" | "primitives"));
        insert(pad, list("options", [list("clearance", [atom("outline")]), list("anchor", [atom(&anchor)])]));
        insert(pad, list("primitives", first));
    } else if pad.get("primitives").is_none() {
        insert(pad, list("primitives", []));
    }
    Ok(())
}
/// A shape of a pad as a drawing of the footprint.
fn drawing(mut g: Sexpr, (at, angle): (XY, f64), layer: &str) -> Sexpr {
    turned(&mut g, "gr_", angle);
    transform(&mut g, &|p| spin([at[0] + p[0], at[1] + p[1]], at, angle), 0.);
    let width = stroke_width(&g).unwrap_or(0.);
    let key = g.key().replacen("gr_", "fp_", 1);
    let closed = matches!(key.as_str(), "fp_poly" | "fp_rect" | "fp_circle");
    let filled = is_filled(&g);
    let items = g.items_mut();
    items[0] = atom(&key);
    items.retain(|n| !matches!(n.key(), "width" | "stroke" | "fill" | "layer" | "uuid" | "tstamp"));
    items.push(list("stroke", [list("width", [num(width)]), list("type", [atom("solid")])]));
    items.extend(closed.then(|| list("fill", [atom(if filled { "yes" } else { "no" })])));
    items.extend([list("layer", [quote(layer)]), list("uuid", [uuid()])]);
    g
}
/// A drawing as a shape of the pad. KiCad has no ellipses there: a whole one becomes a polygon.
fn primitive(n: &Sexpr, (at, angle): (XY, f64)) -> Option<Sexpr> {
    let mut g = n.clone();
    let filled = is_filled(&g);
    let width = stroke_width(&g).unwrap_or(0.);
    if g.key() == "fp_ellipse" {
        let mut line = crate::engine::ellipses::read(&g)?.line();
        line.pop();
        g = list("fp_poly", [list("pts", line.into_iter().map(|p| list("xy", p.map(num))))]);
    }
    let key = g.key().to_owned();
    if !matches!(key.as_str(), "fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly" | "fp_curve") {
        return None;
    }
    turned(&mut g, "fp_", angle);
    transform(&mut g, &|p| { let p = spin(p, at, -angle); [p[0] - at[0], p[1] - at[1]] }, 0.);
    let key = g.key().replacen("fp_", "gr_", 1);
    let items = g.items_mut();
    items[0] = atom(&key);
    items.retain(|n| matches!(n.key(), "" | "pts" | "start" | "mid" | "end" | "center" | "radius" | "angle") || matches!(n, Sexpr::Atom(_)));
    items.push(list("width", [num(width)]));
    if matches!(key.as_str(), "gr_poly" | "gr_rect" | "gr_circle") {
        items.push(list("fill", [atom(if filled { "yes" } else { "no" })]));
    }
    Some(g)
}
fn ground(n: &Sexpr) -> Vec<Shape> {
    let mut pen = Pen { items: vec![], y: 1. };
    pen.graphic(1, n, 1, is_filled(n).then_some(1), stroke_width(n).unwrap_or(0.));
    pen.items.into_iter().map(|i| i.shape).collect()
}

/// A pad taken apart: its identity, and that of the drawings its shapes became.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Apart {
    pub pad: String,
    pub own: Vec<String>,
}

/// The shapes of a pad become drawings, to be changed like any others.
/// What only says where its number or its thermal spokes go stays with it.
pub fn take_apart(cell: &mut Sexpr, at: usize) -> Result<Apart, String> {
    let pad = cell.items_mut().get_mut(at).filter(|n| n.key() == "pad").ok_or("Select a pad first")?;
    if pad.get("padstack").is_some() {
        return Err("This pad has a shape for each layer, which cannot be taken apart here".into());
    }
    if identity(pad).is_none() {
        pad.items_mut().push(list("uuid", [uuid()]));
    }
    let pad_id = identity(pad).unwrap_or_default();
    let (Some(place), layer) = (place(pad), layer(pad)) else { return Err("This pad has no place".into()) };
    let mut made = vec![];
    if let Some(all) = pad.get_mut("primitives") {
        let (stay, go): (Vec<_>, Vec<_>) = std::mem::replace(all, list("primitives", [])).items()[1..].iter().cloned().partition(|g| matches!(g.key(), "gr_bbox" | "gr_vector"));
        all.items_mut().extend(stay);
        made.extend(go.into_iter().filter(|g| g.key().starts_with("gr_")).map(|g| drawing(g, place, layer)));
    }
    // Only its anchor is left, which needs no shapes.
    if pad.arg(2) == "custom" && pad.get("primitives").is_none_or(|p| p.items().len() == 1) {
        let anchor = pad.at(&["options", "anchor"]).map_or("circle".into(), |a| a.arg(0));
        pad.items_mut()[3] = atom(&anchor);
        pad.items_mut().retain(|n| !matches!(n.key(), "options" | "primitives"));
    }
    // KiCad writes drawings before pads.
    let first = cell.items().iter().position(|n| n.key() == "pad").unwrap_or(at);
    let own = made.iter().filter_map(identity).collect();
    cell.items_mut().splice(first..first, made);
    Ok(Apart { pad: pad_id, own })
}

/// Drawings on the pad's layer that lie on it, or on one that does, become its shapes. Gives how many.
/// Those that came from it need only touch: many library pads are made of shapes side by side, which
/// KiCad leaves behind.
pub fn put_together(cell: &mut Sexpr, Apart { pad: name, own }: &Apart) -> Result<usize, String> {
    let pad = find(cell, name)?;
    let Some(place) = place(pad) else { return Err("This pad has no place".into()) };
    let layer = layer(pad);
    let mut reached = pad_copper(pad);
    let mut left: Vec<(usize, Sexpr, Vec<Shape>)> = cell.items().iter().enumerate()
        .filter(|(_, n)| n.key().starts_with("fp_") && n.get("layer").is_some_and(|l| l.arg(0) == layer))
        .filter_map(|(i, n)| Some((i, primitive(n, place)?, ground(n)))).collect();
    let (mut shapes, mut gone) = (vec![], vec![]);
    let mut from = 0;
    while from < reached.len() {
        let next = reached.len();
        let mut rest = vec![];
        for (i, shape, on) in left {
            let more = if identity(&cell.items()[i]).is_some_and(|u| own.contains(&u)) { 0.001 } else { 0. };
            if overlap(&reached[from..next], &on, more) {
                gone.push(i);
                shapes.push((i, shape));
                reached.extend(on);
            } else {
                rest.push((i, shape, on));
            }
        }
        (left, from) = (rest, next);
    }
    if shapes.is_empty() {
        return Ok(0);
    }
    // In the order they are drawn in.
    shapes.sort_by_key(|s| s.0);
    let pad = find(cell, name)?;
    into_custom(pad)?;
    let count = shapes.len();
    if let Some(all) = pad.get_mut("primitives") {
        all.items_mut().extend(shapes.into_iter().map(|s| s.1));
    }
    let went: Vec<String> = gone.iter().filter_map(|i| identity(&cell.items()[*i])).collect();
    gone.sort_unstable();
    for i in gone.into_iter().rev() {
        cell.items_mut().remove(i);
    }
    leave_groups(cell, went);
    Ok(count)
}

/// Takes these out of their groups. A group that is left with nothing goes too, and out of its own.
pub(super) fn leave_groups(cell: &mut Sexpr, mut went: Vec<String>) {
    while !went.is_empty() {
        let mut empty = vec![];
        cell.items_mut().retain_mut(|group| {
            let Some(m) = Some(&mut *group).filter(|n| n.key() == "group").and_then(|g| g.get_mut("members")) else { return true };
            let before = m.items().len();
            m.items_mut().retain(|m| !went.contains(&m.text()));
            let left = m.items().len();
            if left > 1 || left == before {
                return true;
            }
            empty.extend(group.get("id").map(|i| i.arg(0)).or_else(|| identity(group)));
            false
        });
        went = empty;
    }
}
/// Takes these out by their places, and out of their groups.
pub(super) fn take_out(cell: &mut Sexpr, gone: &[usize]) {
    let went: Vec<String> = gone.iter().filter_map(|i| identity(cell.items().get(*i)?)).collect();
    let mut at = 0;
    cell.items_mut().retain(|_| {
        at += 1;
        !gone.contains(&(at - 1))
    });
    leave_groups(cell, went);
}

/// These cannot go, so that they are hidden.
const FIXED: [&str; 4] = ["Reference", "Value", "Datasheet", "Description"];
/// New drawings, where a footprint has its own.
pub(crate) fn put_in(cell: &mut Sexpr, made: Vec<Sexpr>) {
    super::footprint_editor::insert(cell, made);
}
/// Older files have the reference and the value as texts.
fn fixed(n: &Sexpr) -> bool {
    match n.key() {
        "property" => FIXED.contains(&n.arg(0).as_str()),
        "fp_text" => matches!(n.arg(0).as_str(), "reference" | "value"),
        _ => false,
    }
}
/// The originals go, but for the fields that every footprint has.
pub(crate) fn remove(cell: &mut Sexpr, used: &[usize]) {
    let (stay, go): (Vec<usize>, Vec<usize>) = used.iter().partition(|i| cell.items().get(**i).is_some_and(fixed));
    for i in stay {
        if let Some(n) = cell.items_mut().get_mut(i) {
            // After its kind, its name and its words, which may read the same.
            let mut place = 0;
            n.items_mut().retain(|c| {
                place += 1;
                place <= 3 || c.key() != "hide" && !matches!(c, Sexpr::Atom(a) if a == "hide")
            });
            let at = n.items().iter().position(|c| matches!(c.key(), "uuid" | "tstamp" | "effects")).unwrap_or(n.items().len());
            n.items_mut().insert(at, list("hide", [atom("yes")]));
        }
    }
    take_out(cell, &go);
}

/// The pad numbers of a net tie group, where a backslash takes the next letter as it is.
fn tied(group: &str) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut letters = group.chars();
    while let Some(c) = letters.next() {
        match c {
            ',' => all.push(String::new()),
            c => {
                let c = if c == '\\' { letters.next() } else { Some(c) };
                if let Some(last) = all.last_mut() {
                    last.extend(c);
                }
            }
        }
    }
    all.into_iter().map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).collect()
}
/// Drawings that lie on a pad become part of it, for every pad but those of a net tie and those with
/// a shape for each layer. Gives how many drawings went into how many pads.
pub fn merge_all(cell: &mut Sexpr) -> Result<[usize; 2], String> {
    let ties: Vec<String> = cell.get("net_tie_pad_groups").map(|g| g.items()[1..].iter().flat_map(|g| tied(&g.text())).collect()).unwrap_or_default();
    let mut pads = vec![];
    for pad in cell.items_mut().iter_mut().filter(|n| n.key() == "pad" && n.get("padstack").is_none()) {
        if ties.contains(&pad.arg(0)) {
            continue;
        }
        if identity(pad).is_none() {
            pad.items_mut().push(list("uuid", [uuid()]));
        }
        pads.extend(identity(pad));
    }
    let mut done = [0; 2];
    for pad in pads {
        let n = put_together(cell, &Apart { pad, own: vec![] })?;
        done[0] += n;
        done[1] += usize::from(n > 0);
    }
    Ok(done)
}

#[cfg(test)]
#[path = "pad_shapes_tests.rs"]
mod tests;
