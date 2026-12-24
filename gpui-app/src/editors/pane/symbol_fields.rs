//! The Symbol Fields Table: the fields of every part of the project in one grid, alike parts in one
//! row, to be changed together and written to all sheets at once. It also exports the part list.
use super::*;
use crate::editors::{
    library::natural,
    sexpr::{self, Sexpr, atom, list, quote},
};
use board_setup::{Clip, TextBox};
use std::collections::{BTreeMap, HashMap, HashSet};

#[path = "bom_variables.rs"]
mod variables;
#[path = "symbol_formats.rs"]
mod formats;
#[path = "variant_preview.rs"]
mod preview;
#[path = "variant_manager.rs"]
mod manager;
#[path = "symbol_variants.rs"]
mod variants;
#[path = "symbol_presets.rs"]
mod presets;
#[path = "symbol_fields_view.rs"]
mod view;
#[path = "assign_footprints.rs"]
pub(super) mod assign;
#[path = "assign_footprints_view.rs"]
pub(super) mod assign_view;
pub(super) use view::render;

const REFERENCE: &str = "Reference";
const QUANTITY: &str = "${QUANTITY}";
const NUMBER: &str = "${ITEM_NUMBER}";

/// A mark that a symbol has or has not: KiCad's name of the column, its heading, what the list says of
/// a part that has it, and how a sheet spells it.
struct Mark {
    column: &'static str,
    label: &'static str,
    says: &'static str,
    key: &'static str,
    on: &'static str,
    off: &'static str,
}
const fn mark(column: &'static str, label: &'static str, says: &'static str, key: &'static str, on: &'static str, off: &'static str) -> Mark {
    Mark { column, label, says, key, on, off }
}
const BOM: &str = "${EXCLUDE_FROM_BOM}";
const DNP: &str = "${DNP}";
const MARKS: [Mark; 5] = [
    mark(DNP, "DNP", "DNP", "dnp", "yes", "no"),
    mark(BOM, "Exclude from BOM", "Excluded from BOM", "in_bom", "no", "yes"),
    mark("${EXCLUDE_FROM_BOARD}", "Exclude from Board", "Excluded from board", "on_board", "no", "yes"),
    mark("${EXCLUDE_FROM_SIM}", "Exclude from Simulation", "Excluded from simulation", "exclude_from_sim", "yes", "no"),
    mark("${EXCLUDE_FROM_POS_FILES}", "Exclude from Position Files", "Excluded from position files", "in_pos_files", "no", "yes"),
];
fn mark_of(column: &str) -> Option<&'static Mark> {
    MARKS.iter().find(|m| m.column == column)
}

/// One symbol in a sheet's file. On a sheet that is used more than once it is more than one part.
#[derive(Clone, Debug, PartialEq)]
struct Symbol {
    target: Option<variants::Target>,
    file: PathBuf,
    uuid: String,
    /// By column name. What the symbol has not is missing.
    values: HashMap<String, String>,
}

/// One part with a reference of its own. Its units are symbols that share all their fields.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    // One sheet instance per symbol, in the same order as symbols.
    instances: Vec<String>,
    inherited: variants::Inherited,
    reference: String,
    unit_refs: Vec<(String, variants::Inherited)>,
    symbols: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
struct Column {
    name: String,
    label: String,
    /// The name in the sheets, where it is another one there yet.
    was: Option<String>,
    show: bool,
    group: bool,
}
impl Column {
    fn new(name: &str) -> Self {
        let label = match name {
            QUANTITY => "Qty",
            NUMBER => "#",
            _ => mark_of(name).map_or(name, |m| m.label),
        };
        Self { name: name.into(), label: label.into(), was: None, show: true, group: false }
    }
    /// Neither the reference nor what is counted here can be changed here.
    fn fixed(&self) -> bool {
        matches!(self.name.as_str(), REFERENCE | QUANTITY | NUMBER)
    }
    fn filed(&self) -> &str {
        self.was.as_deref().unwrap_or(&self.name)
    }
}

/// A row stands for all its parts. Under an open one its parts follow, each by itself.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    parts: Vec<usize>,
    inner: bool,
}

/// Which text is being typed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Typing {
    Cell,
    Preset,
    VariantName,
    VariantDescription,
    Format(formats::Field),
    Filter,
    NewField,
    Rename(usize),
}

type Changed = BTreeMap<(usize, usize), String>;

pub(super) struct Table {
    root: PathBuf,
    symbols: Vec<Symbol>,
    parts: Vec<Part>,
    columns: Vec<Column>,
    /// What is typed and not yet in the sheets: a symbol, a column, its text.
    changed: Changed,
    past: Vec<Changed>,
    rows: Vec<Row>,
    /// Rows that show each of their parts, by the first one's reference.
    open: HashSet<String>,
    grouped: bool,
    /// Parts left out of the part list are left out here too.
    listed: bool,
    sort: (usize, bool),
    filter: String,
    views: presets::Views,
    variables: variables::Variables,
    formats: formats::Formats,
    manager: manager::Editor,
    variants: Vec<String>,
    variant: String,
    preview: Option<preview::Preview>,
    /// The row, and the column by its number among all.
    at: (usize, usize),
    typing: Option<(Typing, TextBox)>,
    /// Closing was asked for once with changes that are not written.
    leaving: bool,
    error: String,
    note: String,
    scroll: UniformListScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    Cell(usize, usize, usize),
    Sort(usize),
    Show(usize),
    Group(usize),
    Open(usize),
    View(presets::Command),
    NextVariant,
    Preview,
    FitPreview(bool),
    Manage(manager::Command),
    NextFormat,
    Format(formats::Command),
    Grouped,
    Listed,
    Filter,
    NewField,
    Rename(usize),
    Undo,
    Apply,
    Export,
    Close,
}

