//! Labels, flags, texts and sheets as KiCad arranges their fields, turns them and mirrors them.
use super::*;
use crate::editors::tools::Mirror;

#[path = "relabel.rs"]
mod relabel;

/// What a project says about the space around labels, and its usual line.
pub(in crate::engine::blood) struct Ratios {
    offset: f64,
    label: f64,
    line: i64,
}
impl Ratios {
    pub(in crate::engine::blood) fn of(project: &Value) -> Self {
        let read = |k: &str, usual| project["schematic"]["drawing"][k].as_f64().unwrap_or(usual);
        Self { offset: read("text_offset_ratio", 0.15), label: read("label_size_ratio", 0.375), line: (read("default_line_thickness", 6.) * MIL as f64).round() as i64 }
    }
}

fn angle(n: &Sexpr) -> i64 {
    (n.get("at").and_then(|a| a.num(2)).unwrap_or(0.).round() as i64).rem_euclid(360)
}
fn at(n: &Sexpr) -> Option<Point> {
    n.xy("at").map(|p| p.map(iu))
}
fn put_at(n: &mut Sexpr, p: Point, angle: i64) {
    let new = list("at", [num(p[0] as f64 / 1e4), num(p[1] as f64 / 1e4), num(angle as f64)]);
    match n.get("at").is_some_and(|old| old.compact() == new.compact()) {
        true => {}
        false => n.set(new),
    }
}
/// The word of `pair` in how a text is aligned, or none in the middle.
pub(in crate::engine::blood) fn aligned(n: &Sexpr, pair: [&str; 2]) -> Option<usize> {
    let j = n.at(&["effects", "justify"])?;
    pair.iter().position(|w| j.flag(w))
}
pub(in crate::engine::blood) const ACROSS: [&str; 2] = ["left", "right"];
pub(in crate::engine::blood) fn align(n: &mut Sexpr, pair: [&str; 2], to: Option<usize>) {
    if aligned(n, pair) == to {
        return;
    }
    if n.get("effects").is_none() {
        n.set(list("effects", [list("font", [list("size", [num(1.27), num(1.27)])])]));
    }
    let Some(e) = n.get_mut("effects") else { return };
    let mut words: Vec<Sexpr> = e.get("justify").map(|j| j.items()[1..].to_vec()).unwrap_or_default();
    words.retain(|w| !pair.contains(&w.text().as_str()));
    // KiCad writes left or right before top or bottom.
    if let Some(i) = to {
        words.insert(if pair == ACROSS { 0 } else { words.iter().position(|w| w.text() == "mirror").unwrap_or(words.len()) }, atom(pair[i]));
    }
    let i = e.items().iter().position(|c| c.key() == "justify");
    e.items_mut().retain(|c| c.key() != "justify");
    if !words.is_empty() {
        let i = i.or_else(|| e.items().iter().position(|c| c.key() == "font").map(|i| i + 1)).unwrap_or(1);
        e.items_mut().insert(i, list("justify", words));
    }
}
fn other_way(n: &mut Sexpr) {
    let to = aligned(n, ACROSS).map(|i| 1 - i);
    align(n, ACROSS, to);
}
/// A label points to where its angle says, and its text runs from there.
fn point_to(n: &mut Sexpr, p: Point, angle: i64) {
    let angle = angle.rem_euclid(360);
    put_at(n, p, angle);
    align(n, ACROSS, Some((angle >= 180) as usize));
}
/// Width, height and line of a text's letters.
fn letters(n: &Sexpr) -> [i64; 3] {
    let font = n.at(&["effects", "font"]);
    let [h, w] = font.and_then(|f| f.xy("size")).unwrap_or([1.27; 2]).map(iu);
    let thick = font.and_then(|f| f.get("thickness")).and_then(|t| t.num(0)).map(iu).filter(|t| *t > 1);
    let thick = thick.unwrap_or(if font.is_some_and(|f| f.flag("bold")) { (w as f64 / 5.).round() as i64 } else { pen(w) });
    [w, h, thick.min((w.min(h) as f64 * 0.25).round() as i64)]
}
fn part(ratio: f64, of: i64) -> i64 {
    (ratio * of as f64).round() as i64
}
fn is_label(n: &Sexpr) -> bool {
    matches!(n.key(), "label" | "global_label" | "hierarchical_label")
}
fn is_flag(n: &Sexpr) -> bool {
    matches!(n.key(), "netclass_flag" | "directive_label")
}
pub(super) fn arranges(n: &Sexpr) -> bool {
    is_label(n) || is_flag(n) || n.key() == "sheet"
}
/// The page numbers beside a global label.
fn pages(f: &Sexpr) -> bool {
    matches!(f.arg(0).as_str(), "Intersheetrefs" | "Intersheet References")
}

