//! Bring parts on a board up to date with their footprint library, or give them another footprint.
//! What the board says of a part stays: its texts and fields, nets, links and own clearances.
use super::update_pcb::{on_back, property, said, word};
use super::*;
use crate::editors::text_style::{is_free, stand};
use crate::editors::sexpr::{Sexpr, list, num};
use std::collections::{BTreeMap, BTreeSet};

/// Set on pads and parts as often on the board as in the library, so an update leaves them.
const OWN: [&str; 14] = [
    "clearance", "solder_mask_margin", "solder_paste_margin", "solder_paste_margin_ratio", "zone_connect",
    "thermal_bridge_width", "thermal_bridge_angle", "thermal_gap", "thermal_width",
    "tenting", "covering", "plugging", "filling", "capping",
];
/// What comes from the library with the pads and the drawing: KiCad's choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Taking {
    /// The part goes to where its pads stay in place.
    pub in_place: bool,
    /// Texts and fields that the library does not have go away.
    pub extra: bool,
    /// Layers of texts, and which are shown.
    pub layers: bool,
    /// Sizes and styles of texts.
    pub looks: bool,
    pub places: bool,
    pub words: bool,
    pub attributes: bool,
    pub clearances: bool,
    pub models: bool,
    pub scale: bool,
}
impl Taking {
    /// As KiCad has them at first, to update parts or to give them another footprint.
    pub fn usual(another: bool) -> Self {
        Self {
            in_place: true, extra: false, clearances: true, models: true,
            layers: another, looks: another, places: another, words: another, attributes: another, scale: another,
        }
    }
}

/// A pad's ties to the board.
const TIES: [&str; 4] = ["uuid", "net", "pinfunction", "pintype"];
/// The fields that every part has.
const BOUND: [&str; 4] = ["Reference", "Value", "Datasheet", "Description"];
/// What a part has from its library besides drawing and pads.
const TAKEN: [&str; 7] = [
    "descr", "tags", "private_layers", "net_tie_pad_groups", "duplicate_pad_numbers_are_jumpers", "stackup", "embedded_fonts",
];

fn is_drawing(n: &Sexpr) -> bool {
    matches!(n.key(), "pad" | "zone" | "point" | "barcode" | "image" | "table" | "dimension")
        || n.key().starts_with("fp_") && n.key() != "fp_text"
}

/// A dimension's text has an id of its own.
fn nameless(n: &mut Sexpr) {
    if matches!(n, Sexpr::List(_)) {
        n.items_mut().retain(|c| c.key() != "uuid");
        n.items_mut().iter_mut().for_each(nameless);
    }
}

/// How the same thing is written in every file version. `turn` is the part's angle, which pads include.
fn even(n: &Sexpr, turn: f64) -> Sexpr {
    let kind = n.key().to_owned();
    let head = if kind == "pad" { 4 } else { 1 };
    let mut out: Vec<Sexpr> = n.items().iter().take(head).cloned().collect();
    let mut rest: Vec<Sexpr> = vec![];
    for c in n.items().iter().skip(head) {
        let key = c.key();
        if TIES.contains(&key) || kind == "pad" && OWN.contains(&key) || matches!(key, "tstamp" | "render_cache" | "zone_layer_connections" | "status") {
            continue;
        }
        let one = |v: &str| c.items().len() == 2 && c.arg(0) == v;
        match key {
            "locked" | "remove_unused_layers" | "keep_end_layers" if one("no") => continue,
            "locked" => continue,
            "at" if kind == "pad" => {
                let mut angle = (c.num(2).unwrap_or(0.) - turn).rem_euclid(360.);
                match n.arg(2).as_str() {
                    "circle" => angle = 0.,
                    "rect" | "oval" | "roundrect" => angle = angle.rem_euclid(180.),
                    _ => {}
                }
                let whole = if matches!(n.arg(2).as_str(), "rect" | "oval" | "roundrect") { 180. } else { 360. };
                if whole - angle < 0.001 {
                    angle = 0.;
                }
                rest.push(list("at", [num(c.num(0).unwrap_or(0.)), num(c.num(1).unwrap_or(0.)), num(angle)]));
            }
            "padstack" => {
                let mut c = c.clone();
                for l in c.items_mut().iter_mut().filter(|l| l.key() == "layer") {
                    l.items_mut().retain(|c| !OWN.contains(&c.key()));
                }
                rest.push(c);
            }
            "layers" => {
                let mut names: Vec<_> = c.items()[1..].to_vec();
                names.sort_by_key(Sexpr::text);
                rest.push(list("layers", names));
            }
            "width" if kind.starts_with("fp_") => rest.push(list("stroke", [num(c.num(0).unwrap_or(0.)), Sexpr::Atom("solid".into())])),
            "stroke" if kind.starts_with("fp_") => {
                let style = Some(word(c, "type")).filter(|t| !t.is_empty() && t != "default").unwrap_or("solid".into());
                rest.push(list("stroke", [num(c.get("width").and_then(|w| w.num(0)).unwrap_or(0.)), Sexpr::Atom(style)]));
            }
            "fill" if kind.starts_with("fp_") => {
                if !matches!(c.arg(0).as_str(), "none" | "no") {
                    rest.push(list("fill", [Sexpr::Atom("yes".into())]));
                }
            }
            _ => {
                let mut c = c.clone();
                nameless(&mut c);
                rest.push(c);
            }
        }
    }
    // Old files fill a polygon without saying so.
    if kind == "fp_poly" && n.get("fill").is_none() {
        rest.push(list("fill", [Sexpr::Atom("yes".into())]));
    }
    // A rectangle that was turned by an odd angle is saved as a polygon.
    if kind == "fp_poly" {
        let mut points: Vec<XY> = n.get("pts").into_iter().flat_map(|p| p.all("xy")).filter_map(|p| Some([p.num(0)?, p.num(1)?])).collect();
        let same = |a: XY, b: XY| (a[0] - b[0]).hypot(a[1] - b[1]) < 2e-6;
        if points.len() > 1 && same(points[0], points[points.len() - 1]) {
            points.pop();
        }
        let of = |i: usize, pick: fn(f64, f64) -> f64| points.iter().map(|p| p[i]).reduce(pick).unwrap_or(0.);
        let (low, high) = ([of(0, f64::min), of(1, f64::min)], [of(0, f64::max), of(1, f64::max)]);
        let corners = [low, [high[0], low[1]], high, [low[0], high[1]]];
        rest.retain(|c| c.key() != "pts");
        if points.len() == 4 && corners.iter().all(|c| points.iter().any(|p| same(*p, *c))) {
            out = vec![Sexpr::Atom("fp_rect".into())];
            rest.extend([list("start", low.map(num)), list("end", high.map(num))]);
        } else {
            rest.push(list("pts", points.into_iter().map(|p| list("xy", p.map(num)))));
        }
    }
    let ends = |r: &[Sexpr]| {
        let of = |k: &str| r.iter().find(|c| c.key() == k).and_then(|c| Some([c.num(0)?, c.num(1)?]));
        Some((of("start")?, of("end")?))
    };
    if let Some((a, b)) = ends(&rest) {
        let (a, b) = match kind.as_str() {
            "fp_line" | "fp_arc" if (a[0] - b[0]).abs() > 0.001 && a[0] > b[0] || (a[0] - b[0]).abs() <= 0.001 && a[1] > b[1] => (b, a),
            "fp_rect" => ([a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])]),
            _ => (a, b),
        };
        for c in &mut rest {
            match c.key() {
                "start" => *c = list("start", a.map(num)),
                "end" => *c = list("end", b.map(num)),
                _ => {}
            }
        }
    }
    // Only their order in the file differs.
    rest.sort_by(|a, b| a.key().cmp(b.key()));
    out.extend(rest);
    Sexpr::List(out)
}

