//! Copy and paste, in the text KiCad's own editors put on the clipboard: a small board whose
//! origin is the place it was copied from, or a sheet's symbol definitions and items where they were.
use super::*;
use crate::canvas::Item;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use crate::editors::{text_style, tools::Numbers};
use super::board_edits::identity;
use std::collections::{HashMap, HashSet};

/// What a clipboard holds.
#[derive(Debug, Default)]
pub(super) struct Clip {
    board: bool,
    version: Option<Sexpr>,
    layers: Option<Sexpr>,
    definitions: Vec<Sexpr>,
    items: Vec<Sexpr>,
}

/// What a clipboard holds, as it looks.
pub struct Glimpse {
    pub board: bool,
    pub shapes: Vec<Item>,
}

impl Clip {
    pub fn parse(text: &str) -> R<Self> {
        const NOTHING: &str = "There is nothing on the clipboard that can be pasted here";
        if !text.trim_start().starts_with('(') {
            return Err(NOTHING.into());
        }
        // A sheet's clipboard is several expressions, not one.
        let all = sexpr::parse(&format!("(clip {text}\n)")).map_err(|_| NOTHING)?;
        let mut clip = Self::default();
        let (mut nets, mut items) = (HashMap::new(), vec![]);
        let mut take = |n: &Sexpr| match n.key() {
            "version" => clip.version = Some(n.clone()),
            "layers" => clip.layers = Some(n.clone()),
            "lib_symbols" => clip.definitions.extend(n.all("symbol").cloned()),
            "net" => {
                nets.insert(n.arg(0), n.arg(1));
            }
            _ if identity(n).is_some() => {
                let mut item = n.clone();
                board_edits::by_uuid(&mut item);
                items.push(item);
            }
            _ => {}
        };
        for root in all.items().iter().skip(1) {
            match root.key() {
                "kicad_pcb" | "kicad_sch" => root.items().iter().for_each(&mut take),
                _ => take(root),
            }
        }
        clip.items = items;
        clip.board = all.items().iter().any(|n| matches!(n.key(), "kicad_pcb" | "footprint"));
        if clip.items.is_empty() {
            return Err(NOTHING.into());
        }
        if clip.board {
            clip.items.iter_mut().for_each(|n| name_nets(n, &nets));
        }
        Ok(clip)
    }
    /// A document of its own, for the engine to draw.
    fn document(&self) -> String {
        let version = self.version.clone().unwrap_or_else(|| list("version", [atom("20260306")]));
        let mut n = vec![version, list("generator", [quote("kicad-blood")])];
        if self.board {
            n.extend(self.layers.clone());
        } else {
            n.extend([placement::fresh(), list("paper", [quote("A4")]), list("lib_symbols", self.definitions.iter().cloned())]);
        }
        n.extend(self.items.iter().cloned());
        list(if self.board { "kicad_pcb" } else { "kicad_sch" }, n).to_file()
    }
}

/// Older boards number their nets, and list the names. Newer ones have only the names.
fn name_nets(n: &mut Sexpr, nets: &HashMap<String, String>) {
    let Sexpr::List(children) = n else { return };
    for child in children.iter_mut() {
        if child.key() != "net" {
            name_nets(child, nets);
            continue;
        }
        let numbered = matches!(child.items().get(1), Some(Sexpr::Atom(a)) if !a.starts_with('"'));
        if numbered {
            let name = child.items().get(2).map(|_| child.arg(1)).or_else(|| nets.get(&child.arg(0)).cloned());
            *child = list("net", [quote(&name.unwrap_or_default())]);
        }
    }
    children.retain(|c| c.key() != "net" || !c.arg(0).is_empty());
}

/// Older boards refer to a board-local net table. Never reuse source codes.
fn number_nets(item: &mut Sexpr, codes: &HashMap<String, u32>) -> R<()> {
    // Zone keepouts on older boards carry an explicit unconnected net.
    if item.key() == "zone" && item.get("net").is_none() {
        item.items_mut().push(list("net", [atom("0")]));
        return Ok(());
    }
    let pad = item.key() == "pad";
    let Sexpr::List(children) = item else { return Ok(()) };
    for child in children {
        if child.key() == "net" {
            let name = child.arg(0);
            let code = codes.get(&name).ok_or_else(|| format!("No net {name} on this board"))?;
            let mut args = vec![atom(&code.to_string())];
            if pad { args.push(quote(&name)); }
            *child = list("net", args);
        } else {
            number_nets(child, codes)?;
        }
    }
    Ok(())
}

/// A footprint's place as KiCad 10.99 writes it, or as KiCad 10 does. Nothing else differs.
fn placed_as(n: &mut Sexpr, newer: bool) -> R<()> {
    let Some(i) = n.items().iter().position(|c| matches!(c.key(), "at" | "transform")) else {
        return Err("A footprint without a place".into());
    };
    let old = &n.items()[i];
    n.items_mut()[i] = match (old.key(), newer) {
        ("at", true) => {
            let at = |i| num(old.num(i).unwrap_or(0.));
            list("transform", [list("translate", [at(0), at(1)]), list("rotate", [at(2)]), list("scale", [num(1.), num(1.)])])
        }
        ("transform", false) => {
            let [x, y] = old.xy("translate").ok_or("A footprint without a place")?;
            if old.xy("scale").is_some_and(|s| s != [1.; 2]) {
                return Err("This footprint is scaled, which the board's older format cannot hold".into());
            }
            let angle = old.get("rotate").and_then(|r| r.num(0)).filter(|a| *a != 0.);
            list("at", [x, y].into_iter().chain(angle).map(num))
        }
        _ => return Ok(()),
    };
    Ok(())
}

