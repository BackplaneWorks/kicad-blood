//! KiCad library tables. Editing a registration never changes the library itself.
use super::{
    board_setup::{Clip, TextBox},
    multiboard_view::typed,
    sexpr::{self, Sexpr, atom, list, quote},
    symbol_browser::{self, HostPlatform},
};
use crate::theme::Theme;
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, PathPromptOptions, Pixels, Point, UTF16Selection,
    UniformListScrollHandle, Window, div, prelude::*, px, size, uniform_list,
};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const SYM: &str = "sym-lib-table";
pub const FP: &str = "fp-lib-table";
const FIELDS: [(&str, &str); 5] = [
    ("name", "Nickname"),
    ("uri", "Path / URI"),
    ("type", "Plugin"),
    ("options", "Options"),
    ("descr", "Description"),
];

pub fn kind(file: &Path) -> Option<&'static str> {
    match file.file_name()?.to_str()? {
        SYM => Some(SYM),
        FP => Some(FP),
        _ => None,
    }
}

pub fn globals(file: &str) -> Vec<PathBuf> {
    symbol_browser::global_lib_tables(file, HostPlatform::current(), &|k| std::env::var(k).ok())
}
fn global(file: &str) -> Result<PathBuf, String> {
    if let Some(p) = globals(file).into_iter().next() {
        return Ok(p);
    }
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = var("KICAD_CONFIG_HOME")
        .or_else(|| match HostPlatform::current() {
            HostPlatform::Linux => var("XDG_CONFIG_HOME")
                .or_else(|| Some(var("HOME")?.join(".config")))
                .map(|d| d.join("kicad")),
            HostPlatform::Windows => var("APPDATA")
                .or_else(|| Some(var("USERPROFILE")?.join("AppData/Roaming")))
                .map(|d| d.join("kicad")),
            HostPlatform::MacOs => Some(var("HOME")?.join("Library/Preferences/kicad")),
        })
        .ok_or("Cannot find the KiCad settings folder")?;
    Ok(base.join("10.0").join(file))
}

// Keep variable references intact in the file. Expand only for discovery and the preview.
pub fn resolve(
    raw: &str,
    project: Option<&Path>,
    stock: Option<&Path>,
    symbol: bool,
    get: &dyn Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    let mut rest = raw;
    let mut result = String::new();
    while let Some(i) = rest.find('$') {
        result.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let end = match rest.as_bytes().first() {
            Some(b'{') => '}',
            Some(b'(') => ')',
            _ => {
                result.push('$');
                continue;
            }
        };
        let (key, next) = rest[1..].split_once(end)?;
        rest = next;
        let suffix = if symbol {
            "SYMBOL_DIR"
        } else {
            "FOOTPRINT_DIR"
        };
        let value = if key == "KIPRJMOD" {
            project?.to_string_lossy().into_owned()
        } else {
            get(key).filter(|s| !s.is_empty()).or_else(|| {
                matches!(
                    key.strip_suffix(suffix),
                    Some("KICAD_" | "KICAD9_" | "KICAD10_")
                )
                .then_some(stock?)
                .map(|p| p.to_string_lossy().into_owned())
            })?
        };
        result.push_str(&value);
    }
    result.push_str(rest);
    Some(project.unwrap_or(Path::new("")).join(result))
}

pub fn resolved(raw: &str, project: &Path, symbol: bool) -> Option<PathBuf> {
    let dirs = if raw.contains("KICAD") {
        symbol_browser::library_folders(if symbol { "SYMBOL" } else { "FOOTPRINT" })
    } else {
        vec![]
    };
    resolve(
        raw,
        Some(project),
        dirs.iter().find(|p| p.is_dir()).map(PathBuf::as_path),
        symbol,
        &|k| std::env::var(k).ok(),
    )
}

