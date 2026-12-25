//! A copy for people with an older KiCad: which version and where to, then what would change in it,
//! then the copy. `blood-kicad-cli ... downgrade` compares and writes; it reads the saved files.
use super::{board_setup::{Clip, TextBox}, multiboard::find_blood_cli, multiboard_view::typed};
use crate::{theme::Theme, ui::icons::{Icon, icon, icon_button}};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, PathPromptOptions, Render, Rgba,
    SharedString, Stateful, Window, div, prelude::*, px,
};
use std::{path::{Path, PathBuf}, process::Command, rc::Rc};

/// The versions there is a copy for, newest first.
const TARGETS: [&str; 2] = ["10.0", "9.0"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Project,
    Board,
    Schematic,
    Symbols,
    Footprints,
}
impl What {
    pub fn of(path: &Path) -> Option<Self> {
        Some(match path.extension()?.to_str()? {
            "kicad_pro" => Self::Project,
            "kicad_pcb" => Self::Board,
            "kicad_sch" => Self::Schematic,
            "kicad_sym" => Self::Symbols,
            "pretty" => Self::Footprints,
            _ => return None,
        })
    }
    // 10.0 retains variants. Flattening only applies to a 9.0 design copy.
    fn flattens(self, target: usize) -> bool {
        TARGETS[target] == "9.0" && matches!(self, Self::Board | Self::Schematic | Self::Project)
    }
    fn command(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Board => "pcb",
            Self::Schematic => "sch",
            Self::Symbols => "sym",
            Self::Footprints => "fp",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Board => "board",
            Self::Schematic => "schematic",
            Self::Symbols => "symbol library",
            Self::Footprints => "footprint library",
        }
    }
    /// Where the copy goes inside the chosen folder. A project and a schematic are several files.
    fn place(self, path: &Path, folder: &Path) -> PathBuf {
        let name = if matches!(self, Self::Project | Self::Schematic) { path.file_stem() } else { path.file_name() };
        folder.join(name.unwrap_or_default())
    }
}

/// One line of the report: approximate, drop or block, what, and what becomes of it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Change {
    fate: &'static str,
    what: String,
    note: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
struct Report {
    changes: Vec<Change>,
    /// As it was written, to keep.
    text: String,
}
impl Report {
    /// `None` for a text that is no report.
    fn read(text: &str) -> Option<Self> {
        let (mut fate, mut changes) = (None, vec![]);
        if !text.starts_with("KiCad Compatibility Report") {
            return None;
        }
        for line in text.lines() {
            let deep = line.len() - line.trim_start().len();
            let line = line.trim();
            match deep {
                0 if !line.is_empty() => {
                    fate = match line.rsplit_once(": ").map(|l| l.0) {
                        Some("Approximate") => Some("Approximate"),
                        Some("Drop") => Some("Drop"),
                        Some("Cannot export") => Some("Cannot export"),
                        _ => None,
                    }
                }
                2 => if let Some(fate) = fate {
                    changes.push(Change { fate, what: line.strip_suffix(" (1)").unwrap_or(line).to_owned(), note: String::new() });
                },
                4.. => if let (Some(_), Some(last)) = (fate, changes.last_mut()) {
                    last.note = line.to_owned();
                },
                _ => {}
            }
        }
        // The report says that the export is off, whatever it lists.
        if text.contains("Export is blocked") && !changes.iter().any(|c| c.fate == "Cannot export") {
            changes.push(Change { fate: "Cannot export", what: "Unsupported features".into(), note: String::new() });
        }
        Some(Self { changes, text: text.to_owned() })
    }
    fn blocked(&self) -> bool {
        self.changes.iter().any(|c| c.fate == "Cannot export")
    }
}

