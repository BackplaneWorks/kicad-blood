//! Project manager: the files of a KiCad project as a tree (schematic hierarchy, board, libraries, outputs),
//! and new projects. Reading happens off the UI thread; opening a file is the embedding pane's business.
use super::sexpr::{self, Sexpr, atom, list, num, quote};
use crate::{
    theme::Theme,
    ui::{Icon, icon, tooltip},
};
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, PathPromptOptions, Render, SharedString, Window, div, prelude::*,
    px, uniform_list,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Schematic,
    Board,
    MultiBoardSchematic,
    MultiBoardAssembly,
    Gerber,
    DrawingSheet,
    LibraryTable,
    SymbolLibrary,
    Footprint,
    /// A folder of footprints or of unpacked symbols; it opens in the tree, not in an editor.
    Library,
    Rules,
    Section,
}

impl FileKind {
    /// Vector icon representing this project tree entry kind.
    pub fn icon(self) -> Option<Icon> {
        match self {
            Self::Schematic => Some(Icon::Schematic),
            Self::Board => Some(Icon::Pcb),
            Self::MultiBoardSchematic => Some(Icon::Hierarchy),
            Self::MultiBoardAssembly => Some(Icon::View3d),
            Self::Gerber => Some(Icon::Plot),
            Self::DrawingSheet => Some(Icon::Sheet),
            Self::LibraryTable => Some(Icon::Folder),
            Self::SymbolLibrary => Some(Icon::SymbolEditor),
            Self::Footprint => Some(Icon::FootprintEditor),
            Self::Library => Some(Icon::Folder),
            Self::Rules => Some(Icon::Rules),
            Self::Section => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: FileKind,
    pub label: String,
    pub note: String,
    pub path: PathBuf,
    pub depth: usize,
    pub missing: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Project {
    pub file: PathBuf,
    pub entries: Vec<Entry>,
}

fn sorted(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut files: Vec<_> = files.filter(|p| p.extension().is_some_and(|e| e == extension)).collect();
    files.sort();
    files
}

fn sorted_gerbers(dir: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut files: Vec<_> = files
        .filter(|p| p.is_file() && super::gerbview::is_gerber_file(p))
        .collect();
    files.sort_by(|a, b| {
        let ja = a.extension().is_some_and(|e| e.eq_ignore_ascii_case("gbrjob"));
        let jb = b.extension().is_some_and(|e| e.eq_ignore_ascii_case("gbrjob"));
        jb.cmp(&ja).then_with(|| a.cmp(b))
    });
    files
}

fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into()
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into()
}

fn read(path: &Path) -> Result<Sexpr, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    sexpr::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The libraries in a project's own `sym-lib-table` or `fp-lib-table`: name and resolved path.
pub fn table(dir: &Path, file: &str) -> Vec<(String, PathBuf)> {
    let Ok(root) = read(&dir.join(file)) else { return vec![] };
    root.all("lib").filter(|l| !l.flag("disabled")).filter_map(|l| {
        let uri = l.get("uri")?.arg(0);
        Some((l.get("name")?.arg(0), super::lib_tables::resolved(&uri, dir, file == "sym-lib-table")?))
    }).collect()
}

impl Project {
    /// Reads a project from its `.kicad_pro`, or from any design file (including `.kicad_mbsch`/`.kicad_mbasm`/Gerbers) or folder holding one.
    pub fn load(path: &Path) -> Result<Self, String> {
        let is_mb = path
            .extension()
            .is_some_and(|e| e == "kicad_mbsch" || e == "kicad_mbasm");
        let is_wks = path.extension().is_some_and(|e| e == "kicad_wks");
        let is_gerb = super::gerbview::is_gerber_file(path);
        let (file, dir) = if path.extension().is_some_and(|e| e == "kicad_pro") {
            let d = path.parent().unwrap_or(Path::new(".")).to_path_buf();
            (path.to_path_buf(), d)
        } else {
            let dir = if path.is_dir() { path } else { path.parent().unwrap_or(Path::new(".")) };
            let twin = dir.join(format!("{}.kicad_pro", stem(path)));
            let mut found = if twin.is_file() { vec![twin] } else { sorted(dir, "kicad_pro") };
            match found.len() {
                1 => {
                    let f = found.remove(0);
                    let d = f.parent().unwrap_or(Path::new(".")).to_path_buf();
                    (f, d)
                }
                0 => {
                    if (is_mb || is_wks || is_gerb) && path.is_file() {
                        (path.to_path_buf(), dir.to_path_buf())
                    } else {
                        let mb: Vec<_> = sorted(dir, "kicad_mbsch")
                            .into_iter()
                            .chain(sorted(dir, "kicad_mbasm"))
                            .collect();
                        if mb.len() == 1 {
                            (mb[0].clone(), dir.to_path_buf())
                        } else if mb.len() > 1 {
                            let f = mb
                                .iter()
                                .find(|p| p.extension().is_some_and(|e| e == "kicad_mbsch"))
                                .cloned()
                                .unwrap_or_else(|| mb[0].clone());
                            (f, dir.to_path_buf())
                        } else {
                            let has_gerbs = !sorted_gerbers(dir).is_empty()
                                || !sorted_gerbers(&dir.join("mfg/gerbers")).is_empty()
                                || !sorted_gerbers(&dir.join("gerbers")).is_empty();
                            if has_gerbs {
                                (dir.to_path_buf(), dir.to_path_buf())
                            } else {
                                return Err(format!("{} holds no KiCad project", dir.display()));
                            }
                        }
                    }
                }
                n => return Err(format!("{} holds {n} projects, open one of them", dir.display())),
            }
        };
        if !file.exists() {
            return Err(format!("{} does not exist", file.display()));
        }
        let standalone_mb = file
            .extension()
            .is_some_and(|e| e == "kicad_mbsch" || e == "kicad_mbasm");
        let standalone_gerb = file.is_dir() || super::gerbview::is_gerber_file(&file);
        let standalone = standalone_mb || standalone_gerb;
        let mut entries = Vec::new();
        let section = |entries: &mut Vec<Entry>, label: &str| {
            entries.push(Entry {
                kind: FileKind::Section,
                label: label.into(),
                note: String::new(),
                path: PathBuf::new(),
                depth: 0,
                missing: false,
            })
        };
        let entry = |kind, label: String, note: String, path: PathBuf, depth| Entry {
            kind,
            label,
            note,
            missing: !path.exists(),
            path,
            depth,
        };

        let mbsch_files = sorted(&dir, "kicad_mbsch");
        let mbasm_files = sorted(&dir, "kicad_mbasm");
        if !mbsch_files.is_empty() || !mbasm_files.is_empty() {
            section(&mut entries, "Multi-Board");
            for p in &mbsch_files {
                entries.push(entry(FileKind::MultiBoardSchematic, stem(p), file_name(p), p.clone(), 1));
                if let Ok(mb) = super::multiboard::load_schematic(p) {
                    for m in &mb.modules {
                        let title = if m.title.is_empty() { m.id.as_str() } else { m.title.as_str() };
                        if !m.schematic.is_empty() {
                            let child = super::multiboard::resolve_rel(&mb.base, &m.schematic);
                            entries.push(entry(
                                FileKind::Schematic,
                                format!("{title} (Schematic)"),
                                file_name(&child),
                                child,
                                2,
                            ));
                        }
                        if !m.pcb.is_empty() {
                            let child = super::multiboard::resolve_rel(&mb.base, &m.pcb);
                            entries.push(entry(
                                FileKind::Board,
                                format!("{title} (PCB)"),
                                file_name(&child),
                                child,
                                2,
                            ));
                        }
                    }
                }
            }
            for p in &mbasm_files {
                entries.push(entry(FileKind::MultiBoardAssembly, stem(p), file_name(p), p.clone(), 1));
            }
        }

        let mut seen = BTreeSet::new();
        if !standalone {
            section(&mut entries, "Schematic");
            let root = file.with_extension("kicad_sch");
            entries.push(entry(FileKind::Schematic, stem(&root), file_name(&root), root.clone(), 1));
            seen.insert(root.clone());
            sheets(&root, 2, &mut vec![root.clone()], &mut seen, &mut entries);

            section(&mut entries, "Boards");
            let main = file.with_extension("kicad_pcb");
            entries.push(entry(FileKind::Board, stem(&main), file_name(&main), main.clone(), 1));
            for p in sorted(&dir, "kicad_pcb").into_iter().filter(|p| *p != main) {
                entries.push(entry(FileKind::Board, stem(&p), file_name(&p), p, 1));
            }
            for p in sorted(&dir, "kicad_dru") {
                entries.push(entry(FileKind::Rules, "Design rules".into(), file_name(&p), p, 1));
            }
        } else {
            let local_pcbs = sorted(&dir, "kicad_pcb");
            if !local_pcbs.is_empty() {
                section(&mut entries, "Boards");
                for p in local_pcbs {
                    entries.push(entry(FileKind::Board, stem(&p), file_name(&p), p, 1));
                }
            }
        }

        // Schematics nothing refers to are easy to edit by mistake, so they are named as such.
        let loose: Vec<_> = sorted(&dir, "kicad_sch").into_iter().filter(|p| !seen.contains(p)).collect();
        if !loose.is_empty() {
            section(&mut entries, "Not in this schematic");
            entries.extend(loose.into_iter().map(|p| entry(FileKind::Schematic, stem(&p), file_name(&p), p, 1)));
        }

        let wks_files = sorted(&dir, "kicad_wks");
        if !wks_files.is_empty() {
            section(&mut entries, "Drawing sheets");
            for p in wks_files {
                entries.push(entry(FileKind::DrawingSheet, stem(&p), file_name(&p), p, 1));
            }
        }

        let mut gerbers: Vec<(PathBuf, String)> = Vec::new();
        for (sub, prefix) in [(dir.clone(), ""), (dir.join("mfg/gerbers"), "mfg/gerbers/"), (dir.join("gerbers"), "gerbers/")] {
            for p in sorted_gerbers(&sub) {
                let note = format!("{prefix}{}", file_name(&p));
                gerbers.push((p, note));
            }
        }
        if !gerbers.is_empty() {
            section(&mut entries, "Gerbers");
            for (p, note) in gerbers {
                entries.push(entry(FileKind::Gerber, stem(&p), note, p, 1));
            }
        }

        section(&mut entries, "Manage libraries");
        for (file, label) in [("sym-lib-table", "Manage Symbol Libraries…"), ("fp-lib-table", "Manage Footprint Libraries…")] {
            entries.push(Entry { kind: FileKind::LibraryTable, label: label.into(), note: file.into(), missing: false, path: dir.join(file), depth: 1 });
        }
        for (label, tables, extension, folder) in [
            ("Symbol libraries", "sym-lib-table", "kicad_sym", "kicad_symdir"),
            ("Footprint libraries", "fp-lib-table", "", "pretty"),
        ] {
            let mut libs = table(&dir, tables);
            let disabled: BTreeSet<_> = read(&dir.join(tables)).ok().into_iter().flat_map(|root| {
                root.all("lib").filter(|l| l.flag("disabled")).filter_map(|l|
                    super::lib_tables::resolved(&l.get("uri")?.arg(0), &dir, tables == "sym-lib-table")).collect::<Vec<_>>()
            }).collect();
            for p in sorted(&dir, extension).into_iter().chain(sorted(&dir, folder)) {
                if !disabled.contains(&p) && !libs.iter().any(|(_, known)| *known == p) {
                    libs.push((stem(&p), p));
                }
            }
            if !libs.is_empty() {
                section(&mut entries, label);
            }
            for (name, p) in libs {
                let kind = if p.extension().is_some_and(|e| e == "kicad_sym") { FileKind::SymbolLibrary } else { FileKind::Library };
                entries.push(entry(kind, name, file_name(&p), p, 1));
            }
        }
        Ok(Self { file, entries })
    }

    /// Directory containing this project (or `self.file` itself when opened as a standalone folder).
    pub fn directory(&self) -> &Path {
        if self.file.is_dir() {
            &self.file
        } else {
            self.file.parent().unwrap_or(Path::new("."))
        }
    }

    pub fn name(&self) -> String {
        if self.file.is_dir() {
            file_name(&self.file)
        } else {
            stem(&self.file)
        }
    }

    /// The files in a library folder, one per part.
    fn inside(lib: &Entry) -> Vec<Entry> {
        let (extension, kind) = if lib.path.extension().is_some_and(|e| e == "pretty") {
            ("kicad_mod", FileKind::Footprint)
        } else {
            ("kicad_sym", FileKind::SymbolLibrary)
        };
        let one = |p: PathBuf| Entry {
            kind,
            label: stem(&p),
            note: String::new(),
            path: p,
            depth: lib.depth + 1,
            missing: false,
        };
        sorted(&lib.path, extension).into_iter().map(one).collect()
    }

    /// Makes `folder/<name>/` or uses `folder` when it already carries the name; never overwrites a file.
    pub fn create(folder: &Path) -> Result<PathBuf, String> {
        let name = folder.file_name().and_then(|n| n.to_str()).filter(|n| !n.starts_with('.')).ok_or("Give the new project a folder name")?;
        let at = |ext: &str| folder.join(format!("{name}.{ext}"));
        let files = [
            ("kicad_sch", blank_schematic().to_file()),
            ("kicad_pcb", blank_board().to_file()),
            // Last, so that a project file only ever appears beside a complete project.
            ("kicad_pro", format!("{{\n  \"meta\": {{\n    \"filename\": \"{name}.kicad_pro\",\n    \"version\": 3\n  }}\n}}\n")),
        ];
        if let Some((ext, _)) = files.iter().find(|(ext, _)| at(ext).exists()) {
            return Err(format!("{} already exists", at(ext).display()));
        }
        std::fs::create_dir_all(folder).map_err(|e| format!("Cannot make {}: {e}", folder.display()))?;
        for (ext, text) in files {
            let path = at(ext);
            let write = || {
                use std::io::Write;
                std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?.write_all(text.as_bytes())
            };
            write().map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
        }
        Ok(at("kicad_pro"))
    }
}

/// Adds the sheets inside `file`. `trail` is the chain of files above, so a sheet that contains itself ends.
fn sheets(file: &Path, depth: usize, trail: &mut Vec<PathBuf>, seen: &mut BTreeSet<PathBuf>, out: &mut Vec<Entry>) {
    let Ok(root) = read(file) else { return };
    let dir = file.parent().unwrap_or(Path::new("."));
    // In page order, as KiCad lists them; the file keeps the order they were drawn in.
    let page = |s: &Sexpr| {
        let n = s.at(&["instances", "project", "path", "page"]).and_then(|p| p.arg(0).parse().ok());
        n.unwrap_or(u32::MAX)
    };
    let mut inside: Vec<&Sexpr> = root.all("sheet").collect();
    inside.sort_by_key(|s| page(s));
    for sheet in inside {
        // KiCad 6 wrote "Sheet name" and "Sheet file" with a space.
        let prop = |a: &str, b: &str| {
            sheet.all("property").find(|p| [a, b].contains(&p.arg(0).as_str())).map(|p| p.arg(1)).unwrap_or_default()
        };
        let path = dir.join(prop("Sheetfile", "Sheet file"));
        let looped = trail.contains(&path);
        out.push(Entry {
            kind: FileKind::Schematic,
            label: prop("Sheetname", "Sheet name"),
            note: if looped { "contains itself".into() } else { file_name(&path) },
            missing: !path.is_file(),
            path: path.clone(),
            depth,
        });
        seen.insert(path.clone());
        if !looped && depth < 32 {
            trail.push(path.clone());
            sheets(&path, depth + 1, trail, seen, out);
            trail.pop();
        }
    }
}

fn header(kind: &str, version: f64) -> Vec<Sexpr> {
    let tail = [list("version", [num(version)]), list("generator", [quote("kicad_blood")]), list("generator_version", [quote("10.0")])];
    std::iter::once(atom(kind)).chain(tail).collect()
}

/// A new empty sheet in a file that is not there yet.
pub(super) fn make_schematic(file: &Path) -> Result<(), String> {
    use std::io::Write;
    let made = std::fs::File::options().write(true).create_new(true).open(file);
    let text = blank_schematic().to_file();
    made.and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("{}: {e}", file.display()))
}

fn blank_schematic() -> Sexpr {
    let mut v = header("kicad_sch", 20260306.);
    let page = list("sheet_instances", [list("path", [quote("/"), list("page", [quote("1")])])]);
    v.extend([list("uuid", [super::library::uuid()]), list("paper", [quote("A4")]), list("lib_symbols", []), page]);
    v.push(list("embedded_fonts", [atom("no")]));
    Sexpr::List(v)
}

fn blank_board() -> Sexpr {
    const LAYERS: &[(u32, &str, &str, &str)] = &[
        (0, "F.Cu", "signal", ""),
        (2, "B.Cu", "signal", ""),
        (9, "F.Adhes", "user", "F.Adhesive"),
        (11, "B.Adhes", "user", "B.Adhesive"),
        (13, "F.Paste", "user", ""),
        (15, "B.Paste", "user", ""),
        (5, "F.SilkS", "user", "F.Silkscreen"),
        (7, "B.SilkS", "user", "B.Silkscreen"),
        (1, "F.Mask", "user", ""),
        (3, "B.Mask", "user", ""),
        (17, "Dwgs.User", "user", "User.Drawings"),
        (19, "Cmts.User", "user", "User.Comments"),
        (21, "Eco1.User", "user", "User.Eco1"),
        (23, "Eco2.User", "user", "User.Eco2"),
        (25, "Edge.Cuts", "user", ""),
        (27, "Margin", "user", ""),
        (31, "F.CrtYd", "user", "F.Courtyard"),
        (29, "B.CrtYd", "user", "B.Courtyard"),
        (35, "F.Fab", "user", ""),
        (33, "B.Fab", "user", ""),
    ];
    let layers = LAYERS.iter().map(|(id, name, kind, shown)| {
        let shown = (!shown.is_empty()).then(|| quote(shown));
        Sexpr::List([num(*id as f64), quote(name), atom(kind)].into_iter().chain(shown).collect())
    });
    let mut v = header("kicad_pcb", 20260206.);
    v.extend([
        list("general", [list("thickness", [num(1.6)]), list("legacy_teardrops", [atom("no")])]),
        list("paper", [quote("A4")]),
        list("layers", layers),
        list("setup", [list("pad_to_mask_clearance", [num(0.)])]),
        list("embedded_fonts", [atom("no")]),
    ]);
    Sexpr::List(v)
}

/// Sent when the person opens a file; the pane picks the editor by extension.
pub struct Open(pub PathBuf);
/// The project is wanted as a copy for an older KiCad.
pub struct ExportOlder;
/// There is no file dialog, so a path is typed on this page.
pub struct Typing;

#[derive(Clone, Copy, PartialEq)]
enum New {
    /// Nothing new: a file that is there already, to be opened.
    Open,
    /// A project, by its folder.
    Project,
    /// A multi-board schematic, by its file. The view writes it when it is first saved.
    System,
}

pub struct ProjectManager {
    project: Option<Project>,
    open_libs: BTreeSet<PathBuf>,
    rows: Vec<Entry>,
    selected: usize,
    /// The path being typed for something new.
    naming: Option<(New, String)>,
    message: Option<String>,
    /// The system's file dialog is up.
    asking: bool,
    /// Only the newest load may land.
    load: u64,
    /// The load that landed last.
    landed: u64,
    /// When the project's folder (or its Gerber subfolders) last got or lost a file, as listed.
    changed: Option<FolderStamp>,
    focus: FocusHandle,
    theme: Theme,
    ime_marked_utf16: usize,
}

impl EventEmitter<Open> for ProjectManager {}
impl EventEmitter<ExportOlder> for ProjectManager {}
impl EventEmitter<Typing> for ProjectManager {}

impl Focusable for ProjectManager {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ProjectManager {
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }
    pub fn new(cx: &mut Context<Self>) -> Self {
        // Files are made by the views beside this one, by agents and by other programs.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                if this.update(cx, |this, cx| this.look_at_folder(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            project: None,
            open_libs: BTreeSet::new(),
            rows: vec![],
            selected: 0,
            naming: None,
            message: None,
            asking: false,
            load: 0,
            landed: 0,
            changed: None,
            focus: cx.focus_handle(),
            theme: Theme::default(),
            ime_marked_utf16: 0,
        }
    }

