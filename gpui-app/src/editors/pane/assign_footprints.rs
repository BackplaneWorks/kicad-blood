//! Assign Footprints: the parts of the whole schematic beside the footprints that suit them, as in
//! KiCad's CvPcb, and written to all sheets at once.
use super::*;
use crate::editors::{footprint_editor::FootprintKind, library::{Kind, LibDoc, Unit}};
use std::sync::{Arc, OnceLock};

/// A footprint in a library, as far as the lists need it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::editors::pane) struct Print {
    /// `Library:Name`
    pub id: String,
    pub file: PathBuf,
    pub pads: usize,
    /// The name, description and keywords in small letters, for searching.
    pub words: String,
    pub says: String,
}
impl Print {
    pub fn library(&self) -> &str {
        self.id.split_once(':').map_or("", |p| p.0)
    }
    fn name(&self) -> &str {
        self.id.split_once(':').map_or(&self.id, |p| p.1)
    }
}

/// The text in quotes after `head`.
fn quoted(text: &str, head: &str) -> Option<String> {
    let rest = text[text.find(head)? + head.len()..].trim_start();
    let mut out = String::new();
    let mut chars = rest.strip_prefix('"')?.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    None
}
/// A number that a schematic pin can have: `12`, `A1`, `AB10`, but not `MP`.
fn electrical(number: &str) -> bool {
    let digits = number.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    number.len() - digits.len() <= 2 && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}
