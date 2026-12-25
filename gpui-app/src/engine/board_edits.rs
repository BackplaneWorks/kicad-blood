//! Edits that rewrite whole items: flip, duplicate, drag, zones, graphics, text and properties.
//! Each becomes one Blood transaction, so one undo. The rules follow KiCad's `Flip` methods.
use super::*;
use super::sheet_drag::Swing;
use crate::editors::rotation::Twist;
use crate::editors::text_style;
use crate::editors::{
    library::uuid,
    sexpr::{Sexpr, atom, list, num, quote},
    tools::{Graphic, Mirror, ZoneSpec, elbow45, elbow90},
};
use std::collections::{BTreeMap, HashSet};

/// The items an edit writes and the ones it removes.
#[derive(Default)]
pub(super) struct Batch {
    pub put: Vec<Sexpr>,
    pub gone: Vec<Raw>,
    /// Which of `put` the person should end up holding; all of them when empty.
    pub made: Vec<usize>,
    /// Sheets only: what is written may need junctions, or leave some without a purpose.
    pub join: bool,
    /// Boards only: new pieces by their UUID, and the item that each was a part of. They go into its group.
    pub born: Vec<(String, u64)>,
    /// Boards only: `made` is turned about this point once it is written.
    pub turn: Option<(XY, f64)>,
    /// Sheets only: those of `put` that edits right after this one turn, and where they come to be then.
    pub swing: Option<(Swing, Vec<usize>)>,
}

/// An item's UUID, which KiCad 6 and 7 call `tstamp`, and a group's `id`.
pub(super) fn identity(n: &Sexpr) -> Option<&Sexpr> {
    if n.key() == "rule_area" { return n.at(&["polyline", "uuid"]); }
    n.get("uuid").or_else(|| n.get("tstamp")).or_else(|| n.get("id").filter(|_| matches!(n.key(), "group" | "generated")))
}

/// An item of an older board with all of its identities under their name of today.
pub(super) fn by_uuid(n: &mut Sexpr) {
    let group = matches!(n.key(), "group" | "generated") && n.get("uuid").is_none();
    let Sexpr::List(children) = n else { return };
    for c in children {
        if c.key() == "tstamp" || group && c.key() == "id" {
            *c = list("uuid", [quote(&c.arg(0))]);
        } else {
            by_uuid(c);
        }
    }
}

fn same(a: XY, b: XY) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < 2e-6
}

/// The key of a point in a list, for items that are not footprints.
const POINTS: [&str; 6] = ["at", "start", "mid", "end", "center", "xy"];

/// Apply `f` to every point of an item. Offsets inside a zone's layer properties are not points.
fn map_points(n: &mut Sexpr, f: &dyn Fn(XY) -> XY) {
    let Sexpr::List(items) = n else { return };
    for c in items.iter_mut() {
        // A tuning pattern has its points as `(end (xy 1 2))`.
        if POINTS.contains(&c.key()) && let (Some(x), Some(y)) = (c.num(0), c.num(1)) {
            let p = f([x, y]);
            let v = c.items_mut();
            v[1] = num(p[0]);
            v[2] = num(p[1]);
        } else if !matches!(c.key(), "hatch_position" | "effects" | "stroke" | "render_cache") {
            map_points(c, f);
        }
    }
}

/// Transform every `(xy x y)` point inside a `(render_cache ...)` block in board coordinates.
fn map_render_cache(rc: &mut Sexpr, f: &dyn Fn(XY) -> XY) {
    let Sexpr::List(items) = rc else { return };
    for c in items.iter_mut() {
        if c.key() == "xy" {
            if let (Some(x), Some(y)) = (c.num(0), c.num(1)) {
                let p = f([x, y]);
                let v = c.items_mut();
                v[1] = num(p[0]);
                v[2] = num(p[1]);
            }
        } else {
            map_render_cache(c, f);
        }
    }
}

/// Update the cached draw rotation angle stored at `(render_cache "<text>" <angle> ...)`.
fn update_render_cache_angle(rc: &mut Sexpr, f: impl Fn(f64) -> f64) {
    if rc.items().len() > 2 && rc.num(1).is_some() {
        let a = turned(f(rc.num(1).unwrap_or(0.)));
        rc.items_mut()[2] = a;
    }
}

/// Whether KiCad would auto-flip a footprint text by 180° to keep it upright at `angle`.
fn keeps_upright_flip(n: &Sexpr, angle: f64) -> bool {
    if text_style::is_free(n) {
        return false;
    }
    let mut a = angle.rem_euclid(360.);
    if a > 180. {
        a -= 360.;
    }
    !(a > -90. && a <= 90.)
}

/// `PCB_TEXT::KeepUpright`, which `FOOTPRINT::Rotate` ends with: a text that would stand on its
/// head is turned half round and aligned the other way, so that it stays where it is.
pub(super) fn settle_texts(fp: &mut Sexpr) {
    for c in fp.items_mut().iter_mut().filter(|c| matches!(c.key(), "property" | "fp_text")) {
        let angle = c.get("at").and_then(|a| a.num(2)).unwrap_or(0.).rem_euclid(360.);
        if text_style::is_free(c) || angle < 180. {
            continue;
        }
        map_angle(c, |_| angle - 180.);
        if let Some(j) = c.get_mut("effects").and_then(|e| e.get_mut("justify")) {
            for word in j.items_mut().iter_mut().skip(1) {
                let other = match word.text().as_str() {
                    "left" => "right",
                    "right" => "left",
                    "top" => "bottom",
                    "bottom" => "top",
                    _ => continue,
                };
                *word = atom(other);
            }
        }
        c.items_mut().retain(|c| c.key() != "render_cache");
    }
}

/// Rotate a board-space point CCW by `deg` degrees around `origin` (KiCad Y-down coordinates).
pub(super) fn rotate_ccw(origin: XY, deg: f64) -> impl Fn(XY) -> XY {
    let (s, c) = deg.to_radians().sin_cos();
    move |p: XY| {
        let [dx, dy] = [p[0] - origin[0], p[1] - origin[1]];
        [origin[0] + dx * c + dy * s, origin[1] - dx * s + dy * c]
    }
}

pub(super) fn move_to(n: &mut Sexpr, f: &dyn Fn(XY) -> XY) {
    if n.key() == "footprint" {
        for c in n.items_mut() {
            match c.key() {
                "at" => {
                    if let (Some(x), Some(y)) = (c.num(0), c.num(1)) {
                        let p = f([x, y]);
                        c.items_mut()[1] = num(p[0]);
                        c.items_mut()[2] = num(p[1]);
                    }
                }
                "transform" => {
                    if let Some(p) = c.xy("translate") {
                        c.set(list("translate", f(p).map(num)));
                    }
                }
                // Both use GetPosition() in board coordinates, even inside a footprint.
                "barcode" | "image" => map_points(c, f),
                // KiCad writes a dimension's points and text in board coordinates too.
                "dimension" => move_to(c, f),
                "property" | "fp_text" | "fp_text_box" => {
                    if let Some(rc) = c.get_mut("render_cache") {
                        map_render_cache(rc, f);
                    }
                }
                _ => {}
            }
        }
        return;
    }
    if let Some(rc) = n.get_mut("render_cache") {
        map_render_cache(rc, f);
    }
    if let Some(t) = n.get_mut("gr_text") {
        if let Some(rc) = t.get_mut("render_cache") {
            map_render_cache(rc, f);
        }
    }
    map_points(n, f);
}
pub(super) fn shift(n: &mut Sexpr, [dx, dy]: XY) {
    move_to(n, &|p| [p[0] + dx, p[1] + dy]);
}

/// An angle as KiCad writes a text's or a pad's, from 0 up to a full turn.
fn turned(a: f64) -> Sexpr {
    // Tidy the noise of subtracting floats first.
    num(((a * 1e6).round() / 1e6).rem_euclid(360.))
}
/// A footprint's own angle, which it writes from -180 to 180.
fn half_turned(a: f64) -> Sexpr {
    let a = ((a * 1e6).round() / 1e6).rem_euclid(360.);
    num(if a > 180. { a - 360. } else { a })
}
fn set_angle(at: &mut Sexpr, a: Sexpr) {
    let v = at.items_mut();
    v.truncate(3);
    v.push(a);
}
fn map_angle(n: &mut Sexpr, f: impl Fn(f64) -> f64) {
    if let Some(at) = n.get_mut("at") {
        let a = turned(f(at.num(2).unwrap_or(0.)));
        set_angle(at, a);
    }
}

/// Turn a text that lies on the board about a point, against the clock.
pub(super) fn turn_text(n: &mut Sexpr, center: XY, by: f64) -> R<()> {
    units(by)?;
    move_to(n, &rotate_ccw(center, by));
    map_angle(n, |a| a + by);
    if let Some(rc) = n.get_mut("render_cache") {
        update_render_cache_angle(rc, |a| a + by);
    }
    Ok(())
}
impl Doc {
    /// Texts of footprints on the other side. As in KiCad they are mirrored in the footprint, which may be turned.
    fn flipped_pieces(&self, pieces: &[u64], center: XY, down: bool, copper: usize) -> R<Vec<Sexpr>> {
        let mut out: Vec<Sexpr> = vec![];
        for id in pieces {
            let owner = self.expression(self.get(self.owner(*id)?)?)?;
            let at = out.iter().position(|n| identity(n).map(Sexpr::compact) == identity(&owner).map(Sexpr::compact)).unwrap_or_else(|| {
                out.push(owner);
                out.len() - 1
            });
            let place = pads::Place::of(&out[at])?;
            let turn = place.turn;
            self.change_piece(&mut out[at], *id, &mut |n| {
                let c = pads::Place::into(&place, center);
                let over = |p: XY| {
                    let q = pads::Place::into(&place, p);
                    place.out(if down { [q[0], 2. * c[1] - q[1]] } else { [2. * c[0] - q[0], q[1]] })
                };
                move_to(n, &over);
                let by = 2. * turn + if down { 180. } else { 0. };
                map_angle(n, |a| by - a);
                if let Some(rc) = n.get_mut("render_cache") {
                    update_render_cache_angle(rc, |a| by - a);
                }
                flip_layers(n, copper);
                flip_text(n);
                Ok(())
            })?;
        }
        Ok(out)
    }
}

