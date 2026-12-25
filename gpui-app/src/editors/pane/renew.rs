//! Update Symbols from Library and Change Symbols, on all sheets, with KiCad's choices of what comes along.
use super::*;
use crate::editors::sexpr::Sexpr;
use crate::engine::renew::{self, MANDATORY, Numbers, Renewal, Renewed};
use crate::review_focus::glob;

#[derive(Default)]
pub(super) struct Symbols {
    files: Vec<(PathBuf, Sexpr)>,
    library: BTreeMap<String, Result<Sexpr, String>>,
    /// The symbol that they become, when it is another.
    to: Option<String>,
    /// The UUIDs of those selected, and what their parts are called.
    held: BTreeSet<String>,
    parts: BTreeSet<String>,
    project: String,
}

const HELD: &str = "Selected now";
const WHOLE: &str = "With the other units of these parts";
const PART: &str = "Of part (R1*)";
const VALUE: &str = "With value (10k*)";
const FROM: &str = "From library (Device:R*)";
const TEXT: &str = "Field texts";
const EMPTY: &str = "Field texts that are empty in the library";
const EXTRA: &str = "Remove fields that the library does not have";
const SHOWN: &str = "Which fields are shown";
const LOOKS: &str = "Sizes and styles of fields";
const PLACES: &str = "Places of fields";
const MARKS: &str = "Attributes: BOM, board, position files, simulation";
const PINS: &str = "Reset pin functions";
const MAPS: &str = "Reset pin maps";
const POWER: &str = "Values of power symbols, which name their nets";

fn field_tick(name: &str) -> String {
    format!("Field: {name}")
}
fn word(n: &Sexpr, key: &str) -> String {
    n.get(key).map(|k| k.arg(0)).unwrap_or_default()
}

impl Form {
    fn lay_out_symbols(&mut self) {
        let new = self.symbols.to.is_some();
        let mut names: BTreeSet<String> = BTreeSet::new();
        for (_, tree) in &self.symbols.files {
            for p in tree.all("symbol").flat_map(|s| s.all("property")).filter(|p| p.items().get(1).is_none_or(|a| a.text() != "private")) {
                names.insert(renew::name_of(p));
            }
        }
        let defs = || self.symbols.library.values().filter_map(|d| d.as_ref().ok());
        names.extend(defs().flat_map(renew::given).map(renew::name_of));
        let power = new && defs().any(|d| d.get("power").is_some());
        self.head("Which symbols");
        if !self.symbols.held.is_empty() {
            self.tick(HELD, true);
            if new {
                self.tick(WHOLE, true);
            }
        }
        for name in [PART, VALUE, FROM] {
            self.text(name, "");
        }
        self.head("Take from the library, with the drawing and the pins");
        for (name, on) in [(TEXT, true), (EMPTY, false), (EXTRA, false), (SHOWN, new), (LOOKS, new), (PLACES, new), (MARKS, new), (PINS, new), (MAPS, new), (POWER, power)] {
            self.tick(name, on);
        }
        self.head("Of these fields");
        for name in MANDATORY.iter().map(|n| n.to_string()).chain(names.into_iter().filter(|n| !MANDATORY.contains(&n.as_str()))) {
            // As in KiCad, the number and the value are the person's own.
            let on = name != "Reference" && (name != "Value" || power);
            self.tick(field_tick(&name), on);
        }
        self.active = self.fields.iter().position(|f| !matches!(f.value, Value::Head)).unwrap_or(0);
    }
    fn renewal(&self) -> Renewal {
        let of = |f: &Field| f.name.strip_prefix("Field: ").filter(|_| matches!(f.value, Value::Tick(true))).map(str::to_owned);
        Renewal {
            fields: self.fields.iter().filter_map(of).collect(),
            extra: self.is(EXTRA),
            text: self.is(TEXT),
            empty: self.is(EMPTY),
            shown: self.is(SHOWN),
            looks: self.is(LOOKS),
            places: self.is(PLACES),
            attributes: self.is(MARKS),
            alternates: self.is(PINS),
            maps: self.is(MAPS),
            power: self.is(POWER),
        }
    }
    /// What becomes of each of these sheets.
    fn renewed(&self, files: &[(PathBuf, Sexpr)]) -> Vec<Renewed> {
        let own = &self.symbols;
        let called = |s: &Sexpr| renew::numbers_of(s, &own.project);
        let like = |name: &str, text: &str| self.typed(name).ok().filter(|p| !p.is_empty()).is_none_or(|p| glob(&p.to_lowercase(), &text.to_lowercase()));
        let meant = |s: &Sexpr| {
            let held = || own.held.contains(&word(s, "uuid")) || self.is(WHOLE) && called(s).iter().any(|r| own.parts.contains(r));
            (!self.is(HELD) || held())
                && called(s).iter().any(|r| like(PART, r))
                && like(VALUE, &s.all("property").find(|p| p.arg(0) == "Value").map(|p| p.arg(1)).unwrap_or_default())
                && like(FROM, &word(s, "lib_id"))
        };
        let taken = files.iter().flat_map(|f| f.1.all("symbol")).flat_map(called).collect();
        let mut numbers = Numbers { taken, ..Default::default() };
        let how = self.renewal();
        files.iter().map(|f| renew::renew(&f.1, &meant, own.to.as_deref(), &own.library, &how, &mut numbers, &own.project)).collect()
    }
    pub(super) fn symbols_outcome(&self) -> Result<String, String> {
        let done = self.renewed(&self.symbols.files);
        let mut what: BTreeMap<&str, usize> = BTreeMap::new();
        done.iter().flat_map(|d| &d.parts).flat_map(|p| &p.1).for_each(|w| *what.entry(w).or_default() += 1);
        let mut left: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (why, parts) in done.iter().flat_map(|d| &d.left) {
            left.entry(why).or_default().extend(parts.iter().map(String::as_str));
        }
        let few = |all: &BTreeSet<&str>| {
            let shown: Vec<&str> = all.iter().take(4).copied().collect();
            if all.len() > 4 { format!("{} and {} more", shown.join(", "), all.len() - 4) } else { shown.join(", ") }
        };
        let left: String = left.iter().map(|(why, parts)| format!(". {} left as is: {why}", few(parts))).collect();
        let n = done.iter().map(|d| d.parts.len()).sum();
        if n == 0 {
            return Err(format!("Nothing to change: the symbols meant are as in the library{left}"));
        }
        let sheets = done.iter().filter(|d| !d.items.is_empty()).count();
        let what: Vec<String> = what.into_iter().map(|(w, n)| format!("{w} {n}")).collect();
        Ok(format!("{} will change on {} ({}){left}", counted(n, "symbol"), counted(sheets, "sheet"), what.join(", ")))
    }
}