/// How many different pins the pads of a footprint file take, by KiCad's rules.
fn pads_in(text: &str) -> usize {
    let mut seen = HashSet::new();
    for pad in text.split("(pad ").skip(1) {
        let (number, rest) = match pad.strip_prefix('"') {
            Some(p) => p.split_once('"').unwrap_or_default(),
            None => pad.split_once(char::is_whitespace).unwrap_or_default(),
        };
        let layers = rest.split_once("(layers ").and_then(|l| l.1.split_once(')')).map_or("", |l| l.0);
        if !layers.contains(".Cu") || rest.trim_start().starts_with("np_thru_hole") {
            continue;
        }
        match number.split_once('_') {
            _ if electrical(number) => { seen.insert(number); }
            Some((a, b)) if electrical(a) && electrical(b) => seen.extend([a, b]),
            _ => {}
        }
    }
    seen.len()
}
pub(in crate::editors::pane) fn print_of((id, file): (String, PathBuf)) -> Print {
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let [says, tags] = ["(descr ", "(tags "].map(|k| quoted(&text, k).unwrap_or_default());
    let words = format!("{id} {says} {tags}").to_lowercase();
    Print { pads: pads_in(&text), id, file, words, says }
}
/// All of them. KiCad's own libraries do not change, so those are read once.
pub(in crate::editors::pane) fn read_prints(files: Vec<(String, PathBuf)>) -> Vec<Print> {
    type Known = std::sync::Mutex<HashMap<PathBuf, (std::time::SystemTime, Print)>>;
    static KNOWN: OnceLock<Known> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    let stamp = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let each = files.len().div_ceil(threads).max(1);
    let old = known.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let read = |(id, file): &(String, PathBuf)| {
        let now = stamp(file);
        match old.get(file) {
            Some((then, print)) if *then == now && print.id == *id => (now, print.clone()),
            _ => (now, print_of((id.clone(), file.clone()))),
        }
    };
    let all: Vec<_> = std::thread::scope(|s| {
        let parts: Vec<_> = files.chunks(each).map(|part| s.spawn(move || part.iter().map(read).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap_or_default()).collect()
    });
    known.lock().unwrap_or_else(|e| e.into_inner()).extend(all.iter().map(|(at, p)| (p.file.clone(), (*at, p.clone()))));
    all.into_iter().map(|p| p.1).collect()
}

/// The footprint in this file, with the view on all of it.
pub(in crate::editors::pane) fn picture(file: &Path, view: &mut canvas::Viewport) -> Option<canvas::Scene> {
    let doc = LibDoc::open(file).ok()?;
    let scene = canvas::Scene::new(FootprintKind.draw(&doc, doc.cell(doc.parts().first()?.0)?, Unit { number: 1, style: 1 }));
    // A long name must not make the footprint small.
    let drawn = scene.items().iter().filter(|i| !i.shape.is_text()).map(|i| i.bounds()).reduce(shared::union);
    view.fit(drawn.unwrap_or_else(|| scene.bounds()));
    Some(scene)
}

/// Whether all of `text` is as `pattern` says, with `*` for anything and `?` for one letter.
fn matches(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < t.len() {
        if p.get(i) == Some(&'*') {
            star = Some((i, j));
            i += 1;
        } else if p.get(i).is_some_and(|c| *c == '?' || *c == t[j]) {
            (i, j) = (i + 1, j + 1);
        } else if let Some((at, from)) = star {
            star = Some((at, from + 1));
            (i, j) = (at + 1, from + 1);
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}
/// A symbol's own idea of its footprints. The library counts only where the pattern has one.
pub(in crate::editors::pane) fn suits(filters: &[String], print: &Print) -> bool {
    filters.is_empty() || filters.iter().any(|f| {
        let f = f.to_lowercase();
        matches(&f, &if f.contains(':') { print.id.to_lowercase() } else { print.name().to_lowercase() })
    })
}
/// Every word somewhere in the name, description or keywords.
fn found(words: &[String], print: &Print) -> bool {
    words.iter().all(|w| match w.contains(['*', '?']) {
        true => matches(&format!("*{w}*"), &print.words),
        false => print.words.contains(w.as_str()),
    })
}

/// What an association file says: a value and its footprint, each in quotes.
fn pairs(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(|l| {
        let mut parts = l.split(['\'']);
        let value = parts.nth(1)?;
        let print = parts.nth(1)?;
        (!value.is_empty() && !print.is_empty()).then(|| (value.replace(' ', "_"), print.to_owned()))
    }).collect()
}
/// The footprint that KiCad would give a part by itself.
fn automatic<'a>(value: &str, filters: &'a [String], pairs: &'a [(String, String)], prints: &HashMap<&str, &Print>) -> Option<&'a str> {
    let all: Vec<_> = pairs.iter().filter(|p| p.0.eq_ignore_ascii_case(value)).filter_map(|p| Some((p, *prints.get(&*p.1)?))).collect();
    let suited = all.iter().find(|(_, print)| all.len() == 1 || suits(filters, print)).or(all.first());
    if let Some((p, _)) = suited {
        return Some(&p.1);
    }
    match filters {
        [one] if prints.contains_key(&**one) => Some(one),
        _ => None,
    }
}

/// What stands in one line of the middle list.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Item {
    pub reference: String,
    pub value: String,
    symbols: Vec<usize>,
    pub filters: Vec<String>,
    pub pins: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Focus {
    Libraries,
    #[default]
    Parts,
    Prints,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::editors::pane) enum Command {
    Library(usize),
    /// The row, whether others stay chosen, and whether all up to it are.
    Part(usize, bool, bool),
    Print(usize, usize),
    BySymbol,
    ByPins,
    ByLibrary,
    Next(isize),
    Assign,
    Clear,
    ClearAll,
    Automatic,
    LoadEqu,
    LoadCmp,
    SaveCmp,
    ToggleEquList,
    AddProjectEqu,
    RemoveProjectEqu(usize),
    MoveProjectEqu(usize, isize),
    Undo,
    Redo,
    Apply,
    Close,
}

type Given = BTreeMap<usize, String>;

pub(in crate::editors::pane) struct Assign {
    symbols: Vec<Symbol>,
    pub items: Vec<Item>,
    /// `None` while the libraries are being read.
    pub prints: Option<Arc<Vec<Print>>>,
    pub libraries: Vec<String>,
    pub library: usize,
    pub by_symbol: bool,
    pub by_pins: bool,
    pub by_library: bool,
    pub text: TextBox,
    /// By numbers in `prints`.
    pub shown: Vec<usize>,
    pub at: usize,
    pub picked: std::collections::BTreeSet<usize>,
    from: usize,
    pub print: usize,
    pub focus: Focus,
    /// New footprints, by symbol.
    to: Given,
    past: Vec<Given>,
    future: Vec<Given>,
    pairs: Vec<(String, String)>,
    pub project_file: PathBuf,
    pub project_dir: PathBuf,
    pub equ_files: Vec<String>,
    pub show_equ_list: bool,
    pub drawn: Option<(PathBuf, canvas::Scene)>,
    pub view: canvas::Viewport,
    session: Arc<()>,
    leaving: bool,
    pub error: String,
    pub note: String,
    pub scrolls: [UniformListScrollHandle; 3],
}

impl Assign {
    fn new(sheets: &[(PathBuf, Sexpr)], symbols: Vec<Symbol>, parts: Vec<Part>, pairs: Vec<(String, String)>) -> Self {
        let mut known: HashMap<(PathBuf, String), (Vec<String>, usize)> = HashMap::new();
        let mut names: HashMap<(PathBuf, String), String> = HashMap::new();
        for (file, sheet) in sheets {
            for def in sheet.get("lib_symbols").into_iter().flat_map(|l| l.all("symbol")) {
                let filters = def.all("property").find(|p| p.arg(0) == "ki_fp_filters").map(|p| p.arg(1)).unwrap_or_default();
                let pins: HashSet<String> = def.all("symbol").flat_map(|u| u.all("pin")).filter_map(|p| p.get("number")).flat_map(|n| crate::engine::stacked_pins(&n.arg(0))).collect();
                known.insert((file.clone(), def.arg(0)), (filters.split_whitespace().map(str::to_owned).collect(), pins.len()));
            }
            for n in sheet.all("symbol") {
                let name = n.get("lib_name").or(n.get("lib_id")).map(|l| l.arg(0)).unwrap_or_default();
                names.insert((file.clone(), n.get("uuid").map(|u| u.arg(0)).unwrap_or_default()), name);
            }
        }
        let board = |p: &Part| !p.symbols.iter().any(|&s| symbols[s].values.contains_key("${EXCLUDE_FROM_BOARD}"));
        let items: Vec<Item> = parts.into_iter().filter(board).map(|p| {
            let first = &symbols[p.symbols[0]];
            let name = names.get(&(first.file.clone(), first.uuid.clone())).cloned().unwrap_or_default();
            let (filters, pins) = known.get(&(first.file.clone(), name)).cloned().unwrap_or_default();
            Item { reference: p.reference, value: first.values.get("Value").cloned().unwrap_or_default(), symbols: p.symbols, filters, pins }
        }).collect();
        let mut out = Self {
            symbols, items, prints: None, libraries: vec![], library: 0, by_symbol: true, by_pins: false, by_library: false,
            text: TextBox::line(String::new()), shown: vec![], at: 0, picked: [0].into(), from: 0, print: 0, focus: Focus::Parts,
            to: Given::new(), past: vec![], future: vec![], pairs,
            project_file: PathBuf::new(), project_dir: PathBuf::new(), equ_files: vec![], show_equ_list: false,
            drawn: None, view: Default::default(), session: Arc::new(()), leaving: false,
            error: String::new(), note: String::new(), scrolls: Default::default(),
        };
        if !out.items.is_empty() && !out.of(0).is_empty() {
            out.next(1);
        }
        out
    }
    /// The footprint of a part, as it will be.
    pub fn of(&self, i: usize) -> &str {
        let s = self.items[i].symbols[0];
        self.to.get(&s).map(String::as_str).unwrap_or_else(|| self.symbols[s].values.get("Footprint").map_or("", String::as_str))
    }
    pub fn changed(&self, i: usize) -> bool {
        self.items[i].symbols.iter().any(|s| self.to.contains_key(s))
    }
    pub fn pending(&self) -> usize {
        (0..self.items.len()).filter(|&i| self.changed(i)).count()
    }
    pub fn missing(&self) -> usize {
        (0..self.items.len()).filter(|&i| self.of(i).is_empty()).count()
    }
    pub fn can(&self, redo: bool) -> bool {
        !if redo { &self.future } else { &self.past }.is_empty()
    }
    /// Whether the libraries have this footprint, once they have been read.
    pub fn known(&self, id: &str) -> bool {
        self.prints.as_ref().is_none_or(|all| all.iter().any(|p| p.id == id))
    }
    fn have(&mut self, prints: Vec<Print>) {
        self.libraries.clear();
        for p in &prints {
            if self.libraries.last().is_none_or(|l| l != p.library()) {
                self.libraries.push(p.library().to_owned());
            }
        }
        self.libraries.sort_by(|a, b| order(a, b));
        self.libraries.dedup();
        self.prints = Some(Arc::new(prints));
        self.narrow();
    }
    /// List the footprints that suit the part, and hold on to the one it has.
    pub fn narrow(&mut self) {
        let Some(prints) = self.prints.clone() else { return };
        let words: Vec<String> = self.text.text.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let item = self.items.get(self.at);
        let library = self.libraries.get(self.library).filter(|_| self.by_library);
        self.shown = (0..prints.len()).filter(|&i| {
            let p = &prints[i];
            (!self.by_symbol || item.is_none_or(|item| suits(&item.filters, p)))
                && (!self.by_pins || item.is_none_or(|item| item.pins == p.pads))
                && library.is_none_or(|l| l == p.library())
                && found(&words, p)
        }).collect();
        let now = if self.at < self.items.len() { self.of(self.at).to_owned() } else { String::new() };
        self.print = self.shown.iter().position(|&i| prints[i].id == now).unwrap_or(0);
        self.scrolls[2].scroll_to_item(self.print, ScrollStrategy::Center);
        self.draw();
    }
    pub fn chosen(&self) -> Option<&Print> {
        self.prints.as_ref()?.get(*self.shown.get(self.print)?)
    }
    /// The drawing of the footprint in hand.
    fn draw(&mut self) {
        let Some(file) = self.chosen().map(|p| p.file.clone()) else { return self.drawn = None };
        if self.drawn.as_ref().is_some_and(|d| d.0 == file) {
            return;
        }
        self.drawn = picture(&file, &mut self.view).map(|scene| (file, scene));
    }
    fn step(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.to.clone();
        change(self);
        let was = |s: &usize| self.symbols[*s].values.get("Footprint").map_or("", String::as_str);
        let same: Vec<usize> = self.to.iter().filter(|(s, text)| was(s) == **text).map(|(s, _)| *s).collect();
        same.iter().for_each(|s| { self.to.remove(s); });
        if self.to != before {
            self.past.push(before);
            self.future.clear();
        }
    }
    /// All units get it, and so do the same symbols on other copies of their sheet.
    fn give(&mut self, i: usize, id: &str) {
        for s in self.items[i].symbols.clone() {
            self.to.insert(s, id.to_owned());
        }
    }
    fn choose(&mut self, row: usize, more: bool, upto: bool) {
        if row >= self.items.len() {
            return;
        }
        if upto {
            self.picked = (self.from.min(row)..=self.from.max(row)).collect();
        } else if more {
            if !self.picked.remove(&row) {
                self.picked.insert(row);
            }
            self.from = row;
        } else {
            self.picked = [row].into();
            self.from = row;
        }
        self.at = row;
        self.scrolls[1].scroll_to_item(row, ScrollStrategy::Center);
        self.narrow();
    }
    /// Go to the next part without a footprint, if there is one.
    fn next(&mut self, by: isize) -> bool {
        let n = self.items.len() as isize;
        let next = (1..=n).map(|k| (self.at as isize + k * by).rem_euclid(n) as usize).find(|&i| self.of(i).is_empty());
        if let Some(i) = next {
            self.choose(i, false, false);
        }
        next.is_some()
    }
    fn assign(&mut self) -> Result<(), String> {
        let id = self.chosen().ok_or("Choose a footprint from the list on the right")?.id.clone();
        let picked = self.picked.clone();
        self.step(|a| picked.iter().for_each(|&i| a.give(i, &id)));
        self.note = match picked.len() {
            1 => format!("{} gets {id}", self.items[*picked.first().unwrap_or(&0)].reference),
            n => format!("{n} parts get {id}"),
        };
        if !self.next(1) {
            self.note.push_str(". All parts have a footprint");
        }
        Ok(())
    }
    fn automatic(&mut self, selected: Option<&[(String, String)]>) -> Result<(), String> {
        let source = selected.unwrap_or(&self.pairs);
        let count = source.len();
        let prints = self.prints.clone().ok_or("The libraries are still being read")?;
        let by_id: HashMap<&str, &Print> = prints.iter().map(|p| (p.id.as_str(), p)).collect();
        let give: Vec<(usize, String)> = (0..self.items.len()).filter(|&i| self.of(i).is_empty()).filter_map(|i| {
            let item = &self.items[i];
            Some((i, automatic(&item.value, &item.filters, source, &by_id)?.to_owned()))
        }).collect();
        let n = give.len();
        self.step(|a| give.iter().for_each(|(i, id)| a.give(*i, id)));
        self.note = match (n, count) {
            (0, 0) => "No part names a single footprint, and the project lists no association files".into(),
            (0, _) => "No part without a footprint is in the association files".into(),
            (1, _) => "1 part got a footprint".into(),
            _ => format!("{n} parts got a footprint"),
        };
        self.narrow();
        Ok(())
    }
    fn go(&mut self, by: isize, upto: bool) {
        let to = |at: usize, n: usize| (at as isize).saturating_add(by).clamp(0, n.max(1) as isize - 1) as usize;
        match self.focus {
            Focus::Libraries => {
                self.library = to(self.library, self.libraries.len());
                self.scrolls[0].scroll_to_item(self.library, ScrollStrategy::Center);
                if self.by_library {
                    self.narrow();
                }
            }
            Focus::Parts => self.choose(to(self.at, self.items.len()), false, upto),
            Focus::Prints => {
                self.print = to(self.print, self.shown.len());
                self.scrolls[2].scroll_to_item(self.print, ScrollStrategy::Center);
                self.draw();
            }
        }
    }
    /// What a key does. `Err` with what the clipboard is asked for.
    fn key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>) -> Result<Option<Command>, Clip> {
        Ok(Some(match (key, cmd) {
            ("escape", _) if !self.text.text.is_empty() => {
                self.text = TextBox::line(String::new());
                self.narrow();
                return Ok(None);
            }
            ("escape", _) => Command::Close,
            ("s", true) => Command::Apply,
            ("enter", _) => Command::Assign,
            ("z", true) => if shift { Command::Redo } else { Command::Undo },
            ("y", true) => Command::Redo,
            ("c", true) => return Err(Clip::Copy(if self.focus == Focus::Prints { self.chosen().map(|p| p.id.clone()).unwrap_or_default() } else if self.items.is_empty() { String::new() } else { self.of(self.at).to_owned() })),
            ("v", true) => return Err(Clip::Paste),
            ("delete", _) => Command::Clear,
            ("tab", _) => {
                use Focus::*;
                self.focus = match (self.focus, shift) {
                    (Libraries, false) | (Prints, true) => Parts,
                    (Parts, false) | (Libraries, true) => Prints,
                    _ => Libraries,
                };
                return Ok(None);
            }
            ("up" | "down" | "pageup" | "pagedown" | "home" | "end", _) => {
                let by = match key { "up" => -1, "down" => 1, "pageup" => -15, "pagedown" => 15, "home" => isize::MIN / 2, _ => isize::MAX / 2 };
                self.go(by, shift);
                return Ok(None);
            }
            _ => {
                let was = self.text.text.clone();
                let clip = self.text.key(key, cmd, shift, typed);
                if self.text.text != was {
                    self.narrow();
                }
                return clip.map_or(Ok(None), Err);
            }
        }))
    }
    /// The symbols as they are to be written, by sheet. Refuses if one is not what the lists show.
    fn written(&self, sheets: &[(PathBuf, Sexpr)]) -> Result<HashMap<PathBuf, Vec<Sexpr>>, String> {
        let mut out: HashMap<PathBuf, Vec<Sexpr>> = HashMap::new();
        for (&s, id) in &self.to {
            let known = &self.symbols[s];
            let sheet = sheets.iter().find(|(file, _)| *file == known.file);
            let node = sheet.and_then(|(_, sheet)| sheet.all("symbol").find(|n| n.get("uuid").is_some_and(|u| u.arg(0) == known.uuid)));
            let node = node.filter(|n| read_symbol(&known.file, n) == *known);
            let mut node = node.ok_or("The schematic changed meanwhile. Close this and open it again")?.clone();
            write_symbol(&mut node, "Footprint", id);
            out.entry(known.file.clone()).or_default().push(node);
        }
        Ok(out)
    }
}

/// Format a chosen `.equ` path relative to `${KIPRJMOD}` when it lies inside `project_dir`.
fn equ_entry_for_path(path: &Path, project_dir: &Path) -> String {
    let rel = path.strip_prefix(project_dir).ok().map(PathBuf::from).or_else(|| {
        let canon_p = std::fs::canonicalize(path).ok()?;
        let canon_d = std::fs::canonicalize(project_dir).ok()?;
        canon_p.strip_prefix(&canon_d).ok().map(PathBuf::from)
    });
    if let Some(rel) = rel {
        let joined = rel.to_string_lossy().replace('\\', "/");
        if !joined.is_empty() {
            return format!("${{KIPRJMOD}}/{joined}");
        }
    }
    path.to_string_lossy().into_owned()
}

/// Expand `${KIPRJMOD}` / `${KI*}` and load all `(value, footprint)` pairs from project `.equ` entries.
fn load_equ_pairs(entries: &[String], project_dir: &Path) -> (Vec<(String, String)>, Vec<String>) {
    let (mut known, mut errors) = (vec![], vec![]);
    let dir_str = project_dir.to_string_lossy();
    for name in entries {
        let mut path = name.replace("${KIPRJMOD}", &dir_str);
        for (k, v) in std::env::vars().filter(|(k, _)| k.starts_with("KI")) {
            path = path.replace(&format!("${{{k}}}"), &v);
        }
        match std::fs::read_to_string(project_dir.join(&path)) {
            Ok(text) => known.extend(pairs(&text)),
            Err(e) => errors.push(format!("Association file {name}: {e}")),
        }
    }
    (known, errors)
}

/// Atomically persist `cvpcb.equivalence_files` in `<project>.kicad_pro`, preserving all other keys.
fn save_project_equ_files(project_file: &Path, entries: &[String]) -> Result<(), String> {
    use std::io::Write;
    let mut root: serde_json::Value = if project_file.exists() {
        let raw = std::fs::read_to_string(project_file)
            .map_err(|e| format!("{}: {e}", project_file.display()))?;
        serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid project JSON {}: {e}", project_file.display()))?
    } else {
        serde_json::json!({})
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| format!("Expected JSON object in {}", project_file.display()))?;
    let cvpcb = obj
        .entry("cvpcb")
        .or_insert_with(|| serde_json::json!({}));
    let cvpcb_obj = cvpcb
        .as_object_mut()
        .ok_or_else(|| format!("Expected 'cvpcb' object in {}", project_file.display()))?;
    cvpcb_obj.insert("equivalence_files".into(), serde_json::json!(entries));

    let mut text = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    text.push('\n');
    let parent = project_file.parent().unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    tmp.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    tmp.persist(project_file)
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", project_file.display()))
}

/// Only overwrite the exact name confirmed in the save dialog.
fn save_links(mut path: PathBuf, text: &str) -> Result<(), String> {
    use std::io::Write;
    let append = path.extension().is_none();
    if append {
        path.set_extension("cmp");
    }
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmp")) {
        return Err("Choose a .cmp filename".into());
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))
        .map_err(|e| e.to_string())?;
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let result = if append { file.persist_noclobber(&path) } else { file.persist(&path) };
    result.map(|_| ()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Read the reference and library ID fields shared by CvPcb and Pcbnew.
/// An explicit empty IdModule clears the assignment. A missing field is an error.
fn cmp_links(text: &str) -> Result<HashMap<&str, &str>, String> {
    let mut links = HashMap::new();
    let mut record = None;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        match line {
            "BeginCmp" if record.is_none() => record = Some((None, None)),
            "BeginCmp" => return Err("Nested BeginCmp".into()),
            "EndCmp" => {
                let Some((Some(reference), Some(id))) = record.take() else {
                    return Err("Incomplete footprint link".into());
                };
                if reference == "" || links.insert(reference, id).is_some_and(|old| old != id) {
                    return Err(format!("Missing or conflicting reference '{reference}'"));
                }
            }
            _ => {
                let Some((reference, id)) = record.as_mut() else { continue };
                let Some((key, value)) = line.split_once('=') else { continue };
                let field = match key.trim() {
                    "Reference" => reference,
                    "IdModule" => id,
                    _ => continue,
                };
                let value = value.trim_end().strip_suffix(';').ok_or("Incomplete footprint link")?;
                if field.replace(value.trim()).is_some() {
                    return Err(format!("Duplicate {} field", key.trim()));
                }
            }
        }
    }
    if record.is_some() || links.is_empty() {
        return Err("Expected complete BeginCmp and EndCmp records".into());
    }
    Ok(links)
}

impl Assign {
    fn import_links(&mut self, text: &str) -> Result<(), String> {
        let links = cmp_links(text)?;
        let mut changes = Given::new();
        let mut matched = 0;
        for item in &self.items {
            let Some(&id) = links.get(item.reference.as_str()) else { continue };
            matched += 1;
            for &s in &item.symbols {
                if changes.insert(s, id.into()).is_some_and(|old| old != id) {
                    return Err(format!("Conflicting footprints for shared symbol {}", item.reference));
                }
            }
        }
        if matched == 0 {
            return Err("No references match the schematic".into());
        }
        self.step(|a| a.to.extend(changes));
        self.note = format!("Matched {matched} parts. Review the assignments before applying");
        self.narrow();
        Ok(())
    }

    fn export_links(&self) -> Result<String, String> {
        let mut out = String::from("Cmp-Mod V01 Created by Blood\n");
        let mut seen = HashSet::new();
        for (i, item) in self.items.iter().enumerate() {
            let reference = &item.reference;
            let id = self.of(i);
            if reference.is_empty() || reference.ends_with('?') || !seen.insert(reference) {
                return Err("Annotate all parts with unique references before exporting".into());
            }
            if reference.contains(['\r','\n']) || id.contains(['\r','\n']) {
                return Err(format!("Cannot export a multiline footprint link for {reference}"));
            }
            let value = item.value.replace(['\r','\n'], " ");
            out.push_str(&format!("\nBeginCmp\nReference = {reference};\nValeurCmp = {value};\nIdModule  = {id};\nEndCmp\n"));
        }
        out.push_str("\nEndListe\n");
        Ok(out)
    }

    fn choose_links(&self, command: Command, cx: &mut Context<KicadBloodPane>) -> Result<(), String> {
        let session = self.session.clone();
        let output = if command == Command::SaveCmp { Some(self.export_links()?) } else { None };
        let root = &self.symbols[self.items[0].symbols[0]].file;
        let save = output.as_ref().map(|_| cx.prompt_for_new_path(root.parent().unwrap_or(Path::new(".")), root.with_extension("cmp").file_name().and_then(|n| n.to_str())));
        let equ = command == Command::LoadEqu;
        let open = save.is_none().then(|| cx.prompt_for_paths(PathPromptOptions {
            files: true, directories: false, multiple: equ, prompt: Some(if equ { "Use .equ files" } else { "Import .cmp" }.into()),
        }));
        cx.spawn(async move |this, cx| {
            let result = async {
                if let (Some(prompt), Some(text)) = (save, output) {
                    let Some(path) = prompt.await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())? else { return Ok(None) };
                    cx.background_executor().spawn(async move { save_links(path, &text) }).await?;
                    return Ok(Some(String::new()));
                }
                let Some(paths) = open.unwrap().await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())? else { return Ok(None) };
                cx.background_executor().spawn(async move {
                    let mut data = String::new();
                    for path in paths {
                        let ext = if equ { "equ" } else { "cmp" };
                        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
                            return Err(format!("Choose a .{ext} file"));
                        }
                        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                        if equ && pairs(&text).is_empty() {
                            return Err(format!("No equivalences in {}", path.display()));
                        }
                        data.push_str(&text);
                        data.push('\n');
                    }
                    Ok(Some(data))
                }).await
            }.await;
            let _ = this.update(cx, |this, cx| {
                let Some(a) = this.assign.as_mut().filter(|a| Arc::ptr_eq(&a.session, &session)) else { return };
                let done = result.and_then(|text| match text {
                    None => Ok(()),
                    Some(_) if command == Command::SaveCmp => { a.note = "Saved footprint links".into(); Ok(()) }
                    Some(text) if equ => a.automatic(Some(&pairs(&text))),
                    Some(text) => a.import_links(&text),
                });
                if let Err(e) = done { a.error = e; }
                cx.notify();
            });
        }).detach();
        Ok(())
    }

    fn update_equ_files(&mut self, next: Vec<String>, label: &str) -> Result<(), String> {
        if self.project_file.as_os_str().is_empty() {
            return Err("No project file available to save .equ list".into());
        }
        save_project_equ_files(&self.project_file, &next)?;
        let (known, errors) = load_equ_pairs(&next, &self.project_dir);
        self.equ_files = next;
        self.pairs = known;
        self.error = errors.join(". ");
        self.note = label.into();
        Ok(())
    }

    fn choose_project_equ(&self, cx: &mut Context<KicadBloodPane>) -> Result<(), String> {
        if self.project_file.as_os_str().is_empty() {
            return Err("No project file available to save .equ list".into());
        }
        let session = self.session.clone();
        let project_dir = self.project_dir.clone();
        let open = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add project .equ files".into()),
        });
        cx.spawn(async move |this, cx| {
            let result: Result<Option<Vec<String>>, String> = async {
                let Some(paths) = open.await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())? else {
                    return Ok(None);
                };
                cx.background_executor().spawn(async move {
                    let mut entries = Vec::with_capacity(paths.len());
                    for path in paths {
                        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("equ")) {
                            return Err("Choose a .equ file".into());
                        }
                        let text = std::fs::read_to_string(&path)
                            .map_err(|e| format!("{}: {e}", path.display()))?;
                        if pairs(&text).is_empty() {
                            return Err(format!("No equivalences in {}", path.display()));
                        }
                        entries.push(equ_entry_for_path(&path, &project_dir));
                    }
                    Ok(Some(entries))
                }).await
            }.await;
            let _ = this.update(cx, |this, cx| {
                let Some(a) = this.assign.as_mut().filter(|a| Arc::ptr_eq(&a.session, &session)) else { return };
                match result {
                    Ok(None) => {}
                    Ok(Some(added)) => {
                        let mut next = a.equ_files.clone();
                        let before = next.len();
                        for entry in added {
                            if !next.contains(&entry) {
                                next.push(entry);
                            }
                        }
                        let diff = next.len() - before;
                        if diff == 0 {
                            a.note = "Already in project .equ list".into();
                        } else {
                            let msg = format!(
                                "Added {} project .equ file{} and saved project",
                                diff,
                                if diff == 1 { "" } else { "s" }
                            );
                            if let Err(e) = a.update_equ_files(next, &msg) {
                                a.error = e;
                            }
                        }
                    }
                    Err(e) => a.error = e,
                }
                cx.notify();
            });
        }).detach();
        Ok(())
    }
}

