//! Labels, class flags, texts and text boxes changed into one another, items that change places,
//! and nets led out of a bus, all as KiCad does it.
use super::*;
use crate::editors::sexpr::quote;
use crate::engine::blood::{board_edits::{Batch, shift}, placement::fresh, sheet_nets::members, sheet_settings::filed_name};
use crate::editors::tools::{Becomes, LabelKind};

/// What KiCad calls the text of something that has none.
const EMPTY: &str = "<empty>";
const UPWARDS: [&str; 2] = ["top", "bottom"];
/// The room around the words in a new text box: three quarters of the usual letter.
const MARGIN: i64 = 9525;

fn mm(p: Point) -> [Sexpr; 2] {
    p.map(|v| num(v as f64 / 1e4))
}
fn plain_font(size: f64) -> Sexpr {
    list("font", [list("size", [num(size), num(size)])])
}
fn key(to: Becomes) -> &'static str {
    match to {
        Becomes::Label(LabelKind::Local) => "label",
        Becomes::Label(LabelKind::Global) => "global_label",
        Becomes::Label(LabelKind::Hier) => "hierarchical_label",
        Becomes::Label(LabelKind::Flag) => "netclass_flag",
        Becomes::Text => "text",
        Becomes::TextBox => "text_box",
    }
}
/// A text as the name of a net. Only a group of nets can have spaces.
fn net_name(text: &str) -> String {
    let text = text.replace(['\n', '\r', '\t'], "_");
    let group = text.contains('{') && !members(&text, &HashMap::new()).is_empty();
    match filed_name(&if group { text } else { text.replace(' ', "_") }) {
        name if name.is_empty() => EMPTY.into(),
        name => name,
    }
}
/// The page numbers beside a new global label, which stay hidden until the project shows them.
fn page_numbers(at: Point) -> Sexpr {
    let [x, y] = mm(at);
    let how = list("effects", [plain_font(1.27), list("justify", [atom("left")]), list("hide", [atom("yes")])]);
    list("property", [quote("Intersheetrefs"), quote("${INTERSHEET_REFS}"), list("at", [x, y, num(0.)]), how])
}
/// A label of this kind that points to `turn`, with its letters as in `effects`.
fn label(key: &str, name: &str, shape: &str, at: Point, turn: i64, effects: Sexpr, ratios: &Ratios) -> Sexpr {
    let [x, y] = mm(at);
    let mut n = list(key, [quote(name), list("at", [x, y, num(0.)]), effects, fresh()]);
    match key {
        "label" => {}
        "netclass_flag" => {
            n.items_mut().insert(2, list("shape", [atom("round")]));
            n.items_mut().insert(2, list("length", [num(2.54)]));
        }
        _ => n.items_mut().insert(2, list("shape", [atom(shape)])),
    }
    point_to(&mut n, at, turn);
    align(&mut n, UPWARDS, matches!(key, "label" | "netclass_flag").then_some(1));
    if key == "global_label" {
        n.items_mut().push(page_numbers(at));
        arrange(&mut n, ratios);
    }
    n
}