/// What is asked for.
#[derive(Clone, Debug, PartialEq)]
struct Pass {
    what: What,
    path: PathBuf,
    target: usize,
    drop: bool,
    variant: String,
    to: PathBuf,
}
impl Pass {
    fn args(&self, report: &Path, write: bool) -> Vec<std::ffi::OsString> {
        let mut args: Vec<std::ffi::OsString> = vec![self.what.command().into(), "downgrade".into(), self.path.clone().into(), "--target".into(), TARGETS[self.target].into()];
        if self.what.flattens(self.target) && !self.variant.is_empty() {
            args.extend(["--variant".into(), self.variant.clone().into()]);
        }
        if self.drop {
            args.push("--drop-approximations".into());
        }
        if write {
            args.extend(["--force".into(), "-o".into(), self.to.clone().into()]);
        } else {
            args.extend(["--dry-run".into(), "--report".into(), report.into()]);
        }
        args
    }
    /// Nothing that is there already is written into.
    fn free(&self) -> Result<(), String> {
        let empty = || std::fs::read_dir(&self.to).is_ok_and(|mut d| d.next().is_none());
        match (self.to.symlink_metadata().is_ok(), self.what) {
            (false, _) => Ok(()),
            // KiCad writes a project into an empty folder too.
            (true, What::Project) if empty() => Ok(()),
            _ => Err(format!("{} is there already. Choose a folder without it", self.to.display())),
        }
    }
    fn run(&self, cli: &Path, args: Vec<std::ffi::OsString>) -> Result<(), String> {
        let mut run = Command::new(cli);
        run.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            run.creation_flags(0x0800_0000);
        }
        let out = run.output().map_err(|e| format!("Cannot run {}: {e}", cli.display()))?;
        if out.status.success() {
            return Ok(());
        }
        let said = [out.stderr, out.stdout].map(|b| String::from_utf8_lossy(&b).trim().to_owned());
        let why = said.iter().flat_map(|s| s.lines()).find(|l| !l.trim().is_empty() && !l.starts_with("  ["));
        Err(why.map_or_else(|| format!("The export ended with {}", out.status), |l| l.trim_start_matches("error: ").to_owned()))
    }
    fn compare(&self, cli: &Path) -> Result<Report, String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let file = dir.path().join("report.txt");
        self.run(cli, self.args(&file, false))?;
        let text = std::fs::read_to_string(&file).map_err(|e| format!("Cannot read the report: {e}"))?;
        Report::read(&text).ok_or_else(|| "The report cannot be read".into())
    }
    /// Writes the copy, unless what would change is no longer what was agreed to: then that comes back.
    fn write(&self, cli: &Path, agreed: &Report) -> Result<Option<Report>, String> {
        self.free()?;
        let now = self.compare(cli)?;
        if now.blocked() || now != *agreed {
            return Ok(Some(now));
        }
        if let Some(folder) = self.to.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("Cannot make {}: {e}", folder.display()))?;
        }
        self.run(cli, self.args(Path::new(""), true)).map(|_| None)
    }
}

enum Step {
    Choose,
    Look(Pass, Report),
    Done(PathBuf),
}

pub struct Close;
type Unsaved = Rc<dyn Fn(&mut App) -> Vec<PathBuf>>;
type SaveAll = Rc<dyn Fn(&mut App) -> Result<(), String>>;

pub struct OlderVersion {
    what: What,
    path: PathBuf,
    target: usize,
    drop: bool,
    variants: Vec<String>,
    variant: TextBox,
    editing_variant: bool,
    folder: TextBox,
    picked_folder: Option<PathBuf>,
    step: Step,
    /// Counts what is being worked out, so that an answer for an earlier question is let go.
    turn: usize,
    busy: bool,
    message: Option<(bool, String)>,
    left: Vec<PathBuf>,
    unsaved: Unsaved,
    save: SaveAll,
    theme: Theme,
    focus: FocusHandle,
    ime_marked_utf16: usize,
}
impl EventEmitter<Close> for OlderVersion {}
impl Focusable for OlderVersion {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The folder of a person's documents. A copy inside the project would be a project in a project.
fn documents() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
    let inner = home.join("Documents");
    if inner.is_dir() { inner } else { home }
}
/// What was typed as a folder: `~` and variables stand for what they do elsewhere.
fn folder(text: &str, picked: Option<&Path>, project: &Path, var: impl Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    // The chooser returns a literal path. Only interpret variables in typed input.
    if let Some(p) = picked.filter(|p| p.is_absolute() && p.to_string_lossy() == text) {
        return Ok(p.to_owned());
    }
    let (mut out, mut rest) = (String::new(), text.trim());
    if rest.is_empty() {
        return Err("Choose a folder for the copy".into());
    }
    if let Some(inner) = rest.strip_prefix('~').filter(|r| r.is_empty() || r.starts_with(['/', '\\'])) {
        out = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok_or("There is no home folder")?;
        rest = inner;
    }
    while let Some((before, name, after)) = rest.split_once("${").and_then(|(b, r)| r.split_once('}').map(|(n, a)| (b, n, a))) {
        out.push_str(before);
        out.push_str(&if name == "KIPRJMOD" { project.to_string_lossy().into_owned() } else { var(name).ok_or_else(|| format!("${{{name}}} is not set"))? });
        rest = after;
    }
    out.push_str(rest);
    let path = PathBuf::from(out);
    if path.is_absolute() { Ok(path) } else { Err("Give the whole path of the folder".into()) }
}