/// New UUIDs throughout. What names another item of the same clipboard, as a group its members,
/// names the new one.
fn renew(items: &mut [Sexpr]) {
    fn each(n: &mut Sexpr, new: &mut HashMap<String, Sexpr>) {
        if matches!(n.key(), "uuid" | "tstamp") {
            let old = n.arg(0);
            *n = new.entry(old).or_insert_with(placement::fresh).clone();
        } else if let Sexpr::List(children) = n {
            children.iter_mut().for_each(|c| each(c, new));
        }
    }
    let mut new = HashMap::new();
    items.iter_mut().for_each(|n| each(n, &mut new));
    fn reconnect(n: &mut Sexpr, new: &HashMap<String, Sexpr>) {
        if let Some(members) = n.get_mut("members") {
            let kept: Vec<_> = (0..members.items().len() - 1)
                .filter_map(|i| Some(quote(&new.get(&members.arg(i))?.arg(0)))).collect();
            *members = list("members", kept);
        }
        if let Sexpr::List(children) = n {
            children.iter_mut().for_each(|c| reconnect(c, new));
        }
    }
    items.iter_mut().for_each(|n| reconnect(n, &new));
}

/// `R12` where that is free, else the first number that is. `R?` stays.
fn numbered(name: &str, used: &HashSet<String>) -> String {
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    if prefix == name || !used.contains(name) {
        return name.to_owned();
    }
    // Power symbols count with leading zeros.
    let wide = name.len() - prefix.len();
    let wide = if name[prefix.len()..].starts_with('0') { wide } else { 0 };
    (1u64..).map(|n| format!("{prefix}{n:0wide$}")).find(|n| !used.contains(n)).expect("endless numbers")
}

/// `R12` is `R` and 12, `#PWR01` is `#PWR` and 1, and `R?` has no number.
pub(super) fn split(name: &str) -> (&str, Option<u64>) {
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?');
    (prefix, name[prefix.len()..].parse().ok())
}
/// Number new symbols in every copy of their sheet in this project, as KiCad does. Those that
/// have a number keep it where it is free, or else count on from it. Fields say what they are `here`.
pub(super) fn number(symbols: &mut [&mut Sexpr], project: &str, here: Option<&str>, numbers: &Numbers) {
    let mut used: HashSet<(String, u64)> = numbers.taken.iter().filter_map(|t| split(t).1.map(|n| (split(t).0.to_owned(), n))).collect();
    let mut occupied: HashMap<(String, u64), Vec<(String, String, u32)>> = HashMap::new();
    for (reference, lib, value, unit) in &numbers.parts {
        let (prefix, Some(n)) = split(reference) else { continue };
        occupied.entry((prefix.to_owned(), n)).or_default().push((lib.clone(), value.clone(), *unit));
    }
    let names: Vec<String> = symbols.iter().map(|s| reference_of(s).unwrap_or_default()).collect();
    let metas: Vec<(String, String, u32)> = symbols.iter().map(|s| {
        let lib = s.get("lib_id").map(|l| l.arg(0)).unwrap_or_default();
        let val = s.all("property").find(|p| p.arg(0) == "Value").map(|p| p.arg(1)).unwrap_or_default();
        let unit = s.get("unit").and_then(|u| u.num(0)).unwrap_or(1.).round().max(1.) as u32;
        (lib, val, unit)
    }).collect();
    let mut order: Vec<usize> = (0..symbols.len()).filter(|&i| !names[i].is_empty()).collect();
    order.sort_by_key(|&i| (split(&names[i]).0, split(&names[i]).1.unwrap_or(u64::MAX)));
    let mut given: Vec<Vec<String>> = vec![vec![]; symbols.len()];
    for (_, after) in &numbers.copies {
        // The units of a part stay together.
        let mut parts: HashMap<(&str, &str, &str), String> = HashMap::new();
        for &i in &order {
            let name = &*names[i];
            let (lib, val, unit) = &metas[i];
            let (prefix, own) = split(name);
            let power = name.starts_with('#');
            if let Some(new) = parts.get(&(name, lib.as_str(), val.as_str())).filter(|_| own.is_some()) {
                if let Some(n) = split(new).1 {
                    occupied.entry((prefix.to_owned(), n)).or_default().push((lib.clone(), val.clone(), *unit));
                }
                given[i].push(new.clone());
                continue;
            }
            let group_units: Vec<u32> = if own.is_some() {
                order.iter().copied().filter(|&j| names[j] == name && metas[j].0 == *lib && metas[j].1 == *val).map(|j| metas[j].2).collect()
            } else {
                vec![*unit]
            };
            let unique_units = {
                let mut u = group_units.clone();
                u.sort_unstable();
                u.dedup();
                u.len() == group_units.len()
            };
            let fits = |n: u64, used: &HashSet<(String, u64)>, occupied: &HashMap<(String, u64), Vec<(String, String, u32)>>| {
                let key = (prefix.to_owned(), n);
                if !used.contains(&key) {
                    return true;
                }
                if power || lib.is_empty() || !unique_units {
                    return false;
                }
                occupied.get(&key).is_some_and(|existing| {
                    !existing.is_empty()
                        && existing.iter().all(|(el, ev, eu)| el == lib && ev == val && !group_units.contains(eu))
                })
            };
            let from = own.filter(|n| *n > 0 && !numbers.by_page).unwrap_or(after + 1);
            let new = match given[i].first() {
                Some(first) if numbers.shared && !power => first.clone(),
                _ => {
                    let n = (from..).find(|&n| fits(n, &used, &occupied)).expect("endless numbers");
                    match own == Some(n) {
                        true => name.to_owned(),
                        false => format!("{prefix}{}{n}", if power { "0" } else { "" }),
                    }
                }
            };
            if let Some(n) = split(&new).1 {
                let key = (prefix.to_owned(), n);
                used.insert(key.clone());
                occupied.entry(key).or_default().push((lib.clone(), val.clone(), *unit));
            }
            parts.insert((name, lib.as_str(), val.as_str()), new.clone());
            given[i].push(new);
        }
    }
    let same = |path: &str| here.is_some_and(|h| h.trim_end_matches('/') == path.trim_end_matches('/'));
    let shown = numbers.copies.iter().position(|c| same(&c.0)).unwrap_or(0);
    for i in order {
        let Some(now) = given[i].get(shown) else { continue };
        let unit = symbols[i].get("unit").and_then(|u| u.num(0)).unwrap_or(1.);
        let paths = numbers.copies.iter().zip(&given[i]).map(|((path, _), r)| list("path", [quote(path), list("reference", [quote(r)]), list("unit", [num(unit)])]));
        let own = list("instances", [list("project", std::iter::once(quote(project)).chain(paths))]);
        name(symbols[i], now);
        symbols[i].items_mut().retain(|c| c.key() != "instances");
        symbols[i].items_mut().push(own);
    }
}
/// What the symbol's field says.
pub(super) fn name(symbol: &mut Sexpr, reference: &str) {
    if let Some(p) = symbol.items_mut().iter_mut().find(|p| p.key() == "property" && p.arg(0) == "Reference") {
        p.items_mut()[2] = quote(reference);
    }
}