/// The fields of a label, flag or sheet where KiCad puts them.
pub(in crate::engine::blood) fn arrange(n: &mut Sexpr, ratios: &Ratios) {
    let Some(from) = at(n) else { return };
    if n.key() == "sheet" {
        sheet_names(n, from, ratios);
    } else if is_flag(n) {
        beside_flag(n, from, ratios);
    } else {
        beside_label(n, from, ratios);
    }
    if n.get("property").is_some() && !n.flag("fields_autoplaced") {
        n.items_mut().retain(|c| c.key() != "fields_autoplaced");
        let before = |c: &Sexpr| if is_label(n) || is_flag(n) { matches!(c.key(), "effects" | "uuid" | "property") } else { matches!(c.key(), "stroke" | "fill" | "uuid" | "property") };
        let i = n.items().iter().position(before).unwrap_or(n.items().len());
        n.items_mut().insert(i, list("fields_autoplaced", [atom("yes")]));
    }
}
fn beside_label(n: &mut Sexpr, from: Point, ratios: &Ratios) {
    let [_, high, pen] = letters(n);
    let margin = 2 * part(ratios.offset, high);
    let global = n.key() == "global_label";
    let mut length = 0;
    let mut down = high / 2;
    if global {
        let text = n.arg(0).replace("{slash}", "/");
        let around = part(ratios.label, high);
        let half = high / 2 + around;
        let [w, _] = sized(n, &text);
        let points = match n.get("shape").map(|s| s.arg(0)).as_deref() {
            Some("input" | "output") => half,
            Some("bidirectional" | "tri_state") => 2 * half,
            _ => 0,
        };
        length = (w + 2 * around + pen + 3 + points).max(2 * (half + pen + 3)) + 2 * (pen / 2);
        down += margin + pen + margin;
    }
    let turn = angle(n);
    // The page numbers come first, wherever the file has them.
    let mut order: Vec<usize> = (0..n.items().len()).filter(|i| n.items()[*i].key() == "property").collect();
    order.sort_by_key(|i| !(global && pages(&n.items()[*i])));
    for i in order {
        let f = &mut n.items_mut()[i];
        let high = letters(f)[1];
        let first = global && pages(f);
        let along = length + margin;
        let below = down + high / 2;
        let off = match (turn, first) {
            (90, true) => [0, -along],
            (180, true) => [-along, 0],
            (270, true) => [0, along],
            (_, true) => [along, 0],
            (90 | 270, _) => [below, 0],
            _ => [0, below],
        };
        put_at(f, [from[0] + off[0], from[1] + off[1]], if matches!(turn, 90 | 270) { 90 } else { 0 });
        align(f, ACROSS, Some((turn >= 180) as usize));
        if first {
            down += high + margin;
        }
    }
}
fn beside_flag(n: &mut Sexpr, from: Point, ratios: &Ratios) {
    let mut margin = part(ratios.offset, letters(n)[1]);
    if n.at(&["effects", "font"]).is_some_and(|f| f.flag("italic")) {
        margin = part(1.5, margin);
    }
    let wide = matches!(n.get("shape").map(|s| s.arg(0)).as_deref(), Some("diamond" | "rectangle"));
    let aside = 20 * MIL * (1 + wide as i64) + margin;
    let mut up = n.get("length").and_then(|l| l.num(0)).map_or(100 * MIL, iu);
    let turn = angle(n);
    for f in n.items_mut().iter_mut().filter(|f| f.key() == "property" && !f.arg(1).is_empty()) {
        let off = match turn {
            90 => [-up, -aside],
            180 => [aside, up],
            270 => [up, -aside],
            _ => [aside, -up],
        };
        put_at(f, [from[0] + off[0], from[1] + off[1]], if matches!(turn, 90 | 270) { 90 } else { 0 });
        align(f, ACROSS, Some(0));
        up -= letters(f)[1] + margin;
    }
}
fn sheet_names(n: &mut Sexpr, from: Point, ratios: &Ratios) {
    let Some(size) = n.xy("size").map(|p| p.map(iu)) else { return };
    let line = n.at(&["stroke", "width"]).and_then(|w| w.num(0)).map(iu).filter(|w| *w > 0).unwrap_or(ratios.line);
    let border = (line as f64 / 2.).round() as i64 + 4;
    let upright = n.get("pin").is_some() && n.all("pin").all(|p| matches!(angle(p), 90 | 270));
    for f in n.items_mut().iter_mut().filter(|f| f.key() == "property") {
        let below = match f.arg(0).as_str() {
            "Sheetname" | "Sheet name" => false,
            "Sheetfile" | "Sheet file" => true,
            _ => continue,
        };
        let [w, h, _] = letters(f);
        let margin = border + part(if below { 0.4 } else { 0.5 }, w.max(h));
        let off = match (upright, below) {
            (true, false) => [-margin, size[1]],
            (true, true) => [size[0] + margin, size[1]],
            (false, false) => [0, -margin],
            (false, true) => [0, size[1] + margin],
        };
        put_at(f, [from[0] + off[0], from[1] + off[1]], if upright { 90 } else { 0 });
        align(f, ACROSS, Some(0));
        align(f, ["top", "bottom"], Some(!below as usize));
    }
}