fn read_symbol(file: &Path, node: &Sexpr) -> Symbol {
    let mut values: HashMap<String, String> = HashMap::new();
    for p in node.all("property").filter(|p| !p.arg(0).starts_with("ki_")) {
        values.insert(p.arg(0), p.arg(1));
    }
    for m in &MARKS {
        if node.get(m.key).is_some_and(|n| n.arg(0) == m.on) {
            values.insert(m.column.into(), m.says.into());
        }
    }
    Symbol { target: None, file: file.into(), uuid: node.get("uuid").map(|u| u.arg(0)).unwrap_or_default(), values }
}

/// The symbol with this text in this column.
fn write_symbol(node: &mut Sexpr, name: &str, text: &str) {
    let nodes = node.items_mut();
    if let Some(m) = mark_of(name) {
        let value = list(m.key, [atom(if text.is_empty() { m.off } else { m.on })]);
        match nodes.iter().position(|n| n.key() == m.key) {
            Some(i) => nodes[i] = value,
            None => {
                let at = nodes.iter().position(|n| matches!(n.key(), "uuid" | "property")).unwrap_or(nodes.len());
                nodes.insert(at, value);
            }
        }
        return;
    }
    if let Some(p) = nodes.iter_mut().find(|n| n.key() == "property" && n.arg(0) == name) {
        if let Some(value) = p.items_mut().get_mut(2) {
            *value = quote(text);
        }
        return;
    }
    if text.is_empty() {
        return;
    }
    // A new field is hidden and lies on the symbol, spelled as this file spells its hidden ones.
    let hidden = |n: &&Sexpr| n.flag("hide") || n.get("effects").is_some_and(|e| e.flag("hide"));
    let like = nodes.iter().filter(|n| n.key() == "property" && n.arg(0) != REFERENCE).find(hidden).cloned();
    let mut new = like.unwrap_or_else(|| {
        let size = list("size", [sexpr::num(1.27), sexpr::num(1.27)]);
        let effects = list("effects", [list("font", [size]), list("hide", [atom("yes")])]);
        list("property", [quote(name), quote(text), effects])
    });
    new.items_mut()[1] = quote(name);
    new.items_mut()[2] = quote(text);
    if let Some(at) = nodes.iter().find(|n| n.key() == "at") {
        let turned = list("at", [0, 1].map(|i| sexpr::num(at.num(i).unwrap_or(0.))).into_iter().chain([sexpr::num(0.)]));
        match new.items().iter().position(|n| n.key() == "at") {
            Some(i) => new.items_mut()[i] = turned,
            None => new.items_mut().insert(3, turned),
        }
    }
    let end = nodes.iter().rposition(|n| n.key() == "property").map_or(nodes.len(), |i| i + 1);
    nodes.insert(end, new);
}

/// Before the lower number: `R2` before `R10`, and a text before one that goes on.
fn order(a: &str, b: &str) -> std::cmp::Ordering {
    natural(a).partial_cmp(&natural(b)).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.cmp(b))
}

#[cfg(test)]
fn collect(sheets: &[(PathBuf, Sexpr)], copies: impl Fn(&Path) -> Vec<String>, project: &str) -> (Vec<Symbol>, Vec<Part>) {
    collect_project(sheets, copies, project, &serde_json::Value::Null)
}

/// All parts of the project: what stands in its sheets, once for each copy of a sheet.
fn collect_project(sheets: &[(PathBuf, Sexpr)], copies: impl Fn(&Path) -> Vec<String>, project: &str, settings: &serde_json::Value) -> (Vec<Symbol>, Vec<Part>) {
    collect_variant(sheets, copies, project, settings, "")
}

