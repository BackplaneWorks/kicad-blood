//! What the pin table does without a screen: which rows it has and in what order, one row for all
//! pins of a name, pins that change unit, and the table as CSV the way KiCad's own reads and writes it.
use super::{
    library::{self, Field, FieldKind, Kind, Unit, id, node, number, set_field, set_number},
    sexpr::{Sexpr, num},
    symbol_editor::{self, PIN_SHAPES, PIN_TYPES, SymbolKind, holder, pin_fields, unit_of},
};
use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap},
};

/// The distance between pins that this places by itself.
const STEP: f64 = 2.54;

/// How the table is looked at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub by: &'static str,
    pub down: bool,
    pub grouped: bool,
    /// Pins that every unit or body shares show with each.
    pub unit: Option<u32>,
    pub style: Option<u32>,
}
impl Default for Look {
    fn default() -> Self {
        Self { by: "Number", down: false, grouped: false, unit: None, style: None }
    }
}

/// Rows made by hand from what was selected at the time. They hold for as long as these are the pins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picked {
    /// Only these are shown.
    pub only: Option<BTreeSet<u64>>,
    /// These are one row, the first.
    pub together: Option<BTreeSet<u64>>,
    among: Vec<u64>,
}
impl Picked {
    /// Nothing is picked any more once pins came, went or changed places.
    pub fn check(&mut self, kind: &dyn Kind, cell: &Sexpr) {
        let now: Vec<u64> = kind.rows(cell).into_iter().map(|r| r.0).collect();
        if self.among != now {
            *self = Self { among: now, ..Self::default() };
        }
    }
}

/// Numbers by their size and text by letters, so that A2 comes before A10.
pub fn order(a: &str, b: &str) -> Ordering {
    if let (Ok(a), Ok(b)) = (a.parse::<f64>(), b.parse::<f64>()) {
        return a.total_cmp(&b);
    }
    let (mut l, mut r) = (a, b);
    while let (Some(p), Some(q)) = (l.chars().next(), r.chars().next()) {
        if p.is_ascii_digit() && q.is_ascii_digit() {
            let run = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
            let ((x, more), (y, rest)) = (l.split_at(run(l)), r.split_at(run(r)));
            let [x, y] = [x, y].map(|n| n.trim_start_matches('0'));
            let which = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
            if which.is_ne() {
                return which;
            }
            (l, r) = (more, rest);
        } else {
            let which = p.to_lowercase().cmp(q.to_lowercase());
            if which.is_ne() {
                return which;
            }
            (l, r) = (&l[p.len_utf8()..], &r[q.len_utf8()..]);
        }
    }
    l.len().cmp(&r.len()).then_with(|| a.cmp(b))
}

/// The unit an item is in. Zero is shared by all, as are a footprint's pads.
pub fn place(cell: &Sexpr, at: u64) -> Unit {
    let outer = (at >> 32) as usize;
    let own = cell.items().get(outer).filter(|n| outer > 0 && n.key() == "symbol").and_then(unit_of);
    own.unwrap_or(Unit { number: 0, style: 0 })
}

