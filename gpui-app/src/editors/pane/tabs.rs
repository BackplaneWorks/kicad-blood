//! What is open in a pane, one tab for each file and each place a sheet is used in, and the panes beside it.
use super::*;
use crate::editors::split::{Leaf, Own, TABS};
use crate::ui::icons::{Icon, icon, icon_button};

#[derive(Clone, Debug)]
pub(super) struct Tab {
    pub mode: EditorMode,
    pub path: PathBuf,
    /// Which use of the sheet it is, as the tree has it.
    pub instance: Option<String>,
    /// Where it was left when the pane went to another use of the same sheet.
    left: Option<Left>,
}
#[derive(Clone, Debug)]
struct Left {
    camera: (XY, f64),
    chosen: std::collections::BTreeSet<u64>,
}
impl Tab {
    fn is(&self, mode: EditorMode, path: &Path, instance: Option<&str>) -> bool {
        self.mode == mode && self.path == path && self.instance.as_deref() == instance
    }
    fn icon(&self) -> Icon {
        match self.mode {
            EditorMode::Schematic => Icon::Schematic,
            EditorMode::Pcb => Icon::Pcb,
            EditorMode::Viewer3D => Icon::View3d,
            EditorMode::Symbol => Icon::SymbolEditor,
            _ => Icon::FootprintEditor,
        }
    }
}
#[derive(Default)]
pub(super) struct Tabs {
    all: Vec<Tab>,
    at: usize,
    /// The use of each sheet that its view position belongs to.
    shown: HashMap<PathBuf, Option<String>>,
}
impl Tabs {
    /// `open` are all libraries that are open.
    fn show_library(&mut self, mode: EditorMode, path: &Path, open: &[PathBuf]) {
        if self.all.get(self.at).is_some_and(|t| t.is(mode, path, None)) {
            return;
        }
        if let Some(at) = self.all.iter().position(|t| t.is(mode, path, None)) {
            self.at = at;
        } else if let Some(t) = self.all.get_mut(self.at).filter(|t| t.mode == mode && !open.contains(&t.path)) {
            // Saved under another name.
            t.path = path.to_owned();
        } else {
            self.at = if self.all.is_empty() { 0 } else { self.at.saturating_add(1).min(self.all.len()) };
            self.all.insert(self.at, Tab { mode, path: path.to_owned(), instance: None, left: None });
        }
    }
}
/// How a pane is to show what it was made for, once that is open.
#[derive(Clone)]
pub(super) struct Wanted {
    part: Option<(String, crate::editors::library::Unit)>,
    path: PathBuf,
    mode: EditorMode,
    instance: Option<String>,
    left: Option<Left>,
}
/// What the other panes were last told is chosen here.
#[derive(Default, PartialEq)]
pub(super) struct Shown {
    file: PathBuf,
    copy: String,
    revision: u64,
    chosen: Vec<u64>,
    to: usize,
}
/// What to show beside.
pub enum Beside {
    /// The same again.
    Same,
    /// The schematic, the board or the 3D view of the design.
    Partner(EditorMode),
    File(PathBuf, Option<String>),
}

impl KicadBloodPane {
    /// For the embedder after the last container has left. On true, remove
    /// the cached editor in the same GPUI update. On false retain it for
    /// reopening or a later idle check. Never use this to decide what to save.
    pub fn prepare_idle_release(&mut self, cx: &mut Context<Self>) -> bool {
        if self.group.main.entity_id() != self.id() {
            return false;
        }
        let Some(turn) = crate::engine::try_idle_turn() else { return false };
        if !self.idle_here(cx)
            || self.other_panes().iter().any(|p| !p.update(cx, |p, cx| p.idle_here(cx)))
            || self.group.guests().iter().any(|g| g.unsaved(cx))
        {
            return false;
        }
        // GPUI releases dropped entities before running deferred effects.
        // Keep agent writes out until the last handles have been withdrawn.
        App::defer(cx, move |_| drop(turn));
        true
    }

    fn idle_here(&mut self, cx: &App) -> bool {
        if self.ipc.has_clients() || !self.transactions.is_empty() || self.loading.is_some() || self.reading
            || self.filling || self.ui.plan.run.is_some() || self.plan_hand.is_some()
            // These editors keep drafts outside the document until Enter or Apply.
            || self.prompt.as_ref().is_some_and(|p| p.typed || p.at.is_some())
            || self.fields.is_some() || self.assign.is_some() || self.variables.is_some()
            || self.page_settings.is_some() || self.bulk.is_some() || self.board_setup.is_open
            || self.sync_pins.is_some() || self.back_annotation.is_some()
            || self.update_pcb_dialog.is_open || self.annotate_dialog.is_open
            || self.open_libraries().any(|lib| lib.read(cx).dirty())
        {
            return false;
        }
        self.sheets.values_mut().chain(self.parked_schematics.values_mut()).all(|s| {
            s.shared.claims().next().is_none()
                && !s.doc.claims().iter().any(|c| !c.human)
                && s.doc.clean_for_release()
        })
    }