/// The layer on the other side. Inner copper mirrors within the stack.
pub(super) fn other_side(name: &str, copper: usize) -> String {
    if let Some(rest) = name.strip_prefix("F.") {
        return format!("B.{rest}");
    }
    if let Some(rest) = name.strip_prefix("B.") {
        return format!("F.{rest}");
    }
    let inner = name.strip_prefix("In").and_then(|n| n.strip_suffix(".Cu")).and_then(|n| n.parse::<usize>().ok());
    match inner {
        Some(n) if copper >= 4 && n >= 1 && n + 2 <= copper => format!("In{}.Cu", copper - 1 - n),
        _ => name.to_string(),
    }
}
fn two_sided(name: &str) -> bool {
    name.starts_with("F.") || name.starts_with("B.")
}
/// Where a layer comes in KiCad's own order, for the pair a via spans.
pub(super) fn depth(name: &str) -> usize {
    match name {
        "F.Cu" => 0,
        "B.Cu" => usize::MAX,
        _ => name.trim_start_matches("In").trim_end_matches(".Cu").parse().unwrap_or(1),
    }
}
pub(super) fn flip_layers(n: &mut Sexpr, copper: usize) {
    // A backdrill keeps its order: its first layer tells the side it is drilled from.
    let via = n.key() == "via";
    let stacked = matches!(n.key(), "via" | "pad") && n.get("padstack").is_some();
    let Sexpr::List(items) = n else { return };
    for c in items.iter_mut() {
        match c.key() {
            "layer" | "layers" => {
                for l in c.items_mut().iter_mut().skip(1) {
                    if let Sexpr::Atom(a) = l {
                        // `knockout` sits here too, unquoted.
                        if a.starts_with('"') {
                            let name = l.text();
                            *l = quote(&other_side(&name, copper));
                        }
                    }
                }
                if via && c.items().len() == 3 && depth(&c.arg(0)) > depth(&c.arg(1)) {
                    c.items_mut().swap(1, 2);
                }
            }
            "tenting" | "covering" | "plugging" => {
                for side in c.items_mut().iter_mut().skip(1) {
                    let to = match side {
                        Sexpr::Atom(a) => match a.as_str() {
                            "front" => atom("back"),
                            "back" => atom("front"),
                            _ => continue,
                        },
                        Sexpr::List(v) => {
                            v[0] = match v[0].text().as_str() {
                                "front" => atom("back"),
                                "back" => atom("front"),
                                _ => continue,
                            };
                            continue;
                        }
                    };
                    *side = to;
                }
                c.items_mut()[1..].sort_by_key(|s| s.key() == "back" || s.text() == "back");
            }
            "front_post_machining" => c.items_mut()[0] = atom("back_post_machining"),
            "back_post_machining" => c.items_mut()[0] = atom("front_post_machining"),
            _ => flip_layers(c, copper),
        }
    }
    let ends = ["front_post_machining", "back_post_machining"].map(|k| items.iter().position(|c| c.key() == k));
    if let [Some(front), Some(back)] = ends {
        if front > back {
            items.swap(front, back);
        }
    }
    if stacked {
        padstack::turn_over(n);
    }
}
/// Text is read from the side it is on, so moving it over mirrors it.
pub(super) fn flip_text(n: &mut Sexpr) {
    if !n.get("layer").is_some_and(|l| two_sided(&l.arg(0))) {
        return;
    }
    let Some(effects) = n.get_mut("effects") else { return };
    match effects.get_mut("justify") {
        Some(j) => {
            let was = j.items().len();
            j.items_mut().retain(|w| w.text() != "mirror");
            if j.items().len() == was {
                j.items_mut().push(atom("mirror"));
            }
            if j.items().len() == 1 {
                effects.items_mut().retain(|c| c.key() != "justify");
            }
        }
        None => {
            // Before `hide`, after the font, as KiCad writes it.
            let at = effects.items().iter().position(|c| c.key() == "font").map_or(1, |i| i + 1);
            effects.items_mut().insert(at, list("justify", [atom("mirror")]));
        }
    }
}
fn swap_ends(n: &mut Sexpr) {
    if let (Some(a), Some(b)) = (n.xy("start"), n.xy("end")) {
        n.set(list("start", b.map(num)));
        n.set(list("end", a.map(num)));
    }
}
/// A pad keeps its copper but is seen from below: everything in its own frame mirrors in y.
pub(super) fn flip_pad(pad: &mut Sexpr) {
    let up = |p: XY| [p[0], -p[1]];
    let mut stack = vec![pad];
    while let Some(n) = stack.pop() {
        for c in n.items_mut().iter_mut().filter(|c| !c.items().is_empty()) {
            match c.key() {
                "offset" | "rect_delta" | "trapezoid_delta" => {
                    if let (Some(x), Some(y)) = (c.num(0), c.num(1)) {
                        c.items_mut()[1] = num(x);
                        c.items_mut()[2] = num(-y);
                    }
                }
                "chamfer" => {
                    let on: HashSet<String> = c.items()[1..].iter().map(Sexpr::text).collect();
                    let v = c.items_mut();
                    v.truncate(1);
                    for (corner, from) in [
                        ("top_left", "bottom_left"),
                        ("top_right", "bottom_right"),
                        ("bottom_left", "top_left"),
                        ("bottom_right", "top_right"),
                    ] {
                        if on.contains(from) {
                            v.push(atom(corner));
                        }
                    }
                }
                "primitives" => {
                    for shape in c.items_mut().iter_mut().filter(|c| !c.items().is_empty()) {
                        map_points(shape, &up);
                        if shape.key() == "gr_arc" {
                            swap_ends(shape);
                        }
                    }
                }
                "drill" | "padstack" | "layer" => stack.push(c),
                _ => {}
            }
        }
    }
}

/// `FOOTPRINT::Flip` left to right: its frame mirrors top to bottom, then it turns half round.
pub(super) fn flip_footprint(fp: &mut Sexpr, x: f64, copper: usize) -> R<()> {
    move_to(fp, &|p| [2. * x - p[0], p[1]]);
    let half = |a: f64| 180. - a;
    if let Some(t) = fp.get_mut("transform") {
        let angle = t.get("rotate").and_then(|r| r.num(0)).unwrap_or(0.);
        t.set(list("rotate", [half_turned(half(angle))]));
    } else {
        map_angle(fp, half);
    }
    flip_layers(fp, copper);
    let up = |p: XY| [p[0], -p[1]];
    for c in fp.items_mut().iter_mut().filter(|c| !c.items().is_empty()) {
        match c.key().to_string().as_str() {
            "pad" => {
                if let Some(at) = c.get_mut("at") {
                    let (px, py) = (at.num(0).unwrap_or(0.), at.num(1).unwrap_or(0.));
                    let a = half(at.num(2).unwrap_or(0.));
                    let mut v = vec![num(px), num(-py)];
                    let a = turned(a);
                    if a.text() != "0" {
                        v.push(a);
                    }
                    *at = list("at", v);
                }
                flip_pad(c);
            }
            "property" | "fp_text" => {
                map_points(c, &up);
                map_angle(c, |a| -a);
                flip_text(c);
                let new_angle = c.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
                if keeps_upright_flip(c, new_angle) {
                    c.items_mut().retain(|c| c.key() != "render_cache");
                } else if let Some(rc) = c.get_mut("render_cache") {
                    update_render_cache_angle(rc, |a| -a);
                }
            }
            "fp_text_box" => {
                map_points(c, &up);
                let mut new_angle = 0.;
                if let Some(a) = c.get_mut("angle") {
                    new_angle = -a.num(0).unwrap_or(0.);
                    let v = turned(new_angle);
                    a.items_mut()[1] = v;
                }
                flip_text(c);
                if keeps_upright_flip(c, new_angle) {
                    c.items_mut().retain(|c| c.key() != "render_cache");
                } else if let Some(rc) = c.get_mut("render_cache") {
                    update_render_cache_angle(rc, |a| -a);
                }
            }
            "barcode" => plates::flip(c),
            // Moved already. Its text goes round with the footprint. KiCad 17.4 turns the height of a horizontal
            // or vertical one the other way, which leaves its line on the wrong side of what it measures.
            "dimension" => flip_dimension(c, half),
            // FOOTPRINT::Flip mirrors drawings top-to-bottom and then turns the
            // footprint 180 degrees. move_to already reflected the board centre.
            "image" => pictures::flip_in_footprint(c)?,
            "fp_ellipse" | "fp_ellipse_arc" => {
                map_points(c, &up);
                ellipses::mirror(c, Mirror::Vertical);
            }
            "table" => {
                map_points(c, &up);
                plates::flip_footprint_table(c);
            }
            "zone" => {
                map_points(c, &up);
                flip_hatch(c, 0.);
            }
            "fp_arc" => {
                map_points(c, &up);
                swap_ends(c);
            }
            k if k.starts_with("fp_") || k == "point" => map_points(c, &up),
            _ => {}
        }
    }
    settle_texts(fp);
    Ok(())
}
/// Hatching mirrors about an axis at `axis` degrees.
fn flip_hatch(zone: &mut Sexpr, axis: f64) {
    let Some(fill) = zone.get_mut("fill") else { return };
    let turn = |n: &mut Sexpr| {
        let a = num((2. * axis - n.num(0).unwrap_or(0.)).rem_euclid(180.));
        n.items_mut()[1] = a;
    };
    if let Some(h) = fill.get_mut("hatch_orientation") {
        turn(h);
    }
    if let Some(o) = fill.get_mut("thieving").and_then(|t| t.get_mut("orientation")) {
        turn(o);
    }
}
/// What is left to do for a dimension whose points are mirrored left to right already. `angle` is for its text.
fn flip_dimension(n: &mut Sexpr, angle: impl Fn(f64) -> f64) {
    let vertical = n.get("orientation").is_some_and(|o| o.num(0) == Some(1.));
    if n.get("type").is_some_and(|t| t.arg(0) == "aligned" || vertical) {
        if let Some(h) = n.get("height").and_then(|h| h.num(0)) {
            n.set(list("height", [num(-h)]));
        }
    }
    if let Some(t) = n.get_mut("gr_text") {
        map_angle(t, angle);
        flip_text(t);
        // KiCad draws the letters anew.
        t.items_mut().retain(|c| c.key() != "render_cache");
    }
    settle_text(n);
}
/// Any other board item, left to right about `x`.
fn flip_item(n: &mut Sexpr, x: f64, copper: usize) -> R<()> {
    let kind = n.key().to_string();
    if matches!(kind.as_str(), "group" | "generated") {
        return Err(format!("A {kind} cannot be flipped yet"));
    }
    move_to(n, &|p| [2. * x - p[0], p[1]]);
    flip_layers(n, copper);
    match kind.as_str() {
        "gr_text" => {
            map_angle(n, |a| -a);
            flip_text(n);
            if let Some(rc) = n.get_mut("render_cache") {
                update_render_cache_angle(rc, |a| -a);
            }
        }
        "gr_text_box" | "table" | "barcode" => plates::flip(n),
        "drill_chart" | "stackup_table" => drill_charts::flip(n),
        "image" => pictures::mirror(n, Mirror::Horizontal)?,
        "gr_ellipse" | "gr_ellipse_arc" => ellipses::mirror(n, Mirror::Horizontal),
        "gr_arc" => swap_ends(n),
        "zone" => flip_hatch(n, 90.),
        "dimension" => flip_dimension(n, |a| -a),
        _ => {}
    }
    Ok(())
}
/// A schematic item mirrored on itself about `at`.
fn mirror_symbolic(n: &mut Sexpr, at: XY, how: Mirror) -> R<()> {
    let flip = |c: XY| move |p: XY| match how {
        Mirror::Horizontal => [2. * c[0] - p[0], p[1]],
        Mirror::Vertical => [p[0], 2. * c[1] - p[1]],
    };
    match n.key().to_string().as_str() {
        "symbol" => {
            n.xy("at").ok_or("Missing symbol position")?;
            // The fields are mirrored with it, and KiCad then no longer calls them its own.
            move_to(n, &flip(at));
            n.items_mut().retain(|c| c.key() != "fields_autoplaced");
            // Reversed twice about different axes is half a turn.
            let (this, other) = if how == Mirror::Horizontal { ("y", "x") } else { ("x", "y") };
            match n.get("mirror").map(|m| m.arg(0)) {
                Some(m) if m == this => n.items_mut().retain(|c| c.key() != "mirror"),
                Some(m) if m == other => {
                    n.items_mut().retain(|c| c.key() != "mirror");
                    map_angle(n, |a| a + 180.);
                }
                _ => {
                    let i = n.items().iter().position(|c| c.key() == "at").map_or(1, |i| i + 1);
                    n.items_mut().insert(i, list("mirror", [atom(this)]));
                }
            }
        }
        "wire" | "bus" | "bus_entry" | "junction" | "no_connect" | "polyline" | "rule_area" | "circle" | "rectangle" | "bezier" => {
            map_points(n, &flip(at));
            if n.key() == "bus_entry" {
                let size = n.xy("size").ok_or("Missing bus entry size")?;
                let [w, h] = if how == Mirror::Horizontal { [-size[0], size[1]] } else { [size[0], -size[1]] };
                n.set(list("size", [num(w), num(h)]));
            }
        }
        "arc" => {
            map_points(n, &flip(at));
            swap_ends(n);
        }
        "ellipse" | "ellipse_arc" => {
            map_points(n, &flip(at));
            ellipses::mirror(n, how);
        }
        // The box goes over; its text stays readable and keeps to the other side.
        "text_box" => {
            let (a, z) = (n.xy("at").ok_or("Missing position")?, n.xy("size").ok_or("Missing size")?);
            let p = flip(at)(a);
            let corner = if how == Mirror::Horizontal { [p[0] - z[0], p[1]] } else { [p[0], p[1] - z[1]] };
            let turn = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
            n.set(list("at", [num(corner[0]), num(corner[1]), num(turn)]));
            if (turn.rem_euclid(180.) == 0.) == (how == Mirror::Horizontal)
                && let Some(j) = n.get_mut("effects").and_then(|e| e.get_mut("justify"))
            {
                for c in j.items_mut().iter_mut().skip(1) {
                    match c.text().as_str() {
                        "left" => *c = atom("right"),
                        "right" => *c = atom("left"),
                        _ => {}
                    }
                }
            }
        }
        // KiCad leaves tables as they are.
        "table" => {}
        "label" | "global_label" | "hierarchical_label" | "text" | "netclass_flag" | "directive_label" | "sheet" => {
            if !autoplace::labels::mirror(n, at, how) {
                return Err("Missing position".into());
            }
        }
        "image" => {
            move_to(n, &flip(at));
            pictures::mirror(n, how)?;
        }
        k => return Err(format!("A {k} cannot be mirrored yet")),
    }
    Ok(())
}

