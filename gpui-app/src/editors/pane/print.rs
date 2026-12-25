//! Print a board or a schematic. The plotter that writes our PDF files draws the pages, so paper
//! shows what a PDF does; `lp` hands them to the printer on Linux and macOS. Windows has nothing
//! that prints a PDF by itself, so there the pages open in the PDF viewer, to be printed from it.
use super::*;
use crate::editors::sexpr::quote;
use board_setup::TextBox;
use std::ffi::OsString;
use std::process::Command as Program;
use ui::{Icon, icon, tooltip};

/// Paper as KiCad names it, as printers do, and how large it is, the long side first.
const PAPERS: [(&str, &str, [f64; 2]); 9] = [
    ("A4", "A4", [297., 210.]),
    ("USLetter", "Letter", [279.4, 215.9]),
    ("A3", "A3", [420., 297.]),
    ("USLegal", "Legal", [355.6, 215.9]),
    ("USLedger", "Tabloid", [431.8, 279.4]),
    ("A5", "A5", [210., 148.]),
    ("A2", "A2", [594., 420.]),
    ("A1", "A1", [841., 594.]),
    ("A0", "A0", [1189., 841.]),
];
const EDGES: &str = "Edge.Cuts";
/// KiCad's limits for a scale of one's own.
const SCALES: std::ops::RangeInclusive<f64> = 0.01..=100.;
/// True to size, but in the middle of the paper: at exactly 1 a plot stays where the board is on its own page.
const TRUE_SIZE: f64 = 1.0000001;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Scale {
    Real,
    Fit,
    Own,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Turn {
    Auto,
    Landscape,
    Portrait,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Pick {
    Shown,
    Copper,
    All,
    None,
}

/// What stays set from one print to the next.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Choice {
    printer: Option<String>,
    copies: u32,
    colour: bool,
    /// The drawing sheet, of a schematic and of a board. KiCad starts without; a schematic is hardly read without it.
    frame: [bool; 2],
    background: bool,
    mirror: bool,
    /// As the plotter counts them: none, small, real size.
    drill: u8,
    one_each: bool,
    edges: bool,
    paper: usize,
    turn: Turn,
    scale: Scale,
    /// Whose colours, by the name of its file. Empty for the one that KiCad is set to.
    theme: String,
}
impl Default for Choice {
    fn default() -> Self {
        Self { printer: None, copies: 1, colour: false, frame: [true, false], background: false, mirror: false, drill: 1, one_each: false, edges: true, paper: 0, turn: Turn::Auto, scale: Scale::Real, theme: String::new() }
    }
}
/// KiCad's colour themes: the name of the file, the name people see and what is behind a board.
#[derive(Clone, PartialEq, Debug)]
struct Colours {
    key: String,
    name: String,
    ground: String,
}
const GROUND: &str = "rgb(0, 16, 35)";

/// Those KiCad has itself, and those in its settings folder. The first is the one it is set to.
fn themes(settings: Option<&Path>) -> Vec<Colours> {
    let one = |key: &str, name: &str, ground: &str| Colours { key: key.into(), name: name.into(), ground: ground.into() };
    let mut all = vec![one("_builtin_default", "KiCad Default", GROUND), one("_builtin_classic", "KiCad Classic", "rgb(0, 0, 0)")];
    let read = |p: PathBuf| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(p).ok()?).ok();
    let files = settings.and_then(|s| std::fs::read_dir(s.join("colors")).ok()).into_iter().flatten().flatten().map(|e| e.path());
    let mut own: Vec<Colours> = files.filter(|p| p.extension().is_some_and(|e| e == "json")).filter_map(|p| {
        let key = p.file_stem()?.to_str()?.to_owned();
        let theme = read(p)?;
        let name = if key == "user" { "User" } else { theme["meta"]["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&key) };
        Some(one(&key, name, theme["board"]["background"].as_str().unwrap_or(GROUND)))
    }).collect();
    own.sort_by(|a, b| a.key.cmp(&b.key));
    all.extend(own);
    let set = settings.and_then(|s| read(s.join("pcbnew.json"))).and_then(|c| Some(c["appearance"]["color_theme"].as_str()?.to_owned())).unwrap_or("user".into());
    let ground = all.iter().find(|t| t.key == set).map_or(GROUND.to_owned(), |t| t.ground.clone());
    all.insert(0, one("", "As in KiCad", &ground));
    all
}

pub(super) struct Printing {
    board: bool,
    path: PathBuf,
    /// Every file of a schematic, once.
    files: Vec<PathBuf>,
    themes: Vec<Colours>,
    /// Layers of a board, or pages of a schematic: the name it goes by, what is shown, and if it is printed.
    parts: Vec<(String, String, bool)>,
    shown: Vec<String>,
    copper: Vec<String>,
    wide: bool,
    own_scale: TextBox,
    printers: Option<Vec<String>>,
    busy: bool,
    note: String,
    scroll: ScrollHandle,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Act {
    Part(usize),
    Pick(Pick),
    Printer(usize),
    Copies(i32),
    Colour(bool),
    Frame,
    Background,
    Theme(usize),
    Mirror,
    Drill(u8),
    OneEach,
    Edges,
    Paper(usize),
    Turn(Turn),
    Scale(Scale),
    Print,
    Preview,
    Close,
}

/// The file the pages are drawn from. A board without its drawing sheet goes on the paper chosen, so
/// it is drawn from a copy with that page. What is not saved yet is drawn from copies too, beside
/// those of all other files that belong to it. Without copies the pages are drawn from the files.
#[derive(Debug)]
struct Job {
    args: Vec<OsString>,
    copies: Vec<(PathBuf, Option<String>)>,
    media: &'static str,
    fit: bool,
}

/// The board with this page in place of its own.
fn on_paper(text: &str, paper: &str, portrait: bool) -> Option<String> {
    let page = format!("(paper {}{})", quote(paper).compact(), if portrait { " portrait" } else { "" });
    match text.find("\n\t(paper ").or_else(|| text.find("\n  (paper ")) {
        Some(at) => {
            let start = at + text[at..].find('(')?;
            let end = start + text[start..].find(')')? + 1;
            Some(format!("{}{page}{}", &text[..start], &text[end..]))
        }
        None => {
            let end = text.trim_end().strip_suffix(')')?.len();
            Some(format!("{}{page}\n)\n", &text[..end]))
        }
    }
}

impl Printing {
    fn scale(&self, choice: &Choice) -> Result<f64, String> {
        match choice.scale {
            Scale::Real => Ok(1.),
            Scale::Fit => Ok(0.),
            Scale::Own => {
                let n = self.own_scale.text.trim().replace(',', ".").parse::<f64>().ok();
                n.filter(|n| SCALES.contains(n)).ok_or_else(|| "The scale must be a number from 0.01 to 100".into())
            }
        }
    }
    /// `unsaved` is the text of each file with changes that are not saved.
    fn job(&self, choice: &Choice, mut unsaved: Vec<(PathBuf, String)>) -> Result<Job, String> {
        let picked: Vec<&str> = self.parts.iter().filter(|p| p.2).map(|p| p.0.as_str()).collect();
        if picked.is_empty() {
            return Err(if self.board { "Choose at least one layer" } else { "Choose at least one sheet" }.into());
        }
        let (paper, media, _) = PAPERS[choice.paper];
        let mut args: Vec<OsString> = vec![if self.board { "pcb" } else { "sch" }.into(), "export".into(), "pdf".into()];
        let mut add = |all: &[&str]| args.extend(all.iter().map(OsString::from));
        if !choice.colour {
            add(&["--black-and-white"]);
        } else if !choice.theme.is_empty() {
            add(&["--theme", &choice.theme]);
        }
        if !self.board {
            add(&["--exclude-pdf-property-popups", "--exclude-pdf-hierarchical-links"]);
            if !choice.frame[0] {
                add(&["--exclude-drawing-sheet"]);
            }
            if !(choice.background && choice.colour) {
                add(&["--no-background-color"]);
            }
            if picked.len() < self.parts.len() {
                let same = |n: &str| self.parts.iter().filter(|p| p.0 == n).count() > 1;
                if let Some(p) = self.parts.iter().find(|p| p.2 && (p.0.is_empty() || p.0.contains(',') || same(&p.0))) {
                    return Err(format!("{} needs a page number of its own to be printed apart from the others", p.1));
                }
                add(&["--pages", &picked.join(",")]);
            }
            let mut copies = vec![];
            if !unsaved.is_empty() {
                copies = self.files.iter().map(|f| (f.clone(), unsaved.iter().position(|u| u.0 == *f).map(|i| unsaved.swap_remove(i).1))).collect();
                if let Some((one, _)) = unsaved.first() {
                    return Err(format!("{} is not a sheet of this schematic. Save it, or open Print again.", one.display()));
                }
            }
            return Ok(Job { args, copies, media, fit: true });
        }
        let mut layers = picked;
        if choice.one_each {
            add(&["--mode-multipage"]);
            if choice.edges {
                add(&["--common-layers", EDGES]);
                if layers.len() > 1 {
                    layers.retain(|l| *l != EDGES);
                }
            }
        } else {
            add(&["--mode-single"]);
        }
        add(&["--layers", &layers.join(","), "--drill-shape-opt", &choice.drill.to_string(), "--no-property-popups"]);
        if choice.mirror {
            add(&["--mirror"]);
        }
        if choice.background && choice.colour && let Some(t) = self.themes.iter().find(|t| t.key == choice.theme) {
            add(&["--bg-color", &t.ground]);
        }
        let scale = self.scale(choice)?;
        let text = unsaved.pop().map(|u| u.1);
        if choice.frame[1] {
            add(&["--include-border-title", "--scale", &scale.to_string()]);
            let copies = text.map(|t| (self.path.clone(), Some(t))).into_iter().collect();
            return Ok(Job { args, copies, media, fit: choice.scale == Scale::Fit });
        }
        add(&["--scale", &if scale == 1. { TRUE_SIZE } else { scale }.to_string()]);
        let portrait = match choice.turn {
            Turn::Auto => !self.wide,
            turn => turn == Turn::Portrait,
        };
        let copy = match text {
            Some(text) => text,
            None => std::fs::read_to_string(&self.path).map_err(|e| format!("{}: {e}", self.path.display()))?,
        };
        let copy = on_paper(&copy, paper, portrait).ok_or("This board has no page to print on")?;
        Ok(Job { args, copies: vec![(self.path.clone(), Some(copy))], media, fit: false })
    }
    fn pick(&mut self, pick: Pick) {
        let (shown, copper) = (&self.shown, &self.copper);
        for p in &mut self.parts {
            p.2 = match pick {
                Pick::Shown => shown.contains(&p.0),
                Pick::Copper => copper.contains(&p.0) || p.0 == EDGES,
                Pick::All => true,
                Pick::None => false,
            };
        }
    }
}

/// Without a console window of its own on Windows.
fn program(name: impl AsRef<std::ffi::OsStr>) -> Program {
    #[allow(unused_mut)]
    let mut run = Program::new(name);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        run.creation_flags(0x08000000);
    }
    run
}
/// The printers of this computer, the usual one first.
fn printers() -> Vec<String> {
    if cfg!(windows) {
        return vec![];
    }
    let ask = |arg: &str| program("lpstat").env("LC_ALL", "C").arg(arg).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let usual = ask("-d").and_then(|t| t.trim().rsplit_once(": ").map(|t| t.1.to_owned()));
    listed(&ask("-e").or_else(|| ask("-a")).unwrap_or_default(), usual.as_deref())
}
fn listed(text: &str, usual: Option<&str>) -> Vec<String> {
    let mut all: Vec<String> = text.lines().filter_map(|l| l.split_whitespace().next()).map(str::to_owned).collect();
    all.sort_by_key(|p| usual != Some(p.as_str()));
    all.dedup();
    all
}
fn send_args(printer: &str, choice: &Choice, job: &Job, title: &str) -> Vec<String> {
    let mut args = vec!["-d".into(), printer.into(), "-n".into(), choice.copies.to_string(), "-t".into(), title.into(), "-o".into(), format!("media={}", job.media), "-o".into()];
    args.push(if job.fit { "fit-to-page" } else { "print-scaling=none" }.into());
    args.push("--".into());
    args
}
/// The drawing sheets that the project names beside itself.
fn frames(project: &Path) -> Vec<PathBuf> {
    let set: serde_json::Value = std::fs::read_to_string(project).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let named = ["schematic", "pcbnew"].into_iter().filter_map(|k| set[k]["page_layout_descr_file"].as_str().map(|f| f.trim_start_matches("${KIPRJMOD}/")));
    let mut all: Vec<PathBuf> = named.filter(|f| !f.is_empty() && Path::new(f).is_relative()).map(|f| project.with_file_name(f)).filter(|f| f.is_file()).collect();
    all.dedup();
    all
}
/// Copies all that a drawing is made of into `dir`, each where it is beside the others, and gives the place of `path`.
fn copied(copies: &[(PathBuf, Option<String>)], path: &Path, dir: &Path) -> Result<PathBuf, String> {
    let shown = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let mut all: Vec<(PathBuf, Option<&str>)> = copies.iter().map(|c| (c.0.clone(), c.1.as_deref())).collect();
    // The project has the text variables and names the first sheets.
    let project = path.with_extension("kicad_pro");
    if project.is_file() {
        all.extend(frames(&project).into_iter().map(|f| (f, None)));
        all.push((project, None));
    }
    let whole = |p: &Path| std::path::absolute(p).map(|p| settled(&p)).map_err(|e| shown(p, e));
    let mut base = whole(path)?.parent().ok_or("This file is in no folder")?.to_owned();
    for (p, _) in &all {
        let p = whole(p)?;
        while !p.starts_with(&base) {
            base = base.parent().ok_or("Its sheets are on different drives. Save before printing.")?.to_owned();
        }
    }
    let place = |p: &Path| Ok::<_, String>(dir.join("from").join(whole(p)?.strip_prefix(&base).map_err(|e| e.to_string())?));
    for (p, text) in &all {
        let to = place(p)?;
        std::fs::create_dir_all(to.parent().unwrap_or(dir)).map_err(|e| shown(&to, e))?;
        match text {
            Some(text) => std::fs::write(&to, text).map_err(|e| shown(&to, e))?,
            None => _ = std::fs::copy(p, &to).map_err(|e| shown(p, e))?,
        }
    }
    place(path)
}
/// All names that sheets have for this file, as `a.kicad_sch` and `sub/../a.kicad_sch`.
fn spelled(files: &[PathBuf], own: &Path) -> Vec<PathBuf> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    let own = real(own);
    let all: Vec<PathBuf> = files.iter().filter(|f| real(f) == own).cloned().collect();
    if all.is_empty() { vec![own] } else { all }
}
/// Without `..` on the way, which a sheet beside the project's folder has.
fn settled(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => _ = out.pop(),
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}
/// Draws the pages into `dir`.
fn draw(cli: &Path, job: &Job, path: &Path, dir: &Path) -> Result<PathBuf, String> {
    let shown = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let stem = path.file_stem().unwrap_or_default();
    let from = if job.copies.is_empty() { path.to_owned() } else { copied(&job.copies, path, dir)? };
    let out = dir.join(stem).with_extension("pdf");
    let run = program(cli).args(&job.args).arg("-o").arg(&out).arg(&from).output().map_err(|e| shown(cli, e))?;
    let said = String::from_utf8_lossy(&run.stderr);
    if run.status.success() && std::fs::metadata(&out).is_ok_and(|m| m.is_file() && m.len() > 0) {
        Ok(out)
    } else {
        Err(format!("Drawing the pages failed: {}", said.lines().last().unwrap_or("nothing was written")))
    }
}
fn send(pdf: &Path, args: &[String]) -> Result<String, String> {
    let run = program("lp").env("LC_ALL", "C").args(args).arg(pdf).output().map_err(|e| format!("lp: {e}"))?;
    let said = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    if run.status.success() { Ok(said(&run.stdout)) } else { Err(format!("The printer did not take it: {}", said(&run.stderr))) }
}

impl KicadBloodPane {
    pub(super) fn open_print(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let board = match self.mode() {
            EditorMode::Pcb => true,
            EditorMode::Schematic => false,
            _ => return Err("Open a board or a schematic to print".into()),
        };
        let sheet = self.sheets.get(&self.mode()).ok_or("Nothing is open to print")?;
        let mut path = sheet.doc.path().to_owned();
        // The page is part of the drawing's bounds, so only the edge says how the board lies.
        let edge = sheet.layers.iter().find(|l| l.name == EDGES).map(|l| l.id);
        let outline: Vec<u64> = sheet.scene.items().iter().filter(|i| Some(i.layer) == edge).map(|i| i.id).collect();
        let wide = sheet.scene.bounds_of(&outline).is_none_or(|b| b[2] - b[0] >= b[3] - b[1]);
        let (mut shown, mut copper) = (vec![], vec![]);
        let mut parts: Vec<(String, String, bool)> = vec![];
        let mut files = vec![];
        if board {
            for l in &sheet.layers {
                let on = !sheet.scene.hidden.contains(&l.id);
                parts.push((l.name.clone(), l.name.clone(), on));
                if on {
                    shown.push(l.name.clone());
                }
                if l.copper {
                    copper.push(l.name.clone());
                }
            }
        } else if let Some(tree) = &self.hierarchy.tree {
            path = tree.nodes.first().map_or(path, |n| n.file.clone());
            for n in tree.nodes.iter().filter(|n| !n.missing) {
                if !files.contains(&n.file) {
                    files.push(n.file.clone());
                }
            }
            parts = tree.nodes.iter().filter(|n| !n.looped && !n.missing).map(|n| (n.page.clone(), format!("{}  {}", n.printed_page(), n.name), true)).collect();
        }
        if parts.is_empty() {
            parts.push((String::new(), "This sheet".into(), true));
        }
        if files.is_empty() {
            files.push(path.clone());
        }
        let own_scale = TextBox::line("1".into());
        let themes = themes(crate::engine::kicad_settings().as_deref());
        if !themes.iter().any(|t| t.key == self.print_choice.theme) {
            self.print_choice.theme.clear();
        }
        self.printing = Some(Printing { board, path, files, themes, parts, shown, copper, wide, own_scale, printers: None, busy: false, note: String::new(), scroll: ScrollHandle::new() });
        let ask = cx.background_executor().spawn(async { printers() });
        cx.spawn(async move |this, cx| {
            let found = ask.await;
            let _ = this.update(cx, |this, cx| {
                if this.print_choice.printer.as_ref().is_none_or(|p| !found.contains(p)) {
                    this.print_choice.printer = found.first().cloned();
                }
                if let Some(p) = this.printing.as_mut() {
                    p.printers = Some(found);
                    cx.notify();
                }
            });
        }).detach();
        Ok(())
    }
    pub(super) fn print_key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>, cx: &mut Context<Self>) {
        match key {
            "escape" => return self.print_act(Act::Close, cx),
            "enter" => return self.print_act(if cfg!(windows) { Act::Preview } else { Act::Print }, cx),
            _ => {}
        }
        if self.print_choice.scale == Scale::Own && let Some(p) = self.printing.as_mut().filter(|p| p.board) {
            let _ = p.own_scale.key(key, cmd, shift, typed);
            p.note.clear();
        }
    }
    fn print_act(&mut self, act: Act, cx: &mut Context<Self>) {
        cx.notify();
        let Some(p) = self.printing.as_mut() else { return };
        let c = &mut self.print_choice;
        if !matches!(act, Act::Close) {
            p.note.clear();
        }
        match act {
            Act::Close => {
                self.printing = None;
                self.refocus = true;
            }
            Act::Part(i) => if let Some(p) = p.parts.get_mut(i) { p.2 = !p.2 },
            Act::Pick(pick) => p.pick(pick),
            Act::Printer(i) => c.printer = p.printers.as_ref().and_then(|all| all.get(i)).cloned(),
            Act::Copies(by) => c.copies = c.copies.saturating_add_signed(by).clamp(1, 99),
            Act::Colour(on) => c.colour = on,
            Act::Frame => c.frame[usize::from(p.board)] ^= true,
            Act::Background => c.background = !c.background,
            Act::Theme(i) => if let Some(t) = p.themes.get(i) { c.theme = t.key.clone() },
            Act::Mirror => c.mirror = !c.mirror,
            Act::Drill(n) => c.drill = n,
            Act::OneEach => c.one_each = !c.one_each,
            Act::Edges => c.edges = !c.edges,
            Act::Paper(i) => c.paper = i,
            Act::Turn(t) => c.turn = t,
            Act::Scale(s) => c.scale = s,
            Act::Print | Act::Preview if !p.busy => {
                if let Err(e) = self.print(act == Act::Print, cx) && let Some(p) = self.printing.as_mut() {
                    p.note = e;
                }
            }
            Act::Print | Act::Preview => {}
        }
    }
    fn print(&mut self, to_printer: bool, cx: &mut Context<Self>) -> Result<(), String> {
        let choice = self.print_choice.clone();
        let printer = match (&choice.printer, to_printer) {
            (Some(p), true) => Some(p.clone()),
            (None, true) => return Err("No printer was found. Preview opens the pages in your PDF viewer.".into()),
            _ => None,
        };
        let p = self.printing.as_ref().ok_or("Nothing to print")?;
        let mode = if p.board { EditorMode::Pcb } else { EditorMode::Schematic };
        let (board, path) = (p.board, p.path.clone());
        let files = p.files.clone();
        // A schematic is drawn as it is on screen once any of its sheets has changes.
        let unsaved = if board {
            let doc = &mut self.sheets.get_mut(&mode).ok_or("Nothing is open to print")?.doc;
            if doc.path() != path {
                return Err("Another board was opened. Open Print again.".into());
            }
            if doc.dirty() { vec![(path.clone(), doc.text()?)] } else { vec![] }
        } else {
            let mut all = vec![];
            for s in self.sheets.get_mut(&mode).into_iter().chain(self.parked_schematics.values_mut()) {
                if !s.doc.dirty() {
                    continue;
                }
                let text = s.doc.text()?;
                all.extend(spelled(&files, s.doc.path()).into_iter().map(|n| (n, text.clone())));
            }
            all
        };
        let job = self.printing.as_ref().ok_or("Nothing to print")?.job(&choice, unsaved)?;
        let cli = find_blood_cli().ok_or("blood-kicad-cli is not beside the editor (or set KICAD_BLOOD_CLI)")?;
        // The viewer reads its file later, so the folder of the last preview stays until the next one.
        let dir = tempfile::Builder::new().prefix("kicad-blood-print-").tempdir().map_err(|e| e.to_string())?;
        let title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let args = printer.as_ref().map(|p| send_args(p, &choice, &job, &title));
        if let Some(p) = self.printing.as_mut() {
            p.busy = true;
            p.note = "Drawing the pages…".into();
        }
        let place = dir.path().to_owned();
        let work = cx.background_executor().spawn(async move {
            let pdf = draw(&cli, &job, &path, &place)?;
            let said = args.map(|a| send(&pdf, &a)).transpose()?;
            Ok::<_, String>((pdf, said))
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |this, cx| {
                let note = match done {
                    Ok((_, Some(said))) => format!("Sent to {}{}", printer.unwrap_or_default(), if said.is_empty() { String::new() } else { format!(" ({said})") }),
                    Ok((pdf, None)) => {
                        cx.open_with_system(&pdf);
                        this.print_preview = Some(dir);
                        "Opened in the PDF viewer".into()
                    }
                    Err(e) => e,
                };
                match this.printing.as_mut() {
                    Some(p) => (p.busy, p.note) = (false, note),
                    None => this.message = Some(note),
                }
                cx.notify();
            });
        }).detach();
        Ok(())
    }
}