pub(super) fn reference_of(symbol: &Sexpr) -> Option<String> {
    symbol.all("property").find(|p| p.arg(0) == "Reference").map(|p| p.arg(1))
}
/// All references a sheet's symbols have, in every copy of it.
pub(crate) fn references(sheet: &Sexpr) -> Vec<String> {
    let mut out = vec![];
    for symbol in sheet.all("symbol") {
        out.extend(reference_of(symbol));
        let paths = symbol.get("instances").into_iter().flat_map(|i| i.all("project")).flat_map(|p| p.all("path"));
        out.extend(paths.filter_map(|p| p.get("reference")).map(|r| r.arg(0)));
    }
    out
}

/// Placed `(reference, lib_id, value, unit)` slots of every symbol on `sheet`, across all copies.
pub(crate) fn part_units(sheet: &Sexpr) -> Vec<(String, String, String, u32)> {
    let mut out = vec![];
    for symbol in sheet.all("symbol") {
        let lib = symbol.get("lib_id").map(|l| l.arg(0)).unwrap_or_default();
        let val = symbol.all("property").find(|p| p.arg(0) == "Value").map(|p| p.arg(1)).unwrap_or_default();
        let base_unit = symbol.get("unit").and_then(|u| u.num(0)).unwrap_or(1.).round().max(1.) as u32;
        let mut had_instance = false;
        for path in symbol.get("instances").into_iter().flat_map(|i| i.all("project")).flat_map(|p| p.all("path")) {
            if let Some(reference) = path.get("reference").map(|r| r.arg(0)) {
                let unit = path.get("unit").and_then(|u| u.num(0)).map(|u| u.round().max(1.) as u32).unwrap_or(base_unit);
                out.push((reference, lib.clone(), val.clone(), unit));
                had_instance = true;
            }
        }
        if !had_instance && let Some(reference) = reference_of(symbol) {
            out.push((reference, lib, val, base_unit));
        }
    }
    out
}

/// A unique hierarchical sheet name: keeps `name` if unused, increments a trailing number
/// (e.g. `Channel 1` -> `Channel 2`), or appends `_1`, `_2`, ... when there is no trailing number.
fn unique_sheet_name(name: &str, used: &HashSet<String>) -> String {
    if !used.contains(name) {
        return name.to_owned();
    }
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    if prefix != name {
        return numbered(name, used);
    }
    (1u64..)
        .map(|n| format!("{name}_{n}"))
        .find(|cand| !used.contains(cand))
        .expect("endless numbers")
}

/// Check that pasting a `(sheet ...)` referencing `sheetfile` into a schematic with UUID `dest_uuid`
/// in `dest_folder` will not create a direct or indirect recursive sheet hierarchy (A -> A or A -> B -> A).
fn check_sheet_cycle(sheetfile: &str, dest_folder: &std::path::Path, dest_uuid: &str) -> R<()> {
    if sheetfile.is_empty() || dest_uuid.is_empty() || dest_folder.as_os_str().is_empty() {
        return Ok(());
    }
    let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut stack = vec![canon(&dest_folder.join(sheetfile))];
    let mut visited = HashSet::new();
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur.clone()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&cur) else { continue };
        let Ok(parsed) = sexpr::parse(&text) else { continue };
        if parsed.get("uuid").is_some_and(|u| u.arg(0) == dest_uuid) {
            return Err(format!(
                "Cannot paste sheet \"{sheetfile}\": it would create a recursive sheet hierarchy"
            ));
        }
        let base = cur.parent().unwrap_or_else(|| std::path::Path::new("."));
        for child in parsed.all("sheet") {
            let Some(sf) = child.all("property").find(|p| p.arg(0) == "Sheetfile").map(|p| p.arg(1)) else {
                continue;
            };
            if !sf.is_empty() {
                stack.push(canon(&base.join(&sf)));
            }
        }
    }
    Ok(())
}