/// Where a text box's words begin when they become a label, and the way that points.
fn from_box(n: &Sexpr, more: i64, grid: f64) -> Option<(Point, i64)> {
    let ([x, y], [w, h]) = (at(n)?, n.xy("size")?.map(iu));
    let margin = |i: usize| n.get("margins").and_then(|m| m.num(i)).map_or(MARGIN, iu);
    let (a, b) = ([x + margin(0) - more, y + margin(1) - more], [x + w - margin(2) + more, y + h - margin(3) + more]);
    let middle = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
    let (p, turn) = match (matches!(angle(n), 90 | 270), aligned(n, ACROSS) == Some(1)) {
        (true, true) => ([middle[0], a[1]], 270),
        (true, false) => ([middle[0], b[1]], 90),
        (false, true) => ([b[0], middle[1]], 180),
        (false, false) => ([a[0], middle[1]], 0),
    };
    let step = grid * 1e4;
    Some((if step > 0. { p.map(|v| ((v as f64 / step).round() * step).round() as i64) } else { p }, turn))
}
/// The box around the words of `n`, with room for them all.
fn around(n: &Sexpr, words: &str, ratios: &Ratios) -> Option<[Point; 2]> {
    let (p, [w, h], [_, high, pen]) = (at(n)?, sized(n, words), letters(n));
    let mut x = match aligned(n, ACROSS) {
        Some(0) => 0,
        Some(_) => -w,
        None => -w / 2,
    };
    let mut y = match aligned(n, UPWARDS) {
        Some(0) => 0,
        Some(_) => -h,
        None => -h / 2,
    };
    // A label's words stand off from where it connects.
    let off = match (n.key(), n.get("shape").map(|s| s.arg(0)).as_deref()) {
        ("label", _) => {
            y -= part(ratios.offset, high) + pen;
            0
        }
        ("global_label", Some("input" | "bidirectional" | "tri_state")) => part(ratios.label, high) + high * 3 / 4,
        ("global_label", _) => part(ratios.label, high),
        ("hierarchical_label", _) => part(ratios.offset, high) + high,
        _ => 0,
    };
    let back = aligned(n, ACROSS) == Some(1);
    x += if back { -off } else { off };
    let mut a = [x - MARGIN, y - MARGIN];
    let mut b = [x + w + MARGIN, y + h + MARGIN];
    let spare = part(0.75, high) / 20;
    if back { a[0] -= spare } else { b[0] += spare }
    if matches!(angle(n), 90 | 270) {
        (a, b) = ([a[1], -b[0]], [b[1], -a[0]]);
    }
    Some([[p[0] + a[0], p[1] + a[1]], [p[0] + b[0], p[1] + b[1]]])
}

/// `n` as another kind of text. `None` when it is of that kind.
fn become_other(n: &Sexpr, to: Becomes, grid: f64, letter: f64, ratios: &Ratios) -> R<Option<Sexpr>> {
    let (from, to) = (n.key(), key(to));
    let same = from == to || is_flag(n) && to == "netclass_flag";
    let named = is_label(n);
    if same {
        return Ok(None);
    }
    if !named && !is_flag(n) && !matches!(from, "text" | "text_box") {
        return Err("Select only labels and texts".into());
    }
    let words = if is_flag(n) { EMPTY.to_owned() } else if named { text_vars::plain(&n.arg(0)) } else { n.arg(0) };
    let mut p = at(n).ok_or("Missing position")?;
    let mut effects = n.get("effects").cloned().unwrap_or_else(|| list("effects", [plain_font(1.27)]));
    effects.items_mut().retain(|c| c.key() != "render_cache");
    let mut turn = if named || is_flag(n) { angle(n) } else { 0 };
    let becomes_label = !matches!(to, "text" | "text_box");
    if from == "text_box" {
        let more = if becomes_label && to != "netclass_flag" { part(ratios.label, letters(n)[1]) } else { 0 };
        (p, turn) = from_box(n, more, grid).ok_or("Missing size")?;
    }
    if !becomes_label {
        let upright = matches!(angle(n), 90 | 270);
        let mut new = list(to, [quote(&words), list("exclude_from_sim", [atom("no")])]);
        let turn = num(if upright { 90. } else { 0. });
        let place = |p: Point| {
            let [x, y] = mm(p);
            list("at", [x, y, turn])
        };
        if to == "text" {
            new.items_mut().push(place(p));
        } else {
            let [a, b] = around(n, &words, ratios).ok_or("Missing position")?;
            new.items_mut().extend([
                place(a),
                list("size", mm([b[0] - a[0], b[1] - a[1]])),
                list("margins", [MARGIN; 4].map(|m| num(m as f64 / 1e4))),
                list("stroke", [list("width", [num(0.)]), list("type", [atom("default")])]),
                list("fill", [list("type", [atom("none")])]),
            ]);
        }
        new.items_mut().extend([effects, fresh()]);
        return Ok(Some(new));
    }
    // A local label's words run away from its wire, the others' have their shape towards it.
    if named && (from == "label" || to == "label") && to != "netclass_flag" {
        turn += 180;
    }
    let shape = match from {
        "label" => "input".into(),
        _ if named => n.get("shape").map_or("input".into(), |s| s.arg(0)),
        _ => "passive".into(),
    };
    let name = if to == "netclass_flag" { String::new() } else { net_name(&words) };
    let mut new = label(to, &name, &shape, p, turn, effects, ratios);
    let had: Vec<Sexpr> = n.all("property").filter(|f| !pages(f)).cloned().collect();
    let own_place = !had.is_empty() && !n.flag("fields_autoplaced");
    let class = had.iter().any(|f| f.arg(0) == "Netclass");
    new.items_mut().extend(had);
    if to == "netclass_flag" && !class {
        // The words of a label name a net, which is no class.
        let [x, y] = mm(p);
        let class = if named { "" } else { &words };
        new.items_mut().push(list("property", [quote("Netclass"), quote(class), list("at", [x, y, num(0.)]), list("effects", [plain_font(letter), list("justify", [atom("left")])])]));
    }
    if !own_place {
        arrange(&mut new, ratios);
    }
    Ok(Some(new))
}

