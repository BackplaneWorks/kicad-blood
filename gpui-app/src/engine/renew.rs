//! Placed symbols brought up to their library, or given another symbol, with KiCad's choices of what
//! the person's own fields and settings make way for.
use super::change_symbol::{drawing, number, part_of, plain};
use super::*;
use crate::editors::schematic_review::transform_pin;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// What is taken from the library beside the drawing and the pins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Renewal {
    /// The fields that any of this is about.
    pub fields: BTreeSet<String>,
    /// Fields that the library does not have go.
    pub extra: bool,
    /// Texts, where the library has one, and where it has none.
    pub text: bool,
    pub empty: bool,
    pub shown: bool,
    pub looks: bool,
    pub places: bool,
    pub attributes: bool,
    pub alternates: bool,
    pub maps: bool,
    /// Also the value of a power symbol, which names its net.
    pub power: bool,
}
/// The numbers taken in the whole project, and what became of those that changed.
#[derive(Clone, Debug, Default)]
pub struct Numbers {
    pub taken: BTreeSet<String>,
    pub renamed: HashMap<String, String>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Renewed {
    /// To write: symbols, and definitions of the sheet's own.
    pub items: Vec<Sexpr>,
    /// The parts that change, and in what.
    pub parts: Vec<(String, BTreeSet<&'static str>)>,
    /// The names of definitions that nothing on the sheet uses once the items are written.
    pub spare: Vec<String>,
    /// Why others stay as they are.
    pub left: BTreeMap<String, BTreeSet<String>>,
}

/// KiCad's own fields, which every symbol has.
pub const MANDATORY: [&str; 5] = ["Reference", "Value", "Footprint", "Datasheet", "Description"];

fn word(n: &Sexpr, key: &str) -> String {
    n.get(key).map(|k| k.arg(0)).unwrap_or_default()
}
/// Where the name of a field is: a private one says so first.
fn named(p: &Sexpr) -> usize {
    if matches!(p.items().get(1), Some(Sexpr::Atom(a)) if a == "private") { 2 } else { 1 }
}
pub fn name_of(p: &Sexpr) -> String {
    p.arg(named(p) - 1)
}
fn text_of(p: &Sexpr) -> String {
    p.arg(named(p))
}
fn field<'a>(n: &'a Sexpr, name: &str) -> Option<&'a Sexpr> {
    n.items().iter().find(|p| p.key() == "property" && name_of(p) == name)
}
/// The fields a library gives. What begins so is about the symbol, not a field of it.
pub fn given(def: &Sexpr) -> impl Iterator<Item = &Sexpr> {
    def.items().iter().filter(|p| p.key() == "property" && !name_of(p).starts_with("ki_"))
}
/// Older files write `~` for nothing.
fn blank(text: &str) -> bool {
    matches!(text, "" | "~")
}
fn hidden(p: &Sexpr) -> bool {
    p.flag("hide") || p.get("effects").is_some_and(|e| e.flag("hide"))
}
/// `inside`: as older files have it, among the effects.
fn hide(p: &mut Sexpr, on: bool, inside: bool) {
    let is = |n: &Sexpr| n.key() == "hide" || matches!(n, Sexpr::Atom(a) if a == "hide");
    let from = named(p) + 2;
    let mut i = 0;
    p.items_mut().retain(|n| {
        i += 1;
        i <= from || !is(n)
    });
    if let Some(e) = p.get_mut("effects") {
        e.items_mut().retain(|n| !is(n));
        if on && inside {
            e.items_mut().push(list("hide", [atom("yes")]));
            return;
        }
    }
    if on {
        let at = p.items().iter().position(|n| n.key() == "at").map_or(p.items().len(), |i| i + 1);
        p.items_mut().insert(at, list("hide", [atom("yes")]));
    }
}
/// Before what comes after it in KiCad's files.
fn put(n: &mut Sexpr, new: Sexpr, before: &[&str]) {
    if n.get(new.key()).is_some() {
        return n.set(new);
    }
    let at = n.items().iter().position(|c| before.contains(&c.key())).unwrap_or(n.items().len());
    n.items_mut().insert(at, new);
}
fn same(a: Option<&Sexpr>, b: Option<&Sexpr>) -> bool {
    a.map(|n| plain(n).compact()) == b.map(|n| plain(n).compact())
}
/// The letters, without whether they are seen.
fn letters(p: &Sexpr) -> Option<Sexpr> {
    let mut e = p.get("effects")?.clone();
    e.items_mut().retain(|n| n.key() != "hide" && !matches!(n, Sexpr::Atom(a) if a == "hide"));
    Some(e)
}
/// Where the library has a field, for a symbol that stands as this one does.
fn place(symbol: &Sexpr, theirs: &Sexpr) -> Option<Sexpr> {
    let mirror = word(symbol, "mirror");
    let turn = symbol.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
    let p = transform_pin(symbol.xy("at")?, turn, mirror == "x", mirror == "y", theirs.xy("at")?);
    let angle = theirs.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
    Some(list("at", p.into_iter().map(|v| (v * 1e4).round() / 1e4).chain([angle]).map(num)))
}
fn prefix(reference: &str) -> &str {
    reference.trim_end_matches(|c: char| c == '?' || c.is_ascii_digit())
}
impl Numbers {
    /// `old` with the letters of the library, and a number that is free. Units stay together.
    fn rename(&mut self, old: &str, letters: &str) -> String {
        let digits = old.find(|c: char| c.is_ascii_digit()).and_then(|i| old[i..].parse::<u32>().ok());
        let Some(mut number) = digits else { return format!("{letters}?") };
        if let Some(new) = self.renamed.get(old).filter(|n| prefix(n) == letters) {
            return new.clone();
        }
        let mut new = format!("{letters}{number}");
        if new != old {
            while self.taken.contains(&new) {
                number += 1;
                new = format!("{letters}{number}");
            }
            self.taken.insert(new.clone());
            self.renamed.insert(old.into(), new.clone());
        }
        new
    }
}
/// All numbers of a symbol, by the copies of its sheet in `project`.
fn each_number(symbol: &mut Sexpr, project: &str, each: &mut dyn FnMut(&mut Sexpr)) {
    let Some(all) = symbol.get_mut("instances") else { return };
    for p in all.items_mut().iter_mut().filter(|n| n.key() == "project" && n.arg(0) == project) {
        for path in p.items_mut().iter_mut().filter(|n| n.key() == "path") {
            if let Some(r) = path.get_mut("reference") {
                each(r);
            }
        }
    }
}
/// What a symbol is called, in every copy of its sheet.
pub fn numbers_of(symbol: &Sexpr, project: &str) -> Vec<String> {
    let mut out = vec![];
    each_number(&mut symbol.clone(), project, &mut |r| out.push(r.arg(0)));
    if out.is_empty() {
        out.extend(field(symbol, "Reference").map(text_of));
    }
    out
}