/// Fit pasted hierarchical `(sheet ...)` items to the destination schematic:
/// reject recursive sheet cycles, preserve an unused sheet UUID in its original parent (so cut+paste
/// back into the same parent keeps child symbol instance paths and PCB links intact), deduplicate
/// `Sheetname` on collision, keep `Sheetfile`, and rewrite `(instances ...)` to `paths`.
pub(super) fn fit_pasted_sheets(
    items: &mut [Sexpr],
    target: &Sexpr,
    paths: &Sexpr,
    dest_folder: &std::path::Path,
    original_sheets: &HashMap<usize, Sexpr>,
) -> R<()> {
    let dest_uuid = target.get("uuid").map(|u| u.arg(0)).unwrap_or_default();
    let mut existing_uuids: HashSet<String> = target
        .items()
        .iter()
        .filter_map(|n| n.get("uuid").map(|u| u.arg(0)))
        .collect();
    existing_uuids.extend(target.all("sheet").flat_map(|s| s.all("pin"))
        .filter_map(|pin| pin.get("uuid").map(|u| u.arg(0))));
    if !dest_uuid.is_empty() {
        existing_uuids.insert(dest_uuid.clone());
    }
    let mut used_names: HashSet<String> = target
        .all("sheet")
        .filter_map(|s| s.all("property").find(|p| p.arg(0) == "Sheetname").map(|p| p.arg(1)))
        .collect();
    let mut used_pages: HashSet<String> = target
        .all("sheet")
        .flat_map(|s| s.get("instances").into_iter())
        .flat_map(|i| i.all("project"))
        .flat_map(|p| p.all("path"))
        .filter_map(|p| p.get("page"))
        .map(|p| p.arg(0))
        .filter(|p| !p.is_empty())
        .collect();
    used_pages.insert("1".into());

    for (idx, n) in items.iter_mut().enumerate().filter(|(_, n)| n.key() == "sheet") {
        if let Some(sf) = n.all("property").find(|p| p.arg(0) == "Sheetfile").map(|p| p.arg(1)) {
            check_sheet_cycle(&sf, dest_folder, &dest_uuid)?;
        }
        // An unused UUID alone does not establish a move: the clipboard may
        // have come from an entirely different parent or project.
        if let Some(original) = original_sheets.get(&idx)
            && let Some(owners) = original.get("instances")
            && let Some(id) = original.get("uuid").map(|u| u.arg(0))
            && uuid_words(&id).is_some()
            && !existing_uuids.contains(&id)
            && owners.all("project").any(|p| p.all("path").any(|old| {
                paths.all("project").any(|dest| dest.arg(0) == p.arg(0)
                    && dest.all("path").any(|path| path.arg(0) == old.arg(0)))
            }))
        {
            *n.get_mut("uuid").ok_or("Missing sheet UUID")? = list("uuid", [quote(&id)]);
            existing_uuids.insert(id);
            for (pin, old) in n.items_mut().iter_mut().filter(|p| p.key() == "pin").zip(original.all("pin")) {
                if let (Some(u), Some(original_id)) = (pin.get_mut("uuid"), old.get("uuid")) {
                    let key = original_id.arg(0);
                    if uuid_words(&key).is_some() && existing_uuids.insert(key) {
                        *u = original_id.clone();
                    }
                }
            }
        }
        if let Some(p) = n.items_mut().iter_mut().find(|p| p.key() == "property" && p.arg(0) == "Sheetname") {
            let old = p.arg(1);
            let new = unique_sheet_name(&old, &used_names);
            used_names.insert(new.clone());
            p.items_mut()[2] = quote(&new);
        }
        let orig_page = n
            .get("instances")
            .and_then(|i| i.all("project").next())
            .and_then(|p| p.all("path").next())
            .and_then(|p| p.get("page"))
            .map(|p| p.arg(0))
            .unwrap_or_default();
        let mut own = paths.clone();
        for path in own
            .items_mut()
            .iter_mut()
            .filter(|p| p.key() == "project")
            .flat_map(|p| p.items_mut())
            .filter(|p| p.key() == "path")
        {
            let orig_page = n.get("instances").into_iter().flat_map(|o| o.all("project"))
                .flat_map(|p| p.all("path")).find(|old| old.arg(0) == path.arg(0))
                .and_then(|old| old.get("page")).map(|p| p.arg(0)).unwrap_or_else(|| orig_page.clone());
            let page = if !orig_page.is_empty() && !used_pages.contains(&orig_page) {
                orig_page.clone()
            } else {
                (2u64..)
                    .map(|k| k.to_string())
                    .find(|p| !used_pages.contains(p))
                    .expect("endless pages")
            };
            used_pages.insert(page.clone());
            *path = list("path", [quote(&path.arg(0)), list("page", [quote(&page)])]);
        }
        n.items_mut().retain(|c| c.key() != "instances");
        n.items_mut().push(own);
    }
    Ok(())
}

/// The definition under another name, with the drawings inside that repeat it.
pub(super) fn renamed(def: &Sexpr, name: &str) -> Sexpr {
    let mut out = def.clone();
    let old = def.arg(0);
    let old = old.rsplit(':').next().unwrap_or_default();
    out.items_mut()[1] = quote(name);
    for unit in out.items_mut().iter_mut().filter(|n| n.key() == "symbol") {
        if let Some(rest) = unit.arg(0).strip_prefix(old) {
            unit.items_mut()[1] = quote(&format!("{name}{rest}"));
        }
    }
    out
}

/// Include descendants of selected groups and the metadata of every completely
/// selected group or tuning pattern. A partial selection never pulls in an unselected sibling.
fn include_groups(board: &Sexpr, items: &mut Vec<Sexpr>) -> R<()> {
    let uuid = |n: &Sexpr| identity(n).map(|u| u.arg(0));
    let groups: Vec<_> = board.all("group").chain(board.all("generated")).filter_map(|g| {
        let members = g.get("members")?;
        let names: Vec<_> = (1..members.items().len()).map(|i| members.arg(i-1)).collect();
        Some((uuid(g)?, g, names))
    }).collect();
    if groups.is_empty() { return Ok(()); }
    let mut selected: HashSet<_> = items.iter().filter_map(uuid).collect();
    let mut lookup = None;
    loop {
        let before = selected.len();
        for (id, group, members) in &groups {
            if selected.contains(id) {
                for name in members {
                    if selected.insert(name.clone()) {
                        let nodes = lookup.get_or_insert_with(|| board.items().iter()
                            .filter_map(|n| Some((uuid(n)?, n))).collect::<HashMap<_, _>>());
                        let node = nodes.get(name).ok_or_else(|| format!("Missing group member {name}"))?;
                        items.push((*node).clone());
                    }
                }
            } else if !members.is_empty() && members.iter().all(|m| selected.contains(m)) {
                selected.insert(id.clone());
                items.push((*group).clone());
            }
        }
        if before == selected.len() { return Ok(()); }
    }
}