fn stroke(width: f64) -> Sexpr {
    list("stroke", [list("width", [num(width)]), list("type", [atom("default")])])
}
pub(super) fn fresh() -> Sexpr {
    list("uuid", [uuid()])
}
fn point(key: &str, p: XY) -> R<Sexpr> {
    for x in p {
        units(x)?;
    }
    Ok(list(key, p.map(num)))
}
pub(super) fn points(v: &[XY]) -> R<Sexpr> {
    Ok(list("pts", v.iter().map(|&p| point("xy", p)).collect::<R<Vec<_>>>()?))
}
fn graphic(layer: &str, width: f64, shape: &Graphic) -> R<Sexpr> {
    let (key, mut body) = match shape {
        Graphic::Line(a, b) => ("gr_line", vec![point("start", *a)?, point("end", *b)?]),
        Graphic::Rect(a, b) => ("gr_rect", vec![point("start", *a)?, point("end", *b)?]),
        Graphic::Circle(c, r) => ("gr_circle", vec![point("center", *c)?, point("end", [c[0] + r, c[1]])?]),
        Graphic::Arc(a, m, b) => ("gr_arc", vec![point("start", *a)?, point("mid", *m)?, point("end", *b)?]),
        Graphic::Ellipse(o) => {
            point("center", o.center)?;
            (if o.part.is_some() { "gr_ellipse_arc" } else { "gr_ellipse" }, ellipses::nodes(o))
        }
        Graphic::Curve(v) => ("gr_curve", vec![points(v)?]),
        Graphic::Poly(v) | Graphic::FilledPoly(v) => ("gr_poly", vec![points(v)?]),
    };
    if !width.is_finite() || width < 0. {
        return Err("Invalid line width".into());
    }
    body.push(stroke(width));
    if !matches!(shape, Graphic::Line(..) | Graphic::Arc(..) | Graphic::Curve(..)) && !matches!(shape, Graphic::Ellipse(o) if o.part.is_some()) {
        body.push(list("fill", [atom(if matches!(shape, Graphic::FilledPoly(_)) { "yes" } else { "no" })]));
    }
    body.extend([list("layer", [quote(layer)]), fresh()]);
    Ok(list(key, body))
}
fn text(layer: &str, at: XY, text: &str, height: f64, pen: Option<f64>) -> R<Sexpr> {
    if !(height > 0. && height.is_finite()) {
        return Err("Invalid text height".into());
    }
    let pen = pen.unwrap_or(height * 0.15);
    if !(pen > 0. && pen.is_finite()) {
        return Err("Invalid text thickness".into());
    }
    let [x, y] = at;
    units(x)?;
    units(y)?;
    let mut effects = list(
        "effects",
        [list("font", [list("size", [num(height), num(height)]), list("thickness", [num(pen)])])],
    );
    if layer.starts_with("B.") {
        effects.items_mut().push(list("justify", [atom("mirror")]));
    }
    Ok(list(
        "gr_text",
        [quote(text), list("at", [num(x), num(y), num(0.)]), list("layer", [quote(layer)]), fresh(), effects],
    ))
}
/// Whether a zone is one of copper, and not of silkscreen or the like, or a rule area.
pub(super) fn is_poured(zone: &Sexpr) -> bool {
    zone.get("keepout").is_none() && zone.get("layer").or(zone.get("layers")).is_some_and(|l| l.items()[1..].iter().any(|l| l.text().ends_with(".Cu")))
}
/// What only copper has goes when a zone is on other layers.
pub(super) fn without_net(zone: &mut Sexpr) {
    if zone.get("keepout").is_none() && !is_poured(zone) {
        zone.items_mut().retain(|c| !matches!(c.key(), "net" | "net_name"));
    }
}
pub(super) fn zone(layer: &str, outline: &[XY], spec: &ZoneSpec) -> R<Sexpr> {
    if outline.len() < 3 {
        return Err("A zone needs three corners".into());
    }
    let copper = layer.ends_with(".Cu");
    if spec.keepout.is_none() && spec.layers.iter().any(|l| l.ends_with(".Cu") != copper) {
        return Err("A zone is on copper layers or on others, not on both".into());
    }
    let mut n = vec![];
    if !spec.net.is_empty() && spec.keepout.is_none() && copper {
        n.push(list("net", [quote(&spec.net)]));
    }
    let mut layers = vec![layer.to_string()];
    layers.extend(spec.layers.iter().filter(|l| *l != layer).cloned());
    n.push(list(if layers.len() > 1 { "layers" } else { "layer" }, layers.iter().map(|l| quote(l))));
    n.push(fresh());
    if !spec.name.is_empty() {
        n.push(list("name", [quote(&spec.name)]));
    }
    n.push(list("hatch", [atom(if spec.keepout.is_some() { "full" } else { "edge" }), num(0.5)]));
    if spec.priority > 0 {
        n.push(list("priority", [num(spec.priority.into())]));
    }
    let gap = list("clearance", [num(if spec.keepout.is_some() { 0. } else { spec.clearance })]);
    n.push(list("connect_pads", if spec.solid { vec![atom("yes"), gap] } else { vec![gap] }));
    n.push(list("min_thickness", [num(spec.min_thickness)]));
    if let Some(no) = &spec.keepout {
        let says = |key, no: bool| list(key, [atom(if no { "not_allowed" } else { "allowed" })]);
        n.push(list(
            "keepout",
            [
                says("tracks", no.tracks),
                says("vias", no.vias),
                says("pads", no.pads),
                says("copperpour", no.copper),
                says("footprints", no.footprints),
            ],
        ));
        n.push(list("placement", [list("enabled", [atom("no")]), list("sheetname", [quote("")])]));
    }
    n.push(list(
        "fill",
        [
            list("thermal_gap", [num(spec.thermal_gap)]),
            list("thermal_bridge_width", [num(spec.thermal_bridge)]),
            list("island_removal_mode", [num(0.)]),
        ],
    ));
    n.push(list("polygon", [points(outline)?]));
    Ok(list("zone", n))
}

/// A number the person typed, in mm unless it says otherwise.
pub fn length(value: &str) -> R<f64> {
    let v = value.trim();
    let (n, unit) = v.split_at(v.find(|c: char| c.is_ascii_alphabetic() || c == '"').unwrap_or(v.len()));
    let n: f64 = n.trim().parse().map_err(|_| format!("{value} is not a length"))?;
    let mm = match unit.trim() {
        "" | "mm" => n,
        "mil" | "mils" => n * 0.0254,
        "in" | "\"" => n * 25.4,
        "um" => n / 1e3,
        u => return Err(format!("{u} is not a unit of length")),
    };
    units(mm)?;
    Ok(mm)
}
pub(super) fn positive(value: &str) -> R<f64> {
    length(value).and_then(|v| if v > 0. { Ok(v) } else { Err("It must be more than zero".into()) })
}
/// The property that puts an item on a net the board may not have yet. "Net" takes only those it has, so that a
/// name mistyped in a script makes none.
pub const NEW_NET: &str = "New net";
pub(super) fn yes(value: &str) -> R<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "yes" | "true" | "1" | "on" => Ok(true),
        "no" | "false" | "0" | "off" => Ok(false),
        _ => Err(format!("{value} is neither yes nor no")),
    }
}