fn collect_variant(sheets: &[(PathBuf, Sexpr)], copies: impl Fn(&Path) -> Vec<String>, project: &str, settings: &serde_json::Value, variant: &str) -> (Vec<Symbol>, Vec<Part>) {
    let (mut symbols, mut parts) = (vec![], BTreeMap::<String, Vec<(u32, usize, Option<String>, variants::Inherited, String)>>::new());
    let paths = variants::sheet_flags(sheets, &copies, project, variant);
    for (file, sheet) in sheets {
        let copies = copies(file);
        let library = presets::UnitNames::from_sheet(sheet);
        let areas = variants::Areas::read(sheet);
        for node in sheet.all("symbol") {
            let own = node.all("property").find(|p| p.arg(0) == REFERENCE).map(|p| p.arg(1)).unwrap_or_default();
            if own.is_empty() || own.starts_with('#') {
                continue;
            }
            let i = symbols.len();
            if variant.is_empty() { symbols.push(read_symbol(file, node)); }
            let id = node.get("lib_name").or_else(|| node.get("lib_id")).map(|n| n.arg(0)).unwrap_or_default();
            for here in &copies {
                let i = if variant.is_empty() { i } else {
                    symbols.push(variants::read(file, sheet, node, project, here, variant));
                    symbols.len() - 1
                };
                let (reference, instance) = crate::engine::reference_unit(node, project, Some(here)).unwrap_or_else(|| (own.clone(), None));
                let unit = instance.or_else(|| node.get("unit")?.arg(0).parse().ok()).unwrap_or(1);
                let full = library.full(&id, &reference, unit, settings);
                // Parts without a number yet are not one part.
                let key = if reference.ends_with('?') { format!("{reference}\0{i}{here}") } else { reference };
                let flags = paths.get(here).copied().unwrap_or_default();
                let flags = areas.symbol(node, &id, unit, flags);
                parts.entry(key).or_default().push((unit, i, full, flags, here.clone()));
            }
        }
    }
    let mut parts: Vec<Part> = parts.into_iter().map(|(key, mut units)| {
        units.sort_by_key(|u| u.0);
        let multiple = units.len() > 1;
        let unit_refs = units.iter_mut().filter_map(|u| {
            u.2.take().or_else(|| multiple.then(|| key.clone())).map(|name| (name, u.3))
        }).collect();
        // A package can have units on different sheets. Only a mark
        // inherited by every placed unit is forced for the whole package.
        let inherited = units.iter().map(|u| u.3).reduce(variants::Inherited::common).unwrap_or_default();
        Part { instances: units.iter_mut().map(|u| std::mem::take(&mut u.4)).collect(), inherited, unit_refs, reference: key.split('\0').next().unwrap_or_default().into(), symbols: units.into_iter().map(|u| u.1).collect() }
    }).collect();
    parts.sort_by(|a, b| order(&a.reference, &b.reference));
    (symbols, parts)
}

