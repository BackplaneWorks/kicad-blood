//! Bring parts on a board up to date with their footprint library, or give them another footprint.
//! What the board says of a part stays: its texts and fields, nets, links and own clearances.
use super::update_pcb::{on_back, property, said, word};
use super::*;
use crate::editors::sexpr::{Sexpr, list, num};
use std::collections::{BTreeMap, BTreeSet};

/// Set on pads and parts as often on the board as in the library, so an update leaves them.
const OWN: [&str; 14] = [
    "clearance", "solder_mask_margin", "solder_paste_margin", "solder_paste_margin_ratio", "zone_connect",
    "thermal_bridge_width", "thermal_bridge_angle", "thermal_gap", "thermal_width",
    "tenting", "covering", "plugging", "filling", "capping",
];
/// A pad's ties to the board.
const TIES: [&str; 4] = ["uuid", "net", "pinfunction", "pintype"];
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
fn matched(old: &[Sexpr], new: &[Sexpr]) -> Vec<Option<usize>> {
    let mut near = vec![];
    for (j, n) in new.iter().enumerate() {
        for (i, o) in old.iter().enumerate().filter(|(_, o)| o.arg(0) == n.arg(0)) {
            if let (Some(a), Some(b)) = (o.xy("at"), n.xy("at")) {
                near.push(((a[0] - b[0]).hypot(a[1] - b[1]), i, j));
            }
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

/// How far the library moved its origin, when all pads with a number of their own moved alike.
fn origin_moved(old: &[Sexpr], new: &[Sexpr]) -> Option<XY> {
    let single = |pads: &[Sexpr]| {
        let mut at: BTreeMap<String, Option<XY>> = BTreeMap::new();
        for p in pads {
            at.entry(p.arg(0)).and_modify(|a| *a = None).or_insert(p.xy("at"));
        }
        at
    };
    let new = single(new);
    let moves: Vec<XY> = single(old)
        .into_iter()
        .filter_map(|(n, a)| Some((a?, (*new.get(&n)?)?)))
        .map(|(a, b)| [a[0] - b[0], a[1] - b[1]])
        .collect();
    let &[x, y] = moves.first()?;
    let alike = moves.iter().all(|m| (m[0] - x).abs() < 0.001 && (m[1] - y).abs() < 0.001);
    (moves.len() > 1 && alike && x.hypot(y) > 0.001).then_some([x, y])
}

/// Move the part's origin by `by`, given in its own frame, and what it keeps the other way.
fn move_origin(fp: &mut Sexpr, by: XY) {
    let (s, c) = turn(fp).to_radians().sin_cos();
    let on_board = [by[0] * c + by[1] * s, by[1] * c - by[0] * s];
    let new_form = fp.get("transform").is_some();
    let place = if new_form { fp.get_mut("transform").and_then(|t| t.get_mut("translate")) } else { fp.get_mut("at") };
    if let Some(p) = place {
        for i in 0..2 {
            let v = p.num(i).unwrap_or(0.) + on_board[i];
            p.items_mut()[i + 1] = num(v);
        }
    }
    for text in fp.items_mut().iter_mut().filter(|c| matches!(c.key(), "property" | "fp_text")) {
        crate::editors::library::transform(text, &|p| [p[0] - by[0], p[1] - by[1]], 0.);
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

/// Give new pads the ties of the old ones they follow. `by` is how far the origin moved between them.
fn tie_pads(old: &[Sexpr], new: &mut [Sexpr], by: Option<XY>) -> PadChanges {
    let from = matched(old, new);
    let mut told = PadChanges { removed: old.len() - from.iter().flatten().count(), ..Default::default() };
    for (pad, from) in new.iter_mut().zip(from) {
        pad.items_mut().retain(|c| !matches!(c.key(), "net" | "pinfunction" | "pintype"));
        let Some(was) = from.map(|i| &old[i]) else {
            told.added += 1;
            continue;
        };
        let at = |p: &Sexpr| p.xy("at").unwrap_or([0.; 2]);
        let (a, b, by) = (at(was), at(pad), by.unwrap_or_default());
        told.moved += usize::from((a[0] - b[0] - by[0]).hypot(a[1] - b[1] - by[1]) > 0.001);
        for key in TIES {
            if let Some(v) = was.get(key) {
                pad.set(v.clone());
            }
        }
    }
    told
}

#[derive(Debug)]
struct Updated {
    /// None when it is as in the library.
    part: Option<Sexpr>,
    pads: PadChanges,
    what: Vec<&'static str>,
    own_model: bool,
}

/// `old` with the pads and drawing of `new`, which stands at the same angle and side. Its 3D models
/// only when `chosen`: a board may show the same part in several colours.
fn updated(old: &Sexpr, new: &Sexpr, chosen: bool) -> R<Updated> {
    if old.get("transform").is_none() && [old, new].iter().any(|f| f.get("zone").is_some()) {
        return Err("The board is in an older file format. Save it first".into());
    }
    let turn = turn(old);
    let pads = |fp: &Sexpr| fp.all("pad").cloned().collect::<Vec<_>>();
    let (old_pads, mut new_pads) = (pads(old), pads(new));
    let mut out = old.clone();
    let origin = origin_moved(&old_pads, &new_pads);
    if let Some(by) = origin {
        move_origin(&mut out, by);
    }
    let pad_changes = tie_pads(&old_pads, &mut new_pads, origin);
    // What each thing of the library's is called on the board, for its groups.
    let mut names: HashMap<String, String> = new.all("group").map(|g| (word(g, "uuid"), word(g, "uuid"))).collect();

    // These are in board coordinates, and `new` stands at the board's origin.
    let on_board = |c: &Sexpr| matches!(c.key(), "barcode" | "image" | "dimension");
    let there = out.at(&["transform", "translate"]).or_else(|| out.get("at"));
    let there = there.map_or([0.; 2], |p| [p.num(0).unwrap_or(0.), p.num(1).unwrap_or(0.)]);

    // What is the same stays as the board has it, and where it is in the file.
    let evens: Vec<(usize, Sexpr)> = out.items().iter().enumerate().filter(|(_, c)| is_drawing(c)).map(|(i, c)| (i, even(c, turn))).collect();
    let mut stays = vec![false; out.items().len()];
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
        let free = |i: &usize| !stays[*i];
        // Two pads that look alike keep apart by their place, which is part of the look.
        match evens.iter().filter(|(i, _)| free(i)).find(|(_, e)| within(e, &shape, by)) {
            Some(&(i, _)) => {
                stays[i] = true;
                names.insert(word(c, "uuid"), word(&out.items()[i], "uuid"));
            }
            None => {
                origins.push(word(c, "uuid"));
                fresh.push(tied);
            }
        }
    }
    let mut changed: BTreeSet<&'static str> = BTreeSet::new();
    let part = |c: &Sexpr| if c.key() == "pad" { "pads" } else { "drawing" };
    let mut gone: Vec<&Sexpr> = evens.iter().filter(|(i, _)| !stays[*i]).map(|e| &e.1).collect();
    for c in &fresh {
        // Within what KiCad itself lets pass, though its library check may still trip over it.
        match gone.iter().position(|g| within(g, &even(c, turn), 1.1e-5)) {
            Some(i) => {
                gone.remove(i);
                changed.insert("rounding");
            }
            None => _ = changed.insert(part(c)),
        }
    }
    changed.extend(gone.into_iter().map(part));
    if changed.len() > 1 {
        changed.remove("rounding");
    }
    // An id that is still in use is not given out twice.
    let kept: std::collections::HashSet<String> =
        evens.iter().filter(|(i, _)| stays[*i]).filter_map(|(i, _)| Some(out.items()[*i].get("uuid")?.arg(0))).collect();
    // A pad that changed keeps the clearances it was given here.
    for pad in fresh.iter_mut().filter(|c| c.key() == "pad") {
        let id = word(pad, "uuid");
        if let Some(was) = old_pads.iter().find(|p| word(p, "uuid") == id) {
            pad.items_mut().retain(|c| !OWN.contains(&c.key()));
            let own: Vec<_> = was.items().iter().filter(|c| OWN.contains(&c.key())).cloned().collect();
            pad.items_mut().extend(own);
        }
        if kept.contains(&id) {
            pad.set(placement::fresh());
        }
    }
    names.extend(origins.into_iter().zip(fresh.iter().map(|c| word(c, "uuid"))));
    let mut i = 0;
    out.items_mut().retain(|c| {
        i += 1;
        !is_drawing(c) || stays[i - 1]
    });

    let end = |out: &Sexpr| out.items().iter().position(|c| matches!(c.key(), "embedded_fonts" | "embedded_files" | "model")).unwrap_or(out.items().len());
    // Texts the library has got since, which are no reason to touch a part. Its fields may name another part to order; those come from the schematic.
    let texts = |fp: &Sexpr| fp.all("fp_text").filter(|t| t.arg(0) == "user").cloned().collect::<Vec<_>>();
    let (had, has) = (texts(old), texts(new));
    let more = has.len().saturating_sub(had.len());
    for t in has.into_iter().filter(|t| had.iter().all(|h| h.arg(1) != t.arg(1))).take(more) {
        let at = end(&out);
        out.items_mut().insert(at, t);
    }
    let at = end(&out);
    out.items_mut().splice(at..at, fresh);

    // Fields go by their name and other texts by their words, the nearest first where several say the same.
    for t in new.all("property") {
        if let Some(o) = property(&out, &t.arg(0)) {
            names.insert(word(t, "uuid"), word(o, "uuid"));
        }
    }
    let mut near = vec![];
    for t in new.all("fp_text") {
        for o in out.all("fp_text").filter(|o| o.arg(0) == t.arg(0) && o.arg(1) == t.arg(1)) {
            let (a, b) = (t.xy("at").unwrap_or_default(), o.xy("at").unwrap_or_default());
            near.push(((a[0] - b[0]).hypot(a[1] - b[1]), word(t, "uuid"), word(o, "uuid")));
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut used = BTreeSet::new();
    for (_, t, o) in near {
        if !names.contains_key(&t) && used.insert(o.clone()) {
            names.insert(t, o);
        }
    }
    names.retain(|_, v| !v.is_empty());
    let mut grouped = list("footprint", new.all("group").cloned());
    placement::name_members(&mut grouped, &|m| names.get(m).cloned());
    if groupings(&grouped) != groupings(&out) {
        out.items_mut().retain(|c| c.key() != "group");
        let at = end(&out);
        out.items_mut().splice(at..at, grouped.all("group").cloned());
        changed.insert("groups");
    }

    for key in TAKEN {
        let plain = |fp: &Sexpr| fp.all(key).filter(|c| c.arg(0) != "no" && c.items().len() > 1).cloned().collect::<Vec<_>>();
        let (a, b) = (plain(old), plain(new));
        if a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| alike(a, b)) {
            continue;
        }
        replace(&mut out, key, b);
        // Words alone are no reason to touch a part.
        if !matches!(key, "descr" | "tags") {
            changed.insert("settings");
        }
    }
    // A model that only the board has was put there by hand.
    let (a, b): (Vec<_>, Vec<_>) = (old.all("model").cloned().collect(), new.all("model").cloned().collect());
    let own_model = !b.is_empty() && (a.len() != b.len() || a.iter().zip(&b).any(|(a, b)| !alike(a, b)));
    if own_model && chosen {
        replace(&mut out, "model", b);
        // The files a library carries for its models.
        let files: Vec<_> = new.all("embedded_files").cloned().collect();
        if !files.is_empty() {
            replace(&mut out, "embedded_files", files);
        }
        changed.insert("3D model");
    }
    let kind = |fp: &Sexpr| ["smd", "through_hole"].into_iter().find(|k| fp.get("attr").is_some_and(|a| a.items().iter().any(|w| w.text() == *k)));
    if kind(old) != kind(new) {
        let mut words: Vec<Sexpr> = out.get("attr").map(|a| a.items()[1..].to_vec()).unwrap_or_default();
        words.retain(|w| !matches!(w.text().as_str(), "smd" | "through_hole"));
        words.splice(0..0, kind(new).map(|k| Sexpr::Atom(k.into())));
        replace(&mut out, "attr", if words.is_empty() { vec![] } else { vec![list("attr", words)] });
        changed.insert("mounting type");
    }
    // Set on boards too, where pads are close.
    let bridges = "allow_soldermask_bridges";
    if chosen && update_pcb::has(old, bridges) != update_pcb::has(new, bridges) {
        update_pcb::set_flag(&mut out, bridges, update_pcb::has(new, bridges));
        changed.insert("mask bridges");
    }
    Ok(Updated { part: (!changed.is_empty()).then_some(out), pads: pad_changes, what: changed.into_iter().collect(), own_model })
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
    /// Parts that keep a 3D model unlike the library's.
    pub own_models: usize,
    pub(super) put: Vec<Sexpr>,
}

impl Doc {
    /// What updating these parts, or all, from their libraries changes. Models only for chosen ones.
    pub(super) fn plan_footprints(&mut self, ids: &[u64]) -> R<FootprintPlan> {
        if self.kind != KB_DOC_BOARD {
            return Err("Only a board has footprints".into());
        }
        let chosen = ids.iter().map(|&id| self.get(id).map(|t| (t.uuid_hi, t.uuid_lo))).collect::<R<Vec<_>>>()?;
        let mut out = FootprintPlan::default();
        let mut library: HashMap<(String, u64, bool), R<Sexpr>> = HashMap::new();
        for t in self.items.iter().filter(|t| t.kind == KB_ITEM_FOOTPRINT) {
            if !chosen.is_empty() && !chosen.contains(&(t.uuid_hi, t.uuid_lo)) {
                continue;
            }
            let mut old = self.expression(*t)?;
            board_edits::by_uuid(&mut old);
            let (lib, reference) = (old.arg(0), said(&old, "Reference"));
            out.parts += 1;
            let new = library.entry((lib.clone(), turn(&old).to_bits(), on_back(&old))).or_insert_with(|| self.stands(&lib, &old));
            let made = new.as_ref().map_err(String::clone).and_then(|new| match updated(&old, new, !ids.is_empty())? {
                // What is new in it gets ids of its own in each part.
                Updated { part: Some(_), .. } => {
                    let mut own = new.clone();
                    placement::renew(&mut own);
                    updated(&old, &own, !ids.is_empty())
                }
                same => Ok(same),
            });
            match made {
                Ok(Updated { part: None, own_model, .. }) => out.own_models += usize::from(own_model),
                Ok(Updated { part: Some(fp), pads, what, own_model }) => {
                    let id = *self.stable.get(&(t.uuid_hi, t.uuid_lo)).ok_or("The part has no id")?;
                    out.own_models += usize::from(own_model && !what.contains(&"3D model"));
                    out.lines.push(FootprintLine { id, reference, footprint: lib, pads, what });
                    out.put.push(fp);
                }
                Err(e) => out.skipped.entry(format!("{lib}: {e}")).or_default().push(reference),
            }
        }
        Ok(out)
    }

    /// The library's footprint as it stands where `part` is.
    fn stands(&self, lib: &str, part: &Sexpr) -> R<Sexpr> {
        if self.library_footprint(lib).is_none() {
            return Err("not in any library".into());
        }
        let (angle, back) = (turn(part), on_back(part));
        let mut fp = self.footprint(lib, [0.; 2], if back { 180. - angle } else { angle })?;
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

    pub(super) fn update_footprints(&mut self, actor: &str, ids: &[u64]) -> R<Vec<u64>> {
        let plan = self.plan_footprints(ids)?;
        if plan.put.is_empty() {
            return Err(plan.skipped.keys().next().cloned().unwrap_or("Up to date with the libraries".into()));
        }
        self.commit_parts(actor, "Update footprints", plan.put)
    }

    /// One undo step. Pads take the nets of those with their number.
    pub(super) fn change_footprints(&mut self, actor: &str, ids: &[u64], lib: &str) -> R<Vec<u64>> {
        if self.kind != KB_DOC_BOARD {
            return Err("Only a board has footprints".into());
        }
        let mut put = vec![];
        let mut parts = 0;
        for t in ids.iter().map(|&id| self.get(id)).collect::<R<Vec<_>>>()? {
            if t.kind != KB_ITEM_FOOTPRINT {
                continue;
            }
            parts += 1;
            let mut old = self.expression(t)?;
            board_edits::by_uuid(&mut old);
            if old.arg(0) != lib {
                put.push(self.changed_footprint(&old, lib)?);
            }
        }
        match (parts, put.len()) {
            (0, _) => Err("Select a footprint first".into()),
            (_, 0) => Err(format!("Already {lib}")),
            _ => self.commit_parts(actor, "Change footprint", put),
        }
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

    fn changed_footprint(&self, old: &Sexpr, lib: &str) -> R<Sexpr> {
        let mut new = self.exchanged(old, lib)?;
        let old_pads: Vec<Sexpr> = old.all("pad").cloned().collect();
        let mut pads: Vec<Sexpr> = new.all("pad").cloned().collect();
        let origin = origin_moved(&old_pads, &pads);
        let were: Vec<String> = pads.iter().map(|p| word(p, "uuid")).collect();
        tie_pads(&old_pads, &mut pads, origin);
        let names: HashMap<String, String> = were.into_iter().zip(pads.iter().map(|p| word(p, "uuid"))).collect();
        placement::name_members(&mut new, &|m| Some(names.get(m).cloned().unwrap_or(m.to_owned())));
        let mut pads = pads.into_iter();
        for slot in new.items_mut().iter_mut().filter(|c| c.key() == "pad") {
            *slot = pads.next().ok_or("Lost a pad")?;
        }
        if let Some(by) = origin {
            // The new texts belong to the new origin already.
            let mut place = new.clone();
            move_origin(&mut place, by);
            for key in ["transform", "at"] {
                place.get(key).into_iter().for_each(|p| new.set(p.clone()));
            }
        }
        // Where it belongs in the schematic, and whether it is fitted.
        for key in ["path", "sheetname", "sheetfile", "units", "component_classes"] {
            if let Some(v) = old.get(key) {
                let after = new.items().iter().rposition(|c| matches!(c.key(), "property" | "path" | "sheetname" | "sheetfile" | "units"));
                new.items_mut().retain(|c| c.key() != key);
                let at = after.map_or(new.items().len(), |i| i + 1).min(new.items().len());
                new.items_mut().insert(at, v.clone());
            }
        }
        for flag in ["dnp", "exclude_from_bom", "exclude_from_pos_files", "board_only"] {
            update_pcb::set_flag(&mut new, flag, update_pcb::has(old, flag));
        }
        Ok(new)
    }
}

impl Document {
    /// What updating these parts, or all, from their libraries changes.
    pub fn plan_footprints(&mut self, ids: &[u64]) -> R<FootprintPlan> {
        let _turn = self.turn()?;
        self.engine.plan_footprints(ids)
    }
}

#[cfg(test)]
#[path = "change_footprint_tests.rs"]
mod tests;