impl Doc {
    pub(super) fn copper(&self) -> usize {
        self.layers.iter().filter(|l| l.copper).count()
    }
    pub(super) fn has_net(&self, name: &str) -> bool {
        self.items.iter().any(|t| t.net_len > 0 && self.text_at(t.net_off, t.net_len) == Ok(name))
    }
    pub(super) fn known_layer(&self, name: &str) -> R<()> {
        self.layers.iter().any(|l| l.name == name).then_some(()).ok_or_else(|| format!("The board has no layer {name}"))
    }
    /// A name for a net that the board does not have yet, which it gets with the first item on it.
    pub(super) fn may_name_net(&self, name: &str) -> R<()> {
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err("A new net needs a name".into());
        }
        if !self.has_net(name) && self.file_version()? < super::fill::NAMED_NETS_SINCE {
            return Err("This board is in an older format. Save it once in KiCad 10 to add nets here".into());
        }
        Ok(())
    }
    /// Boards from before KiCad 10 number their nets; writing names into one would mix the two.
    pub(super) fn named_nets(&self) -> R<()> {
        let Some(t) = self.items.iter().find(|t| t.net_len > 0 && matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_ZONE))
        else {
            return Ok(());
        };
        match self.expression(*t)?.get("net").and_then(|n| n.items().get(1)) {
            Some(Sexpr::Atom(a)) if !a.starts_with('"') => {
                Err("This board is in an older format. Save it once in KiCad 10 to add nets here".into())
            }
            _ => Ok(()),
        }
    }

    /// The edits this module knows, or `None` for the others.
    pub(super) fn rewrite(&mut self, edit: &Edit) -> R<Option<Batch>> {
        let board = self.kind == KB_DOC_BOARD;
        let mut batch = Batch::default();
        let property_owner = |id, key: &str, value: &str| {
            if key == "Locked" && yes(value) == Ok(false) {
                self.inherited_lock(id).unwrap_or(id)
            } else { id }
        };
        match edit {
            Edit::Flip { ids, .. } if self.are_sheet_pins(ids) => batch.put = self.staged_pieces(ids, edit)?,
            Edit::Drag { ids, delta } if self.are_sheet_pins(ids) => batch = self.drag_on_sheet(ids, *delta)?,
            Edit::Flip { ids, center, mirror } => {
                let copper = self.copper();
                let (pieces, whole) = self.split_pieces(ids)?;
                let ids = &if board { self.drawn_items(&whole)? } else { whole };
                for t in if ids.is_empty() && !pieces.is_empty() { vec![] } else { self.owners(ids)? } {
                    let mut n = self.expression(t)?;
                    match (board, n.key() == "footprint") {
                        (true, true) => flip_footprint(&mut n, center[0], copper)?,
                        (true, false) => {
                            flip_item(&mut n, center[0], copper)?;
                            // Its text keeps the angle it gets from left to right, as in KiCad: half a turn back beforehand.
                            if *mirror == Mirror::Vertical && n.key() == "dimension" && let Some(t) = n.get_mut("gr_text") {
                                map_angle(t, |a| a + 180.);
                            }
                        }
                        _ => mirror_symbolic(&mut n, *center, *mirror)?,
                    }
                    batch.put.push(n);
                }
                if !board {
                    batch.put.extend(self.staged_pieces(&pieces, edit)?);
                }
                if board {
                    batch.made = (0..batch.put.len()).collect();
                    // From top to bottom is from left to right and half a turn.
                    let down = *mirror == Mirror::Vertical;
                    batch.turn = down.then_some((*center, 180.));
                    let over = |p: XY| if down { [p[0], 2. * center[1] - p[1]] } else { [2. * center[0] - p[0], p[1]] };
                    batch.put.extend(self.stacks_flipped(ids, &over, copper)?);
                    batch.put.extend(self.flipped_pieces(&pieces, *center, down, copper)?);
                }
            }
            Edit::Duplicate { ids, delta, numbers } => {
                let mut copies = HashMap::new();
                // Texts of footprints stay behind when there is something else to repeat, as in KiCad.
                let text = |id: &u64| board && pieces::is_piece(*id) && !pieces::is_pad(*id);
                let rest: Vec<u64> = ids.iter().copied().filter(|id| !text(id)).collect();
                let ids = if rest.is_empty() { ids } else { &rest };
                for t in self.owners(ids)? {
                    let mut n = self.expression(t)?;
                    if n.key() == "group" {
                        return Err("Duplicate the group's items, not the group".into());
                    }
                    shift(&mut n, *delta);
                    super::placement::renew(&mut n);
                    if board {
                        copies.extend(identity(&n).map(|u| ((t.uuid_hi, t.uuid_lo), u.arg(0))));
                        // The copy is no longer the part the schematic knows.
                        n.items_mut().retain(|c| !matches!(c.key(), "path" | "sheetname" | "sheetfile"));
                    } else if n.key() == "symbol" {
                        // The number of this copy of the sheet, which the field need not repeat.
                        match (numbers, self.reference(&n)) {
                            (Some(_), Some(name)) => super::clipboard::name(&mut n, &name),
                            (Some(_), None) => {}
                            (None, _) => super::placement::unnumber(&mut n),
                        }
                    }
                    batch.put.push(n);
                }
                if board {
                    batch.made = (0..batch.put.len()).collect();
                    batch.put.extend(self.stacks_copied(ids, &copies, &|p| [p[0] + delta[0], p[1] + delta[1]])?);
                }
                if let Some(numbers) = numbers.as_ref().filter(|_| !board) {
                    let sheet = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
                    self.renumber(&mut batch.put, numbers, &sheet)?;
                }
            }
            Edit::DragTurned { ids, delta, about, over, turn } => {
                if board {
                    return Err("Only what is on a sheet turns while it is dragged".into());
                }
                let (pieces, whole) = self.split_pieces(ids)?;
                if !whole.is_empty() {
                    self.owners(&whole)?;
                    let twist = Twist { over: *over, turn: *turn, ..Twist::new(*about) };
                    batch = self.drag_on_sheet(&whole, Swing { twist: Some(twist), delta: *delta })?;
                }
                for n in self.staged_pieces(&pieces, &Edit::Drag { ids: ids.clone(), delta: *delta })? {
                    batch.made.push(batch.put.len());
                    batch.put.push(n);
                }
            }
            Edit::Drag { ids, delta } => {
                let (pieces, whole) = self.split_pieces(ids)?;
                if !whole.is_empty() || pieces.is_empty() {
                    batch = match self.drag_block(&whole, *delta)? {
                        Some(block) => block,
                        None => self.drag(&whole, *delta)?,
                    };
                }
                for n in self.staged_pieces(&pieces, edit)? {
                    batch.made.push(batch.put.len());
                    batch.put.push(n);
                }
            }
            Edit::Zone { points, spec, .. } if self.kind == KB_DOC_SCHEMATIC && spec.keepout.is_some() => {
                batch.put.push(sheet_rule_area::make(points)?);
            }
            Edit::Zone { layer, points, spec } if board => {
                self.known_layer(layer)?;
                spec.layers.iter().try_for_each(|l| self.known_layer(l))?;
                batch.put.push(zone(layer, points, spec)?);
            }
            Edit::Graphic { layer, width, shape } if board => {
                self.known_layer(layer)?;
                batch.put.push(graphic(layer, *width, shape)?);
            }
            Edit::Dimension { layer, shape } if board => {
                self.known_layer(layer)?;
                if shape.flat() {
                    return Err("A dimension needs two different points".into());
                }
                for v in shape.grips().concat() {
                    units(v)?;
                }
                batch.put.push(shape.node(layer, fresh()));
            }
            Edit::Unfill { ids } if board => batch = self.unfill(ids)?,
            Edit::BreakTrack { id, at, grid } if board => batch = self.break_track(*id, *at, *grid)?,
            Edit::Sheet { at, size, name, file, pages } if !board => batch = self.draw_sheet(*at, *size, name, file, pages)?,
            Edit::SheetPin { at, name, shape } if !board => batch = self.sheet_pin(*at, name, shape)?,
            Edit::DropPins { id, names } if !board => {
                let mut n = self.expression(self.get(*id)?)?;
                let had = n.items().len();
                n.items_mut().retain(|c| c.key() != "pin" || !names.contains(&c.arg(0)));
                if n.items().len() == had {
                    return Err("The sheet has no such pin".into());
                }
                batch.put.push(n);
            }
            Edit::SheetPins { id, labels } if !board => batch = self.sheet_pins(*id, labels)?,
            Edit::Graphic { shape, width, .. } if !board => batch = self.sheet_shape(shape, *width)?,
            Edit::ChangeText { ids, to, grid } if !board => batch = self.change_texts(ids, *to, *grid)?,
            Edit::SwapLabels { rows } if !board => batch.put = self.swap_labels(rows)?,
            Edit::PutOn { spots, what } if !board => batch = self.put_on(spots, *what)?,
            Edit::SwapPlaces { ids } if !board => batch = self.swap_places(ids)?,
            Edit::Unfold { at, size, net, label, turn, points } if !board => {
                batch.put = vec![self.entry(*at, *size), self.new_label(crate::editors::tools::LabelKind::Local, net, *label, *turn, "")];
                batch.put.extend(super::placement::wire(points, false)?);
            }
            Edit::Autoplace { ids } if !board => batch = self.autoplace(ids)?,
            Edit::BreakWires { ids, at, to, more, slice } if !board => batch = self.break_wires(ids, *at, &[&[*to], &more[..]].concat(), *slice)?,
            Edit::CutCorners { ids, how } if board => batch = self.cut_corners(ids, *how)?.0,
            Edit::PutTogether { ids, how } if board => batch = self.put_together(ids, *how)?,
            Edit::Convert { ids, to, layer, keep, around } if board => batch = self.convert(ids, to, layer, *keep, *around)?,
            Edit::Mend { ids, how } if board => batch = self.mend(ids, *how)?.0,
            Edit::Outset { made, gone, .. } if board => batch = self.draw_outset(made, gone)?,
            Edit::Stack { stack, net, was, .. } if board => batch = self.put_stack(stack, net, was.as_deref())?,
            Edit::StackFrom { ids } if board => batch = self.stack_from(ids)?,
            Edit::MergeZones { ids } if board => batch = self.merge_zones(ids)?,
            Edit::CutZone { id, points } if board => batch = self.cut_zone(*id, points)?,
            Edit::CopyZone { id, delta, points, layer } if board => batch = self.copy_zone(*id, *delta, points.as_deref(), layer.as_deref())?,
            Edit::TidyDrawings { how, .. } if board => batch = self.tidy_drawings(*how)?,
            Edit::CleanUp { gone, grown } if board => batch = self.tidy_batch(gone, grown)?,
            Edit::Redraw { id, figure, also } if board => batch = self.redraw(*id, figure, also.as_ref())?,
            Edit::Redraw { id, figure, also } => batch = self.redraw_on_sheet(*id, figure, also.as_ref())?,
            Edit::Text { layer, at, text: words, height, pen } if board => {
                self.known_layer(layer)?;
                batch.put.push(text(layer, *at, words, *height, *pen)?);
            }
            Edit::Plate { layer, what, ends, text, height, pen, width, cells } if board => {
                self.known_layer(layer)?;
                batch.put.push(plates::make(layer, *what, *ends, text, *height, *pen, *width, *cells)?);
            }
            Edit::Plate { what, ends, text, height, width, cells, .. } if self.kind == KB_DOC_SCHEMATIC => {
                batch.put.push(plates::sheet_plate(*what, *ends, text, *height, *width, *cells)?);
            }
            Edit::Text { at, text: words, .. } => batch.put.push(list(
                "text",
                [
                    quote(words),
                    list("exclude_from_sim", [atom("no")]),
                    list("at", [num(at[0]), num(at[1]), num(0.)]),
                    list("effects", [list("font", [list("size", [num(1.27), num(1.27)])])]),
                    fresh(),
                ],
            )),
            Edit::SetProperty { id, key, value } if board && pieces::is_pad(*id) => {
                let (owner, at) = self.pad_place(*id)?;
                let mut n = self.expression(self.get(owner)?)?;
                self.set_pad_row(&mut n, at, key, value)?;
                batch.put.push(n);
            }
            Edit::SetProperty { id, key, value } if board && pieces::is_piece(*id) => {
                batch.put = self.with_pieces(&[*id], &mut |n| self.set_board_property(n, key, value))?;
            }
            Edit::SetProperty { id, key, value } if board => {
                let t = self.get(property_owner(*id, key, value))?;
                let mut n = self.expression(t)?;
                self.set_board_property(&mut n, key, value)?;
                batch.put.push(n);
            }
            Edit::SetProperties { changes } if board => {
                let mut place: HashMap<u64, usize> = HashMap::new();
                for (id, key, value) in changes {
                    let owner = if pieces::is_piece(*id) { self.owner(*id)? } else { property_owner(*id, key, value) };
                    let at = match place.get(&owner) {
                        Some(&at) => at,
                        None => {
                            batch.put.push(self.expression(self.get(owner)?)?);
                            *place.entry(owner).or_insert(batch.put.len() - 1)
                        }
                    };
                    if pieces::is_pad(*id) {
                        self.set_pad_row(&mut batch.put[at], self.pad_place(*id)?.1, key, value)?;
                    } else if pieces::is_piece(*id) {
                        self.change_piece(&mut batch.put[at], *id, &mut |n| self.set_board_property(n, key, value))?;
                    } else {
                        self.set_board_property(&mut batch.put[at], key, value)?;
                    }
                }
                if batch.put.is_empty() {
                    return Err("No items selected".into());
                }
            }
            Edit::SetProperty { id, key, value } => batch.put = self.set_on_sheet(&[(*id, key.clone(), value.clone())])?,
            Edit::SetProperties { changes } => batch.put = self.set_on_sheet(changes)?,
            _ => return Ok(None),
        }
        Ok(Some(batch))
    }
    /// The straight wires, buses and drawn lines of a sheet.
    pub(super) fn lines_of(&self, ids: &[u64]) -> R<Vec<(Sexpr, [XY; 2])>> {
        let one = |t| {
            let n = self.expression(t)?;
            let at: Vec<XY> = n.get("pts").into_iter().flat_map(|p| p.all("xy")).filter_map(|p| Some([p.num(0)?, p.num(1)?])).collect();
            match (n.key(), &at[..]) {
                ("wire" | "bus" | "polyline", &[a, b]) if a != b => Ok((n, [a, b])),
                _ => Err("Select only wires, buses or straight lines".into()),
            }
        };
        self.owners(ids)?.into_iter().map(one).collect()
    }
    fn break_wires(&self, ids: &[u64], at: XY, to: &[XY], slice: bool) -> R<Batch> {
        let labels = if slice { vec![] } else { self.labels_on(ids)? };
        let (nodes, lines): (Vec<_>, Vec<_>) = self.lines_of(ids)?.into_iter().unzip();
        let mut batch = Batch::default();
        for (line, (n, (whole, (place, parts)))) in nodes.into_iter().zip(lines.iter().zip(crate::editors::tools::parted(&lines, at, to, slice))).enumerate() {
            if same(place, whole[0]) || same(place, whole[1]) {
                return Err("Point at the wire between its ends".into());
            }
            if parts.iter().any(|p| same(p[0], p[1])) || slice && parts.windows(2).any(|w| same(w[0][1], w[1][0])) {
                return Err("Nothing would be left between the ends there".into());
            }
            for (i, ends) in parts.iter().enumerate() {
                let mut n = n.clone();
                if i > 0 {
                    n.set(fresh());
                }
                n.set(points(ends)?);
                batch.put.push(n);
            }
            let to: Vec<XY> = parts[1..].iter().map(|p| p[0]).collect();
            for (id, _, was) in labels.iter().filter(|l| l.1 == line) {
                let now = crate::editors::tools::label_after(*was, *whole, place, &to);
                if now != *was {
                    let mut n = self.expression(self.get(*id)?)?;
                    shift(&mut n, [now[0] - was[0], now[1] - was[1]]);
                    batch.put.push(n);
                }
            }
        }
        Ok(batch)
    }
    fn owners(&self, ids: &[u64]) -> R<Vec<Raw>> {
        if ids.is_empty() {
            return Err("No items selected".into());
        }
        ids.iter().map(|&id| self.get(id)).collect()
    }

    /// Commit a batch as one undoable step. Gives the ids of what it wrote.
    pub(super) fn commit_batch(&mut self, actor: &str, label: &str, mut batch: Batch) -> R<Vec<u64>> {
        if self.kind == KB_DOC_BOARD {
            self.settle_groups(&mut batch)?;
        }
        let mut keys = vec![];
        for n in &batch.put {
            let identity = identity(n);
            let key = uuid_words(&identity.ok_or("The item has no UUID")?.arg(0)).ok_or("Invalid item UUID")?;
            if keys.contains(&key) {
                return Err("Duplicate item UUID".into());
            }
            keys.push(key);
        }
        let schematic = self.kind == KB_DOC_SCHEMATIC;
        self.commit_keyed(actor, label, batch, keys, if schematic { sections::as_filed } else { sections::board_item })
    }
    pub(super) fn stage_node(&self, tx: u64, n: &Sexpr) -> R<()> {
        let (hi, lo) = uuid_words(&identity(n).ok_or("The item has no UUID")?.arg(0)).ok_or("Invalid item UUID")?;
        let text = sections::board_item(n);
        status("write", unsafe { api().kb_tx_put(self.h, tx, hi, lo, text.as_ptr(), text.len()) })
    }
    /// `keys` are the ids of what is put, in the same order.
    pub(super) fn commit_keyed(&mut self, actor: &str, label: &str, mut batch: Batch, keys: Vec<(u64, u64)>, text: fn(&Sexpr) -> String) -> R<Vec<u64>> {
        let a = api();
        if self.kind == KB_DOC_BOARD && batch.put.iter().any(|n| n.key() == "zone") {
            self.prepare_zones(&mut batch.put)?;
        }
        let (dots, spare) = if batch.join {
            self.joints(Doing::Write(&batch.put, &keys, batch.gone.iter().map(|t| (t.uuid_hi, t.uuid_lo)).collect(), batch.swing.as_ref()))?
        } else {
            Default::default()
        };
        let mut turns = vec![];
        if let Some((about, degrees)) = batch.turn {
            for &i in &batch.made {
                let n = &mut batch.put[i];
                // The marks of a map are at the holes, and the engine leaves a picture's own angle alone.
                if pictures::is(n) { pictures::turn(n, about, degrees)? } else if !drills::is_map(n) { turns.push((keys[i], units(degrees)?, units(about[0])?, units(about[1])?)) }
            }
        }
        let mut tx = 0;
        status("begin", unsafe {
            a.kb_tx_begin(self.h, actor.as_ptr(), actor.len(), label.as_ptr(), label.len(), &mut tx)
        })?;
        let staged = (|| {
            self.stage_joints(tx, &dots, &spare)?;
            for t in &batch.gone {
                status("delete", unsafe { a.kb_tx_delete(self.h, tx, t.uuid_hi, t.uuid_lo) })?;
            }
            for (n, &(hi, lo)) in batch.put.iter().zip(&keys) {
                let text = text(n);
                status("write", unsafe { a.kb_tx_put(self.h, tx, hi, lo, text.as_ptr(), text.len()) })?;
            }
            for ((hi, lo), by, x, y) in turns {
                status("turn", unsafe { a.kb_tx_rotate(self.h, tx, hi, lo, by, x, y) })?;
            }
            self.stage_drops(tx)?;
            status("commit", unsafe { a.kb_tx_commit(self.h, tx, &mut self.rev) })
        })();
        if let Err(e) = staged {
            // A refused commit leaves the transaction open; one that failed may already have closed it.
            unsafe { a.kb_tx_rollback(self.h, tx) };
            return Err(e);
        }
        batch.put.iter().for_each(|n| self.stacks.wrote(n));
        self.refresh()?;
        let made: Vec<_> = if batch.made.is_empty() {
            keys
        } else {
            batch.made.iter().map(|&i| keys[i]).collect()
        };
        Ok(made.iter().filter_map(|k| self.stable.get(k).copied()).collect())
    }

    /// Move items and keep what was joined to them joined. A stretched track or wire is bent so
    /// that it still runs at 45 or 90 degrees.
    fn drag(&mut self, ids: &[u64], delta: XY) -> R<Batch> {
        let board = self.kind == KB_DOC_BOARD;
        if self.kind == KB_DOC_SCHEMATIC {
            self.owners(ids)?;
            return self.drag_on_sheet(ids, delta);
        }
        let moved: HashSet<u64> = ids.iter().copied().collect();
        let mut batch = Batch::default();
        for t in self.owners(ids)? {
            let mut n = self.expression(t)?;
            shift(&mut n, delta);
            batch.made.push(batch.put.len());
            batch.put.push(n);
        }
        batch.put.extend(self.stacks_moved(ids, &|p| [p[0] + delta[0], p[1] + delta[1]])?);
        // Where something can be joined to what moves.
        let slack = 1000;
        let boxes: Vec<_> = self
            .items
            .iter()
            .zip(&self.ids)
            .filter(|(_, id)| moved.contains(id))
            .map(|(t, _)| [t.x0 - slack, t.y0 - slack, t.x1 + slack, t.y1 + slack])
            .collect();
        let candidates: Vec<(usize, Raw)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_WIRE | KB_ITEM_BUS)
                    && !moved.contains(&self.ids[*i])
                    && boxes.iter().any(|b| t.x0 <= b[2] && t.x1 >= b[0] && t.y0 <= b[3] && t.y1 >= b[1])
            })
            .map(|(i, t)| (i, *t))
            .collect();
        for (i, t) in candidates {
            let mut n = self.expression(t)?;
            let ends = if board {
                n.xy("start").zip(n.xy("end"))
            } else {
                n.get("pts").and_then(|p| {
                    let v: Vec<XY> = p.all("xy").filter_map(|x| Some([x.num(0)?, x.num(1)?])).collect();
                    (v.len() == 2).then(|| (v[0], v[1]))
                })
            };
            let Some((a, b)) = ends else { continue };
            let net = self.text_at(t.net_off, t.net_len)?;
            let joined = |p: XY| -> R<bool> {
                for h in self.hits(p, 0.0005)? {
                    let h = h as usize;
                    let other = self.items.get(h).ok_or("Invalid hit")?;
                    let electric = if board {
                        // A pad or a track end on this track's own layer and net.
                        (match other.kind {
                            KB_ITEM_PAD | KB_ITEM_VIA => true,
                            KB_ITEM_TRACK => other.layer == t.layer,
                            _ => false,
                        }) && self.text_at(other.net_off, other.net_len)? == net
                    } else {
                        matches!(other.kind, KB_ITEM_PIN | KB_ITEM_SHEET_PIN | KB_ITEM_WIRE | KB_ITEM_BUS | KB_ITEM_JUNCTION | KB_ITEM_LABEL)
                    };
                    if h != i && electric && moved.contains(&self.ids[h]) {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
            let to = |p: XY| [p[0] + delta[0], p[1] + delta[1]];
            let path = match (joined(a)?, joined(b)?) {
                (false, false) => continue,
                (true, true) => {
                    shift(&mut n, delta);
                    batch.put.push(n);
                    continue;
                }
                // Bend beside the end that moved, so the far one leaves as it did.
                (true, false) => bend(b, a, to(a), board).into_iter().rev().collect::<Vec<_>>(),
                (false, true) => bend(a, b, to(b), board),
            };
            if n.key() == "arc" {
                return Err("A curved track is attached; move it or delete it first".into());
            }
            if path.len() < 2 {
                batch.gone.push(t);
                continue;
            }
            for (k, leg) in path.windows(2).enumerate() {
                let mut piece = n.clone();
                if board {
                    piece.set(point("start", leg[0])?);
                    piece.set(point("end", leg[1])?);
                } else {
                    piece.set(points(leg)?);
                }
                if k > 0 {
                    piece.set(fresh());
                }
                batch.put.push(piece);
            }
        }
        Ok(batch)
    }

    pub(super) fn set_board_property(&self, n: &mut Sexpr, key: &str, value: &str) -> R<()> {
        if let Some(field) = n.items_mut().iter_mut().find(|c| c.key() == "property" && c.arg(0) == key) {
            *field.items_mut().get_mut(2).ok_or("Missing property value")? = quote(value);
            field.items_mut().retain(|c| c.key() != "render_cache");
            return Ok(());
        }
        let kind = n.key().to_string();
        let part = kind == "footprint";
        let (key, value, new) = match key {
            NEW_NET if matches!(kind.as_str(), "segment" | "arc" | "via" | "zone") => ("Net", value.trim(), true),
            _ => (key, value, false),
        };
        if new {
            self.may_name_net(value)?;
        }
        if let Some(mut d) = dimensions::Dimension::read(n) {
            if d.set(key, value)? {
                for v in d.grips().concat() {
                    units(v)?;
                }
                d.write(n);
                if let Some(font) = n.get_mut("gr_text").filter(|_| key == "Text height").and_then(|t| t.get_mut("effects")).and_then(|e| e.get_mut("font")) {
                    font.set(list("size", [num(d.words.size[1]), num(d.words.size[0])]));
                }
                return Ok(());
            }
        }
        if key == "Layer" {
            self.known_layer(value)?;
        }
        if kind == "zone" {
            let all: Vec<String> = self.layers.iter().map(|l| l.name.clone()).collect();
            if zone_settings::set(n, key, value, &all, self.file_version()?)? {
                return Ok(());
            }
        }
        if plates::words::set(n, key, value, self.file_version().unwrap_or(0))? || plates::set(n, key, value)? || pictures::set(n, key, value)? || ellipses::set(n, key, value)? || drills::set(n, key, value)? || teardrops::set(n, key, value)? || kind == "via" && padstack::set(n, key, value, &self.copper_names(), self.file_version()? >= via_spans::BURIED_SINCE)? {
            return Ok(());
        }
        match key {
            "X" | "Y" => {
                let v = length(value)?;
                let from = anchor(n).ok_or("This item has no single position")?;
                shift(n, if key == "X" { [v - from[0], 0.] } else { [0., v - from[1]] });
            }
            "Angle" => {
                let v: f64 = value.trim().trim_end_matches('°').parse().map_err(|_| format!("{value} is not an angle"))?;
                units(v)?;
                if part {
                    set_footprint_angle(n, v)?
                } else {
                    let was = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
                    let origin = anchor(n);
                    map_angle(n, |_| v);
                    if let Some(origin) = origin {
                        let rot = rotate_ccw(origin, v - was);
                        if let Some(rc) = n.get_mut("render_cache") {
                            map_render_cache(rc, &rot);
                            update_render_cache_angle(rc, |_| v);
                        }
                    } else {
                        n.items_mut().retain(|c| c.key() != "render_cache");
                    }
                }
            }
            "Layer" if part => return Err("Flip the footprint to change its side".into()),
            "Layer" => {
                self.known_layer(value)?;
                if matches!(kind.as_str(), "segment" | "arc") && !value.ends_with(".Cu") {
                    return Err(format!("{value} is not copper"));
                }
                if exposed::is_open(n) && value.ends_with(".Cu") {
                    let margin = exposed::margin(n);
                    exposed::lay(n, value, true, margin);
                    return Ok(());
                }
                n.items_mut().retain(|c| c.key() != "layers");
                // Whether it is cut out of a block stands behind the layer's name.
                let cut = n.get("layer").filter(|l| l.flag("knockout")).map(|_| atom("knockout"));
                n.set(list("layer", std::iter::once(quote(value)).chain(cut)));
                if let Some(t) = n.get_mut("gr_text").filter(|_| kind == "dimension") {
                    t.set(list("layer", [quote(value)]));
                }
            }
            "Soldermask opening" | "Soldermask margin" if matches!(kind.as_str(), "segment" | "arc") => {
                let copper = exposed::copper(n).filter(|l| exposed::mask_over(l).is_some()).ok_or("There is no solder mask over an inner layer")?;
                let (open, margin) = match key {
                    "Soldermask opening" => (yes(value)?, exposed::margin(n)),
                    _ if value.trim().is_empty() => (exposed::is_open(n), None),
                    _ => (true, Some(length(value)?)),
                };
                exposed::lay(n, &copper, open, margin);
            }
            "Net" if kind == "zone" && !zone_settings::has_net(n) => return Err("Only a zone of copper that is no thieving has a net".into()),
            "Net" => {
                if kind != "zone" {
                    self.named_nets()?;
                }
                if value.is_empty() {
                    n.items_mut().retain(|c| c.key() != "net");
                } else {
                    if !new && !self.has_net(value) {
                        return Err(format!("The board has no net {value}"));
                    }
                    let net = list("net", [quote(value)]);
                    if n.get("net").is_some() { n.set(net) } else { n.items_mut().insert(1, net) }
                }
            }
            "Width" if matches!(kind.as_str(), "segment" | "arc") => n.set(list("width", [num(positive(value)?)])),
            "Width" => {
                let v = length(value)?;
                n.get_mut("stroke").ok_or("This item has no line width")?.set(list("width", [num(v)]));
            }
            "Size" | "Drill" if kind == "via" => {
                let v = positive(value)?;
                let of = |k: &str| n.get(k).and_then(|s| s.num(0)).unwrap_or(0.);
                let (size, drill) = if key == "Size" { (v, of("drill")) } else { (of("size"), v) };
                if drill >= size {
                    return Err("The drill must be smaller than the via".into());
                }
                let (copper, holes) = padstack::limits(n);
                if drill >= copper {
                    return Err("The drill must be smaller than the via on every layer".into());
                }
                if key == "Drill" && drill > holes {
                    return Err("The drill must not be larger than its backdrill or hole finish".into());
                }
                n.set(list(if key == "Size" { "size" } else { "drill" }, [num(v)]));
            }
            "Text" => {
                n.items_mut()[1] = quote(value);
                n.items_mut().retain(|c| c.key() != "render_cache");
            }
            "Locked" => {
                // Its words may read the same.
                n.items_mut().retain(|c| c.key() != "locked" && !matches!(c, Sexpr::Atom(a) if a == "locked"));
                let on = yes(value)?;
                if on && kind == "via" {
                    pads::put(n, &padstack::VIA, "locked", Some(list("locked", [atom("yes")])));
                } else if on {
                    // Text and footprints put it after their name. KiCad reads a shape's points
                    // first, a dimension's type too, and refuses a board that has anything before them.
                    let shape = kind.starts_with("gr_") && kind != "gr_text" || matches!(kind.as_str(), "dimension" | "segment" | "arc");
                    let at = n.items().iter().position(|c| if shape { matches!(c.key(), "layer" | "layers") } else { !c.items().is_empty() });
                    let at = at.unwrap_or(if shape { n.items().len() } else { 1 });
                    n.items_mut().insert(at, list("locked", [atom("yes")]));
                }
            }
            "Zone name" => {
                n.items_mut().retain(|c| c.key() != "name");
                if !value.is_empty() {
                    let at = n.items().iter().position(|c| c.key() == "hatch").unwrap_or(1);
                    n.items_mut().insert(at, list("name", [quote(value)]));
                }
            }
            "Priority" => {
                let v: u32 = value.trim().parse().map_err(|_| "The priority is a whole number")?;
                n.items_mut().retain(|c| c.key() != "priority");
                if v > 0 {
                    let at = n.items().iter().position(|c| c.key() == "connect_pads").unwrap_or(1);
                    n.items_mut().insert(at, list("priority", [num(v.into())]));
                }
            }
            "Clearance" => {
                let v = length(value)?;
                n.get_mut("connect_pads").ok_or("Not a copper zone")?.set(list("clearance", [num(v)]));
            }
            "Minimum width" => n.set(list("min_thickness", [num(positive(value)?)])),
            "Thermal gap" | "Thermal spoke width" => {
                let v = positive(value)?;
                let k = if key == "Thermal gap" { "thermal_gap" } else { "thermal_bridge_width" };
                n.get_mut("fill").ok_or("Not a copper zone")?.set(list(k, [num(v)]));
            }
            "Pad connection" => {
                let word = match value.trim().to_ascii_lowercase().as_str() {
                    "thermal" => None,
                    "solid" => Some("yes"),
                    "none" => Some("no"),
                    "thermal for through holes" => Some("thru_hole_only"),
                    _ => return Err("Use thermal, solid, none or thermal for through holes".into()),
                };
                let c = n.get_mut("connect_pads").ok_or("Not a copper zone")?.items_mut();
                c.retain(|w| !matches!(w, Sexpr::Atom(_)));
                c.insert(0, atom("connect_pads"));
                if let Some(w) = word {
                    c.insert(1, atom(w));
                }
            }
            _ => return Err(format!("{key} cannot be changed here")),
        }
        Ok(())
    }

    /// What could be edited of an item after these changes, tried on a copy.
    pub(super) fn try_properties(&mut self, id: u64, changes: &[(String, String)]) -> R<Properties> {
        if pieces::is_pad(id) {
            let mut fields = self.preview_pad_properties(id, changes)?;
            fields.retain(|f| f.2);
            return Ok(fields);
        }
        let mut n = self.node_of(id)?;
        let mut locked = self.inherited_lock(id).map(|_| "yes");
        for (key, value) in changes {
            if let Some(lock) = locked.as_mut().filter(|_| key == "Locked") {
                // The lock of its group, which is not written here.
                *lock = if yes(value)? { "yes" } else { "no" };
                continue;
            }
            self.set_board_property(&mut n, key, value)?;
        }
        let mut fields = self.board_properties(&n);
        fields.extend(n.all("property").filter(|f| f.items().len() > 2 && f.items()[1].items().is_empty()).map(|f| (f.arg(0), f.arg(1), true)));
        if let Some((field, lock)) = fields.iter_mut().find(|f| f.0 == "Locked").zip(locked) {
            field.1 = lock.into();
        }
        // The file may have a number for the net it is on.
        if let Some(net) = fields.iter_mut().find(|f| f.0 == "Net").filter(|_| !changes.iter().any(|c| c.0 == "Net" || c.0 == NEW_NET)) {
            let t = self.get(id)?;
            net.1 = self.text_at(t.net_off, t.net_len)?.into();
        }
        fields.retain(|f| f.2);
        Ok(fields)
    }
    /// What a board item offers for editing beyond its fields, in the order a person reads it.
    pub(super) fn board_properties(&self, n: &Sexpr) -> Vec<(String, String, bool)> {
        let kind = n.key();
        let mut out: Vec<(String, String, bool)> = vec![];
        let mut add = |k: &str, v: String| out.push((k.into(), v, true));
        let of = |n: &Sexpr, k: &str| n.get(k).map(|c| c.arg(0));
        if let Some([x, y]) = anchor(n) {
            add("X", num(x).text());
            add("Y", num(y).text());
        }
        if matches!(kind, "footprint" | "gr_text") {
            let a = n.at(&["transform", "rotate"]).and_then(|r| r.num(0)).or_else(|| n.get("at")?.num(2));
            add("Angle", num(a.unwrap_or(0.)).text());
        }
        if kind == "zone" {
            let (key, on) = zone_settings::where_it_is(n);
            add(key, on);
        } else if kind != "footprint" && kind != "via" {
            let track = matches!(kind, "segment" | "arc");
            if let Some(l) = if track { exposed::copper(n) } else { of(n, "layer") } {
                add("Layer", l.clone());
                if track && exposed::mask_over(&l).is_some() {
                    add("Soldermask opening", if exposed::is_open(n) { "yes" } else { "no" }.into());
                    if exposed::is_open(n) {
                        add("Soldermask margin", exposed::margin(n).map_or(String::new(), |m| num(m).text()));
                    }
                }
            }
        }
        if matches!(kind, "segment" | "arc" | "via") || kind == "zone" && zone_settings::has_net(n) {
            add("Net", of(n, "net").unwrap_or_default());
        }
        if let Some(d) = dimensions::Dimension::read(n) {
            for (key, value) in d.properties() {
                add(key, value);
            }
        }
        for (key, value) in plates::properties(n).into_iter().chain(pictures::properties(n)).chain(ellipses::properties(n)).chain(drills::properties(n)) {
            add(&key, value);
        }
        match kind {
            "gr_text_box" => {}
            "segment" | "arc" => add("Width", of(n, "width").unwrap_or_default()),
            "via" => {
                add("Size", of(n, "size").unwrap_or_default());
                add("Drill", of(n, "drill").unwrap_or_default());
                for (key, value) in padstack::properties(n).into_iter().chain(teardrops::properties(n)) {
                    add(&key, value);
                }
            }
            "gr_text" => add("Text", n.arg(0)),
            "zone" => {
                add("Zone name", of(n, "name").unwrap_or_default());
                if n.get("keepout").is_none() && !is_poured(n) {
                    add("Minimum width", of(n, "min_thickness").unwrap_or_default());
                } else {
                    add("Priority", of(n, "priority").unwrap_or("0".into()));
                }
                if is_poured(n) {
                    let pads = n.get("connect_pads");
                    add("Clearance", pads.and_then(|c| of(c, "clearance")).unwrap_or("0".into()));
                    add("Minimum width", of(n, "min_thickness").unwrap_or_default());
                    let how = match pads.map(|c| c.arg(0)).as_deref() {
                        Some("yes") => "solid",
                        Some("no") => "none",
                        Some("thru_hole_only") => "thermal for through holes",
                        _ => "thermal",
                    };
                    // Thieving joins nothing.
                    let joins = zone_settings::has_net(n);
                    if joins {
                        add("Pad connection", how.into());
                    }
                    if let Some(fill) = n.get("fill").filter(|_| joins) {
                        add("Thermal gap", of(fill, "thermal_gap").unwrap_or_default());
                        add("Thermal spoke width", of(fill, "thermal_bridge_width").unwrap_or_default());
                    }
                }
                let all: Vec<String> = self.layers.iter().map(|l| l.name.clone()).collect();
                for (key, value) in zone_settings::properties(n, &all) {
                    add(&key, value);
                }
            }
            k if k.starts_with("gr_") => {
                if let Some(w) = n.at(&["stroke", "width"]) {
                    add("Width", w.arg(0));
                }
            }
            _ => {}
        }
        for (key, value) in plates::words::properties(n, self.file_version().unwrap_or(0)) {
            add(&key, value);
        }
        add("Locked", if n.flag("locked") { "yes" } else { "no" }.into());
        out
    }
}

/// The path from `fixed` to `to`, where the straight run from `fixed` to `from` used to end.
/// It leaves `fixed` the way it did before whenever that is one of the two ways to go.
pub(super) fn bend(fixed: XY, from: XY, to: XY, board: bool) -> Vec<XY> {
    let was = [from[0] - fixed[0], from[1] - fixed[1]];
    let mut best: Option<(f64, Vec<XY>)> = None;
    for first in [true, false] {
        let mut path = vec![fixed];
        path.extend(if board { elbow45(fixed, to, first) } else { elbow90(fixed, to, first) });
        path.dedup_by(|a, b| same(*a, *b));
        let score = path.get(1).map_or(1., |p| {
            let d = [p[0] - fixed[0], p[1] - fixed[1]];
            let len = d[0].hypot(d[1]) * was[0].hypot(was[1]);
            if len > 0. { (d[0] * was[0] + d[1] * was[1]) / len } else { 0. }
        });
        if best.as_ref().is_none_or(|b| score > b.0 + 1e-9) {
            best = Some((score, path));
        }
    }
    best.map(|b| b.1).unwrap_or_default()
}

/// The point an item is placed by. A line or an outline has none.
fn anchor(n: &Sexpr) -> Option<XY> {
    n.get("transform").and_then(|t| t.xy("translate")).or_else(|| n.xy("at")).or_else(|| n.xy("center"))
}
/// Pictures, barcodes and dimensions of a footprint are written in board coordinates. Turn them `by` degrees
/// about where it was, and take them to where it is now.
pub(super) fn carry(fp: &mut Sexpr, was: XY, by: f64, now: XY) -> R<()> {
    let along = [now[0] - was[0], now[1] - was[1]];
    for c in fp.items_mut() {
        match c.key() {
            "image" => pictures::turn(c, was, by)?,
            "barcode" => {
                map_points(c, &rotate_ccw(was, by));
                map_angle(c, |a| a + by);
            }
            "dimension" => {
                map_points(c, &rotate_ccw(was, by));
                if let Some(t) = c.get_mut("gr_text") {
                    map_angle(t, |a| a + by);
                    t.items_mut().retain(|c| c.key() != "render_cache");
                }
                settle_text(c);
            }
            _ => continue,
        }
        shift(c, along);
    }
    Ok(())
}
/// The text of a dimension says what it measures and goes where its settings put it, as KiCad does after
/// every change. A horizontal one measures something else once its footprint has turned.
fn settle_text(n: &mut Sexpr) {
    let Some(mut d) = dimensions::Dimension::read(n) else { return };
    d.settle();
    let Some(t) = n.get_mut("gr_text") else { return };
    t.items_mut()[1] = quote(&d.words.text);
    if let Some(at) = t.get_mut("at") {
        (at.items_mut()[1], at.items_mut()[2]) = (num(d.words.at[0]), num(d.words.at[1]));
        set_angle(at, turned(d.words.angle));
    }
}
/// Pads and texts store their angle on the board, so they turn with the footprint.
pub(super) fn set_footprint_angle(fp: &mut Sexpr, angle: f64) -> R<()> {
    let was = fp.at(&["transform", "rotate"]).and_then(|r| r.num(0)).or_else(|| fp.get("at")?.num(2)).unwrap_or(0.);
    let by = angle - was;
    let origin = anchor(fp);
    if let Some(t) = fp.get_mut("transform") {
        t.set(list("rotate", [half_turned(angle)]));
    } else {
        map_angle(fp, |_| angle);
    }
    if let Some(origin) = origin {
        carry(fp, origin, by, origin)?;
    }
    for c in fp.items_mut().iter_mut().filter(|c| matches!(c.key(), "pad" | "property" | "fp_text" | "fp_text_box")) {
        if c.key() == "fp_text_box" {
            let new_angle = if let Some(a) = c.get_mut("angle") {
                let next = a.num(0).unwrap_or(0.) + by;
                a.items_mut()[1] = turned(next);
                next
            } else {
                by
            };
            if keeps_upright_flip(c, new_angle) || origin.is_none() {
                c.items_mut().retain(|c| c.key() != "render_cache");
            } else if let (Some(origin), Some(rc)) = (origin, c.get_mut("render_cache")) {
                let rot = rotate_ccw(origin, by);
                map_render_cache(rc, &rot);
                update_render_cache_angle(rc, |a| a + by);
            }
            continue;
        }
        map_angle(c, |a| a + by);
        if c.key() == "pad" {
            continue;
        }
        let new_angle = c.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
        if keeps_upright_flip(c, new_angle) || origin.is_none() {
            c.items_mut().retain(|c| c.key() != "render_cache");
        } else if let (Some(origin), Some(rc)) = (origin, c.get_mut("render_cache")) {
            let rot = rotate_ccw(origin, by);
            map_render_cache(rc, &rot);
            update_render_cache_angle(rc, |a| a + by);
        }
    }
    Ok(())
}

/// A closed contour that is quick to ask what lies at a height: its edges are listed by rows.
struct Contour {
    points: Vec<[i64; 2]>,
    /// The point after each one, and where each stands along the contour.
    next: Vec<u32>,
    order: Vec<u64>,
    /// The edges that reach into each row, by the point they start at.
    rows: Vec<Vec<u32>>,
    low: i64,
    tall: i64,
}
impl Contour {
    fn new(ring: &[[i64; 2]]) -> Self {
        let (low, high) = ring.iter().fold((i64::MAX, i64::MIN), |(l, h), p| (l.min(p[1]), h.max(p[1])));
        let count = (ring.len() / 2).clamp(1, 4096);
        let tall = (high - low) / count as i64 + 1;
        let n = ring.len() as u32;
        let mut out =
            Self { points: ring.to_vec(), next: (0..n).map(|i| (i + 1) % n).collect(), order: vec![], rows: vec![vec![]; count], low, tall };
        out.number();
        (0..n).for_each(|i| out.list(i));
        out
    }
    fn number(&mut self) {
        self.order.resize(self.points.len(), 0);
        let (step, mut at) = (u64::MAX / (self.points.len() as u64 + 1), 0);
        for i in 0..self.points.len() as u64 {
            self.order[at] = i * step;
            at = self.next[at] as usize;
        }
    }
    fn row(&self, y: i64) -> usize {
        ((y - self.low) / self.tall) as usize
    }
    fn list(&mut self, i: u32) {
        let (a, b) = self.edge(i);
        for r in self.row(a[1].min(b[1]))..=self.row(a[1].max(b[1])) {
            self.rows[r].push(i);
        }
    }
    fn edge(&self, i: u32) -> ([i64; 2], [i64; 2]) {
        (self.points[i as usize], self.points[self.next[i as usize] as usize])
    }
    /// The edges that may reach height `y`.
    fn level(&self, y: i64) -> impl Iterator<Item = (u32, [i64; 2], [i64; 2])> + '_ {
        let row = if y < self.low { None } else { self.rows.get(self.row(y)) };
        row.into_iter().flatten().map(|&i| {
            let (a, b) = self.edge(i);
            (i, a, b)
        })
    }
    fn holds(&self, hole: &[[i64; 2]]) -> bool {
        // A hole may touch its outline, so let most of its corners decide.
        let inside = |p: [i64; 2]| {
            let mut odd = false;
            for (_, a, b) in self.level(p[1]) {
                if (a[1] > p[1]) != (b[1] > p[1]) {
                    odd ^= (p[0] as f64) < a[0] as f64 + (p[1] - a[1]) as f64 * (b[0] - a[0]) as f64 / (b[1] - a[1]) as f64;
                }
            }
            odd
        };
        hole.iter().filter(|p| inside(**p)).count() * 2 > hole.len()
    }
    /// The nearest edge to the left of a point, the first one along the contour of equals.
    fn left_of(&self, [x, y]: [i64; 2]) -> Option<(f64, u32)> {
        let mut best: Option<(f64, u32)> = None;
        for (i, a, b) in self.level(y) {
            if (a[1] > y) == (b[1] > y) && a[1] != y {
                continue;
            }
            let at = if a[1] == b[1] {
                a[0].max(b[0]) as f64
            } else {
                a[0] as f64 + (y - a[1]) as f64 * (b[0] - a[0]) as f64 / (b[1] - a[1]) as f64
            };
            let first = |j: u32| self.order[i as usize] < self.order[j as usize];
            if at <= x as f64 && best.is_none_or(|b| at > b.0 || at == b.0 && first(b.1)) {
                best = Some((at, i));
            }
        }
        best
    }
    /// Go round by `path` after point `k`.
    fn insert(&mut self, k: u32, path: &[[i64; 2]]) {
        let (first, after) = (self.points.len() as u32, self.next[k as usize]);
        let from = self.order[k as usize];
        let to = if after == 0 { u64::MAX } else { self.order[after as usize] };
        let step = (to - from) / (path.len() as u64 + 1);
        self.points.extend(path);
        self.next.extend(first + 1..first + path.len() as u32);
        self.next.push(after);
        self.next[k as usize] = first;
        self.order.extend((1..=path.len() as u64).map(|i| from + i * step));
        if step == 0 {
            self.number();
        }
        // What is left of the split edge is listed already.
        (first..self.points.len() as u32).for_each(|i| self.list(i));
    }
    fn ring(&self) -> Vec<[i64; 2]> {
        let mut at = 0;
        (0..self.points.len())
            .map(|_| {
                let p = self.points[at];
                at = self.next[at] as usize;
                p
            })
            .collect()
    }
}