/// The point that KiCad has an item by.
fn anchor(n: &Sexpr) -> Option<XY> {
    let first = |n: &Sexpr| n.get("pts").and_then(|p| p.xy("xy"));
    match n.key() {
        "symbol" | "sheet" | "label" | "global_label" | "hierarchical_label" | "netclass_flag" | "directive_label" | "text" | "text_box" | "junction" | "no_connect" | "image" => n.xy("at"),
        "rectangle" => n.xy("start"),
        "circle" | "ellipse" => n.xy("center"),
        "polyline" | "bezier" => first(n),
        "rule_area" => first(n.get("polyline")?),
        "arc" => {
            let [a, m, b] = [n.xy("start")?, n.xy("mid")?, n.xy("end")?];
            let (u, v) = ([m[0] - a[0], m[1] - a[1]], [b[0] - a[0], b[1] - a[1]]);
            let d = 2. * (u[0] * v[1] - u[1] * v[0]);
            let (uu, vv) = (u[0] * u[0] + u[1] * u[1], v[0] * v[0] + v[1] * v[1]);
            (d.abs() > 1e-9).then(|| [a[0] + (v[1] * uu - u[1] * vv) / d, a[1] + (u[0] * vv - v[0] * uu) / d])
        }
        _ => None,
    }
}
/// The justification, and the angle of a field.
fn swap_look(a: &mut Sexpr, b: &mut Sexpr) {
    for pair in [ACROSS, UPWARDS] {
        let (i, j) = (aligned(a, pair), aligned(b, pair));
        align(a, pair, j);
        align(b, pair, i);
    }
}
/// The fields of labels that have just taken each other's place and way.
fn swap_fields(a: &mut Sexpr, b: &mut Sexpr, quarters: i64) {
    let (Some(p), Some(q)) = (at(a), at(b)) else { return };
    for f in fields(a) {
        match b.items_mut().iter_mut().find(|g| g.key() == "property" && g.arg(0) == f.arg(0)) {
            Some(g) => {
                let (Some(x), Some(y)) = (at(f), at(g)) else { continue };
                let (i, j) = (angle(f), angle(g));
                put_at(f, [p[0] + y[0] - q[0], p[1] + y[1] - q[1]], j);
                put_at(g, [q[0] + x[0] - p[0], q[1] + x[1] - p[1]], i);
                swap_look(f, g);
            }
            None => (0..quarters).for_each(|_| turn_text(f, &quarter(p))),
        }
    }
    for g in fields(b).filter(|g| a.all("property").all(|f| f.arg(0) != g.arg(0))) {
        (0..(4 - quarters) % 4).for_each(|_| turn_text(g, &quarter(q)));
    }
}
/// A symbol standing like `like`. Its fields go round with it.
fn stand(n: &mut Sexpr, like: &Stance, mirror: Option<Sexpr>) {
    let Some(was) = Stance::of(n) else { return };
    let now = Stance { at: was.at, angle: like.angle, mirror: like.mirror };
    let ([a, b], c) = ([[1, 0], [0, 1]].map(|p| was.turned(p)), was.at.map(iu));
    for f in fields(n) {
        let Some(p) = at(f) else { continue };
        let d = [p[0] - c[0], p[1] - c[1]];
        let off = now.turned([d[0] * a[0] + d[1] * a[1], d[0] * b[0] + d[1] * b[1]]);
        let turn = angle(f);
        put_at(f, [c[0] + off[0], c[1] + off[1]], turn);
    }
    n.set(list("at", [num(now.at[0]), num(now.at[1]), num(now.angle)]));
    n.items_mut().retain(|c| c.key() != "mirror");
    if let Some(m) = mirror {
        let i = n.items().iter().position(|c| c.key() == "at").map_or(1, |i| i + 1);
        n.items_mut().insert(i, m);
    }
}
/// Two items in each other's place.
fn swap(a: &mut Sexpr, b: &mut Sexpr) -> R<()> {
    let (Some(p), Some(q)) = (anchor(a), anchor(b)) else { return Err("These items have no place to swap".into()) };
    // To the hundred nanometres that a schematic is kept in.
    let by = [0, 1].map(|i| ((q[i] - p[i]) * 1e4).round() / 1e4);
    shift(a, by);
    shift(b, by.map(|v| -v));
    if a.key() != b.key() && !(is_flag(a) && is_flag(b)) {
        return Ok(());
    }
    if is_label(a) || is_flag(a) {
        let (Some(p), Some(q)) = (at(a), at(b)) else { return Ok(()) };
        let (i, j) = (angle(a), angle(b));
        let look = |n: &Sexpr| aligned(n, UPWARDS);
        let (u, v) = (look(a), look(b));
        point_to(a, p, j);
        point_to(b, q, i);
        align(a, UPWARDS, v);
        align(b, UPWARDS, u);
        swap_fields(a, b, ((j - i) / 90).rem_euclid(4));
    } else if matches!(a.key(), "text" | "text_box") {
        swap_look(a, b);
    } else if a.key() == "symbol" && a.get("lib_id").map(|l| l.arg(0)) == b.get("lib_id").map(|l| l.arg(0)) {
        let (Some(x), Some(y)) = (Stance::of(a), Stance::of(b)) else { return Ok(()) };
        let (m, n) = (a.get("mirror").cloned(), b.get("mirror").cloned());
        stand(a, &y, n);
        stand(b, &x, m);
    }
    Ok(())
}