struct Table {
    file: PathBuf,
    original: Option<Vec<u8>>,
    root: Sexpr,
    saved: Sexpr,
}
fn value(row: &Sexpr, i: usize) -> String {
    row.get(FIELDS[i].0).map(|p| p.arg(0)).unwrap_or_default()
}
fn put(row: &mut Sexpr, i: usize, s: &str) {
    if value(row, i) != s {
        row.set(list(FIELDS[i].0, [quote(s)]))
    }
}
impl Table {
    fn open(file: PathBuf) -> Result<Self, String> {
        let head = if kind(&file) == Some(SYM) {
            "sym_lib_table"
        } else {
            "fp_lib_table"
        };
        let (root, original) = match fs::read(&file) {
            Ok(bytes) => {
                let root = sexpr::parse(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
                if root.key() != head {
                    return Err(format!("Expected {head} in {}", file.display()));
                }
                (root, Some(bytes))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (list(head, [list("version", [atom("7")])]), None)
            }
            Err(e) => return Err(e.to_string()),
        };
        Ok(Self {
            file,
            original,
            saved: root.clone(),
            root,
        })
    }
    fn indexes(&self) -> Vec<usize> {
        self.root
            .items()
            .iter()
            .enumerate()
            .filter_map(|(i, l)| (l.key() == "lib").then_some(i))
            .collect()
    }
    fn add(&mut self) -> usize {
        self.root.items_mut().push(list(
            "lib",
            FIELDS
                .iter()
                .map(|(key, _)| list(key, [quote(if *key == "type" { "KiCad" } else { "" })])),
        ));
        self.root.items().len() - 1
    }
    fn save(&mut self) -> Result<(), String> {
        if self.saved == self.root {
            return Ok(());
        }
        let mut names = HashSet::new();
        for (i, row) in self.root.all("lib").enumerate() {
            let name = value(row, 0);
            if name.trim().is_empty() || name.contains(':') || name.trim() != name {
                return Err(format!(
                    "Enter a nickname without colons or surrounding spaces in row {}",
                    i + 1
                ));
            }
            if !names.insert(name.clone()) {
                return Err(format!("Duplicate nickname “{name}”"));
            }
            if value(row, 1).trim().is_empty() || value(row, 2).trim().is_empty() {
                return Err(format!("Enter a path and plugin for {name}"));
            }
        }
        let bytes = self.root.to_file().into_bytes();
        if let Some(old) = &self.original {
            crate::engine::replace_unchanged(&self.file, old, &bytes).map_err(|e| e.to_string())?;
        } else {
            let dir = self.file.parent().ok_or("Missing directory")?;
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
            tmp.write_all(&bytes).map_err(|e| e.to_string())?;
            tmp.persist_noclobber(&self.file)
                .map_err(|e| e.to_string())?;
        }
        self.original = Some(bytes);
        self.saved = self.root.clone();
        Ok(())
    }
}

/// A second explicit request may discard only the draft that prompted it.
#[derive(Default)]
struct Reload(Option<Sexpr>);
impl Reload {
    fn confirmed(&mut self, table: &Table) -> bool {
        if table.saved == table.root || self.0.as_ref() == Some(&table.root) {
            self.0 = None;
            true
        } else {
            self.0 = Some(table.root.clone());
            false
        }
    }