/// Join each hole to the outline around it, so that one closed contour holds the whole area.
/// KiCad stores a pour this way. Rings are in nm; outlines turn one way and holes the other.
pub(super) fn fracture(rings: Vec<Vec<[i64; 2]>>) -> Vec<Vec<[i64; 2]>> {
    let area = |r: &[[i64; 2]]| -> i128 {
        (0..r.len())
            .map(|i| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                a[0] as i128 * b[1] as i128 - b[0] as i128 * a[1] as i128
            })
            .sum()
    };
    let rings: Vec<_> = rings.into_iter().filter(|r| r.len() > 2).map(|r| (area(&r), r)).collect();
    // The biggest ring of all cannot be a hole.
    let Some(sign) = rings.iter().max_by_key(|r| r.0.abs()).map(|r| r.0.signum()) else { return vec![] };
    let (mut outer, holes): (Vec<_>, Vec<_>) = rings.into_iter().partition(|r| r.0.signum() == sign);
    // Smallest first, so that a hole goes to the innermost outline around it.
    outer.sort_by_key(|r| r.0.abs());
    let mut out: Vec<Vec<[i64; 2]>> = outer.into_iter().map(|r| r.1).collect();
    if holes.is_empty() {
        return out;
    }
    let mut shells: Vec<Contour> = out.iter().map(|r| Contour::new(r)).collect();
    let mut grouped: BTreeMap<usize, Vec<Vec<[i64; 2]>>> = BTreeMap::new();
    for (_, hole) in holes {
        if let Some(i) = shells.iter().position(|s| s.holds(&hole)) {
            grouped.entry(i).or_default().push(hole);
        }
    }
    for (i, mut holes) in grouped {
        for h in &mut holes {
            let left = (0..h.len()).min_by_key(|&k| (h[k][0], h[k][1])).unwrap_or(0);
            h.rotate_left(left);
        }
        // Left to right: whatever lies left of a hole is then already part of the contour.
        holes.sort_by_key(|h| h[0]);
        for h in holes {
            let Some((at, k)) = shells[i].left_of(h[0]) else { continue };
            let join = [at.round() as i64, h[0][1]];
            let mut path = vec![join];
            path.extend(&h);
            path.extend([h[0], join]);
            shells[i].insert(k, &path);
        }
        out[i] = shells[i].ring();
        out[i].dedup();
    }
    out
}