/// Equal in KiCad's units, or within `by` mm.
fn alike(a: &Sexpr, b: &Sexpr) -> bool {
    within(a, b, 0.9e-6)
}
fn within(a: &Sexpr, b: &Sexpr, by: f64) -> bool {
    match (a, b) {
        (Sexpr::List(x), Sexpr::List(y)) => {
            // The middle of an arc is worked out, not drawn.
            let by = if a.key() == "mid" { by.max(5e-4) } else { by };
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| within(a, b, by))
        }
        (Sexpr::Atom(x), Sexpr::Atom(y)) if x == y => true,
        (Sexpr::Atom(x), Sexpr::Atom(y)) => match (x.parse::<f64>(), y.parse::<f64>()) {
            (Ok(x), Ok(y)) => (x - y).abs() < by,
            _ => a.text() == b.text(),
        },
        _ => false,
    }
}

fn turn(fp: &Sexpr) -> f64 {
    fp.at(&["transform", "rotate"]).and_then(|r| r.num(0)).or_else(|| fp.get("at")?.num(2)).unwrap_or(0.)
}

/// For each new pad the old one whose place it takes: of the same number, the nearest first.
fn matched(old: &[(String, XY)], new: &[(String, XY)]) -> Vec<Option<usize>> {
    let mut near = vec![];
    for (j, n) in new.iter().enumerate() {
        for (i, o) in old.iter().enumerate().filter(|(_, o)| o.0 == n.0) {
            near.push(((o.1[0] - n.1[0]).hypot(o.1[1] - n.1[1]), i, j));
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut out, mut used) = (vec![None; new.len()], vec![false; old.len()]);
    for (_, i, j) in near {
        if out[j].is_none() && !used[i] {
            (out[j], used[i]) = (Some(i), true);
        }
    }
    out
}

fn turned_back([x, y]: XY, degrees: f64) -> XY {
    let (s, c) = degrees.to_radians().sin_cos();
    [x * c + y * s, y * c - x * s]
}

/// How the new pads lie in the frame of the old ones: turned by so many quarters, then moved. As KiCad
/// has it: where more than half of the pads with a number of their own agree, or on average.
fn frame(old: &[Sexpr], new: &[Sexpr]) -> Option<(XY, f64)> {
    const NEAR: f64 = 1e-5;
    let single = |pads: &[Sexpr]| {
        let mut at: BTreeMap<String, Option<XY>> = BTreeMap::new();
        for p in pads {
            at.entry(p.arg(0)).and_modify(|a| *a = None).or_insert(p.xy("at"));
        }
        at
    };
    let new = single(new);
    let pairs: Vec<(XY, XY)> = single(old).into_iter().filter_map(|(n, a)| Some((a?, (*new.get(&n)?)?))).collect();
    let apart = |a: XY, b: XY| [b[0] - a[0], b[1] - a[1]];
    let long = |v: XY| v[0].hypot(v[1]) >= NEAR;
    let far = |i: usize| {
        let (a, b) = pairs[i];
        pairs[i + 1..].iter().map(|p| (apart(a, p.0), apart(b, p.1))).find(|(a, b)| long(*a) && long(*b))
    };
    let (a, b) = (0..pairs.len()).find_map(far)?;
    let angle = (b[1].atan2(b[0]) - a[1].atan2(a[0])).to_degrees();
    let angle = ((angle / 90.).round() * 90.).rem_euclid(360.);
    let moves: Vec<XY> = pairs.iter().map(|(a, b)| apart(turned_back(*b, angle), *a)).collect();
    let with = |m: XY| moves.iter().filter(|n| !long(apart(m, **n))).count();
    let best = moves.iter().copied().max_by_key(|m| with(*m))?;
    let by = if with(best) > moves.len() / 2 {
        best
    } else {
        [0, 1].map(|i| moves.iter().map(|m| m[i]).sum::<f64>() / moves.len() as f64)
    };
    let by = by.map(|v| if v.abs() < NEAR { 0. } else { (v * 1e6).round() / 1e6 });
    (by != [0.; 2] || angle != 0.).then_some((by, angle))
}

/// Give the part another frame, `by` and `degrees` in its own, with its texts where they are.
fn reframe(fp: &mut Sexpr, by: XY, degrees: f64) {
    let angle = turn(fp);
    let on_board = turned_back(by, angle);
    let new_form = fp.get("transform").is_some();
    let place = if new_form { fp.get_mut("transform").and_then(|t| t.get_mut("translate")) } else { fp.get_mut("at") };
    if let Some(p) = place {
        for i in 0..2 {
            let v = ((p.num(i).unwrap_or(0.) + on_board[i]) * 1e6).round() / 1e6;
            p.items_mut()[i + 1] = num(v);
        }
    }
    let now = (angle + degrees).rem_euclid(360.);
    let now = if now > 180. { now - 360. } else { now };
    if degrees != 0. {
        if let Some(t) = fp.get_mut("transform") {
            t.set(list("rotate", [num(now)]));
        } else if let Some(at) = fp.get_mut("at") {
            at.items_mut().truncate(3);
            at.items_mut().push(num(now));
        }
    }
    for text in fp.items_mut().iter_mut().filter(|c| matches!(c.key(), "property" | "fp_text")) {
        crate::editors::library::transform(text, &|p| turned_back([p[0] - by[0], p[1] - by[1]], -degrees), 0.);
        text.items_mut().retain(|c| c.key() != "render_cache");
    }
}

/// A part's groups by what is in them, whatever the ids of the groups are.
fn groupings(fp: &Sexpr) -> Vec<String> {
    fn told(fp: &Sexpr, g: &Sexpr, deep: usize) -> String {
        let members = g.get("members").map(|m| (1..m.items().len()).map(|i| m.arg(i - 1)).collect::<Vec<_>>()).unwrap_or_default();
        let inner = |m: &String| fp.all("group").find(|g| word(g, "uuid") == *m).filter(|_| deep < 32).map(|g| told(fp, g, deep + 1));
        let mut all: Vec<String> = members.into_iter().map(|m| inner(&m).unwrap_or(m)).collect();
        all.sort();
        format!("({:?} {} {})", g.arg(0), g.flag("locked"), all.join(" "))
    }
    let mut out: Vec<String> = fp.all("group").map(|g| told(fp, g, 0)).collect();
    out.sort();
    out
}

/// What became of a part's pads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PadChanges {
    pub moved: usize,
    pub added: usize,
    pub removed: usize,
}