    fn cancel(&mut self, message: &mut Option<String>) {
        if self.0.take().is_some() {
            *message = None;
        }
    }
}

pub struct Manager {
    project: PathBuf,
    table: Table,
    selected: usize,
    editing: Option<(usize, TextBox)>,
    ime_marked_utf16: usize,
    message: Option<String>,
    scroll: UniformListScrollHandle,
    theme: Theme,
    focus: FocusHandle,
    global: bool,
    reload: Reload,
}
impl Focusable for Manager {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Manager {
    pub fn open(file: &Path, theme: Theme, cx: &mut App) -> Result<gpui::Entity<Self>, String> {
        let table = Table::open(file.into())?;
        Ok(cx.new(|cx| Self {
            project: file.into(),
            table,
            selected: 0,
            editing: None,
            ime_marked_utf16: 0,
            message: None,
            scroll: Default::default(),
            theme,
            focus: cx.focus_handle(),
            global: false,
            reload: Reload::default(),
        }))
    }
    pub fn path(&self) -> &Path {
        &self.table.file
    }
    pub fn set_theme(&mut self, t: Theme, cx: &mut Context<Self>) {
        self.theme = t;
        cx.notify()
    }
    pub fn is_unsaved(&self) -> bool {
        self.table.root != self.table.saved
    }
    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.reload.cancel(&mut self.message);
        let result = self.table.save();
        self.message = Some(match &result {
            Ok(_) => "Saved".into(),
            Err(e) => e.clone(),
        });
        if result.is_ok() {
            self.editing = None;
        }
        cx.notify();
        result
    }
    fn scope(&mut self, global_scope: bool) -> Result<(), String> {
        if self.is_unsaved() {
            return Err("Save or revert your edits before switching tables".into());
        }
        let file = if global_scope {
            global(kind(&self.project).unwrap())?
        } else {
            self.project.clone()
        };
        self.table = Table::open(file)?;
        self.global = global_scope;
        self.select(0);
        Ok(())
    }
    fn select(&mut self, n: usize) {
        self.editing = None;
        self.message = None;
        self.reload.cancel(&mut self.message);
        self.selected = n.min(self.table.indexes().len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.selected, gpui::ScrollStrategy::Center);
    }
    fn field(&mut self, i: usize) {
        self.reload.cancel(&mut self.message);
        if let Some(row) = self.table.root.all("lib").nth(self.selected) {
            self.editing = Some((i, TextBox::line(value(row, i))));
        }
    }
    fn action(&mut self, cmd: &str, cx: &mut Context<Self>) {
        self.message = None;
        let rows = self.table.indexes();
        let at = self.selected;
        let current = rows.get(at).copied();
        if cmd != "Reload" {
            self.reload.cancel(&mut self.message);
        }
        match cmd {
            "Project" | "Global" => {
                if (cmd == "Global") != self.global {
                    self.message = self.scope(cmd == "Global").err()
                }
            }
            "Save" => {
                let _ = self.save(cx);
            }
            "Reload" => {
                if !self.reload.confirmed(&self.table) {
                    self.message =
                        Some("Press F5 or click Reload again to discard unsaved changes".into());
                } else {
                    match Table::open(self.table.file.clone()) {
                        Ok(table) => {
                            self.table = table;
                            self.select(0)
                        }
                        Err(e) => self.message = Some(e),
                    }
                }
            }
            "Add" => {
                self.table.add();
                self.select(rows.len());
                self.field(0)
            }
            _ => {
                if let Some(i) = current {
                    let items = self.table.root.items_mut();
                    match cmd {
                        "Remove" => {
                            items.remove(i);
                            self.select(at)
                        }
                        "Up" if at > 0 => {
                            items.swap(i, rows[at - 1]);
                            self.select(at - 1)
                        }
                        "Down" if at + 1 < rows.len() => {
                            items.swap(i, rows[at + 1]);
                            self.select(at + 1)
                        }
                        "Disable" | "Enable" => {
                            let row = &mut items[i];
                            let disabled = row.flag("disabled");
                            row.items_mut()
                                .retain(|n| n.key() != "disabled" && n.text() != "disabled");
                            if !disabled {
                                row.items_mut().push(list("disabled", []))
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        cx.notify()
    }
    fn browse(&mut self, cx: &mut Context<Self>) {
        self.reload.cancel(&mut self.message);
        cx.notify();
        let sym = kind(&self.project) == Some(SYM);
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: sym,
            directories: !sym,
            multiple: false,
            prompt: Some("Choose library".into()),
        });
        let (file, at, root) = (
            self.table.file.clone(),
            self.selected,
            self.table.root.clone(),
        );
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |this, cx| {
                if this.table.file != file || this.selected != at || this.table.root != root {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(p) = paths.first() {
                            this.reload.cancel(&mut this.message);
                            let uri = if this.global {
                                None
                            } else {
                                p.strip_prefix(this.project.parent().unwrap()).ok()
                            }
                            .map(|s| {
                                format!("${{KIPRJMOD}}/{}", s.to_string_lossy().replace('\\', "/"))
                            })
                            .unwrap_or_else(|| p.to_string_lossy().into_owned());
                            if let Some(&i) = this.table.indexes().get(at) {
                                let row = &mut this.table.root.items_mut()[i];
                                put(row, 1, &uri);
                                if value(row, 0).is_empty() {
                                    put(
                                        row,
                                        0,
                                        &p.file_stem().unwrap_or_default().to_string_lossy(),
                                    )
                                }
                                this.editing = None;
                            }
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        this.message =
                            Some("File chooser unavailable. Enter the path below.".into())
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let cmd = k.modifiers.secondary();
        let key = k.key.as_str();
        cx.stop_propagation();
        if key == "f5" {
            if !e.is_held {
                self.action("Reload", cx);
            }
            return;
        }
        self.reload.cancel(&mut self.message);
        match key {
            "s" if cmd => self.action("Save", cx),
            "escape" | "enter" => {
                self.editing = None;
                self.ime_marked_utf16 = 0;
            }
            "tab" => self.field(
                self.editing
                    .as_ref()
                    .map_or(0, |(i, _)| (i + if k.modifiers.shift { 4 } else { 1 }) % 5),
            ),
            "up" if self.editing.is_none() => self.select(self.selected.saturating_sub(1)),
            "down" if self.editing.is_none() => self.select(self.selected + 1),
            _ => {
                let Some(&index) = self.table.indexes().get(self.selected) else {
                    return;
                };
                let Some((i, text)) = &mut self.editing else {
                    return;
                };
                match text.key(
                    key,
                    cmd,
                    k.modifiers.shift,
                    k.key_char.as_deref().filter(|_| !cmd),
                ) {
                    Some(Clip::Copy(s)) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
                    Some(Clip::Paste) => {
                        if let Some(s) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            text.insert(&s)
                        }
                    }
                    None => {}
                }
                put(&mut self.table.root.items_mut()[index], *i, &text.text);
                self.message = None;
            }
        }
        cx.notify();
    }

    fn insert_ime_text(&mut self, range_utf16: Option<std::ops::Range<usize>>, raw: &str) -> bool {
        let Some(&index) = self.table.indexes().get(self.selected) else {
            return false;
        };
        let Some((i, text)) = &mut self.editing else {
            return false;
        };
        if !apply_ime_commit(text, range_utf16, raw) {
            return false;
        }
        self.reload.cancel(&mut self.message);
        put(&mut self.table.root.items_mut()[index], *i, &text.text);
        self.message = None;
        true
    }
}

impl EntityInputHandler for Manager {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (_, text) = self.editing.as_ref()?;
        let (sub, adj) = text.text_for_utf16_range(range_utf16);
        *adjusted_range = Some(adj);
        Some(sub)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        self.editing.as_ref().map(|(_, text)| text.utf16_selection())
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        (self.editing.is_some() && self.ime_marked_utf16 > 0).then(|| 0..self.ime_marked_utf16)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.ime_marked_utf16 != 0 {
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
        let had_mark = self.ime_marked_utf16 != 0;
        self.ime_marked_utf16 = 0;
        if self.insert_ime_text(range_utf16, text) || had_mark {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() {
            self.ime_marked_utf16 = text.encode_utf16().count();
            cx.notify();
        } else if self.ime_marked_utf16 != 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(element_bounds.origin, size(px(1.), px(16.))))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for Manager {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let sym = kind(&self.project) == Some(SYM);
        let row = self.table.root.all("lib").nth(self.selected);
        let disabled = row.is_some_and(|r| r.flag("disabled"));
        let button = |name: &'static str, active: bool| {
            div()
                .id(name)
                .px_2()
                .py_1()
                .flex_none()
                .cursor_pointer()
                .border_1()
                .border_color(if active { t.accent() } else { t.line() })
                .bg(if active { t.active() } else { t.raise() })
                .hover(move |s| s.bg(t.hover()))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if name == "Browse…" {
                        this.browse(cx)
                    } else {
                        this.action(name, cx)
                    }
                }))
        };
        let rows = self.table.indexes();
        let count = rows.len();
        let table = uniform_list(
            "library-rows",
            count,
            cx.processor(
                move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            let row = &this.table.root.items()[rows[i]];
                            let off = row.flag("disabled");
                            div()
                                .id(i)
                                .flex()
                                .items_center()
                                .h(px(26.))
                                .gap_2()
                                .px_2()
                                .cursor_pointer()
                                .when(i == this.selected, |d| d.bg(t.active()))
                                .hover(move |d| d.bg(t.hover()))
                                .child(
                                    div()
                                        .w(px(30.))
                                        .text_color(if off { t.warn() } else { t.accent() })
                                        .child(if off { "Off" } else { "On" }),
                                )
                                .child(div().w(px(130.)).truncate().child(value(row, 0)))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(t.dim())
                                        .child(value(row, 1)),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select(i);
                                    cx.notify()
                                }))
                        })
                        .collect()
                },
            ),
        )
        .track_scroll(self.scroll.clone())
        .flex_1()
        .min_h(px(90.));
        div()
            .size_full()
            .flex()
            .flex_col()
            .p_2()
            .gap_2()
            .bg(t.panel())
            .text_color(t.text())
            .text_size(px(12.))
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, _| this.focus.focus(w)),
            )
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(if sym {
                        "Symbol libraries"
                    } else {
                        "Footprint libraries"
                    })
                    .child(button("Project", !self.global))
                    .child(button("Global", self.global))
                    .child(button("Reload", false))
                    .child(button("Save", self.is_unsaved())),
            )
            .child(
                div()
                    .text_color(t.dim())
                    .child(self.table.file.display().to_string()),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .flex_wrap()
                    .child(button("Add", false))
                    .when(row.is_some(), |d| {
                        d.child(button("Remove", false))
                            .child(button("Up", false))
                            .child(button("Down", false))
                            .child(button(if disabled { "Enable" } else { "Disable" }, false))
                            .child(button("Browse…", false))
                    }),
            )
            .child(table)
            .when(count == 0, |d| {
                d.child("Add a library to start this table.")
            })
            .when_some(row, |d, row| {
                let uri = value(row, 1);
                let preview = resolved(&uri, self.project.parent().unwrap(), sym);
                d.child(
                    div()
                        .id("library-properties")
                        .flex()
                        .flex_col()
                        .gap_1()
                        .max_h(px(210.))
                        .overflow_y_scroll()
                        .children(FIELDS.iter().enumerate().map(|(i, (_, label))| {
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .flex_none()
                                .child(div().w(px(84.)).child(*label))
                                .child({
                                    let ime_focus = self.focus.clone();
                                    let ime_entity = cx.entity();
                                    div()
                                        .id(("lib-field", i))
                                        .relative()
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(26.))
                                        .px_2()
                                        .flex()
                                        .items_center()
                                        .bg(t.bg())
                                        .border_1()
                                        .cursor_text()
                                        .when_some(
                                            self.editing.as_ref().filter(|e| e.0 == i),
                                            |d, (_, text)| {
                                                d.border_color(t.accent())
                                                    .child(typed(text, &t))
                                                    .child(
                                                        gpui::canvas(
                                                            |_, _, _| {},
                                                            move |bounds, _, window, cx| {
                                                                window.handle_input(
                                                                    &ime_focus,
                                                                    ElementInputHandler::new(bounds, ime_entity.clone()),
                                                                    cx,
                                                                );
                                                            },
                                                        )
                                                        .absolute()
                                                        .inset_0(),
                                                    )
                                            },
                                        )
                                        .when(self.editing.as_ref().is_none_or(|e| e.0 != i), |d| {
                                            d.border_color(t.line())
                                                .child(div().truncate().child(value(row, i)))
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.field(i);
                                            this.ime_marked_utf16 = 0;
                                            cx.notify()
                                        }))
                                })
                        }))
                        .child(div().text_color(t.dim()).child(match preview {
                            Some(p) if p.exists() => p.display().to_string(),
                            Some(p) => format!("Missing file or folder · {}", p.display()),
                            None => "Use an absolute path or a variable such as ${KIPRJMOD}".into(),
                        })),
                )
            })
            .when_some(self.message.clone(), |d, m| {
                d.child(
                    div()
                        .text_color(if m == "Saved" { t.accent() } else { t.warn() })
                        .child(m),
                )
            })
    }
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

    #[test]
    fn table_roundtrip_preserves_metadata_and_checks_external_writes() {
        for file in [SYM, FP] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(file);
            let mut table = Table::open(path.clone()).unwrap();
            let a = table.add();
            let b = table.add();
            for i in [a, b] {
                let row = &mut table.root.items_mut()[i];
                put(row, 0, "Parts");
                put(row, 1, "${KIPRJMOD}/Parts");
                put(row, 3, "key=value");
                put(row, 4, "A \"quoted\" description");
            }
            assert!(table.save().is_err());
            put(&mut table.root.items_mut()[b], 0, "Second");
            table.root.items_mut()[b].set(list("hidden", []));
            table.root.items_mut()[b].set(list("disabled", []));
            table.root.items_mut().swap(a, b);
            let mut stale = Table::open(path.clone()).unwrap();
            stale.root = table.root.clone();
            table.save().unwrap();
            assert!(stale.save().is_err());
            let mut again = Table::open(path.clone()).unwrap();
            assert_eq!(again.root, table.root);
            assert_eq!(
                super::super::project::table(dir.path(), file),
                vec![("Parts".into(), dir.path().join("Parts"))]
            );
            again.root.items_mut().remove(a);
            fs::write(&path, "sentinel").unwrap();
            assert!(again.save().is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), "sentinel");
            fs::remove_file(&path).unwrap();
            assert!(again.save().is_err());
        }
    }
    #[test]
    fn reload_requires_two_requests_for_the_same_edit() {
        let dir = tempfile::tempdir().unwrap();
        let mut table = Table::open(dir.path().join(SYM)).unwrap();
        let mut reload = Reload::default();
        assert!(reload.confirmed(&table));
        let i = table.add();
        assert!(!reload.confirmed(&table));
        assert!(reload.confirmed(&table));

        // Browse interrupts the sequence even if the chooser is dismissed.
        assert!(!reload.confirmed(&table));
        let mut warning = Some("Discard edits?".into());
        reload.cancel(&mut warning);
        assert!(warning.is_none());
        assert!(!reload.confirmed(&table));
        // A new result arriving while a warning is up needs fresh consent.
        put(&mut table.root.items_mut()[i], 1, "new.kicad_sym");
        assert!(!reload.confirmed(&table));
        assert!(reload.confirmed(&table));
    }

    #[test]
    fn paths_expand_custom_and_stock_vars() {
        let dir = tempfile::tempdir().unwrap();
        let get = |key: &str| (key == "PARTS").then(|| "vendor".into());
        for name in [
            "$(PARTS)/A",
            "${KIPRJMOD}/${PARTS}/A",
            "${KICAD10_FOOTPRINT_DIR}/A",
        ] {
            assert_eq!(
                resolve(
                    name,
                    Some(dir.path()),
                    Some(&dir.path().join("vendor")),
                    false,
                    &get
                ),
                Some(dir.path().join("vendor/A"))
            );
        }
        assert_eq!(resolve("${UNKNOWN}/a", None, None, true, &get), None);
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