pub(super) fn render(p: &Printing, c: &Choice, t: &Theme, cx: &mut Context<KicadBloodPane>) -> impl IntoElement + use<> {
    let t = *t;
    let click = |act| cx.listener(move |this, _: &MouseDownEvent, _, cx| this.print_act(act, cx));
    let head = |label: &'static str| div().mt_3().pb_1().text_color(t.accent()).child(label);
    let switch = |id: (&'static str, usize), label: String, on: bool, act| {
        div().id(id).h(px(21.)).flex().flex_shrink_0().items_center().gap_1p5().cursor_pointer().text_color(if on { t.text() } else { t.dim() }).hover(move |s| s.bg(t.hover()))
            .on_mouse_down(MouseButton::Left, click(act))
            .child(div().w(px(13.)).h(px(13.)).flex_shrink_0().flex().items_center().justify_center().border_1().border_color(if on { t.accent() } else { t.dim() })
                .when(on, |d| d.bg(t.accent()).child(icon(Icon::Check).size(px(10.)).text_color(t.on_accent()))))
            .child(div().min_w_0().truncate().child(SharedString::from(label)))
    };
    let choose = |id: (&'static str, usize), label: String, on: bool, act| {
        div().id(id).px_2().py_1().flex_shrink_0().cursor_pointer().whitespace_nowrap()
            .when(on, |d| d.bg(t.accent()).text_color(t.on_accent()))
            .when(!on, |d| d.bg(t.raise()).text_color(t.text()).hover(move |h| h.bg(t.hover())))
            .on_mouse_down(MouseButton::Left, click(act)).child(SharedString::from(label))
    };
    let row = || div().flex().flex_wrap().gap_1().items_center();
    let named = |label: &'static str| div().w(px(74.)).flex_shrink_0().text_color(t.dim()).child(label);

    let mut left = div().w(px(330.)).flex_shrink_0().flex().flex_col();
    if !cfg!(windows) {
        left = left.child(head("Printer")).child(match &p.printers {
            None => div().text_color(t.dim()).child("Looking for printers…"),
            Some(all) if all.is_empty() => div().text_color(t.warn()).child("No printer was found. Preview opens the pages in your PDF viewer."),
            Some(all) => row().children(all.iter().enumerate().map(|(i, name)| choose(("printer", i), name.clone(), c.printer.as_ref() == Some(name), Act::Printer(i)))),
        });
        let step = |id: &'static str, glyph, by| div().id(id).p(px(4.)).bg(t.raise()).cursor_pointer().hover(move |s| s.bg(t.hover())).on_mouse_down(MouseButton::Left, click(Act::Copies(by))).child(icon(glyph).size(px(12.)).text_color(t.text()));
        left = left.child(row().mt_1p5().child(named("Copies")).child(step("print-fewer", Icon::ChevronLeft, -1)).child(div().w(px(26.)).text_center().child(c.copies.to_string())).child(step("print-more", Icon::ChevronRight, 1)));
    }
    left = left.child(head("Output"))
        .child(row().child(choose(("print-colour", 0), "Black and white".into(), !c.colour, Act::Colour(false))).child(choose(("print-colour", 1), "Colour".into(), c.colour, Act::Colour(true))))
        .child(switch(("print-frame", 0), "Print drawing sheet".into(), c.frame[usize::from(p.board)], Act::Frame).mt_1p5());
    if p.board {
        left = left.when(c.colour, |d| d.child(switch(("print-back", 0), "Print background colour".into(), c.background, Act::Background)))
            .child(switch(("print-mirror", 0), "Mirrored".into(), c.mirror, Act::Mirror))
            .child(switch(("print-each", 0), "One page per layer".into(), c.one_each, Act::OneEach))
            .when(c.one_each, |d| d.child(switch(("print-edges", 0), "Board edges on all pages".into(), c.edges, Act::Edges).pl_4()))
            .child(row().mt_1p5().child(named("Drill marks")).children(["None", "Small", "Real size"].into_iter().enumerate().map(|(i, l)| choose(("print-drill", i), l.into(), usize::from(c.drill) == i, Act::Drill(i as u8)))));
    } else if c.colour {
        left = left.child(switch(("print-back", 0), "Print background colour".into(), c.background, Act::Background));
    }
    if c.colour {
        left = left.child(head("Colours")).child(row().children(p.themes.iter().enumerate().map(|(i, theme)| choose(("print-theme", i), theme.name.clone(), c.theme == theme.key, Act::Theme(i)))));
    }
    left = left.child(head("Paper")).child(row().children(PAPERS.iter().enumerate().map(|(i, paper)| choose(("print-paper", i), paper.1.into(), c.paper == i, Act::Paper(i)))));
    if p.board {
        if !c.frame[1] {
            left = left.child(row().mt_1p5().children([("Turned as the board", Turn::Auto), ("Landscape", Turn::Landscape), ("Portrait", Turn::Portrait)].into_iter().enumerate().map(|(i, (l, turn))| choose(("print-turn", i), l.into(), c.turn == turn, Act::Turn(turn)))));
        }
        left = left.child(head("Scale")).child(row().children([("1:1", Scale::Real), ("Fit to page", Scale::Fit), ("Custom", Scale::Own)].into_iter().enumerate().map(|(i, (l, s))| choose(("print-scale", i), l.into(), c.scale == s, Act::Scale(s))))
            .when(c.scale == Scale::Own, |d| {
                let (a, b) = p.own_scale.text.split_at(p.own_scale.caret);
                let marked = !p.own_scale.selected().is_empty();
                d.child(div().w(px(70.)).h(px(22.)).px_2().flex().items_center().border_1().border_color(t.accent()).bg(if marked { t.active() } else { t.bg() })
                    .child(SharedString::from(if marked { p.own_scale.text.clone() } else { format!("{a}│{b}") })))
            }));
    } else {
        left = left.child(div().mt_1p5().text_color(t.dim()).child("Each sheet is made to fit the paper."));
    }
    let list = div().id("print-parts").flex_1().min_h_0().overflow_y_scroll().track_scroll(&p.scroll).border_1().border_color(t.line()).p_1()
        .children(p.parts.iter().enumerate().map(|(i, part)| switch(("print-part", i), part.1.clone(), part.2, Act::Part(i))));
    let picks: &[(&str, Pick)] = if p.board { &[("Shown", Pick::Shown), ("Copper", Pick::Copper), ("All", Pick::All), ("None", Pick::None)] } else { &[("All", Pick::All), ("None", Pick::None)] };
    let right = div().flex_1().min_w_0().min_h_0().flex().flex_col().child(head(if p.board { "Layers" } else { "Sheets" })).child(list)
        .child(row().mt_1p5().children(picks.iter().enumerate().map(|(i, (l, pick))| choose(("print-pick", i), (*l).into(), false, Act::Pick(*pick)))));

    let button = |id: &'static str, glyph, label: &'static str, keys: Option<&'static str>, first: bool, able: bool, act| {
        let fg = if !able { t.faint() } else if first { t.on_accent() } else { t.text() };
        div().id(id).h(px(24.)).px_3().gap_1().flex().flex_shrink_0().items_center().whitespace_nowrap().text_color(fg)
            .bg(if first && able { t.accent() } else { t.raise() })
            .when(able, |d| d.cursor_pointer().on_mouse_down(MouseButton::Left, click(act)))
            .tooltip(tooltip(label, keys, t)).child(icon(glyph).size(px(13.)).text_color(fg)).child(label)
    };
    let name = p.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut foot = div().flex().flex_shrink_0().items_center().gap_2().px_3().py_1p5().bg(t.raise()).border_t_1().border_color(t.line())
        .child(div().id("print-note").flex_1().min_w_0().truncate().text_color(t.dim()).when(!p.note.is_empty(), |d| d.tooltip(tooltip(p.note.clone(), None, t))).child(SharedString::from(p.note.clone())));
    if cfg!(windows) {
        foot = foot.child(button("print-preview", Icon::Print, "Open to print", Some("Enter"), true, !p.busy, Act::Preview));
    } else {
        let able = !p.busy && c.printer.is_some() && p.printers.is_some();
        foot = foot.child(button("print-preview", Icon::View3d, "Preview", None, false, !p.busy, Act::Preview))
            .child(button("print-go", Icon::Print, "Print", Some("Enter"), true, able, Act::Print));
    }
    div().absolute().inset_0().p(px(28.)).flex().items_center().justify_center().occlude().bg(t.overlay_backdrop()).child(
        div().w(px(640.)).max_w_full().h(px(640.)).max_h_full().flex().flex_col().overflow_hidden().bg(t.panel()).border_1().border_color(t.rule()).text_size(px(11.)).text_color(t.text())
            .child(div().flex().flex_shrink_0().items_center().gap_2().px_3().py_1p5().bg(t.raise()).border_b_1().border_color(t.line())
                .child(icon(Icon::Print).size(px(15.)).text_color(t.accent()))
                .child(div().text_size(px(12.)).child("Print"))
                .child(div().flex_1().min_w_0().truncate().text_color(t.dim()).child(SharedString::from(name)))
                .child(div().id("print-close").p(px(3.)).cursor_pointer().hover(move |s| s.bg(t.hover())).tooltip(tooltip("Close", Some("Esc"), t))
                    .on_mouse_down(MouseButton::Left, click(Act::Close)).child(icon(Icon::Close).size(px(13.)).text_color(t.dim()))))
            .child(div().flex_1().min_h_0().flex().gap_4().px_4().pb_3()
                .child(div().id("print-options").min_h_0().overflow_y_scroll().flex_shrink_0().child(left)).child(right))
            .child(foot),
    )
}

#[cfg(test)]
#[path = "print_tests.rs"]
mod tests;