/// Give new pads the ties of the old ones they follow. `by` is how the new frame lies in the old one.
fn tie_pads(old: &[Sexpr], new: &mut [Sexpr], by: Option<(XY, f64)>) -> PadChanges {
    let (by, degrees) = by.unwrap_or_default();
    let at = |p: &Sexpr| p.xy("at").unwrap_or([0.; 2]);
    let were: Vec<_> = old.iter().map(|p| (p.arg(0), at(p))).map(|(n, p)| (n, turned_back([p[0] - by[0], p[1] - by[1]], -degrees))).collect();
    let are: Vec<_> = new.iter().map(|p| (p.arg(0), at(p))).collect();
    let from = matched(&were, &are);
    let mut told = PadChanges { removed: old.len() - from.iter().flatten().count(), ..Default::default() };
    for (j, (pad, from)) in new.iter_mut().zip(from).enumerate() {
        pad.items_mut().retain(|c| !matches!(c.key(), "net" | "pinfunction" | "pintype"));
        let Some(i) = from else {
            told.added += 1;
            continue;
        };
        let (a, b) = (were[i].1, are[j].1);
        told.moved += usize::from((a[0] - b[0]).hypot(a[1] - b[1]) > 0.001);
        let copper = pad.get("layers").is_none_or(|l| l.items().iter().any(|l| l.text().ends_with(".Cu")));
        for key in TIES.into_iter().filter(|k| *k != "net" || copper) {
            if let Some(v) = old[i].get(key) {
                pad.set(v.clone());
            }
        }
    }
    told
}

/// The settings among `n`'s own children, however the file writes them. `round`: spokes at 45 degrees are usual.
fn set_here(n: &Sexpr, round: bool) -> Vec<Sexpr> {
    let mut out: Vec<Sexpr> = n.items().iter().filter(|c| OWN.contains(&c.key())).cloned().collect();
    for c in &mut out {
        if c.key() == "thermal_width" {
            c.items_mut()[0] = Sexpr::Atom("thermal_bridge_width".into());
        }
    }
    out.retain(|c| match c.key() {
        "thermal_bridge_angle" => c.num(0) != Some(if round { 45. } else { 90. }),
        _ => c.items().len() > 1 && c.arg(0) != "none",
    });
    out.sort_by(|a, b| a.key().cmp(b.key()));
    out
}
fn is_round(shape: &str, n: &Sexpr) -> bool {
    shape == "circle" || shape == "custom" && n.at(&["options", "anchor"]).is_some_and(|a| a.arg(0) == "circle")
}
/// A pad's or part's clearances, then those of a pad's layers that have some of their own.
fn own(n: &Sexpr) -> Vec<Sexpr> {
    let mut out = set_here(n, is_round(&n.arg(2), n));
    for l in n.get("padstack").into_iter().flat_map(|p| p.all("layer")) {
        let here = set_here(l, is_round(&word(l, "shape"), l));
        if !here.is_empty() {
            out.push(list("layer", [l.items()[1].clone()].into_iter().chain(here)));
        }
    }
    out
}
/// `pad` with the clearances of `from`, on each of its layers too. Unless `all`, a layer keeps its distance
/// to other copper, as in KiCad.
fn give_own(pad: &mut Sexpr, from: &Sexpr, all: bool) {
    let of_layer = |c: &Sexpr| OWN.contains(&c.key()) && (all || c.key() != "clearance");
    let had = own(pad);
    if all_alike(&had, &own(from)) {
        return;
    }
    if let Some(stack) = pad.get_mut("padstack") {
        for l in stack.items_mut().iter_mut().filter(|l| l.key() == "layer") {
            let theirs = from.get("padstack").and_then(|s| s.all("layer").find(|f| f.arg(0) == l.arg(0))).unwrap_or(from);
            // A mask margin is the whole pad's.
            let given = |c: &&Sexpr| of_layer(c) && (c.key().starts_with("thermal") || matches!(c.key(), "zone_connect" | "clearance"));
            l.items_mut().retain(|c| !of_layer(c));
            l.items_mut().extend(theirs.items().iter().filter(given).cloned());
        }
    }
    let pad = pad.items_mut();
    pad.retain(|c| !OWN.contains(&c.key()));
    let at = pad.iter().position(|c| c.key() == "uuid").unwrap_or(pad.len());
    pad.splice(at..at, from.items().iter().filter(|c| OWN.contains(&c.key())).cloned());
}
fn all_alike(a: &[Sexpr], b: &[Sexpr]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b))
}