// The project registry supplies suggestions. A standalone file can also
// contain variant overrides, so allow a name validated by the CLI.
fn variants(what: What, path: &Path) -> Vec<String> {
    if matches!(what, What::Symbols | What::Footprints) {
        return vec![];
    }
    let Some(project) = std::fs::read(path.with_extension("kicad_pro")).ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok()) else { return vec![] };
    project["schematic"]["variants"].as_array().into_iter().flatten()
        .filter_map(|v| v["name"].as_str()).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

impl OlderVersion {
    /// `unsaved` and `save` are about all that is open, wherever.
    pub fn new(what: What, path: PathBuf, theme: Theme, unsaved: Unsaved, save: SaveAll, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            variants: variants(what, &path), variant: TextBox::default(), editing_variant: false,
            what, path, target: 0, drop: false, picked_folder: None, folder: TextBox::line(documents().to_string_lossy().into_owned()), step: Step::Choose, turn: 0, busy: false, message: None,
            left: vec![], unsaved, save, theme, focus: cx.focus_handle(), ime_marked_utf16: 0,
        };
        let (f, folder) = (this.unsaved.clone(), this.reads());
        // The one that opens this may still be busy with itself.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.left = f(cx).into_iter().filter(|p| p.starts_with(&folder)).collect();
                cx.notify();
            });
        })
        .detach();
        this.message = find_blood_cli().is_none().then(|| (true, "blood-kicad-cli is not beside the editor (or set KICAD_BLOOD_CLI)".into()));
        this
    }
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }
    /// The files it is made of are here. A schematic may have sheets anywhere below, a board has its project.
    fn reads(&self) -> PathBuf {
        if matches!(self.what, What::Symbols | What::Footprints) { self.path.clone() } else { self.path.parent().unwrap_or(Path::new("")).to_owned() }
    }
    fn save_first(&mut self, cx: &mut Context<Self>) {
        let (f, unsaved, folder) = (self.save.clone(), self.unsaved.clone(), self.reads());
        let done = f(cx);
        self.variants = variants(self.what, &self.path);
        self.left = unsaved(cx).into_iter().filter(|p| p.starts_with(&folder)).collect();
        self.message = done.err().map(|e| (true, e));
        self.step = Step::Choose;
        cx.notify();
    }
    fn pass(&self) -> Result<Pass, String> {
        let folder = folder(&self.folder.text, self.picked_folder.as_deref(), self.path.parent().unwrap_or(Path::new("")), |v| std::env::var(v).ok())?;
        let pass = Pass { what: self.what, path: self.path.clone(), target: self.target, variant: self.variant.text.clone(), drop: self.drop, to: self.what.place(&self.path, &folder) };
        pass.free()?;
        Ok(pass)
    }
    /// Continue, then Export.
    fn go(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        cx.notify();
        let ready = find_blood_cli().ok_or("blood-kicad-cli is not beside the editor (or set KICAD_BLOOD_CLI)".to_owned());
        let (cli, pass, agreed) = match (&self.step, ready.and_then(|c| Ok((c, self.pass()?)))) {
            (Step::Done(_), _) => return cx.emit(Close),
            (_, Err(e)) => return self.message = Some((true, e)),
            (Step::Look(_, r), _) if r.blocked() => return,
            (Step::Look(p, r), Ok((cli, _))) => (cli, p.clone(), Some(r.clone())),
            (Step::Choose, Ok((cli, pass))) => (cli, pass, None),
        };
        self.message = None;
        self.busy = true;
        self.turn += 1;
        let (turn, asked) = (self.turn, pass.clone());
        let work = cx.background_executor().spawn(async move {
            match agreed {
                Some(r) => asked.write(&cli, &r).map(|changed| (changed.is_none(), changed)),
                None => {
                    let r = asked.compare(&cli)?;
                    // Nothing changes, so there is nothing to agree to.
                    if !r.changes.is_empty() { return Ok((false, Some(r))) }
                    asked.write(&cli, &r).map(|changed| (changed.is_none(), changed))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.turn != turn {
                    return;
                }
                this.busy = false;
                match found {
                    Err(e) => this.message = Some((true, e)),
                    Ok((true, _)) => this.step = Step::Done(pass.to),
                    Ok((_, r)) => {
                        if matches!(this.step, Step::Look(..)) {
                            this.message = Some((true, "The files changed meanwhile. Look at the list again".into()));
                        }
                        this.step = Step::Look(pass, r.unwrap_or_default());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn back(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        self.busy = false;
        self.message = None;
        self.step = Step::Choose;
        cx.notify();
    }
    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose folder".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(Ok(Some(paths))) => if let Some(p) = paths.first() {
                        this.folder = TextBox::line(p.to_string_lossy().into_owned());
                        this.picked_folder = Some(p.clone());
                        this.editing_variant = false;
                        this.message = None;
                    },
                    Ok(Ok(None)) => {}
                    _ => this.message = Some((true, "No file chooser is available. Type the folder".into())),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn save_report(&mut self, cx: &mut Context<Self>) {
        let Step::Look(pass, report) = &self.step else { return };
        let (text, folder) = (report.text.clone(), pass.to.parent().unwrap_or(Path::new("")).to_owned());
        let answer = cx.prompt_for_new_path(&folder, Some("compatibility-report.txt"));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.message = match answer {
                    Ok(Ok(Some(p))) => Some(match write_report(&p, &text) {
                        Ok(()) => (false, format!("Report saved to {}", p.display())),
                        Err(e) => (true, e),
                    }),
                    Ok(Ok(None)) => return,
                    _ => Some((true, "No file chooser is available".into())),
                };
                cx.notify();
            });
        })
        .detach();
    }
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        cx.notify();
        let k = &e.keystroke;
        let cmd = k.modifiers.secondary();
        let field = if self.editing_variant { &mut self.variant } else { &mut self.folder };
        match k.key.as_str() {
            "tab" if matches!(self.step, Step::Choose) && self.what.flattens(self.target) && !self.busy => self.editing_variant ^= true,
            "escape" if matches!(self.step, Step::Look(..)) => self.back(cx),
            "escape" => cx.emit(Close),
            "enter" => self.go(cx),
            key if matches!(self.step, Step::Choose) && !self.busy => {
                match field.key(key, cmd, k.modifiers.shift, k.key_char.as_deref().filter(|_| !cmd)) {
                    Some(Clip::Copy(t)) => cx.write_to_clipboard(ClipboardItem::new_string(t)),
                    Some(Clip::Paste) => if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) { field.insert(&t) },
                    None => {}
                }
                if !self.editing_variant && self.picked_folder.as_ref().is_some_and(|p| p.to_string_lossy() != field.text) {
                    self.picked_folder = None;
                }
            }
            _ => {}
        }
    }

    fn button(&self, id: &'static str, glyph: Icon, label: &'static str, first: bool, able: bool) -> Stateful<Div> {
        let t = self.theme;
        let ink = if !able { t.faint() } else if first { t.on_accent() } else { t.text() };
        div().id(id).h(px(26.)).px_2().gap_1().flex().flex_none().items_center().whitespace_nowrap().border_1().text_color(ink)
            .border_color(if first && able { t.accent() } else { t.line() })
            .bg(if first && able { t.accent() } else { t.raise() })
            .when(able, |d| d.cursor_pointer().when(!first, |d| d.hover(move |s| s.bg(t.hover()))))
            .child(icon(glyph).size(px(13.)).text_color(ink))
            .child(label)
    }
    fn line(&self, label: &'static str, value: impl IntoElement) -> Div {
        div().flex().flex_none().items_center().gap_2().min_h(px(26.)).child(div().w(px(80.)).flex_none().text_color(self.theme.dim()).child(label)).child(value)
    }
    fn render_choice(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let to = folder(&self.folder.text, self.picked_folder.as_deref(), self.path.parent().unwrap_or(Path::new("")), |v| std::env::var(v).ok()).map(|f| self.what.place(&self.path, &f));
        let names: Vec<String> = self.left.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect();
        div().p_3().gap_2().flex().flex_col()
            .child(self.line("Copy of", div().min_w_0().truncate().child(self.path.display().to_string())))
            .child(self.line("Version", div().flex().gap_1().children(TARGETS.iter().enumerate().map(|(i, v)| {
                let on = self.target == i;
                div().id(("older-target", i)).px_2().py_1().cursor_pointer().whitespace_nowrap().border_1().border_color(if on { t.accent() } else { t.line() })
                    .bg(if on { t.active() } else { t.bg() })
                    .child(format!("KiCad {v}"))
                    .on_click(cx.listener(move |this, _, _, cx| { if !this.busy { this.target = i; this.editing_variant = false; this.message = None; cx.notify() } }))
            }))))
            .when(self.what.flattens(self.target), |d| d
                .child(self.line("Variant", div().flex_1().min_w_0().flex().gap_2()
                    .child(div().id("older-variant").flex_1().min_w_0().h(px(26.)).px_2().flex().items_center().bg(t.bg())
                        .border_1().border_color(if self.editing_variant { t.accent() } else { t.line() }).cursor_text()
                        .when_else(self.editing_variant, |d| d.child(typed(&self.variant, &t)), |d| d.child(
                            div().truncate().child(if self.variant.text.is_empty() { "Base design".to_owned() } else { self.variant.text.clone() })))
                        .on_click(cx.listener(|this, _, _, cx| { this.editing_variant = true; cx.notify() })))
                    .child(self.button("older-base", Icon::Close, "Base design", false, !self.busy)
                        .on_click(cx.listener(|this, _, _, cx| if !this.busy { this.variant = TextBox::default(); this.editing_variant = false; cx.notify() })))))
                .when(!self.variants.is_empty(), |d| d.child(self.line("", div().id("older-variants").flex_1().min_w_0()
                    .max_h(px(80.)).overflow_y_scroll().flex().flex_wrap().gap_1()
                    .children(self.variants.iter().enumerate().map(|(i, name)| {
                        let name = name.clone();
                        div().id(("older-name", i)).px_2().py_1().cursor_pointer().border_1().border_color(t.line())
                            .bg(if name == self.variant.text { t.active() } else { t.bg() }).child(name.clone())
                            .on_click(cx.listener(move |this, _, _, cx| if !this.busy {
                                this.variant = TextBox::line(name.clone());
                                this.editing_variant = false;
                                this.message = None;
                                cx.notify()
                            }))
                    }))))))
            .child(self.line("Folder", div().flex_1().min_w_0().flex().gap_2()
                .child(div().flex_1().min_w_0().h(px(26.)).px_2().flex().items_center().bg(t.bg()).border_1().border_color(if self.editing_variant { t.line() } else { t.accent() }).cursor_text()
                    .id("older-folder").when_else(self.editing_variant, |d| d.child(div().truncate().child(self.folder.text.clone())), |d| d.child(typed(&self.folder, &t)))
                    .on_click(cx.listener(|this, _, _, cx| { this.editing_variant = false; cx.notify() })))
                .child(self.button("older-browse", Icon::Folder, "Browse", false, true).on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))))))
            .child(self.line("", div().min_w_0().truncate().text_color(t.dim()).child(to.map_or_else(|e| e, |p| format!("Written as {}", p.display())))))
            .child(self.line("", div().id("older-drop").flex().items_center().gap_2().cursor_pointer()
                .child(div().size(px(14.)).flex_none().flex().items_center().justify_center().border_1().border_color(if self.drop { t.accent() } else { t.rule() })
                    .when(self.drop, |d| d.child(icon(Icon::Check).size(px(12.)).text_color(t.accent()))))
                .child("Drop features instead of approximating them")
                .on_click(cx.listener(|this, _, _, cx| { this.drop ^= true; cx.notify() }))))
            .when(!names.is_empty(), |d| d.child(
                div().mt_1().p_2().gap_2().flex().items_center().border_1().border_color(t.warn())
                    .child(icon(Icon::Warning).flex_none().text_color(t.warn()))
                    .child(div().flex_1().min_w_0().child(format!("Not saved: {}. The copy is made of the saved files.", names.join(", "))))
                    .child(self.button("older-save", Icon::Save, "Save them", false, true).on_click(cx.listener(|this, _, _, cx| this.save_first(cx)))),
            ))
    }
    fn render_report(&self, pass: &Pass, r: &Report) -> Div {
        let t = self.theme;
        let version = TARGETS[pass.target];
        let mut head = if r.blocked() { format!("This {} uses features that KiCad {version} cannot represent.", self.what.name()) } else { format!("The copy for KiCad {version} will differ in this:") };
        if pass.what.flattens(pass.target) && !pass.variant.is_empty() {
            head = format!("{} — {head}", pass.variant);
        }
        let ink = |fate: &str| -> Rgba { match fate { "Approximate" => t.warn(), _ => t.danger() } };
        let row = |a: AnyElement, b: AnyElement, c: AnyElement| div().flex().gap_2().px_2().py_1()
            .child(div().w(px(90.)).flex_none().child(a)).child(div().w(px(200.)).flex_none().child(b)).child(div().flex_1().min_w_0().child(c));
        div().p_3().gap_2().flex().flex_col().flex_1().min_h_0().child(head).child(
            div().id("older-list").flex_1().min_h_0().overflow_y_scroll().border_1().border_color(t.line())
                .child(row("Action".into_any_element(), "Feature".into_any_element(), "Detail".into_any_element()).bg(t.raise()).text_color(t.dim()))
                .children(r.changes.iter().map(|c| row(
                    div().text_color(ink(c.fate)).child(c.fate).into_any_element(),
                    div().font_weight(FontWeight::BOLD).child(c.what.clone()).into_any_element(),
                    c.note.clone().into_any_element(),
                ).border_t_1().border_color(t.line()))),
        )
    }
}