/// A quarter turn counterclockwise about `c`.
fn quarter(c: Point) -> impl Fn(Point) -> Point {
    move |p| [c[0] + p[1] - c[1], c[1] - (p[0] - c[0])]
}
/// A field or text turned with what it stands on. It is only ever level or upright.
fn turn_text(n: &mut Sexpr, spin: &impl Fn(Point) -> Point) {
    let Some(p) = at(n) else { return };
    let upright = matches!(angle(n), 90 | 270);
    if upright {
        other_way(n);
    }
    put_at(n, spin(p), if upright { 0 } else { 90 });
}
fn fields(n: &mut Sexpr) -> impl Iterator<Item = &mut Sexpr> {
    n.items_mut().iter_mut().filter(|f| f.key() == "property")
}
fn slide(n: &mut Sexpr, by: Point) {
    if let Some(p) = at(n) {
        let turn = angle(n);
        put_at(n, [p[0] + by[0], p[1] + by[1]], turn);
    }
}
/// A pin points out of its sheet, and its name runs inwards.
fn turn_pin(p: &mut Sexpr, to: Point, angle: i64) {
    let angle = angle.rem_euclid(360);
    put_at(p, to, angle);
    align(p, ACROSS, Some(matches!(angle, 0 | 90) as usize));
}

/// Turns a label, flag, text or sheet about `center`, as often as `quarters` says. Not for others.
pub(in crate::engine::blood) fn turn(n: &mut Sexpr, center: XY, quarters: i64, ratios: &Ratios) -> bool {
    if !arranges(n) && n.key() != "text" {
        return false;
    }
    let spin = quarter(center.map(iu));
    for _ in 0..quarters.rem_euclid(4) {
        let Some(p) = at(n) else { return false };
        match n.key() {
            "text" => turn_text(n, &spin),
            "sheet" => {
                let Some([w, h]) = n.xy("size").map(|s| s.map(iu)) else { return false };
                let [x, y] = spin([p[0] + w, p[1]]);
                n.items_mut().iter_mut().filter(|c| c.key() == "at").for_each(|c| *c = list("at", [num(x as f64 / 1e4), num(y as f64 / 1e4)]));
                n.set(list("size", [num(h as f64 / 1e4), num(w as f64 / 1e4)]));
                for pin in n.items_mut().iter_mut().filter(|c| c.key() == "pin") {
                    if let Some(p) = at(pin) {
                        let to = angle(pin) + 90;
                        turn_pin(pin, spin(p), to);
                    }
                }
                fields(n).for_each(|f| slide(f, [x - p[0], y - p[1]]));
            }
            _ => {
                let to = angle(n) + 90;
                point_to(n, spin(p), to);
                fields(n).for_each(|f| turn_text(f, &spin));
            }
        }
    }
    if n.flag("fields_autoplaced") {
        arrange(n, ratios);
    }
    true
}

/// The same for mirroring. The fields go along, also those that KiCad put in place.
pub(in crate::engine::blood) fn mirror(n: &mut Sexpr, center: XY, how: Mirror) -> bool {
    let Some(p) = at(n) else { return false };
    let c = center.map(iu);
    let level = how == Mirror::Horizontal;
    let flip = |p: Point| if level { [2 * c[0] - p[0], p[1]] } else { [p[0], 2 * c[1] - p[1]] };
    // Whether something at this angle lies along the mirroring.
    let along = |angle: i64| (angle % 180 == 0) == level;
    let flipped = |angle: i64| if along(angle) { angle + 180 } else { angle };
    if n.key() == "text" {
        let turn = angle(n);
        if along(turn) {
            other_way(n);
        }
        put_at(n, flip(p), turn);
    } else if n.key() == "sheet" {
        let Some(size) = n.xy("size").map(|s| s.map(iu)) else { return false };
        let mut to = flip(p);
        to[!level as usize] -= size[!level as usize];
        n.set(list("at", to.map(|v| num(v as f64 / 1e4))));
        for pin in n.items_mut().iter_mut().filter(|c| c.key() == "pin") {
            if let Some(p) = at(pin) {
                let angle = flipped(angle(pin));
                turn_pin(pin, flip(p), angle);
            }
        }
        fields(n).for_each(|f| slide(f, [to[0] - p[0], to[1] - p[1]]));
    } else if is_label(n) || is_flag(n) {
        // A flag stands across the way that its angle points.
        let flag = is_flag(n);
        let turn = angle(n);
        point_to(n, flip(p), if along(turn) != flag { turn + 180 } else { turn });
        for f in fields(n) {
            let Some(p) = at(f) else { continue };
            let turn = angle(f);
            if if flag { level } else { along(turn) } {
                other_way(f);
            }
            put_at(f, flip(p), turn);
        }
    } else {
        return false;
    }
    true
}

impl Doc {
    pub(in crate::engine::blood) fn ratios(&self) -> Ratios {
        let project = self.folder.join(format!("{}.kicad_pro", self.copy().0));
        Ratios::of(&fs::read(project).ok().and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or_default())
    }
}