/// The rows: one pin or pad each, or all pins of one name.
pub fn rows(kind: &dyn Kind, cell: &Sexpr, look: &Look, picked: &Picked) -> Vec<Vec<u64>> {
    let mut first: Vec<(String, u64)> = vec![];
    let shown = |own: u32, want: Option<u32>| own == 0 || want.is_none_or(|w| w == own);
    let value = |at: u64| match look.by {
        "Unit" => place(cell, at).number.to_string(),
        "Body" => place(cell, at).style.to_string(),
        by => kind.fields(cell, Some(at)).into_iter().find(|f| f.label == by).map(|f| f.value).unwrap_or_default(),
    };
    let named = |at: u64| node(cell, at).and_then(number).unwrap_or_default();
    let mut out: Vec<(String, Vec<(String, u64)>)> = vec![];
    let mut known: HashMap<String, usize> = HashMap::new();
    for (at, _) in kind.rows(cell) {
        let unit = place(cell, at);
        if !shown(unit.number, look.unit) || !shown(unit.style, look.style) {
            continue;
        }
        if picked.only.as_ref().is_some_and(|o| !o.contains(&at)) {
            continue;
        }
        if picked.together.as_ref().is_some_and(|o| o.contains(&at)) {
            first.push((named(at), at));
            continue;
        }
        if look.grouped {
            let name = node(cell, at).and_then(|n| n.get("name")).map(|n| n.arg(0)).unwrap_or_default();
            if let Some(&row) = known.get(&name) {
                out[row].1.push((named(at), at));
                continue;
            }
            known.insert(name, out.len());
        }
        out.push((String::new(), vec![(named(at), at)]));
    }
    for (key, pins) in &mut out {
        pins.sort_by(|a, b| order(&a.0, &b.0));
        *key = value(pins[0].1);
    }
    out.sort_by(|a, b| {
        let which = order(&a.0, &b.0);
        let which = if look.down { which.reverse() } else { which };
        which.then_with(|| order(&a.1[0].0, &b.1[0].0))
    });
    first.sort_by(|a, b| order(&a.0, &b.0));
    let first = Some(first).filter(|f| !f.is_empty());
    first.into_iter().chain(out.into_iter().map(|r| r.1)).map(|r| r.into_iter().map(|p| p.1).collect()).collect()
}

/// `1-8, 10` for all numbers in use, and those used more than once in one body.
pub fn summary(kind: &dyn Kind, cell: &Sexpr) -> (String, Vec<String>) {
    let mut seen: HashMap<String, Vec<u32>> = HashMap::new();
    let mut twice = BTreeSet::new();
    for (at, _) in kind.rows(cell) {
        let n = node(cell, at).and_then(number).unwrap_or_default();
        let style = place(cell, at).style;
        let styles = seen.entry(n.clone()).or_default();
        if !n.is_empty() && styles.iter().any(|s| *s == style || *s == 0 || style == 0) {
            twice.insert(n);
        }
        styles.push(style);
    }
    let sorted = |mut l: Vec<String>| { l.sort_by(|a, b| order(a, b)); l };
    let all = sorted(seen.into_keys().filter(|n| !n.is_empty()).collect());
    let mut runs: Vec<(String, String, usize)> = vec![];
    for n in all {
        match runs.last_mut() {
            Some((_, last, count)) if last.ends_with(|c: char| c.is_ascii_digit()) && library::following(last) == n => (*last, *count) = (n, *count + 1),
            _ => runs.push((n.clone(), n, 1)),
        }
    }
    let shown = runs.into_iter().map(|(a, b, count)| match count {
        1 => a,
        2 => format!("{a}, {b}"),
        _ => format!("{a}-{b}"),
    });
    (shown.collect::<Vec<_>>().join(", "), sorted(twice.into_iter().collect()))
}

/// The numbers of a row's pins, as one value.
pub fn numbers(cell: &Sexpr, pins: &[u64]) -> String {
    pins.iter().filter_map(|at| number(node(cell, *at)?)).collect::<Vec<_>>().join(", ")
}

/// `1, 2, [3,4]` apart. Brackets hold the numbers of one stacked pin.
fn split_numbers(text: &str) -> Vec<String> {
    let mut deep = 0;
    let parts = text.split(|c| {
        match c {
            '[' => deep += 1,
            ']' => deep -= 1,
            _ => {}
        }
        c == ',' && deep <= 0
    });
    parts.map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()).collect()
}

fn outer(at: u64) -> usize {
    (at >> 32) as usize
}
fn inner(at: u64) -> usize {
    at as u32 as usize
}

/// Take nodes out of their units, last first so that the places of the others hold meanwhile.
fn take(cell: &mut Sexpr, pins: impl IntoIterator<Item = u64>) -> Vec<(u64, Sexpr)> {
    let pins: BTreeSet<u64> = pins.into_iter().collect();
    pins.into_iter().rev().map(|at| (at, cell.items_mut()[outer(at)].items_mut().remove(inner(at)))).collect()
}