impl crate::engine::Document {
    /// What goes with a cut: groups have no shape, and those that are cut whole go with what is in them.
    /// One that loses only some of its members keeps the rest, as when they are deleted.
    pub(crate) fn cut_ids(&mut self, text: &str, ids: &[u64]) -> R<Vec<u64>> {
        if !text.trim_start().starts_with("(kicad_pcb") { return Ok(ids.to_vec()); }
        let _turn = self.turn()?;
        let clip = Clip::parse(text)?;
        let mut cut = vec![];
        for n in &clip.items {
            let name = n.get("uuid").ok_or("Missing clipboard UUID")?.arg(0);
            cut.push(self.find(&name)?);
        }
        Ok(cut)
    }
}

impl Doc {
    /// The id of an owner of items that the engine does not draw, until the next refresh.
    pub(super) fn known(&mut self, key: (u64, u64)) -> u64 {
        let next = self.stable.len() as u64 + 1;
        let id = *self.stable.entry(key).or_insert(next);
        if let std::collections::hash_map::Entry::Vacant(slot) = self.index.entry(id) {
            slot.insert(self.items.len());
            self.ids.push(id);
            self.items.push(Raw { uuid_hi: key.0, uuid_lo: key.1, parent: KB_NONE, ..Raw::default() });
        }
        id
    }

    pub(super) fn drawn_from(bytes: &[u8]) -> R<Self> {
        library()?;
        let mut doc = Doc::default();
        status("read the clipboard", unsafe { api().kb_doc_open_bytes(bytes.as_ptr(), bytes.len(), &mut doc.h) })?;
        doc.drills.keep = true;
        doc.refresh()?;
        Ok(doc)
    }

    /// What an edit would add, as it looks after the flips and turns that follow it.
    pub(super) fn ghost(&mut self, edits: &[Edit]) -> R<Vec<Item>> {
        let (edit, then) = edits.split_first().ok_or("Nothing to draw")?;
        self.apart(edit)?.seen_after(then)
    }
    /// All that is in it, as it looks after these flips and turns.
    fn seen_after(mut self, then: &[Edit]) -> R<Vec<Item>> {
        for edit in then {
            let mut all: Vec<u64> = self.scene.as_ref().ok_or("This cannot be drawn")?.items().iter().map(|i| i.id).collect();
            all.sort();
            all.dedup();
            let edit = match edit.clone() {
                Edit::Flip { center, mirror, .. } => Edit::Flip { ids: all, center, mirror },
                Edit::Rotate { center, degrees, .. } => Edit::Rotate { ids: all, center, degrees },
                Edit::SwapPlaces { .. } => Edit::SwapPlaces { ids: self.as_written()? },
                _ => return Err("Only a flip, a turn or a swap can follow".into()),
            };
            Session::apply(&mut self, "", &edit)?;
        }
        Ok(self.scene.take().ok_or("This cannot be drawn")?.items().to_vec())
    }
    /// The items in the order of the text.
    fn as_written(&mut self) -> R<Vec<u64>> {
        let whole = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
        let keys = whole.items().iter().filter_map(|n| uuid_words(&n.get("uuid")?.arg(0)));
        Ok(keys.filter_map(|k| self.stable.get(&k).copied()).collect())
    }
    /// What an edit would add, in a document of its own.
    fn apart(&mut self, edit: &Edit) -> R<Doc> {
        let board = self.kind == KB_DOC_BOARD;
        if let (Edit::Paste { text, numbers: Some(numbers), .. }, false) = (edit, board) {
            // As it is on the clipboard, with the numbers its parts will have.
            let mut clip = Clip::parse(text)?;
            let sheet = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
            self.renumber(&mut clip.items, numbers, &sheet)?;
            return Doc::drawn_from(clip.document().as_bytes());
        }
        let mut clip = Clip { board, ..Clip::default() };
        match self.rewrite(edit)? {
            Some(batch) => clip.items = batch.put,
            None => {
                let (nodes, definition) = self.made(edit)?;
                clip.items = nodes;
                clip.definitions.extend(definition.map(|d| d.0));
            }
        }
        let whole = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
        if board {
            (clip.version, clip.layers) = (whole.get("version").cloned(), whole.get("layers").cloned());
        } else if clip.definitions.is_empty() {
            let used: HashSet<String> = clip.items.iter().filter_map(name_of).collect();
            clip.definitions = whole.get("lib_symbols").into_iter().flat_map(|l| l.all("symbol")).filter(|d| used.contains(&d.arg(0))).cloned().collect();
        }
        Doc::drawn_from(clip.document().as_bytes())
    }

    /// The items as KiCad copies them. `from` is the place on a board they will be held by.
    /// A text of a footprint as one of the board's own, looking as it did: those know no upright.
    fn copied_piece(&self, id: u64) -> R<Sexpr> {
        if pieces::is_pad(id) {
            return self.copied_pad(id);
        }
        let mut n = self.node_of(id)?;
        plates::words::disown(&mut n);
        if !text_style::is_free(&n)
            && let Some(at) = n.get_mut("at")
        {
            let angle = at.num(2).unwrap_or(0.).rem_euclid(360.);
            if angle > 90. && angle <= 270. {
                at.items_mut().truncate(3);
                at.items_mut().push(num((angle + 180.) % 360.));
            }
        }
        text_style::stand(&mut n, true);
        text_style::show(&mut n, true, false);
        let name = match n.arg(0).as_str() {
            "${REFERENCE}" => "REFERENCE",
            "${VALUE}" => "VALUE",
            _ => return Ok(n),
        };
        let owner = self.expression(self.get(self.owner(id)?)?)?;
        if let Some(said) = text_vars::of_part(&owner, None, name) {
            n.items_mut()[1] = quote(&said);
        }
        Ok(n)
    }