    pub(super) fn id(&self) -> EntityId {
        self.me.entity_id()
    }
    pub(crate) fn other_panes(&self) -> Vec<Entity<KicadBloodPane>> {
        self.group.editors().into_iter().filter(|p| p.entity_id() != self.id()).collect()
    }
    fn now(&self) -> Option<(EditorMode, PathBuf, Option<String>)> {
        let mode = self.mode();
        match mode {
            EditorMode::Project => None,
            EditorMode::Symbol | EditorMode::Footprint => None,
            EditorMode::Viewer3D => Some((mode, self.sheets.get(&EditorMode::Pcb)?.doc.path().to_owned(), None)),
            EditorMode::Pcb => Some((mode, self.sheets.get(&mode)?.doc.path().to_owned(), None)),
            EditorMode::Schematic => {
                let path = self.sheets.get(&mode)?.doc.path().to_owned();
                // While the next file is on its way, the tree is ahead of the sheet.
                let instance = match self.hierarchy.active_node() {
                    Some(node) if is_file(&node.file, &path) => Some(node.instance_path.clone()),
                    Some(_) => return None,
                    None => None,
                };
                Some((mode, path, instance))
            }
        }
    }
    /// Every library and footprint that is open here, shown or not.
    pub(super) fn open_libraries(&self) -> impl Iterator<Item = &Entity<LibraryEditor>> {
        self.libraries.values().chain(&self.parked_libraries)
    }
    /// Shows a library that is open here. False when it is not, and when somebody else wrote its file and
    /// nothing is lost by reading it again.
    pub(super) fn show_library(&mut self, path: &Path, cx: &App) -> bool {
        let Ok(mode @ (EditorMode::Symbol | EditorMode::Footprint)) = editor_for(path) else { return false };
        let Some(found) = self.open_libraries().find(|l| is_file(&l.read(cx).doc.path, path)).cloned() else { return false };
        let l = found.read(cx);
        if !l.dirty() && l.doc.written_elsewhere() {
            return false;
        }
        self.put_library(mode, found);
        true
    }
    /// Whoever goes elsewhere while an open library is read again is not taken back to it. It is read when its
    /// tab is chosen the next time.
    pub(super) fn drop_reread(&mut self, cx: &App) {
        if self.loading.as_ref().is_some_and(|p| self.open_libraries().any(|l| is_file(&l.read(cx).doc.path, p))) {
            self.loading = None;
        }
    }
    /// The one that was shown stays open, with its changes and all that can be undone.
    fn put_library(&mut self, mode: EditorMode, library: Entity<LibraryEditor>) {
        self.parked_libraries.retain(|l| *l != library);
        if let Some(old) = self.libraries.insert(mode, library.clone())
            && old != library
        {
            self.parked_libraries.push(old);
        }
    }
    /// A library that has just been read. It takes the place of an older reading of the same file.
    pub(super) fn add_library(&mut self, mode: EditorMode, library: Entity<LibraryEditor>, cx: &App) {
        let path = library.read(cx).doc.path.clone();
        self.forget_library(&path, cx);
        self.put_library(mode, library);
    }
    /// The page of its kind goes on with the one that was opened last of the others.
    fn forget_library(&mut self, path: &Path, cx: &App) {
        let is = |l: &Entity<LibraryEditor>| is_file(&l.read(cx).doc.path, path);
        self.parked_libraries.retain(|l| !is(l));
        for mode in [EditorMode::Symbol, EditorMode::Footprint] {
            if !self.libraries.get(&mode).is_some_and(is) {
                continue;
            }
            self.libraries.remove(&mode);
            if let Some(i) = self.parked_libraries.iter().rposition(|l| editor_for(&l.read(cx).doc.path) == Ok(mode)) {
                let next = self.parked_libraries.remove(i);
                self.libraries.insert(mode, next);
            }
        }
    }
    fn library_here(&self, cx: &App) -> Option<(EditorMode, PathBuf)> {
        let mode = self.mode();
        matches!(mode, EditorMode::Symbol | EditorMode::Footprint).then(|| Some((mode, self.libraries.get(&mode)?.read(cx).doc.path.clone())))?
    }
    /// The same as `follow_tab` for libraries and footprints.
    fn follow_library_tab(&mut self, cx: &App) {
        let Some((mode, path)) = self.library_here(cx) else { return };
        let open: Vec<PathBuf> = self.open_libraries().map(|l| l.read(cx).doc.path.clone()).collect();
        self.tabs.show_library(mode, &path, &open);
    }
    /// Keeps the tabs in step with what is shown, however it came to be shown.
    pub(super) fn follow_tab(&mut self) {
        let Some((mode, path, instance)) = self.now() else { return };
        let tabs = &mut self.tabs;
        if tabs.all.get(tabs.at).is_some_and(|t| t.is(mode, &path, instance.as_deref())) {
            return;
        }
        if mode != EditorMode::Schematic {
            // There is one board in a pane.
            tabs.all.retain(|t| !matches!(t.mode, EditorMode::Pcb | EditorMode::Viewer3D) || t.path == path);
        }
        tabs.at = match tabs.all.iter().position(|t| t.is(mode, &path, instance.as_deref())) {
            Some(at) => at,
            None => {
                let at = if tabs.all.is_empty() { 0 } else { (tabs.at + 1).min(tabs.all.len()) };
                tabs.all.insert(at, Tab { mode, path: path.clone(), instance: instance.clone(), left: None });
                at
            }
        };
        if mode != EditorMode::Schematic {
            return;
        }
        let was = tabs.shown.insert(path.clone(), instance.clone());
        let Some(was) = was.filter(|w| *w != instance) else { return };
        let Some(sheet) = self.sheets.get_mut(&mode) else { return };
        // Another use of the sheet that was shown: each has a view position and a selection of its own.
        let left = Left { camera: sheet.view.camera(), chosen: sheet.tools.selection.clone() };
        if let Some(t) = tabs.all.iter_mut().find(|t| t.is(mode, &path, was.as_deref())) {
            t.left = Some(left);
        }
        let back = tabs.all[tabs.at].left.take();
        sheet.come_back(back);
    }
    /// Its view position goes with it when a pane beside it shows the same.
    fn left_here(&mut self) -> Option<Left> {
        let sheet = self.sheet().ok()?;
        // Fitted to its pane, it is fitted to the next as well.
        (!sheet.view.is_fitted()).then(|| Left { camera: sheet.view.camera(), chosen: Default::default() })
    }