fn without_drawing(cell: &Sexpr) -> Result<(), String> {
    if cell.get("extends").is_some() { Err("A derived symbol has the pins of the symbol it comes from".into()) } else { Ok(()) }
}

/// Where the pin after this one goes: beside it, and below where pins point left or right.
fn beside(n: &mut Sexpr) {
    let turned = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
    let upright = turned.rem_euclid(180.) > 45. && turned.rem_euclid(180.) < 135.;
    library::transform(n, &|[x, y]| if upright { [x + STEP, y] } else { [x, y - STEP] }, 0.);
}

/// Give a row's pins these numbers. More of them add pins like the last one, fewer remove pins.
pub fn renumber(cell: &mut Sexpr, pins: &[u64], text: &str) -> Result<BTreeSet<u64>, String> {
    let wanted = split_numbers(text);
    if wanted.is_empty() {
        return Err("A row keeps at least one pin number. Delete the pins to remove it".into());
    }
    let last = *pins.last().ok_or("The pins are gone")?;
    for (at, n) in pins.iter().zip(&wanted) {
        set_number(library::node_mut(cell, *at).ok_or("The pin is gone")?, n);
    }
    let mut out: BTreeSet<u64> = pins.iter().take(wanted.len()).copied().collect();
    if wanted.len() > pins.len() {
        let mut like = node(cell, last).ok_or("The pin is gone")?.clone();
        for n in &wanted[pins.len()..] {
            beside(&mut like);
            library::renew(&mut like);
            set_number(&mut like, n);
            let holder = &mut cell.items_mut()[outer(last)];
            holder.items_mut().push(like.clone());
            out.insert(id(outer(last), holder.items().len() - 1));
        }
    } else {
        take(cell, pins[wanted.len()..].iter().copied());
        // Those that stay may have come after one that went.
        out = pins[..wanted.len()].iter().map(|at| at - pins[wanted.len()..].iter().filter(|g| outer(**g) == outer(*at) && **g < *at).count() as u64).collect();
    }
    Ok(out)
}

/// One more pin, like the last one and beside it.
pub fn append(cell: &mut Sexpr, unit: Unit) -> Result<u64, String> {
    without_drawing(cell)?;
    let pins = SymbolKind.rows(cell);
    let Some(&(last, _)) = pins.last() else {
        return SymbolKind.create(cell, library::Tool::Pin, &[[0., 0.]], unit, "").ok_or_else(|| "No pin could be made".into());
    };
    let next = symbol_editor::next_number(pins.iter().filter_map(|p| node(cell, p.0)?.get("number")));
    let mut pin = node(cell, last).ok_or("The pin is gone")?.clone();
    beside(&mut pin);
    library::renew(&mut pin);
    pin.items_mut().retain(|n| n.key() != "alternate");
    set_number(&mut pin, &next);
    if let Some(f) = pin_fields(&pin).into_iter().find(|f| f.label == "Name") {
        set_field(&mut pin, &f, "")?;
    }
    let holder = &mut cell.items_mut()[outer(last)];
    holder.items_mut().push(pin);
    Ok(id(outer(last), holder.items().len() - 1))
}

/// Move pins to another unit or body. Zero is all of them.
pub fn change_unit(cell: &mut Sexpr, pins: &[u64], number: Option<u32>, style: Option<u32>) -> Result<BTreeSet<u64>, String> {
    let to = |at: u64| {
        let own = place(cell, at);
        Unit { number: number.unwrap_or(own.number), style: style.unwrap_or(own.style) }
    };
    let goes: HashMap<u64, Unit> = pins.iter().map(|at| (*at, to(*at))).collect();
    if let Some(at) = pins.iter().find(|at| node(cell, **at).is_none_or(|n| n.key() != "pin")) {
        return Err(format!("{at} is no pin"));
    }
    let mut taken = take(cell, pins.iter().copied());
    taken.reverse();
    let mut out = BTreeSet::new();
    for (at, pin) in taken {
        let place = holder(cell, goes[&at]);
        let holder = &mut cell.items_mut()[place];
        holder.items_mut().push(pin);
        out.insert(id(place, holder.items().len() - 1));
    }
    Ok(out)
}

