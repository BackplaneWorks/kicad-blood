//! What pads and vias have beyond one shape and one hole: copper that differs from layer to layer,
//! backdrills, and the countersinks and counterbores that `KiCad` calls post-machining.
use super::board_edits::{self, depth};
use super::pads::{IN_LAYER, ORDER, put};
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use serde::{Deserialize, Serialize};

/// How the copper differs, and the word in the file.
pub const MODES: [&str; 3] = ["alike on all layers", "front, inner and back", "of its own on each layer"];
const MODE_WORDS: [&str; 3] = ["", "front_inner_back", "custom"];
/// All inner layers together, as the file has it.
pub const INNER: &str = "Inner";
pub const FINISHES: [&str; 3] = ["none", "countersink", "counterbore"];

/// In a file, in this order.
pub(super) const VIA: [&str; 23] = [
    "at", "size", "drill", "backdrill", "tertiary_drill", "front_post_machining", "back_post_machining", "layers", "remove_unused_layers",
    "keep_end_layers", "start_end_only", "locked", "free", "zone_layer_connections", "tenting", "capping", "covering", "plugging", "filling",
    "padstack", "teardrops", "net", "uuid",
];

/// The layers a stack of this mode has besides the front, which is the pad's or via's own.
pub fn layers(mode: usize, copper: &[String]) -> Vec<String> {
    match mode {
        0 => vec![],
        1 => vec![INNER.into(), "B.Cu".into()],
        _ => copper.iter().skip(1).cloned().collect(),
    }
}
pub(super) fn mode(n: &Sexpr) -> usize {
    n.at(&["padstack", "mode"]).and_then(|m| MODE_WORDS.iter().position(|w| *w == m.arg(0))).unwrap_or(0)
}
pub(super) fn all(n: &Sexpr) -> impl Iterator<Item = &Sexpr> {
    n.get("padstack").into_iter().flat_map(|p| p.all("layer"))
}
pub(super) fn all_mut(n: &mut Sexpr) -> impl Iterator<Item = &mut Sexpr> {
    n.get_mut("padstack").into_iter().flat_map(|p| p.items_mut().iter_mut().filter(|c| c.key() == "layer"))
}

/// What a pad or via has at the front, as a layer of a stack.
fn front_as(n: &Sexpr, name: &str) -> Sexpr {
    let mut l = list("layer", [quote(name)]);
    if n.key() != "pad" {
        l.items_mut().extend(n.get("size").cloned());
        return l;
    }
    l.items_mut().push(list("shape", [atom(&n.arg(2))]));
    for key in &IN_LAYER[1..] {
        let own = if *key == "offset" { n.at(&["drill", "offset"]) } else { n.get(key) };
        put(&mut l, &IN_LAYER, key, own.cloned());
    }
    l
}
/// The copper off the hole, which a pad keeps in its drill.
pub(super) fn put_offset(n: &mut Sexpr, new: Option<Sexpr>) {
    let mut drill = n.get("drill").cloned().unwrap_or_else(|| list("drill", []));
    put(&mut drill, &["offset"], "offset", new);
    let empty = drill.items().len() < 2;
    put(n, &ORDER, "drill", (!empty).then_some(drill));
}
/// The other way round.
fn put_front(n: &mut Sexpr, l: &Sexpr) {
    if n.key() != "pad" {
        put(n, &VIA, "size", l.get("size").cloned());
        return;
    }
    if let Some(s) = l.get("shape") {
        n.items_mut()[3] = atom(&s.arg(0));
    }
    for key in &IN_LAYER[1..] {
        let new = l.get(key).cloned();
        if *key == "offset" { put_offset(n, new) } else { put(n, &ORDER, key, new) }
    }
}