impl Doc {
    /// A new label with the project's letters, or a class flag.
    pub(in crate::engine::blood) fn new_label(&self, kind: LabelKind, text: &str, at: XY, turn: f64, shape: &str) -> Sexpr {
        let ratios = self.ratios();
        if kind == LabelKind::Flag {
            let mut n = self.class_flag(at, text);
            labels::turn(&mut n, at, (turn / 90.).round() as i64, &ratios);
            return n;
        }
        let effects = list("effects", [plain_font(self.letter())]);
        label(key(Becomes::Label(kind)), &filed_name(text), if shape.is_empty() { "input" } else { shape }, at.map(iu), turn.round() as i64, effects, &ratios)
    }
    pub(in crate::engine::blood) fn change_texts(&self, ids: &[u64], to: Becomes, grid: f64) -> R<Batch> {
        let (ratios, letter, mut batch) = (self.ratios(), self.letter(), Batch::default());
        for &id in ids {
            let t = self.get(id)?;
            if let Some(new) = become_other(&self.expression(t)?, to, grid, letter, &ratios)? {
                batch.gone.push(t);
                batch.put.push(new);
            }
        }
        if batch.put.is_empty() {
            return Err("There is no other label or text in the selection to change".into());
        }
        Ok(batch)
    }

    /// Each item goes to the place of the next, in the order in which they were chosen.
    pub(in crate::engine::blood) fn swap_places(&self, ids: &[u64]) -> R<Batch> {
        let few = || Err("Select two or more items to swap their places".into());
        let all = ids.iter().map(|&id| self.get(id)).collect::<R<Vec<_>>>()?;
        if all.iter().any(|t| t.kind == KB_ITEM_SHEET_PIN) {
            if all.iter().any(|t| t.kind != KB_ITEM_SHEET_PIN || t.parent != all[0].parent) {
                return Err("Sheet pins only change places with pins of the same sheet".into());
            }
            return if all.len() < 2 { few() } else { self.swap_pins(&all) };
        }
        let mut items = vec![];
        for t in all {
            let n = self.expression(t)?;
            if anchor(&n).is_some() && !n.flag("locked") {
                items.push(n);
            }
        }
        if items.len() < 2 {
            return few();
        }
        let was = items.clone();
        for i in 1..items.len() {
            let (a, b) = items.split_at_mut(i);
            swap(&mut a[i - 1], &mut b[0])?;
        }
        // What a sheet leaves unconnected goes along with it.
        let mut moved = vec![];
        for (old, new) in was.iter().zip(&items).filter(|(n, _)| n.key() == "sheet") {
            moved.extend(old.all("pin").zip(new.all("pin")).filter_map(|(a, b)| Some((at(a)?, at(b)?))));
        }
        self.follow(&moved, &mut items)?;
        Ok(Batch { made: (0..was.len()).collect(), put: items, ..Batch::default() })
    }
    fn swap_pins(&self, pins: &[Raw]) -> R<Batch> {
        let sheet = *self.items.get(pins[0].parent as usize).ok_or("The pin has no sheet")?;
        let mut n = self.expression(sheet)?;
        let place = |n: &Sexpr, t: &Raw| {
            let uuid = uuid_text(t.uuid_hi, t.uuid_lo);
            n.items().iter().position(|p| p.key() == "pin" && p.get("uuid").is_some_and(|u| u.arg(0).eq_ignore_ascii_case(&uuid))).ok_or("The pin is not on its sheet")
        };
        let own: Vec<usize> = pins.iter().map(|t| place(&n, t)).collect::<Result<_, _>>()?;
        let ends = |n: &Sexpr| own.iter().map(|&i| at(&n.items()[i]).map(|p| (p, angle(&n.items()[i])))).collect::<Option<Vec<_>>>().ok_or("Missing position");
        let was = ends(&n)?;
        let mut now = was.clone();
        now.rotate_left(1);
        for (&i, &(p, turn)) in own.iter().zip(&now) {
            turn_pin(&mut n.items_mut()[i], p, turn);
        }
        let mut put = vec![n];
        self.follow(&was.iter().zip(&now).map(|(a, b)| (a.0, b.0)).collect::<Vec<_>>(), &mut put)?;
        Ok(Batch { put, made: vec![0], ..Batch::default() })
    }
    /// Marks for no connection at one of these places go to the other.
    fn follow(&self, moved: &[(Point, Point)], put: &mut Vec<Sexpr>) -> R<()> {
        for (t, _) in self.items.iter().zip(&self.ids).filter(|_| !moved.is_empty()) {
            if t.parent != KB_NONE || t.uuid_hi == 0 && t.uuid_lo == 0 {
                continue;
            }
            let place = [t.at_x / 100, t.at_y / 100];
            let Some((_, to)) = moved.iter().find(|m| m.0 == place && m.0 != m.1) else { continue };
            let mut n = self.expression(*t)?;
            if n.key() == "no_connect" && put.iter().all(|p| p.get("uuid") != n.get("uuid")) {
                n.set(list("at", mm(*to)));
                put.push(n);
            }
        }
        Ok(())
    }