/// `A`, `Z`, `AA`.
pub fn letter(unit: u32) -> String {
    let (mut n, mut out) = (unit, String::new());
    while n > 0 {
        out.insert(0, (b'A' + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    out
}
fn unit_name(cell: &Sexpr, unit: u32) -> Option<String> {
    let own = cell.all("symbol").filter(|c| unit_of(c).is_some_and(|u| u.number == unit));
    own.filter_map(|c| c.get("unit_name")).map(|n| n.arg(0)).find(|n| !n.is_empty())
}
/// What a unit is called in a list, as KiCad has it.
pub fn unit_label(cell: &Sexpr, unit: u32) -> String {
    if unit == 0 { "ALL".into() } else { unit_name(cell, unit).unwrap_or_else(|| format!("Unit {}", letter(unit))) }
}
pub fn style_label(cell: &Sexpr, style: u32) -> String {
    let names = cell.get("body_styles").filter(|s| s.arg(0) != "demorgan");
    match (style, names) {
        (0, _) => "ALL".into(),
        (s, Some(names)) if !names.arg(s as usize - 1).is_empty() => names.arg(s as usize - 1),
        (1, _) => "Standard".into(),
        (2, _) => "Alternate".into(),
        (s, _) => format!("Body {s}"),
    }
}

const HEAD: [&str; 13] = [
    "Number", "Name", "Electrical Type", "Graphic Style", "Orientation", "Number Text Size", "Name Text Size", "Length",
    "X Position", "Y Position", "Visible", "Unit", "Body Style",
];
/// What this table calls them.
const LABELS: [&str; 13] = ["Number", "Name", "Type", "Shape", "Angle", "Number size", "Name size", "Length", "X", "Y", "Hidden", "Unit", "Body"];
const TYPE_NAMES: [&str; 12] = [
    "Input", "Output", "Bidirectional", "Tri-state", "Passive", "Free", "Unspecified", "Power input", "Power output",
    "Open collector", "Open emitter", "Unconnected",
];
const SHAPE_NAMES: [&str; 9] = [
    "Line", "Inverted", "Clock", "Inverted clock", "Input low", "Clock low", "Output low", "Falling edge clock", "NonLogic",
];
const TURNS: [(&str, &str); 4] = [("0", "Right"), ("180", "Left"), ("90", "Up"), ("270", "Down")];

/// The pins as KiCad's pin table exports them. Lengths name their unit, since KiCad takes a bare
/// number in whatever unit its window shows. Y counts downwards there.
pub fn to_csv(cell: &Sexpr, pins: &[u64], units: u32, styles: u32) -> String {
    let line = |l: Vec<String>| l.iter().map(|v| format!("\"{}\"", v.replace('"', "\"\""))).collect::<Vec<_>>().join(",") + "\n";
    let mut out = line(HEAD.map(String::from).to_vec());
    for at in pins {
        let Some(pin) = node(cell, *at) else { continue };
        let (fields, unit) = (pin_fields(pin), place(cell, *at));
        let get = |label: &str| fields.iter().find(|f| f.label == label).map(|f| f.value.clone()).unwrap_or_default();
        let named = |v: String, from: &[&str], to: &[&str]| from.iter().position(|f| *f == v).map_or(v, |i| to[i].to_owned());
        out += &line(LABELS.iter().map(|label| match *label {
            "Type" => named(get("Type"), PIN_TYPES, &TYPE_NAMES),
            "Shape" => named(get("Shape"), PIN_SHAPES, &SHAPE_NAMES),
            "Angle" => { let v = get("Angle"); TURNS.iter().find(|t| t.0 == v).map_or(v, |t| t.1.into()) }
            "Y" => get("Y").parse::<f64>().map_or(String::new(), |y| format!("{} mm", num(-y).text())),
            "X" | "Length" | "Number size" | "Name size" => { let v = get(label); if v.is_empty() { v } else { format!("{v} mm") } }
            "Hidden" => if get("Hidden") == "yes" { "False".into() } else { "True".into() },
            "Unit" => unit_label(cell, if units > 1 { unit.number } else { 0 }),
            "Body" => style_label(cell, if styles > 1 { unit.style } else { 0 }),
            _ => get(label),
        }).collect());
    }
    out
}

/// The cells of a table with commas, semicolons or tabs between them. What is in quotes stays as
/// it is, spaces and all.
fn cells(text: &str) -> Result<Vec<Vec<String>>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut inside = false;
    let head: Vec<char> = text.chars().take_while(|c| { inside ^= *c == '"'; inside || *c != '\n' }).filter(|c| "\t,;\"".contains(*c)).collect();
    // Of the first line only what is not in quotes counts.
    let bare: Vec<char> = head.split(|c| *c == '"').step_by(2).flatten().copied().collect();
    let between = ['\t', ',', ';'].into_iter().find(|c| bare.contains(c)).unwrap_or(',');

    let (mut out, mut row, mut cell) = (vec![], Vec::<(String, bool)>::new(), String::new());
    // In quotes now; this cell had some.
    let (mut quoted, mut had) = (false, false);
    let mut chars = text.chars().chain(['\n']).peekable();
    let (mut line, mut opened) = (1, 0);
    while let Some(c) = chars.next() {
        let last = chars.peek().is_none();
        if quoted && last {
            return Err(format!("A quotation mark opened in line {opened} is never closed. Nothing was read"));
        }
        line += usize::from(c == '\n');
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => { chars.next(); cell.push('"'); }
            '"' if quoted => quoted = false,
            _ if quoted => cell.push(c),
            '"' if !had && cell.trim().is_empty() => { cell.clear(); (quoted, had, opened) = (true, true, line); }
            '\r' => {}
            c if c == between || c == '\n' => {
                let text = std::mem::take(&mut cell);
                row.push((if had { text } else { text.trim().to_owned() }, had));
                had = false;
                if c == '\n' {
                    let row = std::mem::take(&mut row);
                    // A line that starts with # is a remark, unless its first cell is in quotes.
                    let remark = row[0].0.starts_with('#') && !row[0].1;
                    if !remark && row.iter().any(|c| !c.0.is_empty()) {
                        out.push(row.into_iter().map(|c| c.0).collect());
                    }
                }
            }
            // Behind a closing quote only spaces are left out.
            c if had && c.is_whitespace() => {}
            _ => cell.push(c),
        }
    }
    Ok(out)
}

/// Which column of ours each column of the table is.
fn known(head: &[String]) -> Vec<Option<usize>> {
    let same = |h: &str, l: &str| h.trim().eq_ignore_ascii_case(l);
    head.iter().map(|h| (0..HEAD.len()).find(|&i| same(h, HEAD[i]) || same(h, LABELS[i]))).collect()
}
/// Whether the table has lengths that do not say their unit, as those KiCad writes do not.
pub fn needs_unit(text: &str) -> bool {
    let Ok(rows) = cells(text) else { return false };
    let Some((head, rows)) = rows.split_first() else { return false };
    let long = |i: usize| matches!(LABELS[i], "X" | "Y" | "Length" | "Number size" | "Name size");
    let columns: Vec<usize> = known(head).into_iter().enumerate().filter(|(_, k)| k.is_some_and(long)).map(|(c, _)| c).collect();
    rows.iter().any(|r| columns.iter().filter_map(|c| r.get(*c)?.trim().parse::<f64>().ok()).any(|v| v != 0.))
}

/// A length in mm. `bare` is what a number without a unit counts.
fn length(text: &str, bare: f64) -> Option<f64> {
    let text = text.trim();
    let end = text.find(|c: char| !(c.is_ascii_digit() || "+-.".contains(c))).unwrap_or(text.len());
    let one = match text[end..].trim().to_lowercase().as_str() {
        "" => bare,
        "mm" => 1.,
        "cm" => 10.,
        "um" | "µm" | "μm" => 0.001,
        "mil" | "mils" | "thou" => 0.0254,
        "in" | "\"" => 25.4,
        _ => return None,
    };
    let v = text[..end].parse::<f64>().ok()? * one;
    (v.is_finite() && v.abs() <= 10_000.).then_some(v)
}

/// Pins of a table for a symbol: added to its own, or in place of them. An old pin with the same
/// number in the same place keeps what the table has no column for. `bare` is what a length that does
/// not say its unit counts in mm. Gives the new pins and what is worth saying about the table.
pub fn from_csv(cell: &mut Sexpr, text: &str, replace: bool, bare: f64) -> Result<(BTreeSet<u64>, Option<String>), String> {
    without_drawing(cell)?;
    let mut rows = cells(text)?.into_iter();
    let head = rows.next().ok_or("There is no table of pins to read")?;
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let known = known(&head);
    if !known.contains(&Some(0)) {
        return Err("The table's first line has no Number column".into());
    }
    // Any "Count" is of the table's own making.
    let strange: Vec<&str> = head.iter().zip(&known).filter(|(h, k)| k.is_none() && !h.is_empty() && !same(h, "Count")).map(|(h, _)| h.as_str()).collect();
    let rows: Vec<Vec<String>> = rows.collect();
    if rows.is_empty() {
        return Err("The table has no pins".into());
    }
    let at = |label: &str| known.iter().position(|k| *k == LABELS.iter().position(|l| *l == label));
    let (placed, styles) = (at("X").is_some() || at("Y").is_some(), symbol_editor::style_count(cell));
    let units = symbol_editor::unit_count(cell);

    let old: Vec<u64> = SymbolKind.rows(cell).into_iter().map(|r| r.0).collect();
    let low = old.iter().filter_map(|at| node(cell, *at)?.xy("at")).map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let mut left: Vec<(Unit, Sexpr)> = vec![];
    // Where a unit's pins began among its drawings.
    let mut began: HashMap<(u32, u32), usize> = HashMap::new();
    if replace {
        for at in &old {
            let u = place(cell, *at);
            began.entry((u.number, u.style)).or_insert(inner(*at));
        }
        left = old.iter().map(|at| (place(cell, *at), node(cell, *at).unwrap().clone())).collect();
        take(cell, old.iter().copied());
    }
    let mut made: Vec<(Unit, Sexpr)> = vec![];
    for (i, row) in rows.iter().enumerate() {
        let wrong = |what: &str, v: &str| Err(format!("Row {}: {v} is no {what}. Nothing was read", i + 2));
        let value = |label: &str| at(label).and_then(|c| row.get(c)).map(String::as_str).filter(|v| !v.is_empty());
        let mut unit = Unit { number: if at("Unit").is_some() { 0 } else { 1 }, style: if at("Body").is_some() && styles > 1 { 0 } else { 1 } };
        if let Some(v) = value("Unit") {
            unit.number = if same(v, "ALL") || same(v, "All units") { 0 } else {
                let Some(u) = (1..=units.max(26)).find(|u| same(v, &unit_label(cell, *u)) || same(v, &letter(*u)) || v == u.to_string()) else { return wrong("unit", v) };
                u
            };
        }
        if let Some(v) = value("Body") {
            if !same(v, "ALL") && !same(v, "All body styles") {
                let Some(s) = (1..=styles).find(|s| same(v, &style_label(cell, *s)) || v == s.to_string()) else { return wrong("body style of this symbol", v) };
                unit.style = s;
            }
        }
        // A symbol of one unit has its pins there, though the table says ALL.
        let number = value("Number").unwrap_or("");
        let named = |n: &Sexpr| library::number(n).as_deref() == Some(number);
        let single = units == 1;
        let fits = |(u, n): &(Unit, Sexpr)| named(n) && (single || u.number == unit.number) && (styles <= 1 || u.style == unit.style);
        let before = left.iter().position(fits).map(|p| left.remove(p));
        let mut pin = match before {
            Some((was, pin)) => {
                if single && unit.number == 0 { unit.number = was.number; }
                if styles <= 1 { unit.style = was.style; }
                pin
            }
            None => {
                if single && unit.number == 0 { unit.number = 1; }
                symbol_editor::new_pin(number, [0., if low.is_finite() { low - STEP * (i + 1) as f64 } else { -STEP * i as f64 }])
            }
        };
        for f in pin_fields(&pin) {
            let Some(v) = value(&f.label).or((f.label == "Name" && at("Name").is_some()).then_some("")) else { continue };
            let token = |names: &[&str], tokens: &[&str]| names.iter().position(|n| same(n, v)).or(tokens.iter().position(|t| same(t, v))).map(|i| tokens[i].to_owned());
            let new = match f.label.as_str() {
                "Type" => match token(&TYPE_NAMES, PIN_TYPES) { Some(t) => t, None => return wrong("electrical type", v) },
                "Shape" => match token(&SHAPE_NAMES, PIN_SHAPES) { Some(t) => t, None => return wrong("graphic style", v) },
                "Angle" => match TURNS.iter().find(|t| same(t.1, v) || t.0 == v) { Some(t) => t.0.into(), None => return wrong("orientation", v) },
                "Hidden" => {
                    let yes = ["1", "true", "yes"].iter().any(|t| same(t, v));
                    if !yes && !["0", "false", "no"].iter().any(|t| same(t, v)) { return wrong("yes or no", v); }
                    // KiCad's column is Visible, this table's is Hidden.
                    let hidden = same(head[at("Hidden").unwrap()].trim(), "Hidden") == yes;
                    if hidden { "yes" } else { "no" }.into()
                }
                "X" | "Y" | "Length" | "Number size" | "Name size" => {
                    let Some(mm) = length(v, bare) else { return wrong("length", v) };
                    // Y counts downwards in KiCad's table and upwards in the file.
                    let mm = if f.label == "Y" && same(head[at("Y").unwrap()].trim(), "Y Position") { -mm } else { mm };
                    if f.value.parse::<f64>().is_ok_and(|was| (was - mm).abs() < 1e-6) { continue; }
                    num(mm).text()
                }
                _ => v.to_owned(),
            };
            if new != f.value {
                set_field(&mut pin, &f, &new).map_err(|e| format!("Row {}: {e}. Nothing was read", i + 2))?;
            }
        }
        made.push((unit, pin));
    }
    let mut out = vec![];
    for (unit, pin) in made {
        let place = holder(cell, unit);
        let holder = &mut cell.items_mut()[place];
        let end = holder.items().len();
        let at = began.get_mut(&(unit.number, unit.style)).map_or(end, |at| { *at += 1; *at - 1 });
        holder.items_mut().insert(at.min(end), pin);
        out.push(id(place, at.min(end)));
    }
    let mut notes = vec![format!("{} pins read", out.len())];
    if !strange.is_empty() {
        notes.push(format!("columns left out: {}", strange.join(", ")));
    }
    if !placed {
        notes.push("the table has no positions, so new pins are in a column".into());
    }
    Ok((out.into_iter().collect(), Some(notes.join("; "))))
}

/// A row's fields: those of its pins, and all their numbers as one that can be edited.
pub fn numbers_field(cell: &Sexpr, pins: &[u64]) -> Field {
    Field { label: "Number".into(), path: vec!["number"], index: 0, kind: FieldKind::Text, value: numbers(cell, pins) }
}

#[cfg(test)]
#[path = "pin_table_tests.rs"]
mod tests;