/// What a text of a part is called. Texts without a name are only drawn.
fn name_of(text: &Sexpr) -> Option<String> {
    match (text.key(), text.arg(0).as_str()) {
        ("property", name) => Some(name.to_owned()),
        ("fp_text", "reference") => Some("Reference".into()),
        ("fp_text", "value") => Some("Value".into()),
        _ => None,
    }
}
/// Notes in the file that KiCad reads as no field.
fn no_field(name: &str) -> bool {
    matches!(name, "Footprint" | "Sheetname" | "Sheetfile" | "Sheet name" | "Sheet file") || name.starts_with("ki_")
}
fn is_drawn_text(n: &Sexpr) -> bool {
    n.key() == "fp_text" && name_of(n).is_none()
}
/// Such a mark, bare or as a list, but not a text that reads the same.
fn is_word(n: &Sexpr, word: &str) -> bool {
    n.key() == word || matches!(n, Sexpr::Atom(a) if a == word)
}
fn hidden(text: &Sexpr) -> bool {
    text.flag("hide") || text.get("effects").is_some_and(|e| e.flag("hide"))
}
/// Size, style and alignment, in the order they are compared.
fn looks(text: &Sexpr) -> Sexpr {
    let mut e = text.get("effects").cloned().unwrap_or(list("effects", []));
    e.items_mut().retain(|c| !is_word(c, "hide"));
    if let Some(j) = e.get_mut("justify") {
        j.items_mut()[1..].sort_by_key(Sexpr::text);
    }
    e
}
/// KiCad's measure of how much two texts are the same one.
fn likeness(a: &Sexpr, b: &Sexpr) -> f64 {
    let (x, y): (Vec<char>, Vec<char>) = (a.arg(1).chars().collect(), b.arg(1).chars().collect());
    if x.is_empty() || y.is_empty() {
        return 0.;
    }
    let mut row: Vec<usize> = (0..=y.len()).collect();
    for (i, c) in x.iter().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, d) in y.iter().enumerate() {
            let next = if c == d { corner } else { corner.min(row[j]).min(row[j + 1]) + 1 };
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    let mut out = 1. - row[y.len()] as f64 / x.len().max(y.len()) as f64;
    let (p, q) = (a.xy("at").unwrap_or_default(), b.xy("at").unwrap_or_default());
    if (p[0] - q[0]).hypot(p[1] - q[1]) > 1e-6 {
        out *= 0.9;
    }
    if !alike(&looks(a), &looks(b)) {
        out *= 0.9;
    }
    out
}

/// A text of the board with what is taken of the library's.
fn retold(old: &Sexpr, lib: &Sexpr, how: &Taking, words: bool, what: &mut BTreeSet<&'static str>) -> Sexpr {
    let mut out = old.clone();
    let spot = |t: &Sexpr| t.get("at").map_or([0.; 3], |a| [0, 1, 2].map(|i| a.num(i).unwrap_or(0.)));
    let elsewhere = |a: &Sexpr, b: &Sexpr| {
        let (a, b) = (spot(a), spot(b));
        let turn = (a[2] - b[2]).rem_euclid(360.);
        (a[0] - b[0]).hypot(a[1] - b[1]) > 1.5e-6 || turn.min(360. - turn) > 1e-3
    };
    let knockout = |t: &Sexpr| t.get("layer").is_some_and(|l| l.items().iter().any(|w| w.text() == "knockout"));
    let unlike = |a: &Sexpr, b: &Sexpr| !alike(&looks(a), &looks(b)) || knockout(a) != knockout(b) || is_free(a) != is_free(b);
    let mut lib = list("footprint", [lib.clone()]);
    let own = lib.items()[1].get("effects").cloned();
    if how.looks || how.places {
        board_edits::settle_texts(&mut lib);
    }
    let lib = &mut lib.items_mut()[1];
    // Without its looks it is turned, but not aligned anew.
    if let Some(own) = own.filter(|_| !how.looks) {
        lib.set(own);
    }
    let lib = &*lib;
    if words && old.arg(1) != lib.arg(1) {
        out.items_mut()[2] = crate::editors::sexpr::quote(&lib.arg(1));
        what.insert("words of texts");
    }
    let layer = |t: &Sexpr| t.get("layer").map(|l| l.arg(0)).unwrap_or_default();
    let on = |name: &str, out: bool| {
        let mut l = vec![crate::editors::sexpr::quote(name)];
        l.extend(out.then(|| Sexpr::Atom("knockout".into())));
        list("layer", l)
    };
    if how.layers && (layer(old) != layer(lib) || hidden(old) != hidden(lib)) {
        out.set(on(&layer(lib), knockout(old)));
        out.items_mut().retain(|c| !is_word(c, "hide"));
        if let Some(e) = out.get_mut("effects") {
            e.items_mut().retain(|c| !is_word(c, "hide"));
        }
        if hidden(lib) {
            let at = out.items().iter().position(|c| c.key() == "layer").map_or(out.items().len(), |i| i + 1);
            out.items_mut().insert(at, list("hide", [Sexpr::Atom("yes".into())]));
        }
        what.insert("layers of texts");
    }
    if how.looks && unlike(old, lib) {
        let mut e = lib.get("effects").cloned().unwrap_or(list("effects", []));
        e.items_mut().retain(|c| !is_word(c, "hide"));
        if old.get("effects").is_some_and(|e| e.flag("hide")) && !how.layers {
            e.items_mut().push(list("hide", [Sexpr::Atom("yes".into())]));
        }
        out.set(e);
        out.set(on(&layer(&out), knockout(lib)));
        stand(&mut out, !is_free(lib));
        what.insert("looks of texts");
    }
    if how.places && elsewhere(old, lib) && let Some(at) = lib.get("at") {
        // An older file says in the place whether it stays upright, which is not taken with it.
        let free = is_free(&out);
        out.set(at.clone());
        stand(&mut out, !free);
        what.insert("places of texts");
    }
    if out != *old {
        out.items_mut().retain(|c| c.key() != "render_cache");
    }
    out
}