/// Gives it a stack of this mode, or none. `copper` is all of it from the front. A new layer is
/// like the inner ones were, or else like the front.
pub(super) fn set_mode(n: &mut Sexpr, to: usize, copper: &[String]) {
    let order: &[&str] = if n.key() == "pad" { &ORDER } else { &VIA };
    let new = (to > 0).then(|| {
        let made = layers(to, copper).into_iter().map(|name| {
            let old = |w: &str| all(n).find(|l| l.arg(0) == w).cloned();
            let mut l = old(&name).or_else(|| old(INNER)).unwrap_or_else(|| front_as(n, &name));
            l.items_mut()[1] = quote(&name);
            l
        });
        list("padstack", std::iter::once(list("mode", [atom(MODE_WORDS[to])])).chain(made))
    });
    put(n, order, "padstack", new);
}
/// After its layers have got the names of the other side: the back's copper is the front's now.
pub(super) fn turn_over(n: &mut Sexpr) {
    let Some(mut stack) = n.get("padstack").cloned() else { return };
    // An omitted back inherits Inner. A via layer without a size is omitted too.
    // Keep Inner in the stack as it still supplies the internal layers after flipping.
    let front = stack.items().iter().position(|l| l.key() == "layer" && l.arg(0) == "F.Cu");
    let usable = |l: &Sexpr| n.key() == "pad" || l.get("size").is_some();
    let new = front.map(|at| stack.items_mut().remove(at)).filter(usable)
        .or_else(|| stack.all("layer").find(|l| l.arg(0) == INNER && usable(l)).cloned());
    let Some(new) = new else { return };
    // Some files name the front in it as well, which is now the back.
    stack.items_mut().retain(|l| l.key() != "layer" || l.arg(0) != "B.Cu");
    stack.items_mut().push(front_as(n, "B.Cu"));
    stack.items_mut()[1..].sort_by_key(|l| if l.key() == "layer" && l.arg(0) != INNER { depth(&l.arg(0)) } else { 0 });
    put_front(n, &new);
    n.set(stack);
}

/// The widening of a hole at one side of the board.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finish {
    /// A counterbore, which has a depth. A countersink has an angle.
    pub bore: bool,
    pub size: f64,
    pub depth: f64,
    pub angle: f64,
}
impl Finish {
    /// `KiCad` starts with this angle and leaves the rest at 0.
    pub fn usual(bore: bool, hole: f64) -> Self {
        Self { bore, size: rounded(hole * 2.), depth: if bore { 0.2 } else { 0. }, angle: if bore { 0. } else { 82. } }
    }
    pub fn other(&self, bore: bool) -> Self {
        Self { size: self.size, ..Self::usual(bore, 0.) }
    }
}
/// What is done to a hole after it is drilled, from the front and from the back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Machining {
    /// The diameter and the last layer that is cut.
    pub drills: [Option<(f64, String)>; 2],
    pub ends: [Option<Finish>; 2],
}
const SIDES: [&str; 2] = ["F.Cu", "B.Cu"];
const SLOTS: [&str; 2] = ["backdrill", "tertiary_drill"];
const ENDS: [&str; 2] = ["front_post_machining", "back_post_machining"];