impl gpui::EntityInputHandler for OlderVersion {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if !matches!(self.step, Step::Choose) || self.busy {
            return None;
        }
        let field = if self.editing_variant { &self.variant } else { &self.folder };
        let (text, adj) = field.text_for_utf16_range(range_utf16);
        *adjusted_range = Some(adj);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        if !matches!(self.step, Step::Choose) || self.busy {
            return None;
        }
        let field = if self.editing_variant { &self.variant } else { &self.folder };
        Some(field.utf16_selection())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        (matches!(self.step, Step::Choose) && !self.busy && self.ime_marked_utf16 > 0)
            .then_some(0..self.ime_marked_utf16)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.ime_marked_utf16 > 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_mark = self.ime_marked_utf16 > 0;
        self.ime_marked_utf16 = 0;
        if !matches!(self.step, Step::Choose) || self.busy {
            if had_mark {
                cx.notify();
            }
            return;
        }
        if !apply_ime_commit(
            if self.editing_variant { &mut self.variant } else { &mut self.folder },
            range_utf16,
            text,
        ) {
            if had_mark {
                cx.notify();
            }
            return;
        }
        let field = if self.editing_variant { &self.variant } else { &self.folder };
        if !self.editing_variant
            && self.picked_folder.as_ref().is_some_and(|p| p.to_string_lossy() != field.text)
        {
            self.picked_folder = None;
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        new_text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_utf16 = if matches!(self.step, Step::Choose) && !self.busy {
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

impl Render for OlderVersion {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let (body, next, able) = match &self.step {
            Step::Choose => (self.render_choice(cx), ("Continue", Icon::Check), true),
            Step::Look(pass, r) => (self.render_report(pass, r), ("Export", Icon::Export), !r.blocked()),
            Step::Done(to) => (div().p_3().gap_2().flex().items_center().child(icon(Icon::Check).flex_none().text_color(t.accent()))
                .child(div().min_w_0().child(format!("Exported to {}", to.display()))), ("Close", Icon::Close), true),
        };
        let looking = matches!(self.step, Step::Look(..));
        let message = self.message.clone().map(|(wrong, text)| {
            div().flex_none().px_3().py_1().flex().items_center().gap_2().border_t_1().border_color(t.line())
                .child(icon(if wrong { Icon::Warning } else { Icon::Info }).flex_none().text_color(if wrong { t.danger() } else { t.info() }))
                .child(div().min_w_0().child(text))
        });
        let foot = div().h(px(44.)).flex_none().px_2().gap_2().flex().items_center().border_t_1().border_color(t.line())
            .when(looking, |d| d.child(self.button("older-report", Icon::Save, "Save report", false, true).on_click(cx.listener(|this, _, _, cx| this.save_report(cx)))))
            .child(div().flex_1().text_color(t.dim()).child(if self.busy { "Working…" } else { "" }))
            .when(looking, |d| d.child(self.button("older-back", Icon::ChevronLeft, "Back", false, true).on_click(cx.listener(|this, _, _, cx| this.back(cx)))))
            .child(self.button("older-go", next.1, next.0, true, able && !self.busy).on_click(cx.listener(|this, _, _, cx| this.go(cx))));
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
        div().absolute().inset_0().p(px(24.)).flex().items_center().justify_center().occlude().bg(t.overlay_backdrop())
            .track_focus(&self.focus)
            .child(ime_hook)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, window, cx| { this.focus.focus(window); cx.stop_propagation() }))
            .child(
                div().w(px(620.)).max_w_full().max_h_full().when(looking, |d| d.h(px(520.))).flex().flex_col().overflow_hidden().bg(t.panel()).border_1().border_color(t.rule())
                    .text_size(px(11.)).text_color(t.text())
                    .child(div().h(px(34.)).flex_none().pl_3().pr_1().gap_2().flex().items_center().border_b_1().border_color(t.line())
                        .child(icon(Icon::Export).text_color(t.accent()))
                        .child(div().flex_1().text_size(px(13.)).font_weight(FontWeight::BOLD).child(SharedString::from(format!("Export {} for older KiCad", self.what.name()))))
                        .child(icon_button("older-close", Icon::Close, "Close", "Esc", false, &t).on_click(cx.listener(|_, _, _, cx| cx.emit(Close)))))
                    .child(body)
                    .children(message)
                    .child(foot),
            )
    }
}