#[cfg(test)]
#[path = "board_edits_tests.rs"]
mod tests;

#[cfg(test)]
mod render_cache_tests {
    use super::*;

    const FP_BADGE: &str = r#"(footprint "OSHW:Badge" (layer "B.Cu") (at 140 116 0)
        (fp_text user "ES0000??" (at 2 0 0) (layer "B.SilkS")
            (effects (font (face "Liberation Mono") (size 1.8 1.8) (thickness 0.15)) (justify left bottom mirror))
            (render_cache "ES0000??" 0 (polygon (pts (xy 143 117) (xy 142 115))))))"#;

    fn rc_pts(n: &Sexpr) -> Vec<XY> {
        let rc = n.get("render_cache").expect("render_cache present");
        rc.get("polygon")
            .unwrap()
            .get("pts")
            .unwrap()
            .items()
            .iter()
            .skip(1)
            .map(|p| [p.num(0).unwrap(), p.num(1).unwrap()])
            .collect()
    }

    #[test]
    fn footprint_move_transforms_child_render_cache_in_board_coords() {
        let mut fp = sexpr::parse(FP_BADGE).unwrap();
        shift(&mut fp, [3.0, -2.5]);
        let txt = fp.get("fp_text").unwrap();
        let pts = rc_pts(txt);
        assert!((pts[0][0] - 146.0).abs() < 1e-6 && (pts[0][1] - 114.5).abs() < 1e-6);
        assert!((pts[1][0] - 145.0).abs() < 1e-6 && (pts[1][1] - 112.5).abs() < 1e-6);
    }

    #[test]
    fn footprint_flip_mirrors_render_cache_about_flip_x_not_y_zero() {
        let mut fp = sexpr::parse(FP_BADGE).unwrap();
        flip_footprint(&mut fp, 140.0, 2).unwrap();
        let txt = fp.get("fp_text").unwrap();
        let pts = rc_pts(txt);
        // Mirroring x about 140: 143 -> 137, 142 -> 138; Y stays 117 and 115 (NOT -117/-115!).
        assert!((pts[0][0] - 137.0).abs() < 1e-6 && (pts[0][1] - 117.0).abs() < 1e-6, "got {pts:?}");
        assert!((pts[1][0] - 138.0).abs() < 1e-6 && (pts[1][1] - 115.0).abs() < 1e-6, "got {pts:?}");
    }

    #[test]
    fn footprint_rotate_transforms_render_cache_and_drops_on_upright_flip() {
        let mut fp = sexpr::parse(FP_BADGE).unwrap();
        set_footprint_angle(&mut fp, 45.0).unwrap();
        let txt = fp.get("fp_text").unwrap();
        let pts = rc_pts(txt);
        let rc = txt.get("render_cache").unwrap();
        assert_eq!(rc.num(1), Some(45.0));
        // Point (143, 117) relative to (140, 116) is (+3, +1); CCW 45° in Y-down:
        // x' = 140 + 3*cos45 + 1*sin45 = 140 + 4/sqrt(2)
        // y' = 116 - 3*sin45 + 1*cos45 = 116 - 2/sqrt(2)
        let s2 = std::f64::consts::FRAC_1_SQRT_2;
        assert!((pts[0][0] - (140.0 + 4.0 * s2)).abs() < 1e-5, "got {pts:?}");
        assert!((pts[0][1] - (116.0 - 2.0 * s2)).abs() < 1e-5, "got {pts:?}");

        // Rotating past 90° without `unlocked` triggers keep-upright -> drops render_cache.
        set_footprint_angle(&mut fp, 135.0).unwrap();
        assert!(fp.get("fp_text").unwrap().get("render_cache").is_none());
    }

    #[test]
    fn gr_text_move_flip_angle_and_text_edit_handle_render_cache() {
        let mut t = sexpr::parse(
            r#"(gr_text "Hi" (at 10 20 0) (layer "F.SilkS") (uuid "u1")
                (effects (font (face "X") (size 1 1) (thickness 0.1)))
                (render_cache "Hi" 0 (polygon (pts (xy 11 20) (xy 11 21)))))"#,
        )
        .unwrap();
        shift(&mut t, [5.0, -3.0]);
        assert_eq!(rc_pts(&t), vec![[16.0, 17.0], [16.0, 18.0]]);
        flip_item(&mut t, 20.0, 2).unwrap();
        assert_eq!(rc_pts(&t), vec![[24.0, 17.0], [24.0, 18.0]]);
        let doc = Doc::default();
        doc.set_board_property(&mut t, "Angle", "90").unwrap();
        assert!(t.get("render_cache").is_some());
        assert_eq!(t.get("render_cache").unwrap().num(1), Some(90.0));
        doc.set_board_property(&mut t, "Text", "Bye").unwrap();
        assert!(t.get("render_cache").is_none());

        // Editing a footprint property value drops its render_cache.
        let mut fp = sexpr::parse(
            r#"(footprint "R:0603" (at 10 20 0)
                (property "Reference" "R1" (at 0 0 0) (render_cache "R1" 0 (polygon (pts (xy 10 20) (xy 11 20))))))"#,
        )
        .unwrap();
        doc.set_board_property(&mut fp, "Reference", "R2").unwrap();
        assert!(fp.get("property").unwrap().get("render_cache").is_none());
        std::mem::forget(doc);
    }
}