/// A symbol as `def` has it now, and what is new about it.
fn renewed(placed: &Sexpr, def: &Sexpr, lib: &str, how: &Renewal, numbers: &mut Numbers, project: &str, inside: bool) -> R<(Sexpr, BTreeSet<&'static str>)> {
    let mut what = BTreeSet::new();
    let mut out = placed.clone();
    let power = def.get("power").is_some();
    if word(placed, "lib_id") != lib {
        out.set(list("lib_id", [quote(lib)]));
        what.insert("symbol");
    }
    let bodies: BTreeSet<_> = def.all("symbol").filter_map(part_of).collect();
    if number(placed, "unit") > bodies.iter().map(|p| p.0).max().unwrap_or(1).max(1) {
        return Err(format!("{lib} has too few units"));
    }
    if number(placed, "body_style") > 1 && !bodies.iter().any(|p| p.1 == number(placed, "body_style")) {
        out.set(list("body_style", [num(1.)]));
        what.insert("body style");
    }
    renew_pins(&mut out, def, how, &mut what);
    if how.attributes {
        for (key, usual) in [("exclude_from_sim", "no"), ("in_bom", "yes"), ("on_board", "yes"), ("in_pos_files", "yes")] {
            let of = |n: &Sexpr| Some(word(n, key)).filter(|v| !v.is_empty()).unwrap_or_else(|| usual.into());
            if of(&out) != of(def) {
                put(&mut out, list(key, [atom(&of(def))]), &["in_bom", "on_board", "in_pos_files", "dnp", "pin_map_override", "passthrough", "locked", "fields_autoplaced", "uuid"]);
                what.insert("attributes");
            }
        }
    }
    if how.maps && out.get("pin_map_override").is_some() {
        out.items_mut().retain(|n| n.key() != "pin_map_override");
        what.insert("pin map");
    }
    // A library symbol whose file leaves one of these out has it all the same: empty and hidden, at its origin.
    let bare = MANDATORY[2..].iter().map(|name| {
        let font = list("effects", [list("font", [list("size", [num(1.27), num(1.27)])])]);
        list("property", [quote(name), quote(""), list("at", [0., 0., 0.].map(num)), list("hide", [atom("yes")]), font])
    }).collect::<Vec<_>>();
    let mut reset = false;
    let mut kept = vec![];
    for mut own in std::mem::take(out.items_mut()) {
        let name = if own.key() == "property" { name_of(&own) } else { String::new() };
        let private = own.key() == "property" && named(&own) == 2;
        if own.key() != "property" || !(private || how.fields.contains(&name)) {
            kept.push(own);
            continue;
        }
        let Some(theirs) = given(def).find(|p| name_of(p) == name).or_else(|| bare.iter().find(|p| name_of(p) == name)) else {
            if how.extra && !MANDATORY.contains(&name.as_str()) {
                what.insert("fields");
            } else {
                kept.push(own);
            }
            continue;
        };
        if named(theirs) != named(&own) {
            if private { drop(own.items_mut().remove(1)) } else { own.items_mut().insert(1, atom("private")) }
            what.insert("fields");
        }
        let text = text_of(theirs);
        if (if blank(&text) { how.empty } else { how.text }) && name != "Reference" && (name != "Value" || !power || how.power) {
            let old = text_of(&own);
            if old != text && !(blank(&old) && blank(&text)) {
                let at = named(&own) + 1;
                own.items_mut()[at] = quote(if text == "~" { "" } else { &text });
                what.insert("fields");
            }
        }
        if how.shown && hidden(&own) != hidden(theirs) {
            hide(&mut own, hidden(theirs), inside);
            what.insert("what is shown");
        }
        if how.looks {
            let angle = |p: &Sexpr| p.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
            let flags = ["show_name", "do_not_autoplace"];
            let alike = same(letters(&own).as_ref(), letters(theirs).as_ref()) && angle(&own) == angle(theirs) && flags.iter().all(|k| own.flag(k) == theirs.flag(k));
            if !alike {
                let seen = hidden(&own);
                hide(&mut own, false, inside);
                own.items_mut().retain(|n| n.key() != "effects");
                own.items_mut().extend(letters(theirs));
                for key in flags {
                    if own.flag(key) != theirs.flag(key) {
                        put(&mut own, list(key, [atom(if theirs.flag(key) { "yes" } else { "no" })]), &["do_not_autoplace", "effects"]);
                    }
                }
                if let Some([x, y]) = own.xy("at") {
                    own.set(list("at", [x, y, angle(theirs)].map(num)));
                }
                hide(&mut own, seen, inside);
                what.insert("letters");
            }
        }
        if how.places && let Some(mut to) = place(placed, theirs) {
            reset = true;
            // Its turn is one of its looks.
            let turn = own.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
            to.items_mut()[3] = num(turn);
            if !same(own.get("at"), Some(&to)) {
                own.set(to);
                what.insert("places");
            }
        }
        kept.push(own);
    }
    *out.items_mut() = kept;
    let mut end = out.items().iter().rposition(|n| n.key() == "property").map_or(out.items().len(), |i| i + 1);
    for theirs in given(def) {
        let name = name_of(theirs);
        let own = MANDATORY.contains(&name.as_str());
        // KiCad lists no private fields to choose, so it brings none.
        if named(theirs) == 2 || !how.fields.contains(&name) || field(&out, &name).is_some() || own && (blank(&text_of(theirs)) || !how.text) {
            continue;
        }
        let (mut new, at) = (theirs.clone(), named(theirs) + 1);
        if text_of(theirs) == "~" {
            new.items_mut()[at] = quote("");
        }
        new.items_mut().retain(|n| n.key() != "id");
        let seen = hidden(&new);
        hide(&mut new, false, inside);
        hide(&mut new, seen, inside);
        if let Some(to) = place(placed, theirs) {
            new.set(to);
        }
        out.items_mut().insert(end, new);
        end += 1;
        what.insert("fields");
    }
    let letters = given(def).find(|p| name_of(p) == "Reference").map(text_of).unwrap_or_default();
    if how.text && how.fields.contains("Reference") && !blank(&letters) {
        let letters = prefix(&letters).to_owned();
        let was = field(&out, "Reference").map(text_of).unwrap_or_default();
        each_number(&mut out, project, &mut |r| {
            let new = numbers.rename(&r.arg(0), &letters);
            r.items_mut()[1] = quote(&new);
        });
        let new = numbers.rename(&was, &letters);
        if let Some(p) = out.items_mut().iter_mut().find(|p| p.key() == "property" && name_of(p) == "Reference") {
            let at = named(p) + 1;
            p.items_mut()[at] = quote(&new);
        }
        if numbers_of(&out, project) != numbers_of(placed, project) || was != new {
            what.insert("numbers");
        }
    }
    if out.flag("fields_autoplaced") {
        if reset {
            // From now on they lie where the library has them, even where that is the same place.
            out.items_mut().retain(|n| n.key() != "fields_autoplaced");
            what.insert("places");
        } else {
            let mut new = out.clone();
            autoplace::arrange(&mut new, def, None);
            if !new.all("property").zip(out.all("property")).all(|(a, b)| same(Some(a), Some(b))) {
                out = new;
                what.insert("places");
            }
        }
    }
    Ok((out, what))
}
/// The pins that the library has, and none of the other functions that it no longer has.
fn renew_pins(out: &mut Sexpr, def: &Sexpr, how: &Renewal, what: &mut BTreeSet<&'static str>) {
    let theirs: Vec<&Sexpr> = def.all("symbol").flat_map(|s| s.all("pin")).collect();
    let mut order: Vec<String> = theirs.iter().map(|p| word(p, "number")).collect();
    let mut seen = HashSet::new();
    order.retain(|n| seen.insert(n.clone()));
    let own: HashSet<String> = out.all("pin").map(|p| p.arg(0)).collect();
    if own != seen {
        let pins: Vec<Sexpr> = order.iter().map(|n| out.all("pin").find(|p| p.arg(0) == *n).cloned().unwrap_or_else(|| list("pin", [quote(n), placement::fresh()]))).collect();
        out.items_mut().retain(|n| n.key() != "pin");
        let at = out.items().iter().position(|n| n.key() == "instances").unwrap_or(out.items().len());
        out.items_mut().splice(at..at, pins);
        what.insert("pins");
    }
    for pin in out.items_mut().iter_mut().filter(|n| n.key() == "pin") {
        let Some(other) = pin.get("alternate").map(|a| a.arg(0)) else { continue };
        let of = || theirs.iter().filter(|p| word(p, "number") == pin.arg(0));
        let there = of().any(|p| p.all("alternate").any(|a| a.arg(0) == other)) && !of().any(|p| word(p, "name") == other);
        if how.alternates || !there {
            pin.items_mut().retain(|n| n.key() != "alternate");
            what.insert("pin functions");
        }
    }
}