fn rounded(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}
/// The slot with the drill from this side. Where it starts tells, not which of the two it is.
fn slot(n: &Sexpr, side: usize) -> Option<&'static str> {
    SLOTS.into_iter().find(|s| n.get(s).and_then(|d| d.get("layers")).is_some_and(|l| l.arg(0) == SIDES[side]))
}
impl Machining {
    pub fn read(n: &Sexpr) -> Self {
        let of = |n: &Sexpr, key: &str| n.get(key).and_then(|v| v.num(0)).unwrap_or(0.);
        Self {
            drills: [0, 1].map(|side| {
                let d = n.get(slot(n, side)?)?;
                Some((of(d, "size"), d.get("layers")?.arg(1)))
            }),
            ends: ENDS.map(|key| {
                let e = n.get(key)?;
                Some(Finish { bore: e.arg(0) == "counterbore", size: of(e, "size"), depth: of(e, "depth"), angle: of(e, "angle") })
            }),
        }
    }
    /// The size of a new backdrill, for a hole of this diameter.
    pub fn usual(hole: f64, side: usize) -> (f64, String) {
        (rounded(hole * 1.1), SIDES[side].into())
    }
    pub(super) fn write(&self, was: &Self, n: &mut Sexpr) {
        let order: &[&str] = if n.key() == "pad" { &ORDER } else { &VIA };
        for side in 0..2 {
            if self.drills[side] != was.drills[side] {
                let old = slot(n, side);
                let free = |s: &&str| n.get(s).is_none();
                // Its own place, unless the drill of the other side is there.
                let key = old.or_else(|| [SLOTS[side], SLOTS[1 - side]].into_iter().find(free)).unwrap_or(SLOTS[side]);
                let new = self.drills[side].as_ref().map(|(size, to)| list(key, [list("size", [num(*size)]), list("layers", [quote(SIDES[side]), quote(to)])]));
                if new.is_some() || old.is_some() {
                    put(n, order, key, new);
                }
            }
            if self.ends[side] != was.ends[side] {
                let new = self.ends[side].as_ref().map(|e| {
                    let some = |key: &str, v: f64| (v > 0.).then(|| list(key, [num(v)]));
                    let parts = [some("size", e.size), some("depth", e.depth), some("angle", e.angle)];
                    list(ENDS[side], std::iter::once(atom(FINISHES[1 + usize::from(e.bore)])).chain(parts.into_iter().flatten()))
                });
                put(n, order, ENDS[side], new);
            }
        }
    }
    /// For the side panel. `through` for a hole that can be drilled out; a drill that is there can always be taken away.
    pub(super) fn rows(&self, through: bool) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = vec![];
        let mut add = |k: &str, v: &str| out.push((k.into(), v.into()));
        let long = |v: f64| num(v).text();
        for side in 0..2 {
            if through || self.drills[side].is_some() {
                add(DRILLED[side], if self.drills[side].is_some() { "yes" } else { "no" });
            }
            if let Some((size, to)) = &self.drills[side] {
                add(WIDE[side], &long(*size));
                add(CUT[side], to);
            }
        }
        for side in 0..2 {
            add(END[side], FINISHES[self.ends[side].as_ref().map_or(0, |e| 1 + usize::from(e.bore))]);
            if let Some(e) = &self.ends[side] {
                add(END_SIZE[side], &long(e.size));
                if e.bore { add(END_DEPTH[side], &long(e.depth)) } else { add(END_ANGLE[side], &format!("{}°", long(e.angle))) }
            }
        }
        out
    }
    /// Whether it is one of these rows, which then has this value.
    pub(super) fn change(&mut self, key: &str, value: &str, hole: f64, copper: &[String]) -> R<bool> {
        let was = self.clone();
        let side_of = |all: &[&str; 2]| all.iter().position(|k| *k == key);
        if let Some(side) = side_of(&DRILLED) {
            self.drills[side] = if board_edits::yes(value)? { self.drills[side].take().or_else(|| Some(Machining::usual(hole, side))) } else { None };
        } else if let Some(side) = side_of(&WIDE) {
            self.drills[side].as_mut().ok_or("There is no backdrill from there")?.0 = board_edits::positive(value)?;
        } else if let Some(side) = side_of(&CUT) {
            self.drills[side].as_mut().ok_or("There is no backdrill from there")?.1 = value.into();
        } else if let Some(side) = side_of(&END) {
            let to = FINISHES.iter().position(|c| c.eq_ignore_ascii_case(value)).ok_or_else(|| format!("{key} is one of: {}", FINISHES.join("; ")))?;
            self.ends[side] = (to > 0).then(|| match &self.ends[side] {
                Some(e) if e.bore == (to == 2) => e.clone(),
                Some(e) => e.other(to == 2),
                None => Finish::usual(to == 2, hole),
            });
        } else if let Some(side) = side_of(&END_SIZE) {
            self.ends[side].as_mut().ok_or("The hole has no finish there")?.size = board_edits::positive(value)?;
        } else if let Some(side) = side_of(&END_DEPTH) {
            self.ends[side].as_mut().filter(|e| e.bore).ok_or("There is no counterbore there")?.depth = board_edits::length(value)?;
        } else if let Some(side) = side_of(&END_ANGLE) {
            let v = value.trim_end_matches('°').trim_end().parse().map_err(|_| format!("{value} is not an angle"))?;
            self.ends[side].as_mut().filter(|e| !e.bore).ok_or("There is no countersink there")?.angle = v;
        } else {
            return Ok(false);
        }
        if *self != was {
            self.check(hole, copper)?;
        }
        Ok(true)
    }
    pub fn check(&self, hole: f64, copper: &[String]) -> R<()> {
        for (size, to) in self.drills.iter().flatten() {
            units(*size)?;
            if *size < hole {
                return Err("A backdrill is not smaller than the hole".into());
            }
            if !copper.contains(to) {
                return Err(format!("{to} is not a copper layer here"));
            }
        }
        for e in self.ends.iter().flatten() {
            units(e.size)?;
            units(e.depth)?;
            if e.size < hole {
                return Err(format!("A {} is not smaller than the hole", FINISHES[1 + usize::from(e.bore)]));
            }
            if e.bore && e.depth < 0. {
                return Err("The depth of a counterbore cannot be below zero".into());
            }
            if !e.bore && !(0. ..180.).contains(&e.angle) {
                return Err("The angle of a countersink is from 0 to 180°".into());
            }
        }
        Ok(())
    }
}