/// Only ever makes a new file: the chooser also offers the designs in the folder.
fn write_report(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let shown = path.display();
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{shown} already exists. Choose another name for the report"),
        _ => format!("Cannot write {shown}: {e}"),
    })?;
    file.write_all(text.as_bytes()).map_err(|e| format!("Cannot write {shown}: {e}"))
}

fn apply_ime_commit(
    field: &mut TextBox,
    range_utf16: Option<std::ops::Range<usize>>,
    raw: &str,
) -> bool {
    let clean: String = raw.chars().filter(|c| !c.is_control()).collect();
    if (!raw.is_empty() && clean.is_empty()) || (clean.is_empty() && range_utf16.is_none()) {
        return false;
    }
    field.replace_utf16_range(range_utf16, &clean);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const REPORT: &str = "KiCad Compatibility Report\nTarget: KiCad 9.0\n\nCompatibility preview. This report describes planned changes.\nExport requires approval for the changes below.\n\nCounts cover reported items only.\n\nKeep: 1\n  Kept (1)\n    As it is.\n\nApproximate: 3\n  Hatched shape fills (3)\n    Converted to a solid fill.\n\nDrop: 1\n  Pin-to-pad maps (1)\n    Removed.\n\nCannot export: 0\n\nNot exported (not this project's): 0\n";

    #[test]
    fn a_report_is_read_line_by_line() {
        let r = Report::read(REPORT).unwrap();
        let change = |fate, what: &str, note: &str| Change { fate, what: what.into(), note: note.into() };
        assert_eq!(r.changes, [change("Approximate", "Hatched shape fills (3)", "Converted to a solid fill."), change("Drop", "Pin-to-pad maps", "Removed.")]);
        assert!(!r.blocked());
        assert!(Report::read(&REPORT.replace("Cannot export: 0", "Cannot export: 1\n  Too new (1)")).unwrap().blocked());
        assert!(Report::read(&REPORT.replace("Export requires approval for the changes below.", "Export is blocked by unsupported features.")).unwrap().blocked());
        assert_eq!(Report::read("error"), None);
    }

    #[test]
    fn a_folder_may_be_written_with_variables() {
        let var = |v: &str| (v == "HOME" || v == "USERPROFILE" || v == "OUT").then(|| if cfg!(windows) { "C:\\out".to_owned() } else { "/out".to_owned() });
        let base = var("OUT").unwrap();
        let get = |t: &str| folder(t, None, Path::new(&base), var);
        assert_eq!(get("~/a").unwrap(), PathBuf::from(format!("{base}/a")));
        assert_eq!(get("${OUT}/a").unwrap(), get("${KIPRJMOD}/a").unwrap());
        assert!(get("").is_err() && get("a/b").is_err() && get("${NOPE}/a").is_err() && get("~other/a").is_err());
    }

    #[test]
    fn browsed_folder_names_are_literal_until_edited() {
        let dir = tempfile::tempdir().unwrap();
        let picked = dir.path().join("0-${NOT_SET} ");
        let get = |text: &str| folder(text, Some(&picked), dir.path(), |_| None);
        assert_eq!(get(&picked.to_string_lossy()).unwrap(), picked);
        assert_eq!(get("${KIPRJMOD}/copy").unwrap(), dir.path().join("copy"));
        assert!(get("${NOT_SET}/copy").is_err());
    }

    #[test]
    fn a_copy_never_goes_over_anything() {
        let dir = tempfile::tempdir().unwrap();
        let pass = |name: &str| {
            let path = PathBuf::from(name);
            let what = What::of(&path).unwrap();
            Pass { what, to: what.place(&path, dir.path()), path, target: 1, variant: String::new(), drop: true }
        };
        let (project, sheet, board) = (pass("a.kicad_pro"), pass("a.kicad_sch"), pass("a.kicad_pcb"));
        assert_eq!((&project.to, &sheet.to, &board.to), (&dir.path().join("a"), &dir.path().join("a"), &dir.path().join("a.kicad_pcb")));
        assert!(project.free().is_ok() && sheet.free().is_ok() && board.free().is_ok());
        std::fs::create_dir(dir.path().join("a")).unwrap();
        assert!(project.free().is_ok() && sheet.free().is_err());
        std::fs::write(dir.path().join("a/x"), "").unwrap();
        std::fs::write(dir.path().join("a.kicad_pcb"), "").unwrap();
        assert!(project.free().is_err() && board.free().is_err());
        let args = |write| board.args(Path::new("r"), write).iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        assert_eq!(args(false), "pcb downgrade a.kicad_pcb --target 9.0 --drop-approximations --dry-run --report r");
        assert!(args(true).contains("--force -o ") && !args(true).contains("--dry-run"));
    }

    #[test]
    fn flatten_only_designs_for_nine_in_preview_and_write() {
        for what in [What::Project, What::Board, What::Schematic, What::Symbols, What::Footprints] {
            for target in 0..2 {
                let pass = Pass { what, path: "a".into(), target, variant: "Variant 1".into(), drop: false, to: "b".into() };
                for write in [true, false] {
                    let args = pass.args(Path::new("report"), write);
                    let selected = args.windows(2).find(|w| w[0] == "--variant").map(|w| w[1].to_str().unwrap());
                    let supported = target == 1 && matches!(what, What::Board | What::Schematic | What::Project);
                    assert_eq!(selected, supported.then_some("Variant 1"));
                }
            }
        }
    }

    #[test]
    fn a_report_never_goes_over_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let (board, new) = (dir.path().join("a.kicad_pcb"), dir.path().join("report.txt"));
        std::fs::write(&board, "design").unwrap();
        assert!(write_report(&board, "report").unwrap_err().contains("already exists"));
        assert_eq!(std::fs::read_to_string(&board).unwrap(), "design");
        write_report(&new, "report").unwrap();
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "report");
        assert!(write_report(&new, "again").is_err());
    }

    #[test]
    fn ime_commit_rejects_control_only_input_even_with_explicit_range() {
        let mut field = TextBox::line("A😀B".into());
        assert!(!apply_ime_commit(&mut field, Some(1..3), "\r"));
        assert_eq!(field.text, "A😀B");
        assert!(!apply_ime_commit(&mut field, None, ""));
        assert_eq!(field.text, "A😀B");
        assert!(apply_ime_commit(&mut field, Some(1..3), ""));
        assert_eq!(field.text, "AB");
    }
}