    pub fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    /// Lists the files again when the folder got or lost one. A load under way is left alone.
    fn look_at_folder(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_ref().filter(|_| self.load == self.landed) else { return };
        let (file, now) = (p.file.clone(), folder_stamp(&p.file));
        if now.is_some() && now != self.changed {
            // Also when the reading fails, so that it is not tried again every second.
            self.changed = now;
            self.load(file, cx);
        }
    }

    /// Reads the project on a background thread; call again to refresh after files change.
    pub fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.load += 1;
        let load = self.load;
        let work = cx.background_executor().spawn(async move {
            // The time of before the reading, so that a file made during it is seen as a change.
            let time = folder_stamp(&path);
            (Project::load(&path), time)
        });
        cx.spawn(async move |this, cx| {
            let (result, time) = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.load != load {
                    return;
                }
                this.landed = load;
                match result {
                    Ok(p) => {
                        this.changed = time;
                        let chosen = this.rows.get(this.selected).map(|r| r.path.clone());
                        this.project = Some(p);
                        this.message = None;
                        this.list();
                        // The row stays with its file when others come or go above it.
                        // A board of two systems is listed twice; the nearest is meant.
                        let near = |c: PathBuf| (0..this.rows.len()).filter(|i| this.rows[*i].kind != FileKind::Section && this.rows[*i].path == c).min_by_key(|i| i.abs_diff(this.selected));
                        if let Some(i) = chosen.and_then(near) {
                            this.selected = i;
                        }
                    }
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn list(&mut self) {
        self.rows.clear();
        for e in self.project.iter().flat_map(|p| &p.entries) {
            self.rows.push(e.clone());
            if e.kind == FileKind::Library && self.open_libs.contains(&e.path) {
                self.rows.extend(Project::inside(e));
            }
        }
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
    }

    fn activate(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(i).cloned() else { return };
        self.message = None;
        match row.kind {
            FileKind::Section => {}
            _ if row.missing => self.message = Some(format!("{} does not exist", row.path.display())),
            FileKind::Library => {
                if !self.open_libs.remove(&row.path) {
                    self.open_libs.insert(row.path);
                }
                self.list();
            }
            FileKind::Rules => self.message = Some(format!("Design rules are a text file: {}", row.path.display())),
            _ => cx.emit(Open(row.path)),
        }
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let mut i = self.selected as isize + by;
        while self.rows.get(i as usize).is_some_and(|r| r.kind == FileKind::Section) {
            i += by;
        }
        if i >= 0 && (i as usize) < self.rows.len() {
            self.selected = i as usize;
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let ctrl = k.modifiers.secondary();
        if let Some((what, text)) = &mut self.naming {
            match k.key.as_str() {
                "escape" => self.naming = None,
                "backspace" => drop(text.pop()),
                "enter" => {
                    let (what, text) = (*what, text.clone());
                    self.named(what, &text, cx);
                }
                "v" if ctrl => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        // A whole path takes the place of what was there.
                        if Path::new(&plain_path(&t)).is_absolute() {
                            text.clear();
                        }
                        text.push_str(t.trim());
                    }
                }
                _ if !ctrl => text.push_str(k.key_char.as_deref().unwrap_or("")),
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match k.key.as_str() {
            "up" => self.step(-1, cx),
            "down" => self.step(1, cx),
            "enter" => self.activate(self.selected, cx),
            "n" if ctrl => self.start_naming(cx),
            "o" if ctrl => self.ask_file(cx),
            "f5" => {
                if let Some(p) = &self.project {
                    self.load(p.file.clone(), cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn name_system(&mut self, cx: &mut Context<Self>) {
        let dir = here(self.project.as_ref());
        let name = (1..).map(|n| if n == 1 { "system.kicad_mbsch".to_owned() } else { format!("system{n}.kicad_mbsch") });
        let free = name.map(|n| dir.join(n)).find(|p| p.symlink_metadata().is_err()).unwrap_or_default();
        self.ask_name(New::System, free, cx);
    }

    fn start_naming(&mut self, cx: &mut Context<Self>) {
        let base = new_project_base(self.project.as_ref());
        let name = (1..).map(|n| if n == 1 { "project".to_owned() } else { format!("project{n}") });
        let free = name.map(|n| base.join(n)).find(|p| p.symlink_metadata().is_err()).unwrap_or_default();
        self.ask_name(New::Project, free, cx);
    }

    /// Asks for a file that is there already.
    pub(super) fn ask_file(&mut self, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let options = PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Open".into()) };
        let answer = cx.prompt_for_paths(options);
        // Typing starts in the folder of the project.
        let typed = format!("{}{}", here(self.project.as_ref()).display(), std::path::MAIN_SEPARATOR);
        self.await_choice(New::Open, typed, async move { chosen(answer.await) }, cx);
    }

    /// Asks for the place of something new. `free` is the name proposed.
    fn ask_name(&mut self, what: New, free: PathBuf, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let answer = cx.prompt_for_new_path(free.parent().unwrap_or(Path::new("/")), free.file_name().and_then(|n| n.to_str()));
        let typed = free.to_string_lossy().into_owned();
        self.await_choice(what, typed, async move { chosen(answer.await.map(|r| r.map(|p| p.map(|p| vec![p])))) }, cx);
    }

    /// Waits for the system's dialog. Without one the path is typed in, starting from `typed`.
    fn await_choice(&mut self, what: New, typed: String, answer: impl Future<Output = Result<Option<PathBuf>, String>> + 'static, cx: &mut Context<Self>) {
        (self.asking, self.naming, self.message) = (true, None, None);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = false;
                match answer {
                    Ok(Some(path)) if what == New::Open => cx.emit(Open(path)),
                    Ok(Some(path)) => this.named(what, &path.to_string_lossy(), cx),
                    Ok(None) => {}
                    Err(e) => {
                        (this.naming, this.message) = (Some((what, typed)), Some(e));
                        cx.emit(Typing);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens or makes what was chosen or typed. A path that is refused stays to be corrected.
    fn named(&mut self, what: New, text: &str, cx: &mut Context<Self>) {
        let here = here(self.project.as_ref());
        let done = match what {
            New::Open => existing_file(text, &here).map(|f| cx.emit(Open(f))),
            New::System => super::multiboard_view::new_file(text, &here).map(|f| cx.emit(Open(f))),
            New::Project => new_project_folder(text).and_then(|f| Project::create(&f)).map(|f| self.load(f, cx)),
        };
        (self.naming, self.message) = match done {
            Ok(()) => (None, None),
            Err(e) => (Some((what, text.to_owned())), Some(e)),
        };
    }
}

/// The file chosen in the system's dialog, none when it was cancelled.
pub(crate) fn chosen<E>(answer: Result<anyhow::Result<Option<Vec<PathBuf>>>, E>) -> Result<Option<PathBuf>, String> {
    match answer {
        Ok(Ok(paths)) => Ok(paths.and_then(|p| p.into_iter().next())),
        _ => Err("This system offers no file dialog. Type the path instead".into()),
    }
}

/// The file a person names to open it.
fn existing_file(text: &str, folder: &Path) -> Result<PathBuf, String> {
    let file = folder.join(plain_path(text));
    if file.is_file() || file.extension().is_some_and(|e| e == "pretty") && file.is_dir() {
        Ok(file)
    } else if file.is_dir() {
        Err(format!("{} is a folder. Name a file in it", file.display()))
    } else {
        Err(format!("There is no file {}", file.display()))
    }
}

/// The folder of a new project. Its name may be given with the ending of the project file.
fn new_project_folder(text: &str) -> Result<PathBuf, String> {
    let folder = PathBuf::from(plain_path(text));
    if !folder.is_absolute() {
        return Err("Give the full path of the new project's folder".into());
    }
    Ok(if folder.extension().is_some_and(|e| e == "kicad_pro") { folder.with_extension("") } else { folder })
}

fn new_project_base(project: Option<&Project>) -> PathBuf {
    project
        .and_then(|p| p.directory().parent())
        .map(Path::to_path_buf)
        .or_else(user_home_dir)
        .unwrap_or_default()
}

type FolderStamp = [Option<std::time::SystemTime>; 5];

fn folder_stamp(file: &Path) -> Option<FolderStamp> {
    let dir = if file.is_dir() { file } else { file.parent()? };
    let mtime = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
    let root = mtime(dir)?;
    Some([
        Some(root),
        mtime(&dir.join("mfg/gerbers")),
        mtime(&dir.join("gerbers")),
        mtime(&dir.join("sym-lib-table")),
        mtime(&dir.join("fp-lib-table")),
    ])
}

/// Where a new file of the project goes.
fn here(project: Option<&Project>) -> PathBuf {
    project.map(|p| p.directory().to_path_buf()).or_else(user_home_dir).unwrap_or_default()
}

pub(crate) fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
        .or_else(std::env::home_dir)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_uri_path(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Normalize a path typed or pasted by a person (quotes, `file://` URIs, and `~/`).
pub(crate) fn plain_path(text: &str) -> String {
    plain_path_with(text, user_home_dir().as_deref())
}

fn plain_path_with(text: &str, home: Option<&Path>) -> String {
    let text = text.trim().trim_matches(['"', '\'']);
    if text.len() >= 7 && text.is_char_boundary(7) && text[..7].eq_ignore_ascii_case("file://") {
        let rest = &text[7..];
        let Some((authority, tail)) = rest.split_once('/') else {
            return text.to_owned();
        };
        let tail = tail.split_once('#').map_or(tail, |(p, _)| p);
        let decoded = percent_decode_uri_path(tail);
        if authority.is_empty() || authority.eq_ignore_ascii_case("localhost") {
            let b = decoded.as_bytes();
            if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                return decoded;
            }
            return format!("/{decoded}");
        }
        let ab = authority.as_bytes();
        if ab.len() == 2 && ab[0].is_ascii_alphabetic() && ab[1] == b':' {
            return format!("{authority}/{decoded}");
        }
        return format!("//{authority}/{decoded}");
    }
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        if let Some(home) = home {
            return home.join(rest).display().to_string();
        }
    }
    text.to_owned()
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn plain_path_handles_windows_file_uris_and_tilde() {
        let home = Path::new("/home/user");
        assert_eq!(
            plain_path_with("file:///C:/Users/dev/logo.svg", Some(home)),
            "C:/Users/dev/logo.svg"
        );
        assert_eq!(
            plain_path_with("file:///C:/My%20Board+v1.dxf", Some(home)),
            "C:/My Board+v1.dxf"
        );
        assert_eq!(
            plain_path_with("file:///C:/a%2520b.dxf", Some(home)),
            "C:/a%20b.dxf"
        );
        assert_eq!(
            plain_path_with("file://localhost/D:/drawings/a.dxf", Some(home)),
            "D:/drawings/a.dxf"
        );
        assert_eq!(
            plain_path_with("file://LOCALHOST/D:/drawings/a.dxf", Some(home)),
            "D:/drawings/a.dxf"
        );
        assert_eq!(
            plain_path_with("file://server/share/a.svg", Some(home)),
            "//server/share/a.svg"
        );
        assert_eq!(
            plain_path_with("file://localhost2/share/a.svg", Some(home)),
            "//localhost2/share/a.svg"
        );
        assert_eq!(
            plain_path_with("\"file:///home/user/logo.svg\"", Some(home)),
            "/home/user/logo.svg"
        );
        assert_eq!(
            plain_path_with("~/drawings/a.dxf", Some(home)),
            // With a backslash on Windows.
            home.join("drawings/a.dxf").display().to_string()
        );
        assert_eq!(
            plain_path_with("FILE:///C:/logo.svg#layer1", Some(home)),
            "C:/logo.svg"
        );
        assert_eq!(
            plain_path_with("file:///C:/rev%231.svg", Some(home)),
            "C:/rev#1.svg"
        );
        // Ordinary paths keep literal %20 and + untouched.
        assert_eq!(
            plain_path_with("/home/user/My%20Board+v1.dxf", Some(home)),
            "/home/user/My%20Board+v1.dxf"
        );
    }
}

impl gpui::EntityInputHandler for ProjectManager {
    fn text_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        self.naming
            .as_ref()
            .map(|_| gpui::UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        (self.naming.is_some() && self.ime_marked_utf16 > 0).then_some(0..self.ime_marked_utf16)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.ime_marked_utf16 > 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_utf16 = 0;
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if !clean.is_empty()
            && let Some((_, buf)) = &mut self.naming
        {
            buf.push_str(&clean);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        new_text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_utf16 = if self.naming.is_some() {
            new_text.encode_utf16().count()
        } else {
            0
        };
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        Some(gpui::Bounds::new(element_bounds.origin, gpui::size(px(1.), px(18.))))
    }

    fn character_index_for_point(
        &mut self,
        _: gpui::Point<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for ProjectManager {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let button = |id: &'static str, glyph: Icon, label: &'static str, tip: &'static str, key: Option<&'static str>| {
            div()
                .id(id)
                .px_2()
                .py(px(3.))
                .flex()
                .items_center()
                .gap(px(5.))
                .flex_shrink_0()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(t.raise())
                .border_1()
                .border_color(t.line())
                .text_size(px(11.))
                .text_color(t.text())
                .hover(move |s| s.bg(t.hover()))
                .tooltip(tooltip(tip, key, t))
                .child(icon(glyph).size(px(13.)).text_color(t.accent()))
                .child(label)
        };
        let title = self.project.as_ref().map_or("No project is open".into(), |p| p.name());
        let place = self.project.as_ref().map(|p| p.directory().display().to_string());
        let has_project = self.project.is_some();
        let list = uniform_list(
            "files",
            self.rows.len(),
            cx.processor(|this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                let t = &this.theme;
                range
                    .map(|i| {
                        let r = &this.rows[i];
                        let row = div().id(i).w_full().h(px(24.)).px_3().flex().items_center().gap_2().whitespace_nowrap();
                        if r.kind == FileKind::Section {
                            return row
                                .text_size(px(10.))
                                .text_color(t.faint())
                                .child(SharedString::from(r.label.to_uppercase()));
                        }
                        let chevron = match (r.kind, this.open_libs.contains(&r.path)) {
                            (FileKind::Library, true) => Some(Icon::ChevronDown),
                            (FileKind::Library, false) => Some(Icon::ChevronRight),
                            _ => None,
                        };
                        let kind_color = if r.missing {
                            t.warn()
                        } else if i == this.selected {
                            t.accent()
                        } else {
                            t.dim()
                        };
                        let note = if r.missing { format!("{} is missing", r.note) } else { r.note.clone() };
                        row.pl(px(12. + 16. * r.depth as f32))
                            .cursor_pointer()
                            .when(i == this.selected, |d| d.bg(t.active()))
                            .hover(|s| s.bg(t.hover()))
                            .child(
                                div()
                                    .w(px(12.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .when_some(chevron, |d, ic| d.child(icon(ic).size(px(11.)).text_color(t.dim()))),
                            )
                            .when_some(r.kind.icon(), |d, ic| {
                                d.child(icon(ic).size(px(14.)).text_color(kind_color))
                            })
                            .child(SharedString::from(r.label.clone()))
                            .when(r.missing, |d| d.child(icon(Icon::Warning).size(px(12.)).text_color(t.warn())))
                            .child(div().text_color(if r.missing { t.warn() } else { t.faint() }).child(note))
                            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                                this.focus.focus(window);
                                this.selected = i;
                                let folder = this.rows.get(i).is_some_and(|r| r.kind == FileKind::Library);
                                if folder || e.click_count() > 1 {
                                    this.activate(i, cx);
                                }
                                cx.notify();
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1();
        let ime_focus = self.focus.clone();
        let ime_entity = cx.entity();
        let ime_hook = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                window.handle_input(
                    &ime_focus,
                    gpui::ElementInputHandler::new(bounds, ime_entity.clone()),
                    cx,
                );
            },
        )
        .absolute()
        .size_full();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(t.bg())
            .text_color(t.text())
            .text_size(px(12.))
            .track_focus(&self.focus)
            .child(ime_hook)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .bg(t.panel())
                    .border_b_1()
                    .border_color(t.line())
                    .child(icon(Icon::Project).size(px(15.)).text_color(t.accent()))
                    .child(title)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(t.faint())
                            .children(place),
                    )
                    .when(has_project, |d| {
                        d.child(
                            button("refresh-project", Icon::Refresh, "Refresh", "Refresh Project Tree", Some("F5"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.focus.focus(window);
                                    if let Some(p) = &this.project {
                                        this.load(p.file.clone(), cx);
                                    }
                                })),
                        )
                    })
                    .when(has_project, |d| {
                        d.child(
                            button("export-older", Icon::Export, "For older KiCad", "Export a Copy for an Older KiCad Version", None)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(ExportOlder))),
                        )
                    })
                    .child(
                        button("open-file", Icon::Folder, "Open", "Open a Project, Schematic, Board or Library", Some("Ctrl+O"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.focus.focus(window);
                                this.ask_file(cx);
                            })),
                    )
                    .child(
                        button("new-system", Icon::Hierarchy, "New multi-board", "Create a Schematic that Joins Several Boards", None)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.focus.focus(window);
                                this.name_system(cx);
                            })),
                    )
                    .child(
                        button("new-project", Icon::New, "New project", "Create New KiCad Project", Some("Ctrl+N"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.focus.focus(window);
                                this.start_naming(cx);
                            })),
                    ),
            )
            .when_some(self.naming.clone(), |d, (what, text)| {
                d.child(
                    div()
                        .px_3()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .bg(t.raise())
                        .border_b_1()
                        .border_color(t.line())
                        .child(icon(Icon::Folder).size(px(13.)).text_color(t.accent()))
                        .child(div().text_color(t.dim()).child(match what {
                            New::Open => "File to open",
                            New::System => "New multi-board schematic",
                            New::Project => "New project folder",
                        }))
                        .child(format!("{text}|")),
                )
            })
            .child(list)
            .when_some(self.message.clone(), |d, m| {
                d.child(
                    div()
                        .px_3()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .bg(t.raise())
                        .border_t_1()
                        .border_color(t.line())
                        .text_color(t.warn())
                        .child(icon(Icon::Warning).size(px(13.)).text_color(t.warn()))
                        .child(m),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui exports a `test` macro of its own.
    use core::prelude::v1::test;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kb-project-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_path_from_the_dialog_or_typed_is_taken_or_refused_with_the_reason() {
        let d = dir("choose");
        std::fs::create_dir_all(d.join("My.pretty")).unwrap();
        std::fs::write(d.join("a.kicad_pcb"), "").unwrap();
        assert_eq!(existing_file("a.kicad_pcb", &d), Ok(d.join("a.kicad_pcb")));
        assert_eq!(existing_file(&d.join("My.pretty").to_string_lossy(), Path::new("/")), Ok(d.join("My.pretty")));
        assert!(existing_file(&d.to_string_lossy(), &d).unwrap_err().contains("is a folder"));
        assert!(existing_file("b.kicad_pcb", &d).unwrap_err().contains("There is no file"));
        assert_eq!(new_project_folder(&d.join("amp.kicad_pro").to_string_lossy()), Ok(d.join("amp")));
        assert_eq!(new_project_folder(&d.join("amp-1.2").to_string_lossy()), Ok(d.join("amp-1.2")));
        assert!(new_project_folder("amp").is_err());
        let cancelled: Result<_, ()> = Ok(Ok(None));
        assert_eq!(chosen(cancelled), Ok(None));
        assert_eq!(chosen::<()>(Ok(Ok(Some(vec![d.clone()])))), Ok(Some(d.clone())));
        assert!(chosen(Err(())).is_err());
        assert!(chosen::<()>(Ok(Err(anyhow::anyhow!("no portal")))).unwrap_err().contains("Type the path"));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_new_project_loads_and_is_never_overwritten() {
        let d = dir("new").join("amp");
        let file = Project::create(&d).unwrap();
        let p = Project::load(&d).unwrap();
        assert_eq!((p.file.clone(), p.name()), (file, "amp".into()));
        assert!(p.entries.iter().all(|e| !e.missing || e.kind == FileKind::Section));
        assert!(Project::create(&d).unwrap_err().contains("already exists"));
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_tree_follows_sheets_ends_at_loops_and_names_strays() {
        let d = dir("tree");
        std::fs::create_dir_all(&d).unwrap();
        let sheet = |n: &str, f: &str| format!(r#"(sheet (property "Sheetname" "{n}") (property "Sheetfile" "{f}"))"#);
        let write = |f: &str, body: String| std::fs::write(d.join(f), format!("(kicad_sch {body})")).unwrap();
        std::fs::write(d.join("a.kicad_pro"), "{}").unwrap();
        write("a.kicad_sch", sheet("Left", "ch.kicad_sch") + &sheet("Right", "ch.kicad_sch") + &sheet("Gone", "x.kicad_sch"));
        write("ch.kicad_sch", sheet("Again", "a.kicad_sch"));
        write("old.kicad_sch", String::new());
        let p = Project::load(&d.join("a.kicad_sch")).unwrap();
        let got: Vec<_> = p.entries.iter().filter(|e| e.kind == FileKind::Schematic).map(|e| (e.label.as_str(), e.depth, e.missing)).collect();
        assert_eq!(
            got,
            [("a", 1, false), ("Left", 2, false), ("Again", 3, false), ("Right", 2, false), ("Again", 3, false), ("Gone", 2, true), ("old", 1, false)]
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn multiboard_project_lists_mbsch_mbasm_and_child_boards() {
        let d = dir("multiboard");
        std::fs::create_dir_all(d.join("child")).unwrap();
        std::fs::write(d.join("child/main.kicad_sch"), "(kicad_sch)").unwrap();
        std::fs::write(d.join("child/main.kicad_pcb"), "(kicad_pcb)").unwrap();
        std::fs::write(
            d.join("sys.kicad_mbsch"),
            r#"(kicad_mbsch
  (version 20261208)
  (title "Sys")
  (module "m1"
    (title "Main")
    (schematic "child/main.kicad_sch")
    (pcb "child/main.kicad_pcb")
  )
)"#,
        )
        .unwrap();
        std::fs::write(
            d.join("sys.kicad_mbasm"),
            r#"(kicad_mbasm (version 20261208) (name "Asm"))"#,
        )
        .unwrap();

        let p = Project::load(&d.join("sys.kicad_mbsch")).unwrap();
        assert_eq!(p.name(), "sys");
        assert!(p.entries.iter().any(|e| e.kind == FileKind::MultiBoardSchematic && e.label == "sys"));
        assert!(p.entries.iter().any(|e| e.kind == FileKind::MultiBoardAssembly && e.label == "sys"));
        assert!(p.entries.iter().any(|e| e.kind == FileKind::Schematic && e.depth == 2 && !e.missing));
        assert!(p.entries.iter().any(|e| e.kind == FileKind::Board && e.depth == 2 && !e.missing));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn project_manager_discovers_gerbers_in_project_and_standalone_folder() {
        let d = dir("gerbers");
        std::fs::create_dir_all(d.join("mfg/gerbers")).unwrap();
        std::fs::write(d.join("amp.kicad_pro"), "{}").unwrap();
        std::fs::write(d.join("mfg/gerbers/amp.gbrjob"), "{}").unwrap();
        std::fs::write(d.join("mfg/gerbers/amp-F_Cu.gbr"), "M02*\n").unwrap();
        let p = Project::load(&d.join("amp.kicad_pro")).unwrap();
        let gerbs: Vec<_> = p
            .entries
            .iter()
            .filter(|e| e.kind == FileKind::Gerber)
            .map(|e| e.note.as_str())
            .collect();
        assert_eq!(gerbs, ["mfg/gerbers/amp.gbrjob", "mfg/gerbers/amp-F_Cu.gbr"]);

        let s = dir("gerbers-only");
        std::fs::create_dir_all(&s).unwrap();
        std::fs::write(s.join("top.gbr"), "M02*\n").unwrap();
        std::fs::write(s.join("holes.drl"), "M30\n").unwrap();
        let sp = Project::load(&s.join("top.gbr")).unwrap();
        assert_eq!(
            sp.entries.iter().filter(|e| e.kind == FileKind::Gerber).count(),
            2
        );

        // Standalone directory with Gerbers only in mfg/gerbers/ and gerbers/ keeps root dir for F5 reload.
        let sub = dir("gerbers-sub.rev2");
        std::fs::create_dir_all(sub.join("mfg/gerbers")).unwrap();
        std::fs::create_dir_all(sub.join("gerbers")).unwrap();
        std::fs::create_dir_all(sub.join("x")).unwrap();
        std::fs::write(sub.join("mfg/gerbers/top.gbr"), "M02*\n").unwrap();
        std::fs::write(sub.join("gerbers/holes.drl"), "M30\n").unwrap();
        let sub_p = Project::load(&sub).unwrap();
        assert_eq!(sub_p.file, sub);
        assert_eq!(sub_p.directory(), sub.as_path());
        assert_eq!(sub_p.name(), file_name(&sub));
        assert!(sub_p.name().ends_with(".rev2"), "dotted folder name should not be stripped");
        assert_eq!(new_project_base(Some(&sub_p)), sub.parent().unwrap().to_path_buf());
        assert_eq!(here(Some(&sub_p)), sub);
        // Folder stamp agrees across load(&sub) and look_at_folder(&sub_p.file) even when sub/x exists,
        // and records mfg/gerbers and gerbers mtimes independently.
        let stamp_before = folder_stamp(&sub).unwrap();
        assert_eq!(stamp_before, folder_stamp(&sub_p.file).unwrap());
        assert!(stamp_before[1].is_some() && stamp_before[2].is_some());
        let sub_gerbs: Vec<_> = sub_p
            .entries
            .iter()
            .filter(|e| e.kind == FileKind::Gerber)
            .map(|e| e.note.as_str())
            .collect();
        assert_eq!(sub_gerbs, ["mfg/gerbers/top.gbr", "gerbers/holes.drl"]);
        let reloaded = Project::load(&sub_p.file).unwrap();
        assert_eq!(reloaded.entries.len(), sub_p.entries.len());

        std::fs::remove_dir_all(&d).unwrap();
        std::fs::remove_dir_all(&s).unwrap();
        std::fs::remove_dir_all(&sub).unwrap();
    }

    #[test]
    fn project_manager_discovers_drawing_sheets() {
        let d = dir("wks");
        std::fs::create_dir_all(&d).unwrap();
        let wks = d.join("frame.kicad_wks");
        std::fs::write(&wks, "(kicad_wks (version 20220228))\n").unwrap();
        let p = Project::load(&wks).unwrap();
        assert_eq!(p.name(), "frame");
        assert!(p.entries.iter().any(|e| e.kind == FileKind::DrawingSheet && e.label == "frame"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