// ---- What a via offers in Properties ----

const TYPES: [&str; 4] = ["through", "blind", "buried", "micro"];
const KEPT: [&str; 4] = ["all copper layers", "front, back and connected layers", "connected layers only", "front and back only"];
const SETTING: [&str; 3] = ["as the board has it", "yes", "no"];
const TYPE: &str = "Via type";
const FROM: [&str; 2] = ["From layer", "To layer"];
const COPPER: &str = "Copper on";
const STACK: &str = "Sizes";
const SIZE_ON: &str = "Size, ";
const DRILLED: [&str; 2] = ["Backdrill from the front", "Backdrill from the back"];
const WIDE: [&str; 2] = ["Front backdrill size", "Back backdrill size"];
const CUT: [&str; 2] = ["Front backdrill cuts to", "Back backdrill cuts to"];
const END: [&str; 2] = ["Front hole finish", "Back hole finish"];
const END_SIZE: [&str; 2] = ["Front finish size", "Back finish size"];
const END_DEPTH: [&str; 2] = ["Front finish depth", "Back finish depth"];
const END_ANGLE: [&str; 2] = ["Front finish angle", "Back finish angle"];
/// The name, the key in the file and the side in it, if it has sides.
const COVERS: [(&str, &str, Option<usize>); 8] = [
    ("Front tented", "tenting", Some(0)), ("Back tented", "tenting", Some(1)),
    ("Front covered", "covering", Some(0)), ("Back covered", "covering", Some(1)),
    ("Front plugged", "plugging", Some(0)), ("Back plugged", "plugging", Some(1)),
    ("Capped", "capping", None), ("Filled", "filling", None),
];
const FOLLOWS: &str = "Takes the net it touches";