    pub(super) fn go_to_tab(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.all.get(at).cloned() else { return };
        if tab.mode == EditorMode::Schematic {
            let gone = self.activate_schematic_sync(&tab.path, tab.instance.as_deref());
            if gone.is_err() {
                self.tabs.all.remove(at);
                self.tabs.at = 0;
            }
            self.say(gone);
        }
        if matches!(tab.mode, EditorMode::Symbol | EditorMode::Footprint) && !self.show_library(&tab.path, cx) {
            // Written by someone else: it is read again. Its earlier reading is shown until then, so that keys
            // go to the tab that was chosen.
            self.tabs.at = at;
            let earlier = self.open_libraries().find(|l| is_file(&l.read(cx).doc.path, &tab.path)).cloned();
            if let Some(earlier) = earlier {
                self.put_library(tab.mode, earlier);
                self.enter(tab.mode, cx);
                self.follow_library_tab(cx);
            }
            return self.open(tab.path, None, cx);
        }
        self.enter(tab.mode, cx);
        self.follow_library_tab(cx);
        cx.notify();
    }
    pub(super) fn tab_at(&self) -> usize {
        self.tabs.at
    }
    pub(super) fn tab_count(&self) -> usize {
        self.tabs.all.len()
    }
    pub(super) fn step_tab(&mut self, back: bool, cx: &mut Context<Self>) {
        let n = self.tabs.all.len();
        if n > 0 {
            self.go_to_tab((self.tabs.at + if back { n - 1 } else { 1 }) % n, cx);
        }
    }
    /// The files that go when this tab does: those that no other tab of the pane shows.
    fn goes_with(&self, at: usize) -> Option<&PathBuf> {
        let tab = self.tabs.all.get(at)?;
        let kept = self.tabs.all.iter().enumerate().any(|(i, t)| i != at && t.path == tab.path);
        (!kept).then_some(&tab.path)
    }
    pub(super) fn close_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.goes_with(at).cloned() else {
            return self.drop_tab(at, window, cx);
        };
        let lost = self.sheets.values_mut().chain(self.parked_schematics.values_mut())
            .any(|s| s.doc.path() == path && s.doc.alone() && s.doc.dirty())
            || self.open_libraries().map(|l| l.read(cx)).any(|l| l.doc.path == path && l.dirty());
        let id = self.tabs.all[at].clone();
        self.before_closing(if lost { vec![path] } else { vec![] }, window, cx, move |this, window, cx| {
            if let Some(at) = this.tabs.all.iter().position(|t| t.is(id.mode, &id.path, id.instance.as_deref())) {
                this.drop_tab(at, window, cx);
            }
        });
    }
    fn drop_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if at == self.tabs.at {
            self.clear_live_probe(cx);
        }
        let gone = self.goes_with(at).cloned();
        self.tabs.all.remove(at);
        if let Some(path) = gone {
            self.tabs.shown.remove(&path);
            // What is being read again for this tab does not bring it back.
            if self.loading.as_ref().is_some_and(|p| is_file(p, &path)) {
                self.loading = None;
            }
            self.forget_library(&path, cx);
            self.parked_schematics.retain(|p, s| {
                let stays = *p != path;
                if !stays {
                    s.doc.withdraw();
                }
                stays
            });
            let here: Vec<EditorMode> = self.sheets.iter().filter(|(_, s)| s.doc.path() == path).map(|(m, _)| *m).collect();
            for mode in here {
                if let Some(mut sheet) = self.sheets.remove(&mode) {
                    sheet.doc.withdraw();
                    cx.background_executor().spawn(async move { drop(sheet.doc) }).detach();
                }
                if mode == EditorMode::Pcb {
                    self.viewer = None;
                }
            }
        }
        let was = self.tabs.at;
        if self.tabs.all.is_empty() {
            self.tabs.at = 0;
            if self.group.is_split() {
                let id = self.id();
                return self.close_leaf(id, window, cx);
            }
            self.enter(EditorMode::Project, cx);
        } else if at <= was {
            // What was shown is gone, or has moved up by one.
            let next = if at < was { was - 1 } else { was.min(self.tabs.all.len() - 1) };
            self.tabs.at = usize::MAX;
            self.go_to_tab(next, cx);
        }
        cx.notify();
    }
    /// Asks about unsaved files, and goes on unless the person stays.
    fn before_closing(&mut self, unsaved: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        if unsaved.is_empty() {
            return then(self, window, cx);
        }
        let names: Vec<_> = unsaved.iter().map(|p| file_name(p)).collect();
        let answer = window.prompt(gpui::PromptLevel::Warning, "Save changes before closing?", Some(&names.join("\n")), &["Save", "Discard", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.unwrap_or(2);
            let _ = this.update_in(cx, |this, window, cx| {
                if choice == 0 {
                    let saved = this.save_these(&unsaved, cx);
                    if saved.is_err() {
                        this.say(saved);
                        return cx.notify();
                    }
                }
                if choice < 2 {
                    then(this, window, cx);
                }
            });
        })
        .detach();
    }
    fn save_these(&mut self, files: &[PathBuf], cx: &mut Context<Self>) -> Result<(), String> {
        self.make_sheets()?;
        for sheet in self.sheets.values_mut().chain(self.parked_schematics.values_mut()).filter(|s| files.iter().any(|f| f == s.doc.path())) {
            if sheet.doc.dirty() {
                sheet.doc.save()?;
            }
        }
        self.save_libraries(Some(files), cx)
    }
    /// Those among these files, or all. A file that somebody else changed is never written over: only its own
    /// Save asks for that.
    pub(super) fn save_libraries(&mut self, files: Option<&[PathBuf]>, cx: &mut Context<Self>) -> Result<(), String> {
        let asked: Vec<_> = self.open_libraries().filter(|l| {
            let l = l.read(cx);
            l.dirty() && files.is_none_or(|f| f.contains(&l.doc.path))
        }).cloned().collect();
        // One that cannot be written does not keep the others from it.
        let failed: Vec<String> = asked.iter().filter_map(|l| l.update(cx, |l, cx| l.save_unasked(cx)).err()).collect();
        if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
    }
    /// What only this pane has open, with changes.
    fn only_here(&mut self, cx: &App) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = self.sheets.values_mut().chain(self.parked_schematics.values_mut())
            .filter_map(|s| (s.doc.alone() && s.doc.dirty()).then(|| s.doc.path().to_owned())).collect();
        all.extend(self.open_libraries().map(|l| l.read(cx)).filter(|l| l.dirty()).map(|l| l.doc.path.clone()));
        all
    }

    // Panes

    /// Closes a pane of this group, whichever it is.
    pub(crate) fn close_leaf(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.group.is_split() {
            return;
        }
        let group = self.group.clone();
        if id == self.id() {
            // The main pane only leaves the screen: it holds the others, and answers for the host.
            let main = self.group.main.entity_id() == id;
            let lost = if main { vec![] } else { self.only_here(cx) };
            return self.before_closing(lost, window, cx, move |this, window, cx| {
                if let Some(viewer) = &this.viewer {
                    viewer.update(cx, |v, _| v.hide());
                }
                this.clear_live_probe(cx);
                if !main {
                    this.leave_transactions(cx);
                }
                group.take(id, cx);
                let next = group.active.get();
                window.defer(cx, move |window, cx| group.focus(next, window, cx));
            });
        }
        if let Some(guest) = group.guests().into_iter().find(|g| g.id() == id) {
            let path = guest.path(cx);
            if !guest.unsaved(cx) {
                guest.hide(cx);
                self.guest_probe(id, vec![], cx);
                return group.take(id, cx);
            }
            let answer = window.prompt(gpui::PromptLevel::Warning, "Save changes before closing?", Some(&file_name(&path)), &["Save", "Discard", "Cancel"], cx);
            cx.spawn(async move |this, cx| {
                let choice = answer.await.unwrap_or(2);
                let _ = this.update(cx, |this, cx| {
                    let saved = if choice == 0 { guest.save(cx) } else { Ok(()) };
                    if saved.is_ok() && choice < 2 {
                        guest.hide(cx);
                        this.guest_probe(id, vec![], cx);
                        group.take(id, cx);
                    }
                    this.say(saved);
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if let Some(pane) = group.editors().into_iter().find(|p| p.entity_id() == id) {
            window.defer(cx, move |window, cx| pane.update(cx, |p, cx| p.close_leaf(id, window, cx)));
        }
    }
    pub(crate) fn take_focus(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.refocus = true;
        cx.notify();
    }
    pub(super) fn next_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (group, next) = (self.group.clone(), self.group.next(false));
        window.defer(cx, move |window, cx| group.focus(next, window, cx));
    }
    /// The file of the schematic or the board that goes with what is open here.
    fn partner(&self, mode: EditorMode) -> Result<PathBuf, String> {
        let wanted = if mode == EditorMode::Schematic { EditorMode::Schematic } else { EditorMode::Pcb };
        if let Some(open) = self.sheets.get(&wanted) {
            return Ok(open.doc.path().to_owned());
        }
        let extension = if wanted == EditorMode::Schematic { "kicad_sch" } else { "kicad_pcb" };
        let open = self.sheets.values().next().ok_or("Open a schematic or a board first")?.doc.path();
        [self.schematic_root_path(), Some(open.to_owned()), only_project(open)].into_iter().flatten()
            .map(|p| p.with_extension(extension)).find(|p| p.is_file())
            .ok_or_else(|| format!("There is no {} beside {}", wanted.label(), open.display()))
    }
    /// Shows something in a new pane to the right of this one, or below it.
    pub fn show_beside(&mut self, what: Beside, down: bool, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let wanted = match what {
            Beside::Same => {
                if let Some((mode, path)) = self.library_here(cx) {
                    let editor = self.libraries[&mode].read(cx);
                    if editor.dirty() || !path.is_file() {
                        return Err("Save the library or footprint before splitting it".into());
                    }
                    if editor.doc.written_elsewhere() {
                        return Err("The file changed on disk. Reopen it before splitting".into());
                    }
                    Wanted { path, mode, part: editor.split_part(), instance: None, left: None }
                } else {
                    let (mode, path, instance) = self.now().ok_or("Open a schematic, board, library or footprint first")?;
                    Wanted { path, mode, instance, left: self.left_here(), part: None }
                }
            }
            Beside::Partner(mode) => {
                let path = self.partner(mode)?;
                let instance = (mode == EditorMode::Schematic).then(|| self.hierarchy.active_node()).flatten()
                    .filter(|n| is_file(&n.file, &path)).map(|n| n.instance_path.clone());
                Wanted { path, mode, instance, left: None, part: None }
            }
            Beside::File(path, instance) => {
                if let Some(guest) = crate::editors::split::guest(&path, self.theme, cx) {
                    self.group.put(self.id(), down, Leaf::Guest(guest?), cx);
                    // Its keys work at once, also when it was open already.
                    let (group, shown) = (self.group.clone(), self.group.active.get());
                    window.defer(cx, move |window, cx| group.focus(shown, window, cx));
                    return Ok(());
                }
                let mode = editor_for(&path)?;
                Wanted { path, mode, instance, left: None, part: None }
            }
        };
        let options = Options { started: Instant::now(), path: None, socket: None, timings: false };
        let group = self.group.clone();
        let pane = cx.new(|cx| {
            let mut pane = Self::preloaded(options, None, window, cx);
            pane.group = group;
            pane
        });
        let (theme, project) = (self.theme, self.project.read(cx).project().map(|p| p.file.clone()));
        let (mils, grid) = (self.ui.status_bar.use_mils, self.ui.status_bar.grid_style);
        let small = self.pane_width.get() < 2. * INSPECTOR_WIDTH;
        self.group.put(self.id(), down, Leaf::Editor(pane.clone()), cx);
        pane.update(cx, |pane, cx| {
            pane.set_theme(theme, cx);
            pane.ui.status_bar.use_mils = mils;
            pane.ui.status_bar.grid_style = grid;
            // Half a pane has little room for a tree beside the drawing.
            pane.hierarchy.sidebar_open = !small;
            if let Some(file) = project {
                pane.project.update(cx, |p, cx| p.load(file, cx));
            }
            let path = wanted.path.clone();
            pane.wanted = Some(wanted);
            pane.open(path, None, cx);
        });
        cx.notify();
        Ok(())
    }
    /// What was wanted of the file that has just been opened.
    pub(super) fn as_wanted(&mut self, cx: &mut Context<Self>) {
        if let Some((mode, path)) = self.library_here(cx) {
            if self.wanted.as_ref().is_some_and(|w| w.mode == mode && is_file(&w.path, &path)) {
                if let Some((name, unit)) = self.wanted.take().and_then(|w| w.part) {
                    self.libraries[&mode].update(cx, |editor, cx| editor.show_split_part(&name, unit, cx));
                }
            }
            return;
        }
        let Some(open) = self.sheet().ok().map(|s| s.doc.path().to_owned()) else { return };
        if !self.wanted.as_ref().is_some_and(|w| is_file(&w.path, &open)) {
            return;
        }
        let Some(wanted) = self.wanted.take() else { return };
        // Opening made a tab for the first use of the sheet, or for the board under its 3D view.
        self.tabs = Tabs::default();
        if self.mode() == EditorMode::Schematic {
            // The tree with what is unsaved in other panes.
            let read = self.reread_tree();
            self.say(read);
            if let Some(instance) = &wanted.instance {
                let _ = self.hierarchy.enter_sheet(instance);
                self.hierarchy.back_stack.clear();
            }
        }
        if let Ok(sheet) = self.sheet() {
            sheet.come_back(wanted.left);
        }
        if wanted.mode != self.mode() {
            self.enter(wanted.mode, cx);
        }
        self.follow_tab();
    }
    /// A view of another kind wants a file opened: in a pane beside it, or where it is open already.
    pub(crate) fn open_from(&mut self, from: EntityId, path: PathBuf, beside: bool, cx: &mut Context<Self>) {
        let here = self.sheets.values().any(|s| is_file(s.doc.path(), &path));
        let there = self.other_panes().into_iter().find(|p| p.read(cx).sheets.values().any(|s| is_file(s.doc.path(), &path)));
        self.asked = Some((from, path, beside, if here { Some(self.id()) } else { there.map(|p| p.entity_id()) }));
        cx.notify();
    }
    /// Done when drawing, which has the window that a new pane needs.
    fn answer_guest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, path, beside, open)) = self.asked.take() else { return };
        let me = self.me.clone();
        window.defer(cx, move |window, cx| {
            let Some(main) = me.upgrade() else { return };
            let group = main.read(cx).group.clone();
            if let Some(pane) = open.and_then(|id| group.editors().into_iter().find(|p| p.entity_id() == id)) {
                pane.update(cx, |p, cx| p.open(path, None, cx));
                if !group.shows(pane.entity_id()) {
                    group.put(from, false, Leaf::Main, cx);
                }
                return group.focus(pane.entity_id(), window, cx);
            }
            main.update(cx, |main, cx| {
                if beside || !group.shows(main.id()) {
                    let result = main.show_beside(Beside::File(path, None), false, window, cx);
                    main.say(result);
                } else {
                    main.open(path, None, cx);
                }
                cx.notify();
            });
        });
    }

    // What the panes tell each other

    /// After a change here the others catch up, whichever way it was made.
    fn tell_others(&mut self, cx: &mut Context<Self>) {
        let mut marks: Vec<_> = self.sheets.values().chain(self.parked_schematics.values()).map(|s| (s.doc.path().to_owned(), s.doc.mark())).collect();
        marks.sort_unstable();
        if marks == self.told {
            return;
        }
        self.told = marks;
        let peers = self.other_panes();
        if peers.is_empty() {
            return;
        }
        // This one is being drawn, and one of the others may be holding it.
        cx.defer(move |cx| {
            for peer in peers {
                peer.update(cx, |pane, cx| pane.look_again(cx));
            }
        });
    }
    /// A view of another kind may have written files that panes show.
    pub(crate) fn files_written(&mut self, cx: &mut Context<Self>) {
        self.look_again(cx);
        let peers = self.other_panes();
        cx.defer(move |cx| peers.iter().for_each(|p| p.update(cx, |p, cx| p.look_again(cx))));
        cx.notify();
    }
    /// A drawing sheet (`.kicad_wks`) was saved: invalidate cached worksheet layouts across all
    /// open and parked sheets in this pane and its peers without disturbing unsaved edits.
    pub(crate) fn worksheet_saved(&mut self, cx: &mut Context<Self>) {
        let done = self.reread_project();
        self.say(done);
        let peers = self.other_panes();
        cx.defer(move |cx| {
            for peer in peers {
                peer.update(cx, |p, cx| {
                    let done = p.reread_project();
                    p.say(done);
                    cx.notify();
                });
            }
        });
        cx.notify();
    }
    /// A symbol library or footprint was saved in this pane: sync any peer panes holding the same
    /// file (currently shown or parked). Clean idle peers reload in place; dirty peers keep their
    /// edits and show a non-destructive notice.
    pub(super) fn library_saved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let peers = self.other_panes();
        cx.defer(move |cx| {
            for peer in peers {
                let path = path.clone();
                peer.update(cx, |p, cx| {
                    let matching: Vec<Entity<LibraryEditor>> = p
                        .open_libraries()
                        .filter(|l| is_file(&l.read(cx).doc.path, &path))
                        .cloned()
                        .collect();
                    for lib in matching {
                        lib.update(cx, |l, cx| l.reload_from_peer_save(cx));
                    }
                    p.title(cx);
                    cx.notify();
                });
            }
        });
    }
    /// Something was changed or saved in another pane, or by an agent.
    pub(super) fn look_again(&mut self, cx: &mut Context<Self>) {
        let (mut errors, mut anew) = (vec![], false);
        for sheet in self.sheets.values_mut().chain(self.parked_schematics.values_mut()) {
            sheet.look = true;
            // Someone else wrote the file: another program, or a view that only writes files.
            if (sheet.doc.superseded() || sheet.doc.written_elsewhere()) && !sheet.doc.dirty() {
                let path = sheet.doc.path().to_owned();
                match Sheet::load(&path, None) {
                    Ok(read) => {
                        let camera = sheet.view.camera();
                        let mut old = std::mem::replace(sheet, Sheet::new(read));
                        old.doc.withdraw();
                        sheet.come_back(Some(Left { camera, chosen: Default::default() }));
                        anew = true;
                    }
                    Err(e) => errors.push(e),
                }
            }
        }
        // Saved under another name in another pane.
        let parked = std::mem::take(&mut self.parked_schematics);
        self.parked_schematics = parked.into_values().map(|s| (s.doc.path().to_owned(), s)).collect();
        if self.seen_tree != self.group.sheets.get() {
            self.seen_tree = self.group.sheets.get();
            let read = self.reread_tree();
            self.say(read);
        }
        if !errors.is_empty() {
            self.message = Some(errors.join("; "));
        }
        self.stale_3d |= anew || self.mode() == EditorMode::Viewer3D && self.sheets.get_mut(&EditorMode::Pcb).is_some_and(|s| s.doc.behind().unwrap_or(false));
        self.title(cx);
        self.sync();
        self.update_3d(cx);
        cx.notify();
    }
    /// What is under the pointer or chosen here lights up in the others.
    fn show_probe(&mut self, cx: &mut Context<Self>) {
        // A mouse tells of more places than there are pictures.
        let pointed = self.hover_at.take();
        if let Some(raw) = pointed {
            self.hover = self.under_pointer(raw);
        }
        let copy = self.hierarchy.active_path.clone();
        let others = self.other_panes();
        let now = match self.sheet() {
            Ok(sheet) => Shown { file: sheet.doc.path().to_owned(), copy, revision: sheet.doc.revision(), chosen: sheet.tools.ordered(), to: others.len() },
            Err(_) => Shown::default(),
        };
        // Moving over a sheet shows what is there until something is chosen, by hand, key or agent.
        if self.probed.0.chosen != now.chosen || self.probed.0.copy != now.copy || self.probed.0.file != now.file {
            self.hover = None;
        }
        // An edit may have taken the item from under a pointer that stands still.
        if pointed.is_none() && self.probed.0.revision != now.revision {
            self.hover = None;
        }
        let chosen = self.probed.0 != now;
        if !chosen && self.probed.1 == self.hover {
            return;
        }
        let moved = self.probed.0.chosen != now.chosen;
        let switched = self.probed.0.file != now.file || self.probed.0.copy != now.copy;
        if switched {
            self.clear_live_probe(cx);
        }
        if switched || self.probed.0.revision != now.revision {
            self.refresh_received_probe(cx);
        }
        if switched {
            // What a system's view points at may be on the board that is shown now.
            self.ask_guests(cx);
        }
        self.probed = (now, self.hover);
        if self.hover.is_some() {
            // The pointer is here, so it is no longer over any of them.
            cx.defer(move |cx| others.iter().for_each(|p| p.update(cx, |p, _| (p.hover, p.hover_at, p.probed.1) = (None, None, None))));
        }
        self.live_probe(self.hover, moved, cx);
    }
    /// The item under the pointer, while nothing is being done and another pane could show it.
    pub(super) fn see_hover(&mut self, raw: XY, idle: bool) {
        self.hover_at = (idle && self.group.is_split()).then_some(raw);
        if self.hover_at.is_none() {
            self.hover = None;
        }
    }
    fn under_pointer(&mut self, raw: XY) -> Option<u64> {
        let (sheet, filter) = self.picked().ok()?;
        if sheet.tools.mode() != &Mode::Select || sheet.tools.busy() {
            return None;
        }
        sheet.picking(filter).1.hit(raw)
    }

    pub(super) fn draw_group(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.answer_guest(window, cx);
        if self.group.main.entity_id() != self.id() || !self.group.is_split() {
            return self.alone(window, cx).into_any_element();
        }
        let own = self.own.get_or_insert_with(|| {
            let (me, main) = (self.me.clone(), cx.entity());
            cx.new(|cx| {
                cx.observe(&main, |_, _, cx: &mut Context<Own>| cx.notify()).detach();
                Own(me)
            })
        }).clone();
        let (group, theme) = (self.group.clone(), self.theme);
        group.render(own.into(), &theme, cx).into_any_element()
    }
    /// What is shown changed since the last picture, or was left for the others to know.
    pub(super) fn keep_up(&mut self, cx: &mut Context<Self>) {
        self.follow_tab();
        self.follow_library_tab(cx);
        self.tell_others(cx);
        self.show_probe(cx);
    }

    pub(super) fn tab_row(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = self.theme;
        let width = self.pane_width.get();
        let split = self.group.is_split();
        let ready = self.now().is_some();
        let shown = ready || self.library_here(cx).is_some();
        let tree = self.hierarchy.tree.as_ref();
        let tabs: Vec<_> = self.tabs.all.iter().enumerate().map(|(i, tab)| {
            let node = tab.instance.as_ref().and_then(|p| tree?.find_by_path(p));
            let file = tab.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            // A sheet goes by its name, and one that is used in several places also by the sheet above.
            let name = match (node, tree) {
                (Some(n), Some(tree)) if n.depth > 0 => {
                    let several = self.tabs.all.iter().filter(|t| t.path == tab.path && t.mode == tab.mode).count() > 1;
                    if several { tree.name_path(&n.instance_path).trim_matches('/').to_owned() } else { n.name.clone() }
                }
                _ if tab.mode == EditorMode::Viewer3D => format!("{file} 3D"),
                _ => file,
            };
            (i, name, tab.icon(), tab.path.clone(), i == self.tabs.at && shown)
        }).collect();
        let unsaved: Vec<bool> = tabs.iter().map(|t| {
            self.sheets.values_mut().chain(self.parked_schematics.values_mut()).find(|s| s.doc.path() == t.3).is_some_and(|s| s.doc.dirty())
                || self.libraries.values().chain(&self.parked_libraries).map(|l| l.read(cx)).any(|l| l.doc.path == t.3 && l.dirty())
        }).collect();
        let id = self.id();
        let button = |name: &'static str, image, label: &'static str, key: &'static str| {
            icon_button((name, id), image, label, key, false, &theme).size(px(TABS - 4.))
        };
        div()
            .flex()
            .flex_none()
            .w_full()
            .h(px(TABS))
            .items_center()
            .bg(theme.panel())
            .border_b_1()
            .border_color(theme.line())
            .text_size(px(11.))
            .child(
                div().id(("tabs", id)).flex().flex_1().h_full().min_w_0().overflow_x_scroll().children(tabs.into_iter().zip(unsaved).map(|((i, name, image, path, on), unsaved)| {
                    let tint = if on { theme.text() } else { theme.dim() };
                    div()
                        .id(("tab", i))
                        .group("tab")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .h_full()
                        .px_2()
                        .cursor_pointer()
                        .border_r_1()
                        .border_color(theme.line())
                        .text_color(tint)
                        .when(on, |d| d.bg(theme.canvas_bg()))
                        .hover(|d| d.bg(theme.hover()))
                        .tooltip(ui::icons::tooltip(path.display().to_string(), "", &theme))
                        .child(icon(image).size(px(13.)).text_color(tint))
                        .child(div().max_w(px(180.)).truncate().child(name))
                        .when(unsaved, |d| d.child(div().text_color(theme.warn()).child("●")))
                        .child(
                            div().id(("close-tab", i)).size(px(14.)).flex().items_center().justify_center().invisible().group_hover("tab", |d| d.visible())
                                .hover(|d| d.bg(theme.active()))
                                .child(icon(Icon::Close).size(px(10.)).text_color(tint))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_tab(i, window, cx);
                                })),
                        )
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.go_to_tab(i, cx)))
                        .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab(i, window, cx)))
                })),
            )
            .when(shown, |d| {
                let beside = |mode| cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>| {
                    this.run(Command::Beside(mode), window, cx);
                });
                let other = if self.mode() == EditorMode::Schematic { EditorMode::Pcb } else { EditorMode::Schematic };
                let (image, label) = if other == EditorMode::Pcb { (Icon::Pcb, "Board Beside") } else { (Icon::Schematic, "Schematic Beside") };
                let room = ready && (width == 0. || width > 420.);
                d.when(room, |d| {
                    d.child(button("beside", image, label, "").on_click(beside(other)))
                        .when(self.mode() != EditorMode::Viewer3D, |d| d.child(button("3d-beside", Icon::View3d, "3D View Beside", "").on_click(beside(EditorMode::Viewer3D))))
                })
                .child(button("split-right", Icon::SplitRight, "Split Right", "Ctrl+\\").on_click(cx.listener(|this, _, window, cx| this.run(Command::SplitRight, window, cx))))
                .child(button("split-down", Icon::SplitDown, "Split Down", "Ctrl+Shift+\\").on_click(cx.listener(|this, _, window, cx| this.run(Command::SplitDown, window, cx))))
            })
            .when(split, |d| {
                d.child(button("close-pane", Icon::Close, "Close Pane", "Ctrl+Shift+W").on_click(cx.listener(move |this, _, window, cx| this.close_leaf(id, window, cx))))
            })
    }
}
fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}
impl Sheet {
    fn come_back(&mut self, left: Option<Left>) {
        let Some(Left { camera: (center, scale), chosen }) = left else { return };
        self.view.set_camera(center, scale);
        self.tools.selection = chosen;
        self.stale = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires isolated X display and Blood runtime"]
    fn idle_release_checks_every_pane_and_guest() {
        Application::new().with_assets(crate::ui::icons::Assets).run(|cx| {
            cx.open_window(WindowOptions::default(), |window, cx| {
                let options = Options { started: Instant::now(), path: None, socket: None, timings: false };
                let host = cx.new(|cx| KicadBloodPane::new(options, window, cx));
                let board = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/multiboard_sample/carrier/carrier.kicad_pcb");
                host.update(cx, |p, cx| p.show_beside(Beside::File(board, None), false, window, cx)).unwrap();
                let child = host.read(cx).other_panes().remove(0);
                cx.spawn(async move |cx| {
                    for _ in 0..100 {
                        cx.background_executor().timer(Duration::from_millis(50)).await;
                        if child.update(cx, |p, _| p.sheets.contains_key(&EditorMode::Pcb)).unwrap() {
                            break;
                        }
                    }
                    cx.update(|cx| {
                        let idle = |cx: &mut App| host.update(cx, |p, cx| p.prepare_idle_release(cx));
                        std::thread::scope(|threads| {
                            let (ready, wait) = std::sync::mpsc::channel();
                            let (done, hold) = std::sync::mpsc::channel();
                            threads.spawn(move || {
                                let _turn = crate::engine::try_idle_turn().unwrap();
                                ready.send(()).unwrap();
                                let _ = hold.recv_timeout(Duration::from_secs(2));
                            });
                            wait.recv().unwrap();
                            assert!(!idle(cx));
                            done.send(()).unwrap();
                        });
                        child.update(cx, |p, _| {
                            p.ask(Ask::Property { id: 1, fields: vec![("Value".into(), "old".into())], index: 0 }, "old");
                            let draft = p.prompt.as_mut().unwrap();
                            draft.value = "new".into();
                            draft.typed = true;
                        });
                        assert!(!idle(cx));
                        child.update(cx, |p, _| {
                            assert_eq!(p.prompt.take().unwrap().value, "new");
                            p.board_setup.is_open = true;
                        });
                        assert!(!idle(cx));
                        child.update(cx, |p, _| p.board_setup.is_open = false);
                        let client = child.read(cx).client();
                        assert!(!idle(cx));
                        drop(client);
                        child.update(cx, |p, _| {
                            let mode = EditorMode::Pcb;
                            let doc = &p.sheets[&mode].doc;
                            p.transactions.insert(1, Transaction {
                                actor: "agent".into(), mode, on: doc.handle(), path: doc.path().into(), edits: 0, pending: vec![],
                            });
                        });
                        assert!(!idle(cx));
                        child.update(cx, |p, _| {
                            p.transactions.clear();
                            let s = p.sheets.get_mut(&EditorMode::Pcb).unwrap();
                            s.shared.lease("agent", "Agent", [0., 0., 1., 1.], vec![], "route").unwrap();
                        });
                        assert!(!idle(cx));
                        child.update(cx, |p, _| p.sheets.get_mut(&EditorMode::Pcb).unwrap().shared.coedit.leases.clear());
                        assert!(idle(cx));
                        let dir = tempfile::tempdir().unwrap();
                        host.update(cx, |p, cx| {
                            let file = dir.path().join("unsaved.kicad_mbsch");
                            let guest = crate::editors::split::guest(&file, p.theme, cx).unwrap().unwrap();
                            p.group.put(p.id(), false, Leaf::Guest(guest), cx);
                        });
                        assert!(!idle(cx));
                        cx.quit();
                    }).unwrap();
                }).detach();
                cx.new(|_| EmptyView)
            }).unwrap();
        });
    }

    #[test]
    fn each_library_has_a_tab_of_its_own() {
        let [a, b, c, f] = ["a.kicad_sym", "b.kicad_sym", "c.kicad_sym", "f.kicad_mod"].map(PathBuf::from);
        let mut tabs = Tabs::default();
        let names = |t: &Tabs| (t.all.iter().map(|t| t.path.to_string_lossy()[..1].to_owned()).collect::<String>(), t.at);
        tabs.show_library(EditorMode::Symbol, &a, &[a.clone()]);
        tabs.show_library(EditorMode::Footprint, &f, &[a.clone(), f.clone()]);
        assert_eq!(names(&tabs), ("af".into(), 1));
        // Back to the first, and a new one goes beside it.
        let open = [a.clone(), b.clone(), f.clone()];
        tabs.show_library(EditorMode::Symbol, &a, &open);
        tabs.show_library(EditorMode::Symbol, &b, &open);
        assert_eq!(names(&tabs), ("abf".into(), 1));
        // Saved under another name it keeps its tab.
        tabs.show_library(EditorMode::Symbol, &c, &[a.clone(), c.clone(), f.clone()]);
        assert_eq!(names(&tabs), ("acf".into(), 1));
        tabs.show_library(EditorMode::Footprint, &f, &open);
        assert_eq!(names(&tabs), ("acf".into(), 2));
        // Nothing is chosen while a tab closes.
        tabs.at = usize::MAX;
        tabs.show_library(EditorMode::Symbol, &b, &open);
        assert_eq!(names(&tabs), ("acfb".into(), 3));
    }
}