#[derive(Debug)]
struct Updated {
    /// None when it is as in the library.
    part: Option<Sexpr>,
    pads: PadChanges,
    what: Vec<&'static str>,
}

/// `old` with the pads and drawing of `new`, which stands at the same angle and side, and what else is
/// taken. It is another footprint when their names differ.
fn updated(old: &Sexpr, new: &Sexpr, how: &Taking) -> R<Updated> {
    if old.get("transform").is_none() && [old, new].iter().any(|f| f.get("zone").is_some()) {
        return Err("The board is in an older file format. Save it first".into());
    }
    let mut what: BTreeSet<&'static str> = BTreeSet::new();
    let pads = |fp: &Sexpr| fp.all("pad").cloned().collect::<Vec<_>>();
    let old_pads = pads(old);
    let mut out = old.clone();
    let moved = how.in_place.then(|| frame(&old_pads, &pads(new))).flatten();
    let mut turned = None;
    if let Some((by, degrees)) = moved {
        reframe(&mut out, by, degrees);
        what.insert("place");
        if degrees != 0. {
            let mut n = new.clone();
            board_edits::set_footprint_angle(&mut n, turn(&out))?;
            turned = Some(n);
        }
    }
    let new = turned.as_ref().unwrap_or(new);
    let turn = turn(&out);
    let mut new_pads = pads(new);
    let pad_changes = tie_pads(&old_pads, &mut new_pads, moved);
    // What each thing of the library's is called on the board, for its groups.
    let mut names: HashMap<String, String> = new.all("group").map(|g| (word(g, "uuid"), word(g, "uuid"))).collect();

    // These are in board coordinates, and `new` stands at the board's origin.
    let on_board = |c: &Sexpr| matches!(c.key(), "barcode" | "image" | "dimension");
    let there = out.at(&["transform", "translate"]).or_else(|| out.get("at"));
    let there = there.map_or([0.; 2], |p| [p.num(0).unwrap_or(0.), p.num(1).unwrap_or(0.)]);

    // What is the same stays as the board has it, and where it is in the file. Pads have their angle on
    // the board, so none stays when the part turns.
    let still = turned.is_none();
    let evens: Vec<(usize, Sexpr)> = out.items().iter().enumerate().filter(|(_, c)| is_drawing(c)).map(|(i, c)| (i, even(c, turn))).collect();
    let mut stays = vec![false; out.items().len()];
    let mut others: Vec<(usize, Sexpr)> = vec![];
    let (mut fresh, mut origins) = (vec![], vec![]);
    let mut taken = new_pads.into_iter();
    for c in new.items().iter().filter(|c| is_drawing(c)) {
        let mut tied = if c.key() == "pad" { taken.next().ok_or("Lost a pad")? } else { c.clone() };
        if on_board(&tied) {
            board_edits::shift(&mut tied, there);
        }
        let shape = even(if on_board(c) { &tied } else { c }, turn);
        // Turned and rounded once here and once by KiCad.
        let by = if on_board(c) { 2.1e-6 } else { 0.9e-6 };
        let free = |i: &usize| still && !stays[*i];
        // Two pads that look alike keep apart by their place, which is part of the look.
        match evens.iter().filter(|(i, _)| free(i)).find(|(_, e)| within(e, &shape, by)) {
            Some(&(i, _)) => {
                stays[i] = true;
                names.insert(word(c, "uuid"), word(&out.items()[i], "uuid"));
                if how.clearances && c.key() == "pad" && !all_alike(&own(&out.items()[i]), &own(c)) {
                    others.push((i, c.clone()));
                }
            }
            None => {
                origins.push(word(c, "uuid"));
                fresh.push(tied);
            }
        }
    }
    for (i, lib) in others {
        give_own(&mut out.items_mut()[i], &lib, true);
        what.insert("clearances");
    }
    let mut changed: BTreeSet<&'static str> = BTreeSet::new();
    let part = |c: &Sexpr| if c.key() == "pad" { "pads" } else { "drawing" };
    let mut gone: Vec<(usize, &Sexpr)> = evens.iter().filter(|(i, _)| !stays[*i]).map(|e| (e.0, &e.1)).collect();
    let mut ids: Vec<Option<Sexpr>> = vec![None; fresh.len()];
    for (c, id) in fresh.iter().zip(&mut ids) {
        // Within what KiCad itself lets pass, though its library check may still trip over it.
        match gone.iter().position(|(_, g)| within(g, &even(c, turn), 1.1e-5)) {
            Some(i) => {
                *id = out.items()[gone.remove(i).0].get("uuid").cloned();
                changed.insert("rounding");
            }
            None => _ = changed.insert(part(c)),
        }
    }
    // What takes the place of another of its sort goes by its id.
    for (c, id) in fresh.iter().zip(&mut ids).filter(|(c, id)| id.is_none() && c.key() != "pad") {
        if let Some(i) = gone.iter().position(|(_, g)| g.key() == c.key() && g.get("layer").map(|l| l.arg(0)) == c.get("layer").map(|l| l.arg(0))) {
            *id = out.items()[gone.remove(i).0].get("uuid").cloned();
        }
    }
    changed.extend(gone.into_iter().map(|g| part(g.1)));
    if changed.len() > 1 {
        changed.remove("rounding");
    }
    // An id that is still in use is not given out twice.
    let kept: std::collections::HashSet<String> =
        evens.iter().filter(|(i, _)| stays[*i]).filter_map(|(i, _)| Some(out.items()[*i].get("uuid")?.arg(0))).collect();
    for (c, id) in fresh.iter_mut().zip(ids) {
        if c.key() != "pad" {
            if let Some(id) = id {
                c.set(id);
            }
            continue;
        }
        let id = word(c, "uuid");
        if let Some(was) = old_pads.iter().find(|p| word(p, "uuid") == id).filter(|_| !how.clearances) {
            give_own(c, was, false);
        }
        if kept.contains(&id) {
            c.set(placement::fresh());
        }
    }
    names.extend(origins.into_iter().zip(fresh.iter().map(|c| word(c, "uuid"))));
    let mut i = 0;
    out.items_mut().retain(|c| {
        i += 1;
        !is_drawing(c) || stays[i - 1]
    });
    let end = |out: &Sexpr| out.items().iter().position(|c| matches!(c.key(), "embedded_fonts" | "embedded_files" | "model")).unwrap_or(out.items().len());
    let at = end(&out);
    out.items_mut().splice(at..at, fresh);
    what.extend(changed);

    // Fields go by their name and other texts by their words, the most alike first.
    let mut pairs: Vec<(usize, &Sexpr)> = vec![];
    let mut near = vec![];
    for (i, o) in out.items().iter().enumerate().filter(|(_, o)| matches!(o.key(), "property" | "fp_text")) {
        for (j, n) in new.items().iter().enumerate().filter(|(_, n)| matches!(n.key(), "property" | "fp_text")) {
            match (name_of(o), name_of(n)) {
                (Some(a), Some(b)) if a == b => near.push((2., i, j)),
                (None, None) => near.push((likeness(o, n), i, j)),
                _ => {}
            }
        }
    }
    near.retain(|n| n.0 > 0.);
    near.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut had, mut has) = (BTreeSet::new(), BTreeSet::new());
    for (_, i, j) in near {
        if !had.contains(&i) && !has.contains(&j) {
            had.insert(i);
            has.insert(j);
            pairs.push((i, &new.items()[j]));
        }
    }
    let stands_for = said(old, "Value") == old.arg(0).rsplit(':').next().unwrap_or_default();
    for (i, n) in pairs {
        let o = &out.items()[i];
        let words = match name_of(n).as_deref() {
            Some("Reference") => false,
            // A value that is the footprint's name goes with it.
            Some("Value") => stands_for,
            Some(name) if no_field(name) => continue,
            _ => how.words,
        };
        let now = retold(o, n, how, words, &mut what);
        names.insert(word(n, "uuid"), word(o, "uuid"));
        out.items_mut()[i] = now;
    }
    let mut i = 0;
    out.items_mut().retain(|c| {
        i += 1;
        let spare = matches!(c.key(), "property" | "fp_text") && !had.contains(&(i - 1)) && how.extra
            && name_of(c).is_none_or(|n| !no_field(&n) && !BOUND.contains(&n.as_str()));
        if spare {
            what.insert("texts that go away");
        }
        !spare
    });
    for (_, n) in new.items().iter().enumerate().filter(|(j, n)| !has.contains(j) && matches!(n.key(), "property" | "fp_text")) {
        let at = match name_of(n) {
            // Every part has these, though a file may leave them out while they are empty.
            Some(name) if no_field(&name) || BOUND.contains(&name.as_str()) && n.arg(1).is_empty() => continue,
            Some(_) => out.items().iter().rposition(|c| c.key() == "property").map_or_else(|| end(&out), |i| i + 1),
            None => end(&out),
        };
        names.insert(word(n, "uuid"), word(n, "uuid"));
        let mut n = list("footprint", [n.clone()]);
        // KiCad does this when it finds the text there the next time. Then a second update would change it.
        if how.looks {
            board_edits::settle_texts(&mut n);
        }
        out.items_mut().insert(at, n.items_mut().remove(1));
        what.insert("new texts");
    }
    names.retain(|_, v| !v.is_empty());
    let mut grouped = list("footprint", new.all("group").cloned());
    placement::name_members(&mut grouped, &|m| names.get(m).cloned());
    if groupings(&grouped) != groupings(&out) {
        out.items_mut().retain(|c| c.key() != "group");
        let at = end(&out);
        out.items_mut().splice(at..at, grouped.all("group").cloned());
        what.insert("groups");
    }

    for key in TAKEN {
        let plain = |fp: &Sexpr| fp.all(key).filter(|c| c.arg(0) != "no" && c.items().len() > 1).cloned().collect::<Vec<_>>();
        let (a, b) = (plain(old), plain(new));
        if all_alike(&a, &b) {
            continue;
        }
        replace(&mut out, key, b);
        // Words alone are no reason to touch a part.
        if !matches!(key, "descr" | "tags") {
            what.insert("settings");
        }
    }
    if how.models {
        let models = |fp: &Sexpr| fp.all("model").cloned().collect::<Vec<_>>();
        if !all_alike(&models(old), &models(new)) {
            replace(&mut out, "model", models(new));
            // The files a library carries for its models.
            let files: Vec<_> = new.all("embedded_files").cloned().collect();
            if !files.is_empty() {
                replace(&mut out, "embedded_files", files);
            }
            what.insert("3D models");
        }
    }
    const BRIDGES: &str = "allow_soldermask_bridges";
    // Of the drawing rather than of the part: KiCad takes it along each time.
    const BARE: &str = "allow_missing_courtyard";
    if update_pcb::has(old, BARE) != update_pcb::has(new, BARE) {
        update_pcb::set_flag(&mut out, BARE, update_pcb::has(new, BARE));
        what.insert("settings");
    }
    if how.attributes {
        let marks = |fp: &Sexpr| fp.get("attr").map(|a| a.items()[1..].iter().map(Sexpr::text).filter(|w| w != BRIDGES && w != BARE).collect::<BTreeSet<_>>()).unwrap_or_default();
        if marks(old) != marks(new) {
            let mut words: Vec<Sexpr> = marks(new).into_iter().map(Sexpr::Atom).collect();
            // As KiCad files them, how it is mounted first.
            words.sort_by_key(|w| !matches!(w.text().as_str(), "smd" | "through_hole"));
            words.extend([BARE, BRIDGES].into_iter().filter(|w| update_pcb::has(&out, w)).map(|w| Sexpr::Atom(w.into())));
            replace(&mut out, "attr", if words.is_empty() { vec![] } else { vec![list("attr", words)] });
            what.insert("attributes");
        }
    }
    if how.clearances {
        if update_pcb::has(old, BRIDGES) != update_pcb::has(new, BRIDGES) {
            update_pcb::set_flag(&mut out, BRIDGES, update_pcb::has(new, BRIDGES));
            what.insert("clearances");
        }
        if !all_alike(&own(old), &own(new)) {
            out.items_mut().retain(|c| !OWN.contains(&c.key()));
            let at = out.items().iter().position(|c| c.key() == "attr" || c.key() == "embedded_fonts" || is_drawing(c)).unwrap_or(out.items().len());
            out.items_mut().splice(at..at, new.items().iter().filter(|c| OWN.contains(&c.key())).cloned());
            what.insert("clearances");
        }
    }
    if how.scale && let Some(t) = out.get_mut("transform") && t.get("scale").is_some_and(|s| [0, 1].iter().any(|&i| s.num(i) != Some(1.))) {
        t.set(list("scale", [num(1.), num(1.)]));
        what.insert("scale");
    }
    if old.arg(0) != new.arg(0) {
        out.items_mut()[1] = new.items()[1].clone();
        what.insert("footprint");
    }
    Ok(Updated { part: (!what.is_empty()).then_some(out), pads: pad_changes, what: what.into_iter().collect() })
}