    /// The nets in a bus by their names on this sheet, and the point of it nearest to `near`.
    pub(in crate::engine::blood) fn bus_nets(&mut self, id: u64, near: XY) -> R<(XY, Vec<String>)> {
        if self.get(id)?.kind != KB_ITEM_BUS {
            return Err("Select a bus to lead a net out of it".into());
        }
        let [a, b] = self.lines_of(&[id])?[0].1;
        let v = [b[0] - a[0], b[1] - a[1]];
        let t = (((near[0] - a[0]) * v[0] + (near[1] - a[1]) * v[1]) / (v[0] * v[0] + v[1] * v[1])).clamp(0., 1.);
        let at = [0, 1].map(|i| ((a[i] + v[i] * t) * 1e4).round() / 1e4);
        let nets = self.sheet_nets()?.inside(id);
        if nets.is_empty() { Err("This bus has no name that says which nets are in it".into()) } else { Ok((at, nets)) }
    }
    /// An entry on a bus, 100 mil each way.
    pub(in crate::engine::blood) fn entry(&self, at: XY, size: XY) -> Sexpr {
        let line = list("stroke", [list("width", [num(0.)]), list("type", [atom("default")])]);
        list("bus_entry", [list("at", at.map(num)), list("size", size.map(num)), line, fresh()])
    }
}

#[cfg(test)]
#[path = "relabel_tests.rs"]
mod tests;
