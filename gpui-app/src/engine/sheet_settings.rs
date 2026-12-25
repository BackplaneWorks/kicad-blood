//! What can be set on an item of a schematic beside its fields: a label's name and shape, a text's
//! letters, a line's width and style, what a part counts for, its unit.
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};

const YES: &[&str] = &["yes", "no"];
const SHAPES: &[&str] = &["input", "output", "bidirectional", "tri-state", "passive"];
const FLAGS: &[&str] = &["dot", "round", "diamond", "rectangle"];
const STYLES: &[&str] = &["default", "solid", "dash", "dot", "dash-dot", "dash-dot-dot"];
const FILLS: &[&str] = &["none", "outline", "background", "color"];
/// The name here, the word in the file, and whether the file says the opposite.
const COUNTS: [(&str, &str, bool); 5] = [
    ("Exclude from simulation", "exclude_from_sim", false),
    ("Exclude from parts list", "in_bom", true),
    ("Exclude from board", "on_board", true),
    ("Exclude from position files", "in_pos_files", true),
    ("Do not populate", "dnp", false),
];

use back_annotate::letter as unit_name;

/// What a setting can be, going by what it is now.
fn sheet_choices(key: &str, now: &str) -> &'static [&'static str] {
    match key {
        "Shape" if FLAGS.contains(&now) => FLAGS,
        "Shape" => SHAPES,
        "Line style" => STYLES,
        "Fill" => FILLS,
        "Bold" | "Italic" => YES,
        _ if COUNTS.iter().any(|c| c.0 == key) => YES,
        _ => &[],
    }
}

/// A net's name as KiCad files it. A slash would tell sheets apart.
pub(super) fn filed_name(name: &str) -> String {
    name.replace('/', "{slash}").replace(['\n', '\r'], "")
}
fn label(n: &Sexpr) -> bool {
    matches!(n.key(), "label" | "global_label" | "hierarchical_label" | "pin")
}
/// Puts `new` in the place of the item of its name, or before the first of `after`.
pub(super) fn put(n: &mut Sexpr, new: Sexpr, after: &[&str]) {
    if n.get(new.key()).is_some() {
        return n.set(new);
    }
    let i = n.items().iter().position(|c| after.contains(&c.key())).unwrap_or(n.items().len());
    n.items_mut().insert(i, new);
}
fn font(n: &mut Sexpr) -> &mut Sexpr {
    if n.get("effects").is_none() {
        put(n, list("effects", []), &["uuid", "property"]);
    }
    let e = n.get_mut("effects").expect("just put there");
    if e.get("font").is_none() {
        e.items_mut().insert(1, list("font", [list("size", [num(1.27), num(1.27)])]));
    }
    e.get_mut("font").expect("just put there")
}
fn stroked(n: &Sexpr) -> bool {
    matches!(n.key(), "wire" | "bus" | "bus_entry" | "polyline" | "rectangle" | "circle" | "arc" | "bezier" | "text_box" | "sheet" | "ellipse" | "ellipse_arc")
}
fn filled(n: &Sexpr) -> bool {
    // With two points it is a line to KiCad.
    n.key() == "polyline" && n.get("pts").is_some_and(|p| p.all("xy").count() > 2) || matches!(n.key(), "rectangle" | "circle" | "arc" | "bezier" | "text_box" | "ellipse")
}