    /// What these say as they are shown, a line for each, as KiCad's Copy as Text has it. The cells of a
    /// table are parted by tabs. What says nothing is left out.
    pub(super) fn said(&mut self, ids: &[u64]) -> R<String> {
        let vars = std::cell::OnceCell::new();
        // What is drawn has these filled in, and lines broken where a box ends.
        let mut prims = vec![];
        read_into(&mut prims, 1, |p, n, r| unsafe { api().kb_scene_prims(self.h, p, n, r) })?;
        prims.retain(|p: &kicad_scene_Prim| p.kind == KB_PRIM_TEXT);
        let mut out = vec![];
        for &id in ids {
            let t = self.raw(id)?;
            if t.kind == KB_ITEM_PAD {
                continue;
            }
            let text = if matches!(t.kind, KB_ITEM_PIN | KB_ITEM_SHEET_PIN) {
                Session::properties(self, id)?.into_iter().find(|p| p.0 == "Name").map(|p| p.1).filter(|n| n != "~").unwrap_or_default()
            } else if pieces::is_piece(id) {
                self.lettered(&prims, self.pieces.of.iter().position(|p| *p == id), &vars)?
            } else {
                let n = self.expression(t)?;
                match n.key() {
                    "table" | "drill_chart" | "stackup_table" => {
                        let across = n.get("column_count").and_then(|c| c.num(0)).map_or(1, |c| (c as usize).max(1));
                        let cells: Vec<String> = n.get("cells").into_iter().flat_map(|c| c.all("table_cell"))
                            .map(|c| self.spelled(&text_vars::plain(&c.arg(0)), &c.get("layer").map(|l| l.arg(0)).unwrap_or_default(), None, &vars)).collect();
                        cells.chunks(across).map(|row| row.join("\t")).collect::<Vec<_>>().join("\n")
                    }
                    "gr_text" | "gr_text_box" | "dimension" | "text" | "text_box" | "label" | "global_label" | "hierarchical_label" => {
                        self.lettered(&prims, self.index.get(&id).copied(), &vars)?
                    }
                    _ => continue,
                }
            };
            out.push(text.trim().to_owned());
        }
        out.retain(|t| !t.is_empty());
        if out.is_empty() { Err("Nothing selected has a text to copy".into()) } else { Ok(out.join("\n")) }
    }
    /// The words drawn for the item at this place.
    fn lettered(&self, prims: &[kicad_scene_Prim], at: Option<usize>, vars: &std::cell::OnceCell<text_vars::Vars>) -> R<String> {
        let mut lines: Vec<String> = vec![];
        for p in prims.iter().filter(|p| Some(p.item as usize) == at) {
            let text = text_vars::plain(self.text_at(p.first, p.count)?);
            let text = self.spelled(&text, self.layer_name(p.layer), self.sheet_symbol(p.item).as_deref(), vars);
            // One on several layers is drawn once on each.
            if !lines.contains(&text) {
                lines.push(text);
            }
        }
        Ok(lines.join("\n"))
    }

    pub(super) fn copy_out(&mut self, ids: &[u64], from: XY) -> R<String> {
        if ids.is_empty() {
            return Err("No items selected".into());
        }
        // A text goes with its footprint when that is chosen too.
        let (alone, whole) = if self.kind == KB_DOC_BOARD { self.split_pieces(ids)? } else { (vec![], ids.to_vec()) };
        let mut items = alone.into_iter().map(|id| self.copied_piece(id)).collect::<R<Vec<_>>>()?;
        for id in whole {
            let mut n = self.expression(self.get(id)?)?;
            match n.key() {
                "group" if self.kind != KB_DOC_BOARD => return Err("Only board groups can be copied".into()),
                _ => {}
            }
            if let Some(name) = self.reference(&n) {
                if let Some(p) = n.items_mut().iter_mut().find(|p| p.key() == "property" && p.arg(0) == "Reference") {
                    p.items_mut()[2] = quote(&name);
                }
            }
            items.push(n);
        }
        let used: HashSet<String> = items.iter().filter_map(name_of).collect();
        // Without symbols there is nothing on the sheet to look up.
        let whole = if self.kind != KB_DOC_BOARD && used.is_empty() { list("kicad_sch", []) } else {
            sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?
        };
        if self.kind == KB_DOC_BOARD {
            include_groups(&whole, &mut items)?;
            // Older Blood scenes omit non-drawing group owners. Index only
            // copied groups, until the next refresh, so Cut can delete by UUID.
            for group in items.iter_mut().filter(|n| matches!(n.key(), "group" | "generated")) {
                board_edits::by_uuid(group);
                let key = group.get("uuid").and_then(|u| uuid_words(&u.arg(0))).ok_or("Invalid group UUID")?;
                self.known(key);
            }
            for n in &mut items {
                board_edits::shift(n, [-from[0], -from[1]]);
            }
            let nets = whole.all("net").map(|n| (n.arg(0), n.arg(1))).collect();
            items.iter_mut().for_each(|n| name_nets(n, &nets));
            let head = ["version", "layers"].map(|k| whole.get(k).cloned().ok_or(format!("The board has no {k}")));
            let [version, layers] = head;
            let mut n = vec![version?, list("generator", [quote("kicad-blood")]), layers?];
            n.extend(items);
            return Ok(list("kicad_pcb", n).to_file());
        }
        let own = whole.get("lib_symbols").into_iter().flat_map(|l| l.all("symbol")).filter(|d| used.contains(&d.arg(0)));
        let mut out = list("lib_symbols", own.cloned()).to_file();
        items.iter().for_each(|n| out.push_str(&n.to_file()));
        Ok(out)
    }