impl KicadBloodPane {
    pub(in crate::editors::pane) fn open_assign(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.mode() != EditorMode::Schematic {
            return Err("Assign Footprints works on schematics".into());
        }
        let (assign, folder) = self.read_assign()?;
        self.assign = Some(assign);
        let read = cx.background_executor().spawn(async move { read_prints(crate::engine::footprint_files(&folder)) });
        cx.spawn(async move |this, cx| {
            let prints = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(a) = this.assign.as_mut() {
                    a.have(prints);
                    cx.notify();
                }
            });
        }).detach();
        Ok(())
    }
    fn read_assign(&mut self) -> Result<(Assign, PathBuf), String> {
        let sheets = self.sheets_now()?;
        let tree = self.hierarchy.tree.as_ref().ok_or("Open a schematic first")?;
        let copies = |file: &Path| tree.find_by_file(file).into_iter().map(|n| tree.kicad_instance_path(n)).collect();
        let project = tree.root_file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let folder = tree.root_file.parent().unwrap_or(Path::new(".")).to_owned();
        let project_file = tree.root_file.with_extension("kicad_pro");
        let settings: serde_json::Value = std::fs::read(&project_file).ok().and_then(|f| serde_json::from_slice(&f).ok()).unwrap_or_default();
        let (symbols, parts) = collect_project(&sheets, copies, &project, &settings["schematic"]);
        let equ_files: Vec<String> = settings["cvpcb"]["equivalence_files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str().map(str::to_owned))
            .collect();
        let (known, errors) = load_equ_pairs(&equ_files, &folder);
        let mut assign = Assign::new(&sheets, symbols, parts, known);
        assign.project_file = project_file;
        assign.project_dir = folder.clone();
        assign.equ_files = equ_files;
        if assign.items.is_empty() {
            return Err("There are no parts for a board in this schematic yet".into());
        }
        assign.error = errors.join(". ");
        Ok((assign, folder))
    }
    fn write_assign(&mut self) -> Result<(), String> {
        let sheets = self.sheets_now()?;
        let Some(assign) = &self.assign else { return Ok(()) };
        let edits = assign.written(&sheets)?;
        if edits.is_empty() {
            return Err("Nothing was changed yet".into());
        }
        let (parts, sheets) = (assign.pending(), edits.len());
        let mut files: Vec<PathBuf> = edits.keys().cloned().collect();
        files.sort();
        self.on_sheets(&files, |file, doc| doc.rewrite("Assign footprints", &edits[file]))?;
        let (new, _) = self.read_assign()?;
        let Some(old) = self.assign.as_mut() else { return Ok(()) };
        (old.symbols, old.items) = (new.symbols, new.items);
        old.to.clear();
        old.past.clear();
        old.future.clear();
        let s = |n: usize| if n == 1 { "" } else { "s" };
        old.note = format!("Changed {parts} part{} on {sheets} sheet{}. Not saved yet", s(parts), s(sheets));
        let last = old.items.len().saturating_sub(1);
        old.at = old.at.min(last);
        old.picked.retain(|&i| i <= last);
        old.narrow();
        Ok(())
    }
    pub(in crate::editors::pane) fn assign_key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>, cx: &mut Context<Self>) {
        let Some(assign) = self.assign.as_mut() else { return };
        match assign.key(key, cmd, shift, typed) {
            Ok(Some(command)) => self.assign_command(command, cx),
            Ok(None) => {}
            Err(Clip::Copy(text)) => if !text.is_empty() {
                assign.note = format!("Copied {text}");
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            },
            Err(Clip::Paste) => if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let text = text.trim().to_owned();
                // A footprint goes to the parts, anything else into the search.
                if assign.prints.is_some() && assign.known(&text) {
                    let picked = assign.picked.clone();
                    assign.step(|a| picked.iter().for_each(|&i| a.give(i, &text)));
                } else {
                    assign.text.insert(&text);
                }
                assign.narrow();
            },
        }
        cx.notify();
    }
    pub(in crate::editors::pane) fn assign_command(&mut self, command: Command, cx: &mut Context<Self>) {
        cx.notify();
        let Some(a) = self.assign.as_mut() else { return };
        a.error.clear();
        if command != Command::Close {
            a.leaving = false;
        }
        let done = match command {
            Command::Library(i) => {
                (a.focus, a.library, a.by_library) = (Focus::Libraries, i, true);
                a.narrow();
                Ok(())
            }
            Command::Part(i, more, upto) => {
                a.focus = Focus::Parts;
                a.choose(i, more, upto);
                Ok(())
            }
            Command::Print(i, clicks) => {
                (a.focus, a.print) = (Focus::Prints, i);
                a.draw();
                if clicks > 1 { a.assign() } else { Ok(()) }
            }
            Command::BySymbol | Command::ByPins | Command::ByLibrary => {
                let on = match command { Command::BySymbol => &mut a.by_symbol, Command::ByPins => &mut a.by_pins, _ => &mut a.by_library };
                *on = !*on;
                a.narrow();
                Ok(())
            }
            Command::Next(by) => if a.next(by) { Ok(()) } else { Err("All parts have a footprint".into()) },
            Command::Assign => a.assign(),
            Command::Clear => {
                let picked = a.picked.clone();
                a.step(|a| picked.iter().for_each(|&i| a.give(i, "")));
                a.narrow();
                Ok(())
            }
            Command::ClearAll => {
                a.step(|a| (0..a.items.len()).for_each(|i| a.give(i, "")));
                a.narrow();
                Ok(())
            }
            Command::Automatic => a.automatic(None),
            Command::LoadEqu | Command::LoadCmp | Command::SaveCmp => a.choose_links(command, cx),
            Command::ToggleEquList => {
                a.show_equ_list = !a.show_equ_list;
                Ok(())
            }
            Command::AddProjectEqu => a.choose_project_equ(cx),
            Command::RemoveProjectEqu(i) => {
                if i < a.equ_files.len() {
                    let mut next = a.equ_files.clone();
                    next.remove(i);
                    a.update_equ_files(next, "Removed project .equ file and saved project")
                } else {
                    Ok(())
                }
            }
            Command::MoveProjectEqu(i, by) => {
                let target = i as isize + by;
                if i < a.equ_files.len() && target >= 0 && (target as usize) < a.equ_files.len() {
                    let mut next = a.equ_files.clone();
                    next.swap(i, target as usize);
                    a.update_equ_files(next, "Reordered project .equ files and saved project")
                } else {
                    Ok(())
                }
            }
            Command::Undo | Command::Redo => {
                let redo = command == Command::Redo;
                if let Some(to) = if redo { &mut a.future } else { &mut a.past }.pop() {
                    let was = std::mem::replace(&mut a.to, to);
                    if redo { &mut a.past } else { &mut a.future }.push(was);
                    a.narrow();
                }
                Ok(())
            }
            Command::Apply => self.write_assign(),
            Command::Close => {
                let n = a.pending();
                if n > 0 && !std::mem::replace(&mut a.leaving, true) {
                    a.error = format!("{n} part{} not written yet. Apply, or close again to drop the changes", if n == 1 { " is" } else { "s are" });
                } else {
                    self.assign = None;
                    self.refocus = true;
                }
                return;
            }
        };
        if let (Err(e), Some(a)) = (done, self.assign.as_mut()) {
            a.error = e;
        }
        if command == Command::Apply {
            self.sync();
        }
    }
}

#[cfg(test)]
#[path = "assign_footprints_tests.rs"]
mod tests;