/// The first thing two files of one footprint do not agree on.
#[cfg(test)]
pub(super) fn unlike(a: &Sexpr, b: &Sexpr) -> Option<String> {
    let looks = |f: &Sexpr| f.items().iter().filter(|c| is_drawing(c) || matches!(c.key(), "fp_text" | "attr")).map(|c| even(c, 0.)).collect::<Vec<_>>();
    let (a, mut b) = (looks(a), looks(b));
    for x in &a {
        match b.iter().position(|y| if x.key() == "fp_text" { x.arg(1) == y.arg(1) } else { alike(x, y) }) {
            Some(i) => drop(b.remove(i)),
            None => return Some(format!("only here {} | {}", x.compact(), b.iter().find(|y| y.key() == x.key()).map(Sexpr::compact).unwrap_or_default())),
        }
    }
    b.first().map(|y| format!("only there {}", y.compact()))
}

/// Exchange all children of a kind, where the first of them stood.
fn replace(fp: &mut Sexpr, key: &str, with: Vec<Sexpr>) {
    let at = fp.items().iter().position(|c| c.key() == key);
    fp.items_mut().retain(|c| c.key() != key);
    let at = at.unwrap_or_else(|| match key {
        "model" | "embedded_files" | "embedded_fonts" => fp.items().len(),
        _ => fp.items().iter().position(|c| c.key() == "property").unwrap_or(fp.items().len()),
    });
    fp.items_mut().splice(at..at, with);
}