const MAPS: [&str; 2] = ["pin_maps", "associated_footprints"];
/// A sheet's own definition says the same, whatever version wrote it.
fn alike(a: &Sexpr, b: &Sexpr) -> bool {
    let texts = |d: &Sexpr| d.items().iter().filter(|p| p.key() == "property").map(|p| (name_of(p), text_of(p))).filter(|p| !blank(&p.1)).collect::<BTreeSet<_>>();
    let flag = |d: &Sexpr, key: &str| d.get(key).map(|n| plain(n).compact()).filter(|t| !t.contains("(hide no)"));
    let bits = |key: &str| {
        let of = |d: &Sexpr| Some(word(d, key)).filter(|v| !v.is_empty());
        of(a).zip(of(b)).is_none_or(|(a, b)| a == b)
    };
    drawing(a) == drawing(b)
        && texts(a) == texts(b)
        && ["pin_names", "pin_numbers"].iter().all(|k| flag(a, k) == flag(b, k))
        && ["exclude_from_sim", "in_bom", "on_board", "in_pos_files"].iter().all(|k| bits(k))
        && a.get("power").is_some() == b.get("power").is_some()
        && MAPS.iter().all(|k| same(a.get(k), b.get(k)))
}

/// The symbols of a sheet that are `meant`, as their library has them or as the symbol `to`.
pub fn renew(tree: &Sexpr, meant: &dyn Fn(&Sexpr) -> bool, to: Option<&str>, library: &BTreeMap<String, R<Sexpr>>, how: &Renewal, numbers: &mut Numbers, project: &str) -> Renewed {
    let mut done = Renewed::default();
    let own: HashMap<String, &Sexpr> = tree.get("lib_symbols").into_iter().flat_map(|l| l.all("symbol")).map(|d| (d.arg(0), d)).collect();
    let kept = |s: &Sexpr| Some(word(s, "lib_name")).filter(|n| !n.is_empty()).unwrap_or_else(|| word(s, "lib_id"));
    let inside = tree.all("symbol").flat_map(|s| s.all("property")).any(|p| p.get("effects").is_some_and(|e| e.flag("hide")));
    let called = |s: &Sexpr| numbers_of(s, project).join(", ");
    let mut ready = vec![];
    // Those that stay are still drawn as the sheet has them.
    let mut others = HashSet::new();
    for s in tree.all("symbol").filter(|s| s.get("lib_id").is_some()) {
        if !meant(s) {
            others.insert(kept(s));
            continue;
        }
        let id = to.map_or_else(|| word(s, "lib_id"), str::to_owned);
        let result = match library.get(&id) {
            Some(Ok(def)) => renewed(s, def, &id, how, numbers, project, inside).map(|r| (def, r)),
            _ => Err(format!("{id} is in no library")),
        };
        match result {
            Ok((def, r)) => ready.push((s, id, def, r)),
            Err(why) => {
                others.insert(kept(s));
                done.left.entry(why).or_default().insert(called(s));
            }
        }
    }
    let mut new: BTreeMap<String, Sexpr> = BTreeMap::new();
    for (s, id, def, (mut out, mut what)) in ready {
        let old = own.get(&kept(s)).copied();
        let mut def = def.clone();
        if !how.maps && let Some(old) = old {
            def.items_mut().retain(|n| !MAPS.contains(&n.key()));
            for key in MAPS {
                if let Some(map) = old.get(key) {
                    put(&mut def, map.clone(), &["symbol", "embedded_fonts"]);
                }
            }
        }
        match old {
            Some(old) if drawing(old) != drawing(&def) => drop(what.insert("drawing")),
            Some(old) if !alike(old, &def) => drop(what.insert("library data")),
            None => drop(what.insert("drawing")),
            _ => {}
        }
        // It is filed by its own name, unless something else by that name stays on the sheet.
        let base = id.rsplit(':').next().unwrap_or(&id).to_owned();
        let free = |name: &String| match (new.get(name), own.get(name)) {
            (Some(d), _) => alike(d, &def),
            (None, Some(d)) => alike(d, &def) || *name == id && !others.contains(name),
            (None, None) => true,
        };
        let name = [id.clone()].into_iter().chain((1..).map(|n| format!("{base}_{n}"))).find(free).unwrap_or_else(|| id.clone());
        if !new.contains_key(&name) && own.get(&name).is_none_or(|d| !alike(d, &def)) {
            new.insert(name.clone(), if name == id { def } else { clipboard::renamed(&def, &name) });
        }
        out.items_mut().retain(|n| n.key() != "lib_name");
        if name != id {
            out.items_mut().insert(1, list("lib_name", [quote(&name)]));
        }
        if what.is_empty() && s.get("lib_name").is_some_and(|n| n.arg(0) != name) {
            what.insert("own copy");
        }
        if out != *s {
            done.items.push(out);
        }
        if !what.is_empty() {
            done.parts.push((called(s), what));
        }
    }
    done.items.extend(new.into_values());
    if !done.items.is_empty() {
        done.spare = spare(tree, &done.items);
    }
    done
}
/// The definitions of `tree` that nothing needs with `items` written. What is named anywhere on the sheet,
/// or is what another one derives from, is needed.
fn spare(tree: &Sexpr, items: &[Sexpr]) -> Vec<String> {
    fn words(n: &Sexpr, all: &mut HashSet<String>) {
        match n {
            Sexpr::Atom(_) => drop(all.insert(n.text())),
            Sexpr::List(l) => l.iter().for_each(|n| words(n, all)),
        }
    }
    let placed = |s: &&Sexpr| s.key() != "symbol" || s.get("lib_id").is_some();
    let written: HashSet<String> = items.iter().filter(placed).map(|s| word(s, "uuid")).collect();
    let mut named = HashSet::new();
    let stay = tree.items().iter().filter(|n| n.key() != "lib_symbols" && !written.contains(&word(n, "uuid")));
    stay.chain(items.iter().filter(placed)).for_each(|n| words(n, &mut named));
    let now: Vec<&Sexpr> = tree.get("lib_symbols").into_iter().flat_map(|l| l.all("symbol")).collect();
    let defs: BTreeMap<String, &Sexpr> = now.iter().copied().chain(items.iter().filter(|n| !placed(n))).map(|d| (d.arg(0), d)).collect();
    let mut kept: Vec<&str> = defs.keys().filter(|d| named.contains(*d)).map(String::as_str).collect();
    let mut needed = HashSet::new();
    while let Some(name) = kept.pop() {
        if needed.insert(name) && let Some((base, _)) = defs.get(name).and_then(|d| defs.get_key_value(&word(d, "extends"))) {
            kept.push(base);
        }
    }
    now.iter().map(|d| d.arg(0)).filter(|d| !needed.contains(d.as_str())).collect()
}

#[cfg(test)]
#[path = "renew_tests.rs"]
mod tests;