/// What a property of a via can be, where that is a list. `copper` is from the front.
pub(crate) fn choices(key: &str, copper: &[String]) -> Vec<String> {
    let of = |all: &[&str]| all.iter().map(|c| c.to_string()).collect();
    match key {
        TYPE => of(&TYPES),
        COPPER => of(&KEPT),
        STACK => of(&MODES),
        FOLLOWS => of(&["yes", "no"]),
        _ if FROM.contains(&key) || CUT.contains(&key) => copper.to_vec(),
        _ if DRILLED.contains(&key) => of(&["yes", "no"]),
        _ if END.contains(&key) => of(&FINISHES),
        _ if COVERS.iter().any(|c| c.0 == key) => of(&SETTING),
        _ => vec![],
    }
}
/// 0 as the board has it, 1 yes, 2 no.
fn cover(n: &Sexpr, key: &str, side: Option<usize>) -> usize {
    let word = |w: String| match w.as_str() { "yes" => 1, "no" => 2, _ => 0 };
    let Some(c) = n.get(key) else { return 0 };
    let Some(side) = side else { return word(c.arg(0)) };
    let name = ["front", "back"][side];
    if let Some(s) = c.get(name) {
        return word(s.arg(0));
    }
    // Older files name the sides that have it.
    let words: Vec<String> = c.items()[1..].iter().filter(|w| w.items().is_empty()).map(Sexpr::text).collect();
    if words.is_empty() { 0 } else if words.iter().any(|w| w == name) { 1 } else { 2 }
}
fn put_cover(n: &mut Sexpr, key: &str, side: Option<usize>, to: usize) {
    const WORDS: [&str; 3] = ["none", "yes", "no"];
    let new = match side {
        None => (to > 0).then(|| list(key, [atom(WORDS[to])])),
        Some(side) => {
            let mut both = [0, 1].map(|s| cover(n, key, Some(s)));
            both[side] = to;
            (both != [0, 0]).then(|| list(key, [list("front", [atom(WORDS[both[0]])]), list("back", [atom(WORDS[both[1]])])]))
        }
    };
    put(n, &VIA, key, new);
}
fn sort(n: &Sexpr) -> usize {
    n.items().iter().skip(1).find_map(|c| match c {
        Sexpr::Atom(a) => TYPES.iter().position(|t| t == a),
        Sexpr::List(_) => None,
    }).unwrap_or(0)
}
fn kept(n: &Sexpr) -> usize {
    match (n.flag("start_end_only"), n.flag("remove_unused_layers"), n.flag("keep_end_layers")) {
        (true, ..) => 3,
        (_, true, true) => 1,
        (_, true, _) => 2,
        _ => 0,
    }
}
fn on(name: &str) -> String {
    format!("{SIZE_ON}{}", if name == INNER { "inner layers" } else { name })
}

pub(super) fn properties(n: &Sexpr) -> Vec<(String, String)> {
    if n.key() != "via" {
        return vec![];
    }
    let mut out: Vec<(String, String)> = vec![];
    let mut add = |k: &str, v: &str| out.push((k.into(), v.into()));
    let sort = sort(n);
    let ends = [0, 1].map(|i| n.get("layers").map_or(String::new(), |l| l.arg(i)));
    add(TYPE, TYPES[sort]);
    if sort > 0 {
        add(FROM[0], &ends[0]);
        add(FROM[1], &ends[1]);
    }
    add(COPPER, KEPT[kept(n)]);
    add(STACK, MODES[mode(n)]);
    for l in all(n) {
        let name = l.arg(0);
        // Of a blind one the file has the others, too.
        if name == INNER || (depth(&ends[0])..=depth(&ends[1])).contains(&depth(&name)) {
            add(&on(&name), &l.get("size").map_or(String::new(), |s| s.arg(0)));
        }
    }
    for (key, value) in Machining::read(n).rows(sort == 0) {
        add(&key, &value);
    }
    for (name, key, side) in COVERS {
        add(name, SETTING[cover(n, key, side)]);
    }
    add(FOLLOWS, if n.flag("free") { "no" } else { "yes" });
    out
}