    /// Bring in what `copy_out` or KiCad copied, moved by `delta`. `numbers` tells what the
    /// project has; without it symbols lose their numbers. The numbers of symbols
    /// whose own are free stay, so that cut and paste moves a part.
    pub(super) fn paste(&mut self, actor: &str, text: &str, delta: XY, numbers: Option<&Numbers>) -> R<Vec<u64>> {
        let mut clip = Clip::parse(text)?;
        let board = self.kind == KB_DOC_BOARD;
        if clip.board != board {
            return Err(wrong_kind(clip.board));
        }
        let original_sheets: HashMap<usize, Sexpr> = clip
            .items
            .iter()
            .enumerate()
            .filter(|(_, n)| n.key() == "sheet")
            .map(|(i, n)| (i, n.clone()))
            .collect();
        renew(&mut clip.items);
        clip.items.iter_mut().for_each(|n| board_edits::shift(n, delta));
        let mut batch = Batch { join: !board, ..Batch::default() };
        let mut keys = vec![];
        if board {
            // Modern clipboard polygons already include the edge thickness.
            if clip.version.as_ref().and_then(|v| v.num(0)).is_some_and(|v| v >= fill::UNSTROKED_SINCE as f64)
                && clip.items.iter().any(|n| n.key() == "zone") && self.file_version()? < fill::UNSTROKED_SINCE
            {
                for n in clip.items.iter_mut().filter(|n| n.key() == "zone") {
                    fill::unstroked(n);
                }
            }
            let version = self.file_version()?;
            clip.items.iter().try_for_each(|n| zone_settings::fits(n, version))?;
            self.fit_board(&mut clip.items)?;
        } else {
            for (name, def) in self.fit_sheet(&mut clip, numbers, &original_sheets)? {
                let (mut hi, mut lo) = (0, 0);
                status("symbol definition ID", unsafe { api().kb_definition_id(name.as_ptr(), name.len(), &mut hi, &mut lo) })?;
                keys.push((hi, lo));
                batch.put.push(def);
            }
        }
        for n in clip.items {
            keys.push(uuid_words(&n.get("uuid").ok_or("The item has no UUID")?.arg(0)).ok_or("Invalid item UUID")?);
            // A non-drawing group must not be moved a second time with its members.
            if !matches!(n.key(), "group" | "generated") {
                batch.made.push(batch.put.len());
            }
            batch.put.push(n);
        }
        let filed = |n: &Sexpr| match n.key() {
            "symbol" => change_symbol::filed(n),
            _ => sections::as_filed(n),
        };
        self.commit_keyed(actor, "Paste", batch, keys, if board { Sexpr::compact } else { filed })
    }