#[test]
fn embedded_table_and_barcode_flip_in_their_own_frames() {
    let mut fp = sexpr::parse(r#"(footprint "Label" (layer "F.Cu")
        (transform (translate 20 30) (rotate 30))
        (barcode (at 25 33 60) (layer "F.SilkS") (size 2 2))
        (table (column_count 2) (layer "F.SilkS") (column_widths 2 3) (row_heights 1 1)
            (cells
                (table_cell "A" (start 0 1) (end 2 2) (angle 30) (layer "F.SilkS") (effects (justify left)))
                (table_cell "B" (start 2 1) (end 5 2) (layer "F.SilkS") (effects))
                (table_cell "C" (start 0 2) (end 2 3) (layer "F.SilkS") (effects))
                (table_cell "D" (start 2 2) (end 5 3) (layer "F.SilkS") (effects)))))"#).unwrap();
    let original = fp.clone();
    flip_footprint(&mut fp, 18., 2).unwrap();
    assert_eq!(anchor(&fp), Some([16., 30.]));
    let code = fp.get("barcode").unwrap();
    assert_eq!(code.xy("at"), Some([11., 33.]));
    assert_eq!(code.get("at").unwrap().num(2), Some(300.));
    assert_eq!(code.get("layer").unwrap().arg(0), "B.SilkS");
    let table = fp.get("table").unwrap();
    assert_eq!(table.get("column_widths").unwrap().num(0), Some(3.));
    let cells: Vec<_> = table.get("cells").unwrap().all("table_cell").collect();
    assert_eq!(cells.iter().map(|c| c.arg(0)).collect::<Vec<_>>(), ["B", "A", "D", "C"]);
    assert_eq!(cells[1].xy("start"), Some([0., -1.]));
    assert_eq!(cells[1].get("angle").unwrap().num(0), Some(150.));
    assert_eq!(cells[0].get("angle").unwrap().num(0), Some(180.));
    assert!(cells[1].at(&["effects", "justify"]).unwrap().flag("mirror"));
    flip_footprint(&mut fp, 18., 2).unwrap();
    assert_eq!(fp, original);
    shift(&mut fp, [3., 1.]);
    set_footprint_angle(&mut fp, 120.).unwrap();
    assert_eq!(fp.get("barcode").unwrap().xy("at"), Some([26., 26.]));
    assert_eq!(fp.get("barcode").unwrap().get("at").unwrap().num(2), Some(150.));
    assert_eq!(fp.get("table"), original.get("table"));

    fp.get_mut("transform").unwrap().items_mut().retain(|n| n.key() != "rotate");
    flip_footprint(&mut fp, 23., 2).unwrap();
    assert_eq!(fp.at(&["transform", "rotate"]).unwrap().num(0), Some(180.));
}