/// One part of an update.
#[derive(Clone, Debug)]
pub struct FootprintLine {
    pub id: u64,
    pub reference: String,
    pub footprint: String,
    pub pads: PadChanges,
    /// What differs from the library, in words.
    pub what: Vec<&'static str>,
}

#[derive(Default)]
pub struct FootprintPlan {
    pub lines: Vec<FootprintLine>,
    /// Looked at, with those that need nothing.
    pub parts: usize,
    /// Parts by the reason they could not be compared.
    pub skipped: BTreeMap<String, Vec<String>>,
    pub(super) put: Vec<Sexpr>,
}

/// A part as it is on the board now.
pub struct Placed {
    pub id: u64,
    node: Sexpr,
}
impl Placed {
    pub fn reference(&self) -> String {
        said(&self.node, "Reference")
    }
    pub fn value(&self) -> String {
        said(&self.node, "Value")
    }
    pub fn footprint(&self) -> String {
        self.node.arg(0)
    }
}

type Stand = (String, u64, bool);
/// Parts of a board beside what their libraries have now, or beside the footprint they are to get.
#[derive(Default)]
pub struct Shelf {
    pub parts: Vec<Placed>,
    library: HashMap<Stand, R<Sexpr>>,
    to: Option<String>,
}
impl Shelf {
    fn stand(&self, part: &Sexpr) -> Stand {
        (self.to.clone().unwrap_or_else(|| part.arg(0)), turn(part).to_bits(), on_back(part))
    }
    /// What becomes of the parts meant.
    pub fn plan(&self, meant: &dyn Fn(&Placed) -> bool, how: &Taking) -> FootprintPlan {
        let mut out = FootprintPlan::default();
        for p in self.parts.iter().filter(|p| meant(p)) {
            out.parts += 1;
            let key = self.stand(&p.node);
            let new = self.library.get(&key).cloned().unwrap_or_else(|| Err("not looked up".into()));
            let made = new.and_then(|mut new| match updated(&p.node, &new, how)? {
                // What is new in it gets ids of its own in each part.
                Updated { part: Some(_), .. } => {
                    placement::renew(&mut new);
                    updated(&p.node, &new, how)
                }
                same => Ok(same),
            });
            match made {
                Ok(Updated { part: None, .. }) => {}
                Ok(Updated { part: Some(fp), pads, what }) => {
                    out.lines.push(FootprintLine { id: p.id, reference: p.reference(), footprint: key.0, pads, what });
                    out.put.push(fp);
                }
                Err(e) => out.skipped.entry(format!("{}: {e}", key.0)).or_default().push(p.reference()),
            }
        }
        out
    }
}