impl KicadBloodPane {
    /// `to`: another symbol for the parts selected.
    pub(in super::super) fn open_symbols(&mut self, to: Option<String>) -> Result<(), String> {
        if self.mode() != EditorMode::Schematic {
            return Err("This works on schematics".into());
        }
        let files = self.sheets_now()?;
        let project = self.hierarchy.tree.as_ref().and_then(|t| t.root_file.file_stem()).unwrap_or_default().to_string_lossy().into_owned();
        let sheet = self.sheet()?;
        if sheet.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        let (path, revision) = (sheet.doc.path().to_owned(), sheet.doc.revision());
        let ids: BTreeSet<u64> = sheet.tools.selection.iter().copied().chain(sheet.children.iter().map(|c| c.parent)).collect();
        let mut held: BTreeSet<String> = BTreeSet::new();
        for id in ids {
            if sheet.doc.kind(id).is_ok_and(|k| k.0 == "symbol") {
                held.extend(sheet.doc.uuid(id).ok());
            }
        }
        let placed = || files.iter().flat_map(|f| f.1.all("symbol"));
        // Without a number they are parts of their own.
        let parts = placed().filter(|s| held.contains(&word(s, "uuid"))).flat_map(|s| renew::numbers_of(s, &project)).filter(|r| !r.ends_with('?')).collect();
        let ids: BTreeSet<String> = match &to {
            Some(id) => [id.clone()].into(),
            None => placed().map(|s| word(s, "lib_id")).filter(|id| !id.is_empty()).collect(),
        };
        let folder = path.parent().unwrap_or(Path::new(".")).to_owned();
        let library = crate::engine::library_symbols(&folder, ids.iter().map(String::as_str));
        let kind = if to.is_some() { Kind::Exchange } else { Kind::Renew };
        let mut form = Form { symbols: Symbols { files, library, to, held, parts, project }, ..Form::new(kind, path, revision) };
        form.lay_out_symbols();
        form.settle();
        self.bulk = Some(form);
        Ok(())
    }
    pub(super) fn apply_symbols(&mut self) -> Result<(), String> {
        let files = self.sheets_now()?;
        let Some(form) = self.bulk.as_ref() else { return Ok(()) };
        let what = form.outcome()?;
        if files != form.symbols.files {
            return Err("The schematic changed meanwhile. Close this and open it again".into());
        }
        let label = form.kind.title().0;
        let edits: HashMap<PathBuf, Renewed> = files.iter().map(|f| f.0.clone()).zip(form.renewed(&files)).filter(|d| !d.1.items.is_empty()).collect();
        let names: Vec<PathBuf> = files.into_iter().map(|f| f.0).filter(|f| edits.contains_key(f)).collect();
        self.on_sheets(&names, |file, doc| doc.rewrite_without(label, &edits[file].items, &edits[file].spare))?;
        self.message = Some(what.replacen("will change", "changed", 1));
        Ok(())
    }
}