impl Table {
    fn new(root: PathBuf, symbols: Vec<Symbol>, parts: Vec<Part>, settings: &serde_json::Value) -> Self {
        let mut columns: Vec<Column> = vec![];
        // As the project last had them in KiCad, then what else there is.
        for f in settings["fields_ordered"].as_array().into_iter().flatten() {
            let Some(name) = f["name"].as_str().filter(|n| !n.is_empty() && !columns.iter().any(|c| c.name == **n)) else { continue };
            let mut c = Column::new(name);
            c.label = f["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(&c.label).to_owned();
            c.show = f["show"].as_bool().unwrap_or(true);
            c.group = f["group_by"].as_bool().unwrap_or(false);
            columns.push(c);
        }
        let known = !columns.is_empty();
        let usual = [REFERENCE, QUANTITY, "Value", "Footprint", "Datasheet", "Description"].into_iter().chain(MARKS.iter().map(|m| m.column));
        let mut others: Vec<&String> = symbols.iter().flat_map(|s| s.values.keys()).collect();
        others.sort();
        others.dedup();
        for name in usual.chain(others.into_iter().map(String::as_str)) {
            if columns.iter().any(|c| c.name == name) {
                continue;
            }
            let mut c = Column::new(name);
            c.show = name == REFERENCE || (!known && (mark_of(name).is_none() || name == DNP));
            c.group = !known && matches!(name, "Value" | "Footprint" | DNP);
            columns.push(c);
        }
        let sort = settings["sort_field"].as_str().unwrap_or(REFERENCE);
        let sort = columns.iter().position(|c| c.name == sort || c.label == sort).or_else(|| columns.iter().position(|c| c.name == REFERENCE)).unwrap_or(0);
        let mut table = Self {
            root,
            symbols,
            parts,
            changed: Changed::new(),
            past: vec![],
            rows: vec![],
            open: HashSet::new(),
            grouped: settings["group_symbols"].as_bool().unwrap_or(true),
            listed: settings["include_excluded_from_bom"] == false,
            sort: (sort, !settings["sort_asc"].as_bool().unwrap_or(true)),
            filter: settings["filter_string"].as_str().unwrap_or_default().to_owned(),
            views: presets::Views::new(settings),
            manager: Default::default(),
            variants: Vec::new(),
            variant: String::new(),
            preview: None,
            variables: variables::Variables::default(),
            formats: formats::Formats::load(&serde_json::Value::Null),
            at: (0, 0),
            typing: None,
            leaving: false,
            error: String::new(),
            note: String::new(),
            scroll: UniformListScrollHandle::new(),
            columns,
        };
        let first = table.shown().find(|&c| !table.columns[c].fixed()).unwrap_or(0);
        table.at.1 = first;
        table.arrange();
        table
    }
    fn shown(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (0..self.columns.len()).filter(|&c| self.columns[c].show)
    }
    fn of_symbol(&self, s: usize, c: usize) -> &str {
        match self.changed.get(&(s, c)) {
            Some(text) => text,
            None => self.symbols[s].values.get(self.columns[c].filed()).map_or("", String::as_str),
        }
    }
    fn of_part(&self, p: usize, c: usize) -> &str {
        let part = &self.parts[p];
        if let Some(mark) = part.inherited.value(&self.columns[c].name) { return mark; }
        if self.columns[c].name == REFERENCE { &part.reference } else { part.symbols.first().map_or("", |&s| self.of_symbol(s, c)) }
    }
    /// The different texts that the parts of a row have in a column, by the alphabet as in KiCad.
    fn texts<'a>(&'a self, parts: &[usize], c: usize) -> Vec<&'a str> {
        let mut out: Vec<&str> = vec![];
        for &p in parts {
            let text = self.of_part(p, c);
            if !out.contains(&text) {
                out.push(text);
            }
        }
        if self.columns[c].name != REFERENCE {
            out.sort_unstable();
        }
        out
    }
    /// What a cell says, and whether its parts differ.
    fn cell(&self, row: usize, c: usize) -> (String, bool) {
        let parts = &self.rows[row].parts;
        match self.columns[c].name.as_str() {
            REFERENCE => (parts.iter().map(|&p| self.parts[p].reference.as_str()).collect::<Vec<_>>().join(", "), false),
            QUANTITY => (parts.len().to_string(), false),
            NUMBER => (if self.rows[row].inner { String::new() } else { self.rows[..=row].iter().filter(|r| !r.inner).count().to_string() }, false),
            _ => match self.texts(parts, c).as_slice() {
                [one] => ((*one).to_owned(), false),
                many => (many.iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" | "), true),
            },
        }
    }
    /// Whether something in this cell is not in the sheets yet.
    fn is_changed(&self, row: usize, c: usize) -> bool {
        !self.changed.is_empty() && self.rows[row].parts.iter().any(|&p| self.parts[p].symbols.iter().any(|&s| self.changed.contains_key(&(s, c))))
    }
    /// The rows from the start: what is let through, alike parts together, in order.
    fn arrange(&mut self) {
        let pattern = presets::filter(&self.filter);
        let dnp = self.columns.iter().position(|c| c.name == DNP);
        let bom = self.columns.iter().position(|c| c.name == BOM);
        let shown: Vec<usize> = self.shown().collect();
        let by: Vec<usize> = (0..self.columns.len()).filter(|&c| self.columns[c].group && !matches!(self.columns[c].name.as_str(), QUANTITY | NUMBER)).collect();
        // KiCad filters placed units before combining them into a package. Recompute
        // the row's forced marks from the units still visible on this pass.
        let reference_filter = pattern.as_ref().filter(|_| matches!(self.views.scope, presets::Scope::Reference));
        let hide_dnp = self.views.exclude_dnp;
        let listed = self.listed;
        let eligible = |(name, flags): &&(String, variants::Inherited)| {
            (!hide_dnp || flags.value(DNP).is_none())
                && (!listed || flags.value(BOM).is_none())
                && reference_filter.is_none_or(|re| re.is_match(name))
        };
        let mut groups: Vec<Vec<usize>> = vec![];
        let mut known: HashMap<Vec<std::borrow::Cow<'_, str>>, usize> = HashMap::new();
        let mut visible = Vec::with_capacity(self.parts.len());
        for (p, part) in self.parts.iter_mut().enumerate() {
            if !part.unit_refs.is_empty() {
                let Some(flags) = part.unit_refs.iter().filter(eligible).map(|u| u.1)
                    .reduce(variants::Inherited::common) else { continue };
                part.inherited = flags;
            }
            visible.push(p);
        }
        for p in visible {
            if self.listed && bom.is_some_and(|c| !self.of_part(p, c).is_empty()) {
                continue;
            }
            if self.views.exclude_dnp && dnp.is_some_and(|c| !self.of_part(p, c).is_empty()) {
                continue;
            }
            if pattern.as_ref().is_some_and(|re| !self.matches_view(p, &shown, re)) {
                continue;
            }
            if !self.grouped || by.is_empty() {
                groups.push(vec![p]);
                continue;
            }
            let key = by.iter().map(|&c| self.resolved(p, c)).collect();
            let at = *known.entry(key).or_insert(groups.len());
            match groups.get_mut(at) {
                Some(group) => group.push(p),
                None => groups.push(vec![p]),
            }
        }
        // Parts are in the order of their references, so that is the one among equals too.
        let (c, down) = self.sort;
        let turned = |o: std::cmp::Ordering| if down { o.reverse() } else { o };
        match self.columns[c].name.as_str() {
            REFERENCE | NUMBER => {
                if down {
                    groups.reverse();
                }
            }
            QUANTITY => groups.sort_by(|a, b| turned(a.len().cmp(&b.len()))),
            _ => groups.sort_by(|a, b| turned(order(&self.resolved(a[0], c), &self.resolved(b[0], c)))),
        }
        let mut rows = vec![];
        for parts in groups {
            let open = parts.len() > 1 && self.open.contains(&self.parts[parts[0]].reference);
            let each: Vec<Row> = if open { parts.iter().map(|&p| Row { parts: vec![p], inner: true }).collect() } else { vec![] };
            rows.push(Row { parts, inner: false });
            rows.extend(each);
        }
        self.rows = rows;
        self.at.0 = self.at.0.min(self.rows.len().saturating_sub(1));
    }
    fn put(&mut self, row: usize, c: usize, text: &str) {
        let Some(r) = self.rows.get(row).filter(|_| !self.columns[c].fixed()) else { return };
        let text = match mark_of(&self.columns[c].name) {
            Some(m) => if text.trim().is_empty() { "" } else { m.says },
            None => text,
        };
        let symbols: Vec<usize> = r.parts.iter()
            .filter(|&&p| self.parts[p].inherited.value(&self.columns[c].name).is_none())
            .flat_map(|&p| self.parts[p].symbols.iter().copied()).collect();
        for s in symbols {
            let filed = self.symbols[s].values.get(self.columns[c].filed()).map_or("", String::as_str);
            if filed == text {
                self.changed.remove(&(s, c));
            } else {
                self.changed.insert((s, c), text.to_owned());
            }
        }
    }
    /// One step that Undo takes back.
    fn step(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.changed.clone();
        change(self);
        if self.changed != before {
            self.past.push(before);
            self.note.clear();
        }
    }
    fn go(&mut self, rows: isize, columns: isize) {
        self.at.0 = self.at.0.saturating_add_signed(rows).min(self.rows.len().saturating_sub(1));
        let shown: Vec<usize> = self.shown().collect();
        let now = shown.iter().position(|&c| c == self.at.1).unwrap_or(0);
        if let Some(&c) = shown.get(now.saturating_add_signed(columns).min(shown.len().saturating_sub(1))) {
            self.at.1 = c;
        }
        self.scroll.scroll_to_item(self.at.0, ScrollStrategy::Center);
    }
    fn write(&mut self, first: Option<&str>) {
        let (row, c) = self.at;
        if row >= self.rows.len() || self.columns[c].fixed() {
            self.error = match self.columns[c].name.as_str() {
                REFERENCE => "References are given by Annotate or in the part's own properties".into(),
                _ => return,
            };
            return;
        }
        if mark_of(&self.columns[c].name).is_some() {
            return self.toggle();
        }
        let (text, mixed) = self.cell(row, c);
        let mut text = TextBox::line(if mixed { String::new() } else { text });
        if let Some(first) = first {
            text.insert(first);
        }
        self.typing = Some((Typing::Cell, text));
    }
    /// A mark that not all parts of the row have is given to all of them.
    fn toggle(&mut self) {
        let (row, c) = self.at;
        if row < self.rows.len() && mark_of(&self.columns[c].name).is_some() {
            let all = self.texts(&self.rows[row].parts, c).iter().all(|t| !t.is_empty());
            self.step(|t| t.put(row, c, if all { "" } else { "x" }));
        }
    }
    /// Lines and tabs as a spreadsheet copies them, from the cell on.
    fn paste(&mut self, text: &str) {
        let (row, c) = self.at;
        let columns: Vec<usize> = self.shown().filter(|&i| i >= c).collect();
        let lines: Vec<Vec<String>> = text.trim_end_matches(['\r', '\n']).lines().map(|l| l.split('\t').map(str::to_owned).collect()).collect();
        self.step(|t| {
            for (i, line) in lines.iter().enumerate() {
                for (text, &c) in line.iter().zip(&columns) {
                    t.put(row + i, c, text);
                }
            }
        });
    }
    /// What was typed takes effect. An error leaves it as it is.
    fn finish(&mut self) -> Result<(), String> {
        let Some((what, text)) = self.typing.take() else { return Ok(()) };
        let name = text.text.trim().to_owned();
        let taken = |t: &Self, own: Option<usize>| t.columns.iter().enumerate().any(|(i, c)| Some(i) != own && (c.name.eq_ignore_ascii_case(&name) || c.filed() == name));
        match what {
            Typing::Cell => {
                let (row, c) = self.at;
                // Nothing typed over different texts leaves them.
                if !(text.text.is_empty() && self.cell(row, c).1) {
                    self.step(|t| t.put(row, c, &text.text));
                }
            }
            Typing::Format(field) => self.formats.set(field, text.text),
            Typing::VariantName => self.manager.name = name,
            Typing::VariantDescription => self.manager.description = name,
            Typing::Preset => self.views.name = name,
            Typing::Filter => {}
            Typing::NewField | Typing::Rename(_) if name.is_empty() => {}
            Typing::NewField | Typing::Rename(_) if name.contains("${") || name.starts_with("ki_") => {
                self.typing = Some((what, text));
                return Err(format!("A field cannot have the name {name}"));
            }
            Typing::NewField => {
                if taken(self, None) {
                    self.typing = Some((what, text));
                    return Err(format!("There is a field {name} already"));
                }
                self.columns.push(Column::new(&name));
                self.at.1 = self.columns.len() - 1;
            }
            Typing::Rename(c) => {
                if taken(self, Some(c)) {
                    self.typing = Some((what, text));
                    return Err(format!("There is a field {name} already"));
                }
                let filed = self.columns[c].filed().to_owned();
                let column = &mut self.columns[c];
                column.was = (filed != name && self.symbols.iter().any(|s| s.values.contains_key(&filed))).then_some(filed);
                (column.label, column.name) = (name.clone(), name);
            }
        }
        Ok(())
    }
    /// Only fields that people give have a name to change.
    fn renames(&self, c: usize) -> bool {
        let name = self.columns[c].filed();
        self.variant.is_empty() && !self.columns[c].fixed() && mark_of(name).is_none() && !matches!(name, "Value" | "Footprint" | "Datasheet" | "Description") && !name.contains("${")
    }
    /// How many symbols will change.
    fn pending(&self) -> usize {
        self.plan().len()
    }
    /// For each symbol its fields with another name, and those with another text.
    fn plan(&self) -> BTreeMap<usize, (Vec<(&str, &str)>, Vec<(&str, &str)>)> {
        let mut out: BTreeMap<usize, (Vec<(&str, &str)>, Vec<(&str, &str)>)> = BTreeMap::new();
        for c in &self.columns {
            let Some(was) = &c.was else { continue };
            for s in (0..self.symbols.len()).filter(|&s| self.symbols[s].values.contains_key(was)) {
                out.entry(s).or_default().0.push((was.as_str(), c.name.as_str()));
            }
        }
        for ((s, c), text) in &self.changed {
            out.entry(*s).or_default().1.push((&self.columns[*c].name, text));
        }
        out
    }
    /// The symbols as they are to be written, by sheet. Refuses if one is not what the table shows.
    fn written(&self, sheets: &[(PathBuf, Sexpr)]) -> Result<HashMap<PathBuf, Vec<Sexpr>>, String> {
        if !self.variant.is_empty() { return self.write_variant(sheets); }
        let mut out: HashMap<PathBuf, Vec<Sexpr>> = HashMap::new();
        for (s, (renamed, texts)) in self.plan() {
            let known = &self.symbols[s];
            let sheet = sheets.iter().find(|(file, _)| *file == known.file);
            let node = sheet.and_then(|(_, sheet)| sheet.all("symbol").find(|n| n.get("uuid").is_some_and(|u| u.arg(0) == known.uuid)));
            let node = node.filter(|n| read_symbol(&known.file, n) == *known);
            let mut node = node.ok_or("The schematic changed meanwhile. Close the table and open it again")?.clone();
            for (was, name) in renamed {
                if let Some(p) = node.items_mut().iter_mut().find(|n| n.key() == "property" && n.arg(0) == was) {
                    p.items_mut()[1] = quote(name);
                }
            }
            for (name, text) in texts {
                write_symbol(&mut node, name, text);
            }
            out.entry(known.file.clone()).or_default().push(node);
        }
        Ok(out)
    }
    // Keep row positions stable while typing. Before export, regroup and
    // refilter because pending edits may change another field's expression.
    fn export_csv(&mut self) -> String {
        self.arrange();
        self.csv()
    }
    /// The part list as KiCad writes it, of the columns and rows on show.
    fn csv(&self) -> String {
        let format = self.formats.current();
        let shown: Vec<usize> = self.shown().collect();
        let bom = self.columns.iter().position(|c| c.name == BOM);
        let mut out = format.header() + &format.line(shown.iter().map(|&c| self.columns[c].label.clone()));
        let mut number = 0;
        for row in self.rows.iter().filter(|r| !r.inner) {
            let parts: Vec<usize> = row.parts.iter().copied().filter(|&p| bom.is_none_or(|c| self.of_part(p, c).is_empty())).collect();
            if parts.is_empty() {
                continue;
            }
            number += 1;
            out += &format.line(shown.iter().map(|&c| match self.columns[c].name.as_str() {
                REFERENCE => format.references(&self.texts(&parts, c)),
                QUANTITY => parts.len().to_string(),
                NUMBER => number.to_string(),
                _ => self.export_values(&parts, c),
            }));
        }
        out
    }
    /// What a key does. `Err` with what the clipboard is asked for, `Ok(Some)` for the whole table.
    fn key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>) -> Result<Option<Action>, Clip> {
        self.error.clear();
        if key != "escape" {
            self.leaving = false;
        }
        if let Some((what, text)) = &mut self.typing {
            let what = *what;
            match key {
                "escape" => {
                    self.typing = None;
                    if what == Typing::Filter {
                        self.filter.clear();
                        self.arrange();
                    }
                }
                "enter" | "tab" => {
                    match self.finish() {
                        Err(e) => self.error = e,
                        Ok(()) if what == Typing::Cell => match (key, shift) {
                            ("enter", _) => self.go(1, 0),
                            (_, back) => self.go(0, if back { -1 } else { 1 }),
                        },
                        Ok(()) => {}
                    }
                }
                "up" | "down" if what == Typing::Cell => {
                    let _ = self.finish();
                    self.go(if key == "up" { -1 } else { 1 }, 0);
                }
                _ => {
                    let clip = text.key(key, cmd, shift, typed);
                    if what == Typing::Filter {
                        self.filter = text.text.clone();
                        self.arrange();
                    }
                    if let Some(clip) = clip {
                        return Err(clip);
                    }
                }
            }
            return Ok(None);
        }
        match (key, cmd) {
            ("escape", _) => return Ok(Some(Action::Close)),
            ("enter", true) | ("s", true) => return Ok(Some(Action::Apply)),
            ("z", true) => return Ok(Some(Action::Undo)),
            ("f", true) => return Ok(Some(Action::Filter)),
            ("c", true) if self.at.0 < self.rows.len() => return Err(Clip::Copy(self.cell(self.at.0, self.at.1).0)),
            ("v", true) => return Err(Clip::Paste),
            ("up", _) => self.go(-1, 0),
            ("down", _) => self.go(1, 0),
            ("pageup", _) => self.go(-15, 0),
            ("pagedown", _) => self.go(15, 0),
            ("home", true) => self.go(isize::MIN, 0),
            ("end", true) => self.go(isize::MAX, 0),
            ("left", _) => self.go(0, -1),
            ("right", _) => self.go(0, 1),
            ("tab", _) => self.go(0, if shift { -1 } else { 1 }),
            ("space", _) if self.columns[self.at.1].name == REFERENCE => return Ok(Some(Action::Open(self.at.0))),
            ("space", _) if mark_of(&self.columns[self.at.1].name).is_some() => self.toggle(),
            ("enter" | "f2", _) => self.write(None),
            ("delete" | "backspace", _) => {
                let (row, c) = self.at;
                self.step(|t| t.put(row, c, ""));
            }
            (_, false) => if let Some(text) = typed {
                self.write(Some(text));
            },
            _ => {}
        }
        Ok(None)
    }
}