impl Doc {
    /// These parts, or all, and what their libraries have. `to`: beside this footprint instead.
    pub(super) fn shelf(&mut self, ids: &[u64], to: Option<&str>) -> R<Shelf> {
        if self.kind != KB_DOC_BOARD {
            return Err("Only a board has footprints".into());
        }
        let chosen = ids.iter().map(|&id| self.get(id).map(|t| (t.uuid_hi, t.uuid_lo))).collect::<R<BTreeSet<_>>>()?;
        let mut out = Shelf { to: to.map(str::to_owned), ..Default::default() };
        for t in self.items.iter().filter(|t| t.kind == KB_ITEM_FOOTPRINT) {
            let key = (t.uuid_hi, t.uuid_lo);
            if !chosen.is_empty() && !chosen.contains(&key) {
                continue;
            }
            let mut node = self.expression(*t)?;
            board_edits::by_uuid(&mut node);
            let id = *self.stable.get(&key).ok_or("The part has no id")?;
            let stand = out.stand(&node);
            if !out.library.contains_key(&stand) {
                let new = self.stands(&stand.0, &node);
                out.library.insert(stand, new);
            }
            out.parts.push(Placed { id, node });
        }
        Ok(out)
    }

    /// The library's footprint as it stands where `part` is.
    fn stands(&self, lib: &str, part: &Sexpr) -> R<Sexpr> {
        if self.library_footprint(lib).is_none() {
            return Err("not in any library".into());
        }
        let (angle, back) = (turn(part), on_back(part));
        let start = if back { 180. - angle } else { angle };
        let mut fp = self.footprint(lib, [0.; 2], start)?;
        for t in fp.items_mut().iter_mut().filter(|t| t.key() == "fp_text") {
            if let Some(name) = name_of(t) {
                t.items_mut().splice(0..2, [Sexpr::Atom("property".into()), crate::editors::sexpr::quote(&name)]);
            }
        }
        for p in fp.items_mut().iter_mut().filter(|p| p.key() == "property" && p.get("effects").is_none() && !no_field(&p.arg(0))) {
            p.items_mut().push(list("effects", [list("font", [list("size", [num(1.27), num(1.27)])])]));
        }
        for name in ["Datasheet", "Description"] {
            if property(&fp, name).is_none() {
                let blank = sexpr::parse(&format!(r#"(property "{name}" "" (at 0 0 {start}) (layer "F.Fab") (hide yes) (uuid "") (effects (font (size 1.27 1.27))))"#));
                let mut blank = blank.map_err(|e| format!("{e:?}"))?;
                blank.set(placement::fresh());
                fp.items_mut().push(blank);
            }
        }
        if back {
            board_edits::flip_footprint(&mut fp, 0., self.copper())?;
        }
        // Libraries name every inner layer there can be, and the outer ones where a board has no more.
        let inner = self.copper().saturating_sub(2);
        let there = |l: &Sexpr| {
            let n = l.text().strip_prefix("In").and_then(|l| l.strip_suffix(".Cu")).and_then(|n| n.parse::<usize>().ok());
            n.is_none_or(|n| n <= inner)
        };
        for layers in fp.items_mut().iter_mut().filter_map(|c| c.get_mut("layers")) {
            layers.items_mut().retain(there);
            for l in layers.items_mut().iter_mut().filter(|l| inner == 0 && l.text() == "F&B.Cu") {
                *l = crate::editors::sexpr::quote("*.Cu");
            }
        }
        Ok(fp)
    }

    /// One undo step. Pads take the nets of those with their number.
    pub(super) fn renew_footprints(&mut self, actor: &str, ids: &[u64], to: Option<&str>, how: &Taking) -> R<Vec<u64>> {
        let plan = self.shelf(ids, to)?.plan(&|_| true, how);
        if plan.put.is_empty() {
            return Err(plan.skipped.keys().next().cloned().unwrap_or("Up to date with the libraries".into()));
        }
        self.commit_parts(actor, if to.is_some() { "Change footprint" } else { "Update footprints" }, plan.put)
    }

    /// Laid out as KiCad files them, so that a diff shows what changed.
    fn commit_parts(&mut self, actor: &str, label: &str, put: Vec<Sexpr>) -> R<Vec<u64>> {
        let filed = |part: &Sexpr| {
            let file = list("kicad_pcb", [part.clone()]).to_file();
            file.trim_start_matches("(kicad_pcb\n\t").trim_end_matches("\n)\n").to_owned()
        };
        let key = |n: &Sexpr| n.get("uuid").and_then(|u| uuid_words(&u.arg(0))).ok_or("Invalid item UUID");
        let keys = put.iter().map(key).collect::<Result<Vec<_>, _>>()?;
        self.commit_keyed(actor, label, Batch { put, ..Default::default() }, keys, filed)
    }
}

impl Document {
    /// These parts, or all, beside what their libraries have now, or beside another footprint.
    pub fn footprint_shelf(&mut self, ids: &[u64], to: Option<&str>) -> R<Shelf> {
        let _turn = self.turn()?;
        self.engine.footprint_shelf(ids, to)
    }
}

#[cfg(test)]
#[path = "change_footprint_tests.rs"]
mod tests;