/// The colors an item can have of its own, and where its file says them.
fn colors(n: &Sexpr) -> Vec<(&'static str, &'static [&'static str])> {
    let mut out: Vec<(&'static str, &'static [&'static str])> = vec![];
    if stroked(n) {
        out.push(("Line color", &["stroke", "color"]));
    }
    if filled(n) || n.key() == "sheet" {
        out.push(("Fill color", &["fill", "color"]));
    }
    if label(n) || matches!(n.key(), "text" | "text_box" | "property") {
        out.push(("Text color", &["effects", "font", "color"]));
    }
    if n.key() == "junction" {
        out.push(("Color", &["color"]));
    }
    out
}
/// `#RRGGBB`, with two more digits when it is not opaque. KiCad takes a clear black for none.
pub(crate) fn color_name(c: Option<&Sexpr>) -> String {
    let Some(c) = c else { return "default".into() };
    let v = [0, 1, 2].map(|i| c.num(i).unwrap_or(0.).round() as u8);
    let a = c.num(3).unwrap_or(1.);
    match (v, a) {
        ([0, 0, 0], 0.) => "default".into(),
        ([r, g, b], 1.) => format!("#{r:02X}{g:02X}{b:02X}"),
        ([r, g, b], a) => format!("#{r:02X}{g:02X}{b:02X}{:02X}", (a * 255.).round() as u8),
    }
}
/// `None` for the theme's own.
pub(crate) fn color(value: &str) -> R<Option<Sexpr>> {
    if value.is_empty() || value.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    let hex = value.trim_start_matches('#');
    let v = u32::from_str_radix(hex, 16).ok().filter(|_| matches!(hex.len(), 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()));
    let v = v.ok_or(format!("{value} is not a color. Type it as #RRGGBB, #RRGGBBAA or default"))?;
    let [r, g, b, a] = (if hex.len() == 6 { v << 8 | 255 } else { v }).to_be_bytes();
    let a = (a as f64 / 255. * 1e6).round() / 1e6;
    Ok(Some(list("color", [num(r as f64), num(g as f64), num(b as f64), num(a)])))
}
fn paint(n: &mut Sexpr, path: &[&str], new: Option<Sexpr>) -> R<()> {
    let clear = || list("color", [0.; 4].map(num));
    match path[0] {
        "color" => put(n, new.unwrap_or_else(clear), &["uuid"]),
        "effects" => {
            let f = font(n);
            f.items_mut().retain(|c| c.key() != "color");
            f.items_mut().extend(new);
        }
        "stroke" => {
            stroke(n).items_mut().retain(|c| c.key() != "color");
            stroke(n).items_mut().extend(new);
        }
        _ if n.key() == "sheet" => put(n, list("fill", [new.unwrap_or_else(clear)]), &["uuid", "property"]),
        _ => {
            let kind = if new.is_some() { "color".into() } else { n.at(&["fill", "type"]).map(|t| t.arg(0)).filter(|t| t != "color").unwrap_or("none".into()) };
            put(n, list("fill", [list("type", [atom(&kind)])].into_iter().chain(new)), &["effects", "uuid", "property"]);
        }
    }
    Ok(())
}
fn stroke(n: &mut Sexpr) -> &mut Sexpr {
    if n.get("stroke").is_none() {
        put(n, list("stroke", [list("width", [num(0.)]), list("type", [atom("default")])]), &["fill", "effects", "uuid", "property"]);
    }
    n.get_mut("stroke").expect("just put there")
}

/// Everything there is to set, with its value. `units` and `styles` are those of a part's symbol.
fn settings(n: &Sexpr, units: u32, styles: u32) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = vec![];
    let word = |k: &str| n.get(k).map(|c| c.arg(0));
    if label(n) {
        out.push(("Text", text_vars::plain(&n.arg(0))));
    } else if matches!(n.key(), "text" | "text_box") {
        out.push(("Text", n.arg(0)));
    }
    if n.key() == "pin" {
        out.push(("Shape", n.arg(1).replace('_', "-")));
    } else if let Some(shape) = word("shape") {
        out.push(("Shape", shape.replace('_', "-")));
    }
    if matches!(n.key(), "netclass_flag" | "directive_label") {
        out.push(("Pin length", word("length").unwrap_or("2.54".into())));
    } else if label(n) || matches!(n.key(), "text" | "text_box" | "property") {
        let f = n.at(&["effects", "font"]);
        out.push(("Text size", f.and_then(|f| f.get("size")).map_or("1.27".into(), |s| s.arg(0))));
        for (key, word) in [("Bold", "bold"), ("Italic", "italic")] {
            out.push((key, if f.is_some_and(|f| f.flag(word)) { "yes" } else { "no" }.into()));
        }
    }
    if n.key() == "sheet" {
        for (i, key) in ["Width", "Height"].into_iter().enumerate() {
            out.push((key, n.get("size").map_or(String::new(), |s| s.arg(i))));
        }
    }
    if stroked(n) {
        let of = |k: &str| n.at(&["stroke", k]).map(|c| c.arg(0));
        out.push(("Line width", of("width").unwrap_or("0".into())));
        // KiCad draws every sheet's border solid.
        if n.key() != "sheet" {
            out.push(("Line style", of("type").unwrap_or("default".into()).replace('_', "-")));
        }
    }
    if filled(n) {
        out.push(("Fill", n.at(&["fill", "type"]).map_or("none".into(), |t| t.arg(0))));
    }
    if n.key() == "junction" {
        out.push(("Diameter", word("diameter").unwrap_or("0".into())));
    }
    for (key, path) in colors(n) {
        out.push((key, color_name(n.at(path))));
    }
    if n.key() == "symbol" {
        if units > 1 {
            out.push(("Unit", unit_name(word("unit").and_then(|u| u.parse().ok()).unwrap_or(1))));
        }
        if styles > 1 {
            out.push(("Body style", word("body_style").or(word("convert")).unwrap_or("1".into())));
        }
    }
    for (key, name, other) in COUNTS {
        // Older files do not know all of them.
        let there = (n.key() == "rule_area" && name != "in_pos_files")
            || n.get(name).is_some() || matches!((n.key(), name), ("symbol", "in_bom" | "on_board"));
        if there {
            out.push((key, if n.get(name).is_none_or(|c| c.arg(0) != "no") != other && n.get(name).is_some() { "yes" } else { "no" }.into()));
        }
    }
    out
}

/// The settings of a field's letters.
pub(super) fn letters(n: &Sexpr) -> Vec<(&'static str, String)> {
    settings(n, 1, 1)
}
pub(super) fn set_letters(n: &mut Sexpr, key: &str, value: &str) -> R<bool> {
    change(n, key, value, 1, 1)
}
/// Changes one of `settings`. `Ok(false)` when there is none of that name.
fn change(n: &mut Sexpr, key: &str, value: &str, units: u32, styles: u32) -> R<bool> {
    let Some(now) = settings(n, units, styles).into_iter().find(|s| s.0 == key).map(|s| s.1) else { return Ok(false) };
    let all = sheet_choices(key, &now);
    let value = if key == "Text" { value } else { value.trim() };
    let value = match all.iter().find(|c| c.eq_ignore_ascii_case(value)) {
        Some(c) => c,
        None if all.is_empty() => value,
        None => return Err(format!("{key} is one of: {}", all.join(", "))),
    };
    let long = |least: f64| match length(value)? {
        v if v < least => Err(format!("{key} must be at least {least} mm")),
        v => Ok(num(v)),
    };
    if let Some((_, name, other)) = COUNTS.iter().find(|c| c.0 == key) {
        let said = if (value == "yes") != *other { "yes" } else { "no" };
        let later: Vec<&str> = COUNTS.iter().map(|c| c.1).skip_while(|c| *c != *name).skip(1).chain(["locked", "fields_autoplaced", "stroke", "uuid", "polyline"]).collect();
        put(n, list(name, [atom(said)]), &later);
        return Ok(true);
    }
    if let Some((_, path)) = colors(n).into_iter().find(|c| c.0 == key) {
        let new = color(value)?;
        return paint(n, path, new).map(|()| true);
    }
    match key {
        "Text" => {
            let text = if label(n) { filed_name(value) } else { value.to_owned() };
            if text.trim().is_empty() {
                return Err("The text is empty. Delete the item instead".into());
            }
            n.items_mut()[1] = quote(&text);
            if let Some(e) = n.get_mut("effects") {
                e.items_mut().retain(|c| c.key() != "render_cache");
            }
        }
        "Shape" if n.key() == "pin" => n.items_mut()[2] = atom(&value.replace('-', "_")),
        "Shape" => n.set(list("shape", [atom(&value.replace('-', "_"))])),
        "Pin length" => put(n, list("length", [long(0.)?]), &["shape", "at"]),
        "Text size" => {
            let v = long(0.0254)?;
            // Letters drawn wider or narrower stay so.
            let f = font(n);
            let old = f.xy("size").unwrap_or([1.27; 2]);
            let wide = num(v.text().parse::<f64>().unwrap_or(1.27) * if old[0] > 0. { old[1] / old[0] } else { 1. });
            f.set(list("size", [v, wide]));
        }
        "Bold" | "Italic" => {
            let word = key.to_ascii_lowercase();
            let f = font(n);
            f.items_mut().retain(|c| c.key() != word && c.text() != word && !(word == "bold" && c.key() == "thickness"));
            if value == "yes" {
                put(f, list(&word, [atom("yes")]), if word == "bold" { &["italic", "color"] } else { &["color"] });
            }
        }
        "Width" | "Height" => {
            let (i, least) = if key == "Width" { (0, 12.7) } else { (1, 3.81) };
            let v = long(least)?;
            let edge = v.text().parse::<f64>().unwrap_or(least);
            let (at, mut size) = (n.xy("at").ok_or("Missing position")?, n.xy("size").ok_or("Missing size")?);
            size[i] = edge;
            n.set(list("size", size.map(num)));
            // Pins stay on the edge they are on.
            let far = [at[0] + size[0], at[1] + size[1]];
            for p in n.items_mut().iter_mut().filter(|c| c.key() == "pin") {
                let Some(a) = p.get_mut("at") else { continue };
                let (Some(mut x), Some(mut y), turn) = (a.num(0), a.num(1), a.num(2).unwrap_or(0.)) else { continue };
                match turn as i64 {
                    0 => (x, y) = (far[0], y.min(far[1])),
                    180 => y = y.min(far[1]),
                    270 => (x, y) = (x.min(far[0]), far[1]),
                    _ => x = x.min(far[0]),
                }
                a.items_mut()[1] = num(x);
                a.items_mut()[2] = num(y);
            }
        }
        "Line width" | "Line style" => {
            let new = if key == "Line width" { list("width", [long(0.)?]) } else { list("type", [atom(&value.replace('-', "_"))]) };
            stroke(n).set(new);
        }
        "Fill" => {
            let had = n.at(&["fill", "color"]).cloned();
            let color = (value == "color").then(|| had.unwrap_or_else(|| list("color", [num(255.), num(255.), num(194.), num(1.)])));
            put(n, list("fill", [list("type", [atom(value)])].into_iter().chain(color)), &["effects", "uuid", "property"]);
        }
        "Diameter" => n.set(list("diameter", [long(0.)?])),
        "Unit" | "Body style" => {
            let most = if key == "Unit" { units } else { styles };
            let v = (1..=most).find(|v| value == v.to_string() || key == "Unit" && value.eq_ignore_ascii_case(&unit_name(*v)));
            let v = v.ok_or_else(|| if key == "Unit" { format!("Unit is a letter from A to {}", unit_name(most)) } else { format!("{key} is a number from 1 to {most}") })?;
            let word = if key == "Unit" { "unit" } else if n.get("convert").is_some() { "convert" } else { "body_style" };
            put(n, list(word, [num(v as f64)]), &["exclude_from_sim", "in_bom", "on_board", "dnp", "uuid"]);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

impl Doc {
    /// How many units and body styles a part's symbol has.
    pub(super) fn ways(&self, n: &Sexpr) -> (u32, u32) {
        let name = n.get("lib_name").or(n.get("lib_id")).filter(|_| n.key() == "symbol").map(|l| l.arg(0));
        let read = |name: String| -> R<Sexpr> {
            let (mut hi, mut lo) = (0, 0);
            status("symbol definition ID", unsafe { api().kb_definition_id(name.as_ptr(), name.len(), &mut hi, &mut lo) })?;
            let raw = read(4096, |p, n, r| unsafe { api().kb_item_sexpr(self.h, 0, hi, lo, p, n, r) })?;
            sexpr::parse(&decode_snapshot(raw)?).map_err(|e| e.to_string())
        };
        let Some(def) = name.and_then(|n| read(n).ok()) else { return (1, 1) };
        (units::count(&def), units::styles(&def))
    }
    pub(super) fn choices(&self, id: u64, key: &str, now: &str) -> Vec<String> {
        if pieces::is_sheet_field(id) {
            return sheet_fields::choices(key).iter().map(|c| c.to_string()).collect();
        }
        let Ok(n) = self.get(id).and_then(|t| self.expression(t)) else { return vec![] };
        match key {
            "Unit" => (1..=self.ways(&n).0).map(unit_name).collect(),
            "Body style" => (1..=self.ways(&n).1).map(|v| v.to_string()).collect(),
            _ => sheet_choices(key, now).iter().map(|c| c.to_string()).collect(),
        }
    }
    pub(super) fn sheet_settings(&self, n: &Sexpr) -> Vec<(String, String, bool)> {
        let (units, styles) = self.ways(n);
        if n.key() == "table" {
            return plates::properties(n).into_iter().map(|(k, v)| (k, v, true)).collect();
        }
        if pictures::is(n) {
            return pictures::properties(n).into_iter().map(|(k, v)| (k, v, true)).collect();
        }
        let mut all = settings(n, units, styles);
        if n.key() == "rule_area" && let Some(line) = n.get("polyline") {
            all.extend(settings(line, units, styles));
        }
        let (project, here) = self.copy();
        if let Some(unit) = instances::reference_unit(n, project, here).and_then(|r| r.1)
            && let Some(s) = all.iter_mut().find(|s| s.0 == "Unit")
        {
            s.1 = unit_name(unit);
        }
        all.into_iter().map(|(k, v)| (k.into(), v)).chain(ellipses::properties(n)).map(|(k, v)| (k, v, true)).collect()
    }
    /// The items written with their changes made. A sheet's pin is written with its sheet.
    pub(super) fn set_on_sheet(&mut self, changes: &[(u64, String, String)]) -> R<Vec<Sexpr>> {
        let (mut out, mut place) = self.set_places(changes)?;
        for (id, key, value) in changes {
            // Done above.
            if self.put_at(*id, key, value)?.is_some() {
                continue;
            }
            let field = pieces::is_sheet_field(*id);
            let t = self.raw(*id)?;
            if pieces::is_piece(*id) && !field {
                return Err(pieces::PIN.into());
            }
            let pin = t.kind == KB_ITEM_SHEET_PIN;
            let owner = if field { self.owner(*id)? } else if pin { *self.ids.get(t.parent as usize).ok_or("The pin has no sheet")? } else { *id };
            let at = match place.get(&owner) {
                Some(&at) => at,
                None => {
                    out.push(self.expression(self.get(owner)?)?);
                    *place.entry(owner).or_insert(out.len() - 1)
                }
            };
            let n = &mut out[at];
            if field {
                self.set_field(n, *id, key, value)?;
            } else if pin {
                let uuid = uuid_text(t.uuid_hi, t.uuid_lo);
                let own = |p: &&mut Sexpr| p.key() == "pin" && p.get("uuid").is_some_and(|u| u.arg(0).eq_ignore_ascii_case(&uuid));
                self.set_one(n.items_mut().iter_mut().find(own).ok_or("The pin is not on its sheet")?, key, value)?;
            } else {
                self.set_one(n, key, value)?;
            }
        }
        let mut symbols = None;
        for n in &mut out {
            self.resettle(n, &mut symbols)?;
        }
        Ok(out)
    }
    /// The items that get another place or angle, as they are there, and where each is in the list.
    fn set_places(&mut self, changes: &[(u64, String, String)]) -> R<(Vec<Sexpr>, HashMap<u64, usize>)> {
        let mut edits = vec![];
        for (id, key, value) in changes {
            if let Some(edit) = self.put_at(*id, key, value)? {
                edits.push((*id, edit));
            }
        }
        // The angle first, as it turns the item where it is now.
        edits.sort_by_key(|(_, e)| !matches!(e, Edit::Rotate { .. }));
        let (mut out, mut place): (Vec<Sexpr>, HashMap<u64, usize>) = Default::default();
        if edits.is_empty() {
            return Ok((out, place));
        }
        // The engine does it in a transaction that is not kept, and what is there then is taken over.
        let (a, name) = (api(), "Set place");
        let mut tx = 0;
        status("begin", unsafe { a.kb_tx_begin(self.h, name.as_ptr(), name.len(), name.as_ptr(), name.len(), &mut tx) })?;
        let mut symbols = None;
        // The engine refuses a turn of nothing.
        let still = |e: &Edit| matches!(e, Edit::Rotate { degrees, .. } if *degrees == 0.) || matches!(e, Edit::Move { delta, .. } if *delta == [0.; 2]);
        let done = edits.iter().filter(|(_, e)| !still(e)).try_for_each(|(id, edit)| {
            let t = self.get(*id)?;
            self.stage(tx, t, edit)?;
            if matches!(edit, Edit::Rotate { .. }) { self.settle(tx, t, &mut symbols) } else { Ok(()) }
        });
        let read = done.and_then(|()| {
            for (id, _) in &edits {
                if !place.contains_key(id) {
                    let t = self.get(*id)?;
                    let raw = read(4096, |p, n, r| unsafe { a.kb_item_sexpr(self.h, tx, t.uuid_hi, t.uuid_lo, p, n, r) })?;
                    place.insert(*id, out.len());
                    out.push(sexpr::parse(&decode_snapshot(raw)?).map_err(|e| e.to_string())?);
                }
            }
            Ok(())
        });
        status("rollback", unsafe { a.kb_tx_rollback(self.h, tx) })?;
        read.map(|()| (out, place))
    }
    pub(super) fn set_one(&self, n: &mut Sexpr, key: &str, value: &str) -> R<()> {
        let (project, here) = self.copy();
        if n.key() == "rule_area" && let Some(line) = n.get_mut("polyline")
            && change(line, key, value, 1, 1)? {
            return Ok(());
        }
        if pictures::set(n, key, value)? || ellipses::set(n, key, value)? || n.key() == "table" && plates::set(n, key, value)? {
            return Ok(());
        }
        if n.key() == "symbol" && key == "Reference" {
            return instances::rename(n, project, here, value);
        }
        if let Some(field) = n.items_mut().iter_mut().find(|n| n.key() == "property" && n.arg(0) == key) {
            *field.items_mut().get_mut(2).ok_or("Missing property value")? = quote(value);
            return Ok(());
        }
        let (units, styles) = self.ways(n);
        if !change(n, key, value, units, styles)? {
            return Err(format!("This item has no {key} to set"));
        }
        if key == "Unit" {
            let unit = n.get("unit").cloned().ok_or("Missing unit")?;
            let own = n.items_mut().iter_mut().filter(|c| c.key() == "instances").flat_map(|i| i.items_mut());
            let paths = own.filter(|p| p.key() == "project" && p.arg(0) == project).flat_map(|p| p.items_mut());
            let mut found = false;
            for path in paths.filter(|p| p.key() == "path" && here.is_none_or(|h| p.arg(0).trim_end_matches('/') == h.trim_end_matches('/'))) {
                path.set(unit.clone());
                found = true;
            }
            // The entry is of another project when the sheet is open by itself.
            if !found {
                instances::set_unit(n, project, here, &unit)?;
            }
        }
        Ok(())
    }
    /// The edit that a typed position or angle stands for.
    pub(super) fn put_at(&self, id: u64, key: &str, value: &str) -> R<Option<Edit>> {
        if !matches!(key, "X" | "Y" | "Angle") || pieces::is_sheet_field(id) {
            return Ok(None);
        }
        let t = self.get(id)?;
        let n = self.expression(t)?;
        if n.all("property").any(|p| p.arg(0) == key) || key == "Angle" && pictures::is(&n) {
            return Ok(None);
        }
        let at = [mm(t.at_x) as f64, mm(t.at_y) as f64];
        let (moves, turns) = free(&n);
        if key == "Angle" {
            let v: f64 = value.trim().trim_end_matches('°').parse().map_err(|_| format!("{value} is not an angle"))?;
            if !turns {
                return Err("This item does not turn".into());
            }
            if v % 90. != 0. {
                return Err("On a schematic, angles are 0, 90, 180 or 270".into());
            }
            // Seen in a mirror, it turns the other way.
            let mirrored = n.get("mirror").is_some_and(|m| m.arg(0) != "xy");
            let by = v - mm(t.angle.into()) as f64;
            let degrees = if mirrored { -by } else { by }.rem_euclid(360.);
            return Ok(Some(Edit::Rotate { ids: vec![id], center: at, degrees }));
        }
        if !moves {
            return Err("This item has no single place to set".into());
        }
        let v = length(value)?;
        let delta = if key == "X" { [v - at[0], 0.] } else { [0., v - at[1]] };
        Ok(Some(Edit::Move { ids: vec![id], delta }))
    }
}
/// Whether the item has a place to set, and an angle.
pub(super) fn free(n: &Sexpr) -> (bool, bool) {
    let turns = matches!(n.key(), "symbol" | "label" | "global_label" | "hierarchical_label" | "text" | "netclass_flag" | "directive_label");
    (turns || matches!(n.key(), "sheet" | "junction" | "no_connect" | "image"), turns)
}

#[cfg(test)]
#[path = "sheet_settings_tests.rs"]
mod tests;

#[test]
fn legacy_rule_area_flags_stay_outside_the_outline() {
    let mut area = sexpr::parse("(rule_area (polyline (pts)))").unwrap();
    for (key, name, inverted) in COUNTS {
        if name == "in_pos_files" {
            assert!(!change(&mut area, key, "yes", 1, 1).unwrap());
            continue;
        }
        assert!(settings(&area, 1, 1).contains(&(key, "no".into())));
        assert!(change(&mut area, key, "yes", 1, 1).unwrap());
        assert_eq!(area.get(name).unwrap().arg(0), if inverted { "no" } else { "yes" });
        assert!(area.at(&["polyline", name]).is_none());
    }
    assert_eq!(area.items().last().unwrap().key(), "polyline");
}