/// `buried` for boards whose format knows it. `copper` is from the front.
pub(super) fn set(n: &mut Sexpr, key: &str, value: &str, copper: &[String], buried: bool) -> R<bool> {
    if n.key() != "via" {
        return Ok(false);
    }
    let value = value.trim();
    let pick = |all: &[&str]| all.iter().position(|c| c.eq_ignore_ascii_case(value)).ok_or_else(|| format!("{key} is one of: {}", all.join("; ")));
    let hole = n.get("drill").and_then(|d| d.num(0)).unwrap_or(0.);
    let side_of = |all: &[&str; 2]| all.iter().position(|k| *k == key);
    if key == TYPE {
        let to = pick(&TYPES)?;
        n.items_mut().retain(|c| !matches!(c, Sexpr::Atom(a) if TYPES[1..].contains(&a.as_str())));
        if to > 0 {
            let word = if TYPES[to] == "buried" && !buried { "blind" } else { TYPES[to] };
            n.items_mut().insert(1, atom(word));
        } else {
            put(n, &VIA, "layers", Some(list("layers", SIDES.map(quote))));
        }
    } else if let Some(i) = side_of(&FROM) {
        if !copper.iter().any(|l| l == value) {
            return Err(format!("{value} is not a copper layer here"));
        }
        if sort(n) == 0 {
            return Err("A through via goes from the front to the back. Change its type first".into());
        }
        let mut ends = [0, 1].map(|i| n.get("layers").map_or(String::new(), |l| l.arg(i)));
        ends[i] = value.into();
        if ends[0] == ends[1] {
            return Err("A via needs two different layers".into());
        }
        ends.sort_by_key(|l| depth(l));
        put(n, &VIA, "layers", Some(list("layers", ends.iter().map(|l| quote(l)))));
    } else if key == COPPER {
        let to = pick(&KEPT)?;
        let yes = |key: &str, on: bool| Some(list(key, [atom(if on { "yes" } else { "no" })]));
        let less = to == 1 || to == 2;
        let forced = n.get("zone_layer_connections").cloned().unwrap_or_else(|| list("zone_layer_connections", []));
        n.items_mut().retain(|c| !matches!(c.text().as_str(), "remove_unused_layers" | "keep_end_layers"));
        put(n, &VIA, "remove_unused_layers", less.then(|| yes("remove_unused_layers", true)).flatten());
        put(n, &VIA, "keep_end_layers", less.then(|| yes("keep_end_layers", to == 1)).flatten());
        put(n, &VIA, "start_end_only", (to == 3).then(|| yes("start_end_only", true)).flatten());
        put(n, &VIA, "zone_layer_connections", (to > 0).then_some(forced));
    } else if key == STACK {
        let to = pick(&MODES)?;
        if to != mode(n) {
            set_mode(n, to, copper);
        }
    } else if key.starts_with(SIZE_ON) {
        let v = board_edits::positive(value)?;
        if v <= hole {
            return Err("The drill must be smaller than the via".into());
        }
        let l = all_mut(n).find(|l| on(&l.arg(0)) == key).ok_or("The via has no size of its own there")?;
        l.set(list("size", [num(v)]));
    } else if let Some((_, key, side)) = COVERS.iter().find(|c| c.0 == key) {
        let to = pick(&SETTING)?;
        if to != cover(n, key, *side) {
            put_cover(n, key, *side, to);
        }
    } else if key == FOLLOWS {
        let free = !board_edits::yes(value)?;
        n.items_mut().retain(|c| c.text() != "free");
        put(n, &VIA, "free", free.then(|| list("free", [atom("yes")])));
    } else {
        let was = Machining::read(n);
        let mut made = was.clone();
        if !made.change(key, value, hole, copper)? {
            return Ok(false);
        }
        if made != was {
            made.write(&was, n);
        }
    }
    Ok(true)
}
/// The smallest copper and the smallest widened hole, which its drill has to fit in.
pub(super) fn limits(n: &Sexpr) -> (f64, f64) {
    let m = Machining::read(n);
    let copper = all(n).filter_map(|l| l.get("size")?.num(0)).fold(f64::INFINITY, f64::min);
    let holes = m.drills.iter().flatten().map(|d| d.0).chain(m.ends.iter().flatten().map(|e| e.size).filter(|s| *s > 0.));
    (copper, holes.fold(f64::INFINITY, f64::min))
}

#[cfg(test)]
#[path = "padstack_tests.rs"]
mod tests;