#[test]
fn footprint_angle_turns_picture_about_board_anchor() {
    let mut fp = sexpr::parse(r#"(footprint "Label" (layer "F.Cu")
        (transform (translate 20 30) (rotate 30))
        (image (at 25 33) (layer "F.SilkS") (rotate 315)))"#).unwrap();
    set_footprint_angle(&mut fp, 120.).unwrap();
    let pic = fp.get("image").unwrap();
    assert_eq!(pic.xy("at"), Some([23., 25.]));
    assert_eq!(pic.get("rotate").unwrap().num(0), Some(45.));
}

/// Trying changes shows just what making them gives, for some items of each kind.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn what_is_tried_is_what_comes() {
    let mut doc = Document::open(std::path::Path::new(&std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let ids: std::collections::BTreeSet<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
    let free = |p: Properties| p.into_iter().filter(|f| f.2).collect::<Vec<_>>();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let (mut made, mut refused) = (0, 0);
    for id in ids {
        if doc.uuid(id).is_err() {
            continue;
        }
        let own = free(doc.properties(id).unwrap());
        assert_eq!(doc.tried(id, &[]).unwrap(), own, "{:?}", doc.kind(id));
        let n = seen.entry(doc.kind(id).unwrap().0).or_default();
        *n += 1;
        if *n > 6 {
            continue;
        }
        let before = doc.text().unwrap();
        for (key, now, _) in &own {
            let to = match (now.as_str(), now.trim_end_matches(" mm").parse::<f64>()) {
                ("yes", _) => "no".to_owned(),
                ("no", _) => "yes".to_owned(),
                (_, Ok(v)) => format!("{}", ((v + 0.1) * 1e6).round() / 1e6),
                _ if key == "Net" => String::new(),
                _ => continue,
            };
            let shown = doc.tried(id, &[(key.clone(), to.clone())]);
            assert!(doc.text().unwrap() == before, "trying {key} changed the board");
            let edit = Edit::SetProperties { changes: vec![(id, key.clone(), to.clone())] };
            match (shown, doc.apply(&edit)) {
                (Ok(shown), Ok(_)) => {
                    assert_eq!(shown, free(doc.properties(id).unwrap()), "{key} = {to}");
                    doc.undo().unwrap();
                    made += 1;
                }
                (Err(a), Err(b)) => {
                    assert_eq!(a, b);
                    refused += 1;
                }
                (a, b) => panic!("{key} = {to}: tried {a:?}, made {b:?}"),
            }
        }
    }
    assert!(made > 0);
    eprintln!("fill: tried: {made} changes as shown, {refused} refused alike, {seen:?}");
}

#[test]
#[ignore = "requires the real Blood library"]
fn item_form_previews_pad_rows_without_changing_the_board() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../test/parity/pcb_shapes/parts/parts.kicad_pcb");
    let mut doc = Document::open(&file).unwrap();
    let before = doc.text().unwrap();
    let pads: HashSet<_> = doc.scene().unwrap().pieces.iter().map(|p| p.1).filter(|id| pieces::is_pad(*id)).collect();
    assert!(pads.len() >= 2);
    for id in pads {
        let own: Properties = doc.properties(id).unwrap().into_iter().filter(|f| f.2).collect();
        assert_eq!(doc.tried(id, &[]).unwrap(), own);
        let shown = doc.tried(id, &[(NEW_NET.into(), "TEST_NET".into()), ("X".into(), "17.25".into())]).unwrap();
        assert!(shown.iter().any(|r| r.0 == "Net" && r.1 == "TEST_NET"));
        assert!(shown.iter().any(|r| r.0 == "X" && r.1 == "17.25"));
        assert!(doc.tried(id, &[("Net".into(), "NoSuchNet".into())]).is_err());
        assert_eq!(doc.tried(id, &[]).unwrap(), own);
    }
    assert!(doc.text().unwrap() == before);
}