    fn fit_board(&mut self, items: &mut [Sexpr]) -> R<()> {
        for n in items.iter().filter(|n| n.key() != "footprint") {
            for layer in n.all("layer").map(|l| l.arg(0)).chain(n.all("layers").flat_map(|l| (0..l.items().len() - 1).map(|i| l.arg(i)))) {
                if !layer.contains(['*', '&']) {
                    self.known_layer(&layer)?;
                }
            }
        }
        if items.iter().any(|n| n.key() != "zone" && (n.get("net").is_some() || n.all("pad").any(|p| p.get("net").is_some()))) {
            // A board with only pads can still use a numbered net table.
            let legacy = self.named_nets().is_err() || !self.items.iter().any(|t|
                t.net_len > 0 && matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_ZONE));
            if legacy {
                let board = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
                let codes: HashMap<_, _> = board.all("net").filter_map(|n| Some((n.arg(1), n.arg(0).parse::<u32>().ok()?))).collect();
                if !codes.is_empty() {
                    // Top-level zones get both net and net_name in prepare_zones.
                    for item in items.iter_mut().filter(|n| n.key() != "zone") { number_nets(item, &codes)?; }
                }
            }
        }
        // One part of the schematic is one footprint: the link goes along only where it is free.
        let place = |n: &Sexpr| n.get("transform").is_some();
        let (mut linked, mut moved) = (HashSet::new(), None);
        if items.iter().any(|n| n.key() == "footprint") {
            for t in self.items.clone().into_iter().filter(|t| t.kind == KB_ITEM_FOOTPRINT) {
                let n = self.expression(t)?;
                moved = moved.or(Some(place(&n)));
                linked.extend(n.get("path").map(|p| p.arg(0)));
            }
        }
        for n in items.iter_mut().filter(|n| n.key() == "footprint") {
            if let Some(newer) = moved {
                placed_as(n, newer)?;
            }
            n.items_mut().retain(|c| !matches!(c.key(), "version" | "generator" | "generator_version"));
            if n.get("path").is_some_and(|p| !linked.insert(p.arg(0))) {
                n.items_mut().retain(|c| !matches!(c.key(), "path" | "sheetname" | "sheetfile"));
            }
        }
        Ok(())
    }

    /// Fit symbols and hierarchical sheets to this sheet. Gives the definitions it lacks, with the names they go by here.
    fn fit_sheet(&mut self, clip: &mut Clip, numbers: Option<&Numbers>, original_sheets: &HashMap<usize, Sexpr>) -> R<Vec<(String, Sexpr)>> {
        let sheet = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
        let paths = self.copies(&sheet)?;
        let mut names: HashMap<String, String> = HashMap::new();
        let mut added: Vec<(String, Sexpr)> = vec![];
        for n in clip.items.iter_mut().filter(|n| n.key() == "symbol") {
            let name = name_of(n).ok_or("A symbol without a library name")?;
            let here = match names.get(&name) {
                Some(here) => here.clone(),
                None => {
                    let id = n.get("lib_id").map(|l| l.arg(0)).unwrap_or_default();
                    let here = self.fit_definition(&name, &id, clip.definitions.iter().find(|d| d.arg(0) == name), &sheet, &mut added)?;
                    names.insert(name.clone(), here.clone());
                    here
                }
            };
            if here != name {
                n.items_mut().retain(|c| c.key() != "lib_name");
                n.items_mut().insert(1, list("lib_name", [quote(&here)]));
            }
            if numbers.is_none() {
                placement::unnumber(n);
            }
            let reference = reference_of(n).unwrap_or_default();
            let unit = n.get("unit").and_then(|u| u.num(0)).unwrap_or(1.);
            let mut own = paths.clone();
            for path in own.items_mut().iter_mut().filter(|p| p.key() == "project").flat_map(|p| p.items_mut()).filter(|p| p.key() == "path") {
                *path = list("path", [quote(&path.arg(0)), list("reference", [quote(&reference)]), list("unit", [num(unit)])]);
            }
            n.items_mut().retain(|c| c.key() != "instances");
            n.items_mut().push(own);
        }
        if let Some(numbers) = numbers {
            self.renumber(&mut clip.items, numbers, &sheet)?;
        }
        let dest_folder = self.folder.clone();
        fit_pasted_sheets(&mut clip.items, &sheet, &paths, &dest_folder, original_sheets)?;
        Ok(added)
    }
    /// Number what is new on `sheet`, beside what the project and the sheet have.
    pub(super) fn renumber(&self, items: &mut [Sexpr], numbers: &Numbers, sheet: &Sexpr) -> R<()> {
        let mut numbers = numbers.clone();
        numbers.taken.extend(references(sheet));
        let (project, here) = self.copy();
        if numbers.copies.is_empty() {
            let paths = self.copies(sheet)?;
            let own = paths.all("project").find(|p| p.arg(0) == project).or(paths.all("project").next());
            numbers.copies = own.into_iter().flat_map(|p| p.all("path")).map(|p| (p.arg(0), 0)).collect();
        }
        number(&mut items.iter_mut().filter(|n| n.key() == "symbol").collect::<Vec<_>>(), project, here, &numbers);
        Ok(())
    }
    /// The copies of this sheet, as its symbols list them.
    pub(super) fn copies(&self, sheet: &Sexpr) -> R<Sexpr> {
        if let Some(own) = sheet.all("symbol").find_map(|s| s.get("instances")) {
            return Ok(own.clone());
        }
        let (project, here) = self.copy();
        let path = match here {
            Some(here) => here.to_owned(),
            None => format!("/{}", sheet.get("uuid").ok_or("Missing root sheet UUID")?.arg(0)),
        };
        Ok(list("instances", [list("project", [quote(project), list("path", [quote(&path)])])]))
    }
    /// The name `def` goes by on this sheet: its own, or another where the sheet has a different
    /// drawing under that one.
    fn fit_definition(&self, name: &str, id: &str, def: Option<&Sexpr>, sheet: &Sexpr, added: &mut Vec<(String, Sexpr)>) -> R<String> {
        let own = |name: &str| sheet.get("lib_symbols").and_then(|l| l.all("symbol").find(|d| d.arg(0) == name));
        let found;
        let def = match def {
            Some(def) => def,
            None if own(name).is_some() => return Ok(name.to_owned()),
            None => {
                found = self.definition(id)?;
                &found
            }
        };
        let base = name.rsplit(':').next().unwrap_or(name);
        let others = (1..).map(|n| format!("{base}_{n}"));
        for name in std::iter::once(name.to_owned()).chain(others) {
            let there = own(&name).or_else(|| added.iter().find(|a| a.0 == name).map(|a| &a.1));
            match there {
                Some(there) if change_symbol::drawing(there) == change_symbol::drawing(def) => return Ok(name),
                Some(_) => {}
                None => {
                    let def = if name == def.arg(0) { def.clone() } else { renamed(def, &name) };
                    added.push((name.clone(), def));
                    return Ok(name);
                }
            }
        }
        unreachable!("endless names")
    }
}
/// The definition a placed symbol is drawn from.
fn name_of(n: &Sexpr) -> Option<String> {
    n.get("lib_name").or(n.get("lib_id")).map(|l| l.arg(0))
}
fn wrong_kind(board: bool) -> String {
    format!("The clipboard has parts of a {}", if board { "board. Paste them on a board" } else { "schematic. Paste them on a sheet" })
}

/// Read the text on a clipboard and draw it, for a `board` or a sheet.
/// Items copied from a sheet as Repeat Last Item puts them down again: with the next number in a label.
pub fn counted_clip(text: &str) -> R<String> {
    let mut clip = Clip::parse(text)?;
    let labels = clip.items.iter_mut().filter(|n| matches!(n.key(), "label" | "global_label" | "hierarchical_label"));
    let mut out = String::new();
    let mut any = false;
    for n in labels {
        let next = crate::editors::tools::counted_on(&n.arg(0));
        n.items_mut()[1] = quote(&next);
        any = true;
    }
    if !any {
        return Ok(text.into());
    }
    out += &list("lib_symbols", clip.definitions).to_file();
    clip.items.iter().for_each(|n| out.push_str(&n.to_file()));
    Ok(out)
}
/// Whether this is one symbol, which follows the cursor when it is repeated.
pub fn is_symbol_clip(text: &str) -> bool {
    Clip::parse(text).is_ok_and(|c| matches!(&c.items[..], [n] if n.key() == "symbol"))
}

pub fn glimpse(text: &str, board: bool) -> R<Glimpse> {
    glimpse_after(text, board, &[])
}
/// The same once it was flipped and turned.
pub fn glimpse_after(text: &str, board: bool, then: &[Edit]) -> R<Glimpse> {
    let clip = Clip::parse(text)?;
    if clip.board != board {
        return Err(wrong_kind(clip.board));
    }
    let shapes = Doc::drawn_from(clip.document().as_bytes())?.seen_after(then)?;
    Ok(Glimpse { board, shapes })
}

#[cfg(test)]
#[path = "clipboard_tests.rs"]
mod tests;