impl KicadBloodPane {
    pub(super) fn open_fields(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Schematic {
            return Err("The Symbol Fields Table works on schematics".into());
        }
        self.fields = Some(self.read_fields("")?);
        Ok(())
    }
    fn read_fields(&mut self, variant: &str) -> Result<Table, String> {
        let sheets = self.sheets_now()?;
        let tree = self.hierarchy.tree.as_ref().ok_or("Open a schematic first")?;
        let copies = |file: &Path| tree.find_by_file(file).into_iter().map(|n| tree.kicad_instance_path(n)).collect();
        let project = tree.root_file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let file = std::fs::read(tree.root_file.with_extension("kicad_pro")).unwrap_or_default();
        let settings: serde_json::Value = serde_json::from_slice(&file).unwrap_or_default();
        let variants = manager::available(&settings["schematic"], &sheets, &project);
        if !variant.is_empty() && !variants.iter().any(|n| n == variant) {
            return Err("Project variants changed. Reopen the table".into());
        }
        let (mut symbols, parts) = if variant.is_empty() {
            collect_project(&sheets, copies, &project, &settings["schematic"])
        } else {
            collect_variant(&sheets, copies, &project, &settings["schematic"], variant)
        };
        if !variant.is_empty() {
            variants::resolve(&mut symbols, tree.root_file.parent().unwrap_or(Path::new(".")), variant)?;
        }
        if parts.is_empty() {
            return Err("There are no parts in this schematic yet".into());
        }
        let mut table = Table::new(tree.root_file.clone(), symbols, parts, &settings["schematic"]["bom_settings"]);
        table.manager = manager::Editor::load(&settings["schematic"], variant);
        table.variants = variants;
        table.variant = variant.into();
        table.variables = variables::Variables::load(&sheets, &settings);
        table.variables.set_places(tree);
        table.arrange();
        table.formats = formats::Formats::load(&settings["schematic"]);
        table.views.load(file, &settings["schematic"]);
        Ok(table)
    }
    fn write_fields(&mut self) -> Result<(), String> {
        let sheets = self.sheets_now()?;
        let Some(table) = &self.fields else { return Ok(()) };
        let edits = table.written(&sheets)?;
        if edits.is_empty() {
            return Err("Nothing was changed yet".into());
        }
        let (symbols, sheets) = (table.pending(), edits.len());
        let mut files: Vec<PathBuf> = edits.keys().cloned().collect();
        files.sort();
        self.on_sheets(&files, |file, doc| doc.rewrite("Edit symbol fields", &edits[file]))?;
        let variant = self.fields.as_ref().unwrap().variant.clone();
        self.reload_fields(&variant)?;
        let s = |n: usize| if n == 1 { "" } else { "s" };
        self.fields.as_mut().unwrap().note = format!("Changed {symbols} symbol{} on {sheets} sheet{}. Not saved yet", s(symbols), s(sheets));
        Ok(())
    }
    fn reload_fields(&mut self, variant: &str) -> Result<(), String> {
        let mut new = self.read_fields(variant)?;
        if let Some(old) = self.fields.take() {
            // The same view of it as before.
            for c in new.columns.iter_mut() {
                if let Some(was) = old.columns.iter().find(|o| o.name == c.name) {
                    (c.show, c.group, c.label) = (was.show, was.group, was.label.clone());
                }
            }
            let place = |c: &Column| old.columns.iter().position(|o| o.name == c.name).unwrap_or(usize::MAX);
            new.columns.sort_by_key(place);
            // Added, and given to no part yet.
            new.columns.extend(old.columns.iter().filter(|o| o.was.is_none()).filter(|o| !new.columns.iter().any(|c| c.name == o.name)).cloned().collect::<Vec<_>>());
            let find = |c: usize| new.columns.iter().position(|n| n.name == old.columns[c].name).unwrap_or(0);
            (new.sort, new.at) = ((find(old.sort.0), old.sort.1), (old.at.0, find(old.at.1)));
            (new.open, new.grouped, new.listed, new.filter, new.scroll) = (old.open, old.grouped, old.listed, old.filter, old.scroll);
            new.views.keep_selection(&old.views);
            new.formats = old.formats;
            new.manager.open = old.manager.open;
            new.arrange();
        }
        self.fields = Some(new);
        Ok(())
    }
    pub(super) fn fields_key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>, cx: &mut Context<Self>) {
        let Some(table) = self.fields.as_mut() else { return };
        if table.preview.is_some() {
            match key {
                "escape" => self.fields_action(Action::Preview, cx),
                "home" => self.fields_action(Action::FitPreview(false), cx),
                _ => {}
            }
            return;
        }
        match table.key(key, cmd, shift, typed) {
            Ok(Some(action)) => self.fields_action(action, cx),
            Ok(None) => {}
            Err(Clip::Copy(text)) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Err(Clip::Paste) => if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                match &mut table.typing {
                    Some((what, field)) => {
                        field.insert(&text);
                        if *what == Typing::Filter {
                            table.filter = field.text.clone();
                            table.arrange();
                        }
                    }
                    None => table.paste(&text),
                }
            },
        }
        cx.notify();
    }
    fn fields_action(&mut self, action: Action, cx: &mut Context<Self>) {
        cx.notify();
        let Some(table) = self.fields.as_mut() else { return };
        table.error.clear();
        if action != Action::Close {
            table.leaving = false;
        }
        if let Err(e) = table.finish() {
            table.error = e;
            return;
        }
        if action != Action::View(presets::Command::Delete) {
            table.views.deleting = false;
        }
        if action != Action::Format(formats::Command::Delete) {
            table.formats.deleting = false;
        }
        if action != Action::Manage(manager::Command::Delete) {
            table.manager.confirm = false;
        }
        match action {
            Action::Manage(command) => if let Err(e) = self.manage_variant(command) {
                if let Some(t) = self.fields.as_mut() { t.error = e; }
            },
            Action::Format(command) => if let Err(e) = table.format_command(command) {
                table.error = e;
            },
            Action::View(command) => if let Err(e) = table.view_command(command) {
                table.error = e;
            },
            Action::Cell(row, c, clicks) => {
                let again = table.at == (row, c);
                table.at = (row, c);
                if mark_of(&table.columns[c].name).is_some() {
                    table.toggle();
                } else if clicks > 1 || (again && !table.columns[c].fixed()) {
                    table.write(None);
                }
            }
            Action::Sort(c) => {
                table.sort = (c, table.sort.0 == c && !table.sort.1);
                table.arrange();
            }
            Action::Show(c) => {
                table.columns[c].show = !table.columns[c].show || table.shown().count() == 1;
                if !table.columns[table.at.1].show {
                    let first = table.shown().next().unwrap_or(0);
                    table.at.1 = first;
                }
                table.arrange();
            }
            Action::Group(c) => {
                table.columns[c].group = !table.columns[c].group;
                table.arrange();
            }
            Action::Open(row) => {
                if let Some(r) = table.rows.get(row).filter(|r| !r.inner && r.parts.len() > 1) {
                    let key = table.parts[r.parts[0]].reference.clone();
                    if !table.open.remove(&key) {
                        table.open.insert(key);
                    }
                    table.arrange();
                }
            }
            Action::Grouped => {
                table.grouped = !table.grouped;
                table.arrange();
            }
            Action::Listed => {
                table.listed = !table.listed;
                table.arrange();
            }
            Action::Filter => table.typing = Some((Typing::Filter, TextBox::line(table.filter.clone()))),
            Action::NewField => table.typing = Some((Typing::NewField, TextBox::line(String::new()))),
            Action::Rename(c) => if table.renames(c) {
                table.typing = Some((Typing::Rename(c), TextBox::line(table.columns[c].name.clone())));
            },
            Action::Undo => if let Some(before) = table.past.pop() {
                table.changed = before;
            },
            Action::Apply => {
                if let Err(e) = self.write_fields() {
                    if let Some(table) = self.fields.as_mut() {
                        table.error = e;
                    }
                    return;
                }
                self.sync();
            }
            Action::FitPreview(changes) => {
                if let Some(p) = &mut table.preview { p.fit(changes); }
            }
            Action::Preview => {
                if table.preview.take().is_some() { return; }
                if table.pending() != 0 {
                    table.error = "Apply or undo field edits before previewing the sheet".into();
                    return;
                }
                let variant = table.variant.clone();
                let result = self.preview_variant(&variant);
                if let Some(table) = &mut self.fields {
                    match result {
                        Ok(p) => table.preview = Some(p),
                        Err(e) => table.error = e,
                    }
                }
            }
            Action::NextVariant => {
                if table.pending() != 0 {
                    table.error = "Apply or undo field edits before switching variants".into();
                    return;
                }
                let next = table.variants.iter().position(|name| name == &table.variant).map_or(0, |i| i + 1);
                let name = table.variants.get(next).cloned().unwrap_or_default();
                if let Err(e) = self.reload_fields(&name) {
                    self.fields.as_mut().unwrap().error = e;
                }
            }
            Action::NextFormat => {
                table.formats.next();
                table.note = format!("Export to {}", table.export_path().display());
            }
            Action::Export => {
                let to = table.export_path();
                match std::fs::write(&to, table.export_csv()) {
                    Ok(()) => table.note = format!("Wrote {}", to.display()),
                    Err(e) => table.error = format!("{}: {e}", to.display()),
                }
            }
            Action::Close => {
                let n = table.pending();
                if n > 0 && !std::mem::replace(&mut table.leaving, true) {
                    table.error = format!("{n} symbol{} not written yet. Apply, or close again to drop the changes", if n == 1 { " is" } else { "s are" });
                    return;
                }
                self.fields = None;
                self.refocus = true;
            }
        }
    }
}

#[cfg(test)]
#[path = "symbol_fields_tests.rs"]
mod tests;
