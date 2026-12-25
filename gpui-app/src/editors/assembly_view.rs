//! GPUI Multi-Board 3D Assembly view (`.kicad_mbasm`): embeds SexyRendr (`Viewer3dView`)
//! beside an inspector for board instances, 3D placement/rotation transforms, fixed locks,
//! connector mates/standoffs, live collision & pin-alignment checks, undo/redo/save,
//! and jumping straight into any child board's PCB or linked `.kicad_mbsch`.

use super::multiboard::{
    MbAssembly, MbAssemblyEditor, MbCollisionReport, find_blood_cli, resolve_rel,
    run_mb_collisions_for_mates,
};
use crate::{
    theme::Theme,
    ui::{Icon, icon, tooltip},
    viewer3d::{bridge::Board3dSummary, view::Viewer3dView},
};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Render, SharedString,
    Window, canvas, div, prelude::*, px, relative,
};
use std::path::{Path, PathBuf};

/// Events emitted by [`AssemblyView`] to its host pane or split container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssemblyEvent {
    /// Open a child `.kicad_pcb` or linked `.kicad_mbsch` (in a split pane when `beside` is true).
    Open { path: PathBuf, beside: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorTab {
    Instances,
    Mates,
    Checks,
}

const MM_STEPS: &[f64] = &[0.1, 0.5, 1.0, 5.0, 10.0];
const DEG_STEPS: &[f64] = &[1.0, 5.0, 15.0, 45.0, 90.0];

pub struct AssemblyView {
    editor: MbAssemblyEditor,
    viewer3d: Entity<Viewer3dView>,
    theme: Theme,
    focus: FocusHandle,
    tab: InspectorTab,
    step_mm_idx: usize,
    step_deg_idx: usize,
    checking: bool,
    check_seq: u64,
    message: Option<String>,
    /// When the file was last written, as far as this view knows.
    seen: Option<std::time::SystemTime>,
    /// Where the mates put the boards, once that is known.
    poses: Option<MbAssembly>,
    /// Counts the searches for `poses`: a slow old one must not replace a newer answer.
    pose_seq: u64,
    /// Too narrow for the board list beside the 3D picture, so it goes below.
    narrow: bool,
}

/// Below this width the list would leave the 3D picture less room than it takes itself.
const NARROW: f32 = 600.;

impl EventEmitter<AssemblyEvent> for AssemblyView {}

impl Focusable for AssemblyView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Builds a [`Board3dSummary`] from the current in-memory assembly text so SexyRendr reflects
/// unsaved translation/rotation/mate edits live without overwriting the file on disk.
pub(crate) fn summary_for_assembly(editor: &MbAssemblyEditor) -> Board3dSummary {
    let text = editor.assembly.to_sexpr_text();
    let name = assembly_title(&editor.assembly, &editor.path);
    Board3dSummary::from_text_named(&name, &text, Some(editor.path.clone()))
        .unwrap_or_else(|_| Board3dSummary::from_text("(kicad_mbasm (version 20261208))").unwrap())
}

/// Returns a display title for an assembly document.
pub(crate) fn assembly_title(asm: &MbAssembly, path: &Path) -> String {
    if !asm.name.trim().is_empty() {
        asm.name.clone()
    } else {
        path.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Assembly".into())
    }
}

/// Produces an assembly copy with all relative `pcb` and `schematic` paths resolved against
/// `asm.base`, so `blood-kicad-cli multiboard export-step --check-collisions` can run against
/// unsaved edits placed in a temporary file.
pub(crate) fn assembly_with_resolved_paths(asm: &MbAssembly) -> MbAssembly {
    let mut resolved = asm.clone();
    if !resolved.schematic.is_empty() {
        resolved.schematic = resolve_rel(&asm.base, &resolved.schematic)
            .to_string_lossy()
            .into_owned();
    }
    for inst in &mut resolved.instances {
        if !inst.pcb.is_empty() {
            inst.pcb = resolve_rel(&asm.base, &inst.pcb)
                .to_string_lossy()
                .into_owned();
        }
    }
    resolved
}

fn written(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn next_step(idx: usize, steps: &[f64]) -> usize {
    (idx + 1) % steps.len()
}

fn fmt_val(v: f64) -> String {
    let clean = if v.abs() < 1.0e-6 { 0.0 } else { v };
    format!("{clean:.2}")
}

fn invalidate_check_state(
    check_seq: &mut u64,
    checking: &mut bool,
    collisions: &mut Option<MbCollisionReport>,
) {
    *check_seq = check_seq.wrapping_add(1);
    *checking = false;
    *collisions = None;
}

/// Takes the answer of search `seq` when no newer one was started. False when it came too late.
fn take_poses(newest: u64, seq: u64, poses: &mut Option<MbAssembly>, found: Option<MbAssembly>) -> bool {
    if seq == newest {
        *poses = found;
    }
    seq == newest
}

fn finish_check_state(
    check_seq: u64,
    seq: u64,
    checking: &mut bool,
    collisions: &mut Option<MbCollisionReport>,
    message: &mut Option<String>,
    result: Result<MbCollisionReport, String>,
) -> bool {
    if check_seq != seq {
        return false;
    }
    *checking = false;
    match result {
        Ok(report) => {
            let summary = if report.has_violations {
                format!(
                    "{} collision(s), {}/{} pins aligned",
                    report.collisions.len() + report.solid_interferences.len() - report.mated_contacts.len(),
                    report.aligned_pins,
                    report.total_pins
                )
            } else {
                format!(
                    "Clean: 0 collisions ({}/{} pins aligned)",
                    report.aligned_pins, report.total_pins
                )
            };
            *collisions = Some(report);
            *message = Some(summary);
        }
        Err(e) => *message = Some(e),
    }
    true
}

impl AssemblyView {
    /// Opens a `.kicad_mbasm` file as a standalone or embedded GPUI view.
    pub fn open(path: PathBuf, cx: &mut Context<Self>) -> Result<Self, String> {
        Ok(Self::of(MbAssemblyEditor::open(path)?, cx))
    }
    pub fn of(mut editor: MbAssemblyEditor, cx: &mut Context<Self>) -> Self {
        if let Some(first) = editor.assembly.instances.first() {
            editor.selected_instance = Some(first.id.clone());
        }
        if let Some(first) = editor.assembly.mates.first() {
            editor.selected_mate = Some(first.id.clone());
        }
        let summary = summary_for_assembly(&editor);
        let viewer3d = cx.new(|_| Viewer3dView::new(summary));
        // Agents and other windows write these files too.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                if this.update(cx, |this, cx| this.look_at_file(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        let seen = written(&editor.path);
        let mut this = Self {
            editor,
            viewer3d,
            theme: Theme::default(),
            focus: cx.focus_handle(),
            tab: InspectorTab::Instances,
            step_mm_idx: 2,  // 1.0 mm
            step_deg_idx: 2, // 15.0 deg
            checking: false,
            check_seq: 0,
            message: None,
            seen,
            poses: None,
            pose_seq: 0,
            narrow: false,
        };
        this.find_poses(cx);
        this
    }

    /// Finds where the mates put the boards, as a mated board does not stand where its own position says.
    /// It reads the boards, so it does not hold up the window. Only the newest search counts: the boards'
    /// own files can change while the assembly stays the same.
    fn find_poses(&mut self, cx: &mut Context<Self>) {
        self.pose_seq += 1;
        let seq = self.pose_seq;
        let asked = self.editor.assembly.clone();
        let work = cx.background_executor().spawn(async move { crate::editors::multiboard::resolve_assembly_poses(&asked).ok() });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                if take_poses(this.pose_seq, seq, &mut this.poses, found) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Takes over what somebody else wrote, or says so when there are changes here.
    fn look_at_file(&mut self, cx: &mut Context<Self>) {
        let now = written(&self.editor.path);
        if now == self.seen {
            return;
        }
        self.seen = now;
        if !self.editor.changed_on_disk() {
            return;
        }
        if self.editor.dirty {
            self.message = Some("The file has changed on disk, and there are changes here that are not saved. F5 takes the file; Undo then brings these back".into());
        } else if let Err(e) = self.reload(cx) {
            self.message = Some(e);
        } else {
            self.message = Some("Another program changed the file; this is its new state".into());
        }
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.viewer3d.update(cx, |v, cx| {
            v.theme = theme;
            cx.notify();
        });
        cx.notify();
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.viewer3d.update(cx, |v, _| v.hide());
    }

    pub fn path(&self) -> &Path {
        &self.editor.path
    }

    pub fn title(&self) -> String {
        let base = assembly_title(&self.editor.assembly, &self.editor.path);
        if self.editor.dirty {
            format!("{base} *")
        } else {
            base
        }
    }

    pub fn is_unsaved(&self) -> bool {
        self.editor.dirty
    }

    pub fn editor(&self) -> &MbAssemblyEditor {
        &self.editor
    }

    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.editor.save()?;
        self.seen = written(&self.editor.path);
        self.message = Some(format!("Saved {}", self.editor.path.display()));
        cx.notify();
        Ok(())
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let unsaved = self.editor.dirty;
        self.editor.reload()?;
        self.seen = written(&self.editor.path);
        self.sync_viewer(cx);
        // A board may have changed while the assembly's own text did not.
        self.viewer3d.update(cx, |v, cx| v.refresh(cx));
        self.message = Some(if unsaved { "Reloaded from disk. Undo brings back the changes that were not saved" } else { "Reloaded from disk" }.into());
        cx.notify();
        Ok(())
    }

    fn sync_viewer(&mut self, cx: &mut Context<Self>) {
        invalidate_check_state(
            &mut self.check_seq,
            &mut self.checking,
            &mut self.editor.collisions,
        );
        self.find_poses(cx);
        let summary = summary_for_assembly(&self.editor);
        self.viewer3d
            .update(cx, |v, cx| v.sync_board_live(summary, cx));
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.editor.undo() {
            self.message = None;
            self.sync_viewer(cx);
            cx.notify();
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.editor.redo() {
            self.message = None;
            self.sync_viewer(cx);
            cx.notify();
        }
    }

    pub fn nudge_selected_translation(
        &mut self,
        axis: usize,
        delta: f64,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.editor.selected_instance.clone() else { return };
        match self.editor.nudge_instance_translation(&id, axis, delta) {
            Ok(()) => {
                self.message = None;
                self.sync_viewer(cx);
            }
            Err(e) => self.message = Some(e),
        }
        cx.notify();
    }

    pub fn nudge_selected_rotation(&mut self, axis: usize, delta: f64, cx: &mut Context<Self>) {
        let Some(id) = self.editor.selected_instance.clone() else { return };
        match self.editor.nudge_instance_rotation(&id, axis, delta) {
            Ok(()) => {
                self.message = None;
                self.sync_viewer(cx);
            }
            Err(e) => self.message = Some(e),
        }
        cx.notify();
    }

    pub fn detach_selected_instance(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.editor.selected_instance.clone() else { return };
        match self.editor.detach_instance_resolved(&id) {
            Ok(removed) if removed > 0 => {
                self.message = Some(format!(
                    "Detached {removed} incoming mate(s) from '{id}' (solved pose frozen)"
                ));
                self.sync_viewer(cx);
            }
            Ok(_) => {}
            Err(e) => {
                self.message = Some(format!("Cannot detach '{id}': {e}"));
            }
        }
        cx.notify();
    }

    pub fn nudge_selected_mate_offset(&mut self, axis: usize, delta: f64, cx: &mut Context<Self>) {
        let Some(id) = self.editor.selected_mate.clone() else { return };
        let Some(idx) = self.editor.assembly.mate_index(&id) else { return };
        let mut offset = self.editor.assembly.mates[idx].offset;
        offset[axis] += delta;
        if self.editor.set_mate_offset(&id, offset) {
            self.message = None;
            self.sync_viewer(cx);
            cx.notify();
        }
    }

    pub fn nudge_selected_mate_rotate(&mut self, delta: f64, cx: &mut Context<Self>) {
        let Some(id) = self.editor.selected_mate.clone() else { return };
        let Some(idx) = self.editor.assembly.mate_index(&id) else { return };
        let next = (self.editor.assembly.mates[idx].deg + delta) % 360.0;
        if self.editor.set_mate_rotate(&id, next) {
            self.message = None;
            self.sync_viewer(cx);
            cx.notify();
        }
    }

    pub fn toggle_selected_fixed(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.editor.selected_instance.clone() else { return };
        let Some(idx) = self.editor.assembly.instance_index(&id) else { return };
        let next = !self.editor.assembly.instances[idx].fixed;
        self.editor.set_instance_fixed(&id, next);
        self.message = None;
        // A fixed board is one the mates start from.
        self.sync_viewer(cx);
        cx.notify();
    }

    pub fn nudge_selected_standoff(&mut self, delta: f64, cx: &mut Context<Self>) {
        let Some(id) = self.editor.selected_mate.clone() else { return };
        let Some(idx) = self.editor.assembly.mate_index(&id) else { return };
        let next = (self.editor.assembly.mates[idx].standoff + delta).max(0.0);
        self.editor.set_mate_standoff(&id, next);
        self.message = None;
        self.sync_viewer(cx);
        cx.notify();
    }

    pub fn toggle_selected_mate_flip(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.editor.selected_mate.clone() else { return };
        let Some(idx) = self.editor.assembly.mate_index(&id) else { return };
        let next = !self.editor.assembly.mates[idx].flip;
        if self.editor.set_mate_flip(&id, next) {
            self.message = None;
            self.sync_viewer(cx);
            cx.notify();
        }
    }

    pub fn open_instance_pcb(&mut self, instance_id: &str, beside: bool, cx: &mut Context<Self>) {
        match self.editor.resolve_pcb_path(instance_id) {
            Some(path) if path.is_file() => cx.emit(AssemblyEvent::Open { path, beside }),
            Some(path) => self.message = Some(format!("PCB not found: {}", path.display())),
            None => self.message = Some(format!("Instance '{instance_id}' has no PCB path")),
        }
        cx.notify();
    }

    pub fn open_linked_schematic(&mut self, beside: bool, cx: &mut Context<Self>) {
        match self.editor.schematic_path() {
            Some(path) if path.is_file() => cx.emit(AssemblyEvent::Open { path, beside }),
            Some(path) => {
                self.message = Some(format!("Multi-board schematic not found: {}", path.display()))
            }
            None => self.message = Some("No linked .kicad_mbsch in this assembly".into()),
        }
        cx.notify();
    }

    /// Runs `blood-kicad-cli multiboard export-step --check-collisions` off the UI thread.
    pub fn run_collision_check(&mut self, cx: &mut Context<Self>) {
        let Some(cli) = find_blood_cli() else {
            self.message = Some(
                "blood-kicad-cli not found beside the editor (set KICAD_BLOOD_CLI)".into(),
            );
            self.tab = InspectorTab::Checks;
            cx.notify();
            return;
        };
        self.checking = true;
        self.check_seq += 1;
        let seq = self.check_seq;
        self.tab = InspectorTab::Checks;
        self.message = Some("Running 3D collision & pin alignment check…".into());
        let resolved = assembly_with_resolved_paths(&self.editor.assembly);
        let mates = resolved.mates.clone();
        let text = resolved.to_sexpr_text();
        let work = cx.background_executor().spawn(async move {
            let tmp = tempfile::Builder::new()
                .prefix("kb-mbasm-check-")
                .suffix(".kicad_mbasm")
                .tempfile()
                .map_err(|e| format!("Cannot create temp assembly file: {e}"))?;
            std::fs::write(tmp.path(), text)
                .map_err(|e| format!("Cannot write temp assembly file: {e}"))?;
            run_mb_collisions_for_mates(&cli, tmp.path(), &mates)
        });
        cx.spawn(async move |this, cx| {
            let result: Result<MbCollisionReport, String> = work.await;
            let _ = this.update(cx, |this, cx| {
                if finish_check_state(
                    this.check_seq,
                    seq,
                    &mut this.checking,
                    &mut this.editor.collisions,
                    &mut this.message,
                    result,
                ) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let ctrl = k.modifiers.secondary();
        match k.key.as_str() {
            "s" if ctrl => {
                if let Err(err) = self.save(cx) {
                    self.message = Some(err);
                    cx.notify();
                }
            }
            "z" if ctrl && k.modifiers.shift => self.redo(cx),
            "z" if ctrl => self.undo(cx),
            "y" if ctrl => self.redo(cx),
            "f5" => {
                if let Err(err) = self.reload(cx) {
                    self.message = Some(err);
                    cx.notify();
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for AssemblyView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let step_mm = MM_STEPS[self.step_mm_idx];
        let step_deg = DEG_STEPS[self.step_deg_idx];
        let title = self.title();
        let has_schematic = !self.editor.assembly.schematic.is_empty();

        let tool_btn = |id: &'static str,
                        glyph: Icon,
                        label: String,
                        tip: &'static str,
                        key: Option<&'static str>| {
            div()
                .id(id)
                .px_2()
                .py(px(3.))
                .flex()
                .items_center()
                .gap(px(4.))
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
                .child(SharedString::from(label))
        };

        let tab_btn = |id: &'static str, label: &'static str, active: bool, target: InspectorTab| {
            div()
                .id(id)
                .flex_1()
                .py(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(px(11.))
                .bg(if active { t.active() } else { t.panel() })
                .text_color(if active { t.text() } else { t.dim() })
                .border_b_1()
                .border_color(if active { t.accent() } else { t.line() })
                .hover(move |s| s.bg(t.hover()))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window);
                    this.tab = target;
                    cx.notify();
                }))
        };

        let inspector_body = match self.tab {
            InspectorTab::Instances => {
                let selected_id = self.editor.selected_instance.clone();
                let list_rows: Vec<_> = self
                    .editor
                    .assembly
                    .instances
                    .iter()
                    .enumerate()
                    .map(|(i, inst)| {
                        let id = inst.id.clone();
                        let id_open = inst.id.clone();
                        let is_sel = selected_id.as_deref() == Some(inst.id.as_str());
                        let at = self.poses.as_ref().and_then(|p| p.instances.get(i)).map_or(inst.at, |p| p.at);
                        let pose = format!("({}, {}, {}) mm", fmt_val(at[0]), fmt_val(at[1]), fmt_val(at[2]));
                        div()
                            .id(("inst-row", i))
                            .w_full()
                            .px_2()
                            .py(px(5.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .cursor_pointer()
                            .bg(if is_sel { t.active() } else { t.bg() })
                            .border_b_1()
                            .border_color(t.line())
                            .hover(move |s| s.bg(t.hover()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window);
                                this.editor.selected_instance = Some(id.clone());
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_size(px(12.))
                                            .text_color(t.text())
                                            .child(SharedString::from(inst.id.clone()))
                                            .when(inst.fixed, |d| {
                                                d.child(
                                                    icon(Icon::Lock)
                                                        .size(px(11.))
                                                        .text_color(t.warn()),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(t.faint())
                                            .child(SharedString::from(pose)),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("inst-open", i))
                                    .px(px(6.))
                                    .py(px(2.))
                                    .bg(t.raise())
                                    .border_1()
                                    .border_color(t.line())
                                    .text_size(px(10.))
                                    .text_color(t.accent())
                                    .hover(move |s| s.bg(t.hover()))
                                    .tooltip(tooltip("Open child PCB beside", None, t))
                                    .child("PCB")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_instance_pcb(&id_open, true, cx);
                                    })),
                            )
                    })
                    .collect();

                let selected_inst = selected_id
                    .as_deref()
                    .and_then(|id| self.editor.assembly.instance_index(id))
                    .map(|idx| self.editor.assembly.instances[idx].clone());

                let mut panel = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children(list_rows);

                if let Some(inst) = selected_inst {
                    let driving_mate = self.editor.driving_mate(&inst.id).cloned();
                    let axis_row = |label: &'static str,
                                    val: f64,
                                    unit: &'static str,
                                    axis: usize,
                                    is_rot: bool,
                                    step: f64,
                                    disabled: bool| {
                        let minus_id: SharedString =
                            format!("{}-minus-{}", if is_rot { "rot" } else { "pos" }, axis).into();
                        let plus_id: SharedString =
                            format!("{}-plus-{}", if is_rot { "rot" } else { "pos" }, axis).into();
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .py(px(2.))
                            .child(
                                div()
                                    .w(px(64.))
                                    .text_size(px(11.))
                                    .text_color(t.dim())
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(minus_id)
                                            .px(px(7.))
                                            .py(px(1.))
                                            .bg(t.raise())
                                            .border_1()
                                            .border_color(t.line())
                                            .text_color(if disabled { t.faint() } else { t.text() })
                                            .cursor_pointer()
                                            .child("-")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if is_rot {
                                                    this.nudge_selected_rotation(axis, -step, cx);
                                                } else {
                                                    this.nudge_selected_translation(
                                                        axis, -step, cx,
                                                    );
                                                }
                                            })),
                                    )
                                    .child(
                                        div()
                                            .w(px(78.))
                                            .text_size(px(11.))
                                            .text_color(t.text())
                                            .child(SharedString::from(format!(
                                                "{} {unit}",
                                                fmt_val(val)
                                            ))),
                                    )
                                    .child(
                                        div()
                                            .id(plus_id)
                                            .px(px(7.))
                                            .py(px(1.))
                                            .bg(t.raise())
                                            .border_1()
                                            .border_color(t.line())
                                            .text_color(if disabled { t.faint() } else { t.text() })
                                            .cursor_pointer()
                                            .child("+")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if is_rot {
                                                    this.nudge_selected_rotation(axis, step, cx);
                                                } else {
                                                    this.nudge_selected_translation(axis, step, cx);
                                                }
                                            })),
                                    ),
                            )
                    };

                    let mut details = div()
                        .p_2()
                        .bg(t.panel())
                        .border_t_1()
                        .border_color(t.line())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(t.text())
                                        .child(SharedString::from(format!(
                                            "Instance: {}",
                                            inst.id
                                        ))),
                                )
                                .child(
                                    div()
                                        .id("toggle-fixed")
                                        .px_2()
                                        .py(px(2.))
                                        .cursor_pointer()
                                        .bg(t.raise())
                                        .border_1()
                                        .border_color(t.line())
                                        .text_size(px(10.))
                                        .text_color(if inst.fixed {
                                            t.warn()
                                        } else {
                                            t.text()
                                        })
                                        .child(if inst.fixed { "Fixed" } else { "Movable" })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_selected_fixed(cx);
                                        })),
                                ),
                        );

                    if let Some(mate) = driving_mate {
                        details = details
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .py(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(t.accent())
                                            .child(SharedString::from(format!(
                                                "Mated via {} (mate-local)",
                                                mate.id
                                            ))),
                                    )
                                    .child(
                                        div()
                                            .id("detach-mate")
                                            .px_2()
                                            .py(px(1.))
                                            .cursor_pointer()
                                            .bg(t.raise())
                                            .border_1()
                                            .border_color(t.line())
                                            .text_size(px(10.))
                                            .text_color(t.warn())
                                            .child("Detach")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.detach_selected_instance(cx);
                                            })),
                                    ),
                            )
                            .child(axis_row(
                                "Mate X",
                                mate.offset[0],
                                "mm",
                                0,
                                false,
                                step_mm,
                                inst.fixed,
                            ))
                            .child(axis_row(
                                "Mate Y",
                                mate.offset[1],
                                "mm",
                                1,
                                false,
                                step_mm,
                                inst.fixed,
                            ))
                            .child(axis_row(
                                "Standoff",
                                mate.standoff,
                                "mm",
                                2,
                                false,
                                step_mm,
                                inst.fixed,
                            ))
                            .child(axis_row(
                                "Mate RZ",
                                mate.deg,
                                "°",
                                2,
                                true,
                                step_deg,
                                inst.fixed,
                            ));
                    } else {
                        details = details
                            .child(axis_row("X", inst.at[0], "mm", 0, false, step_mm, inst.fixed))
                            .child(axis_row("Y", inst.at[1], "mm", 1, false, step_mm, inst.fixed))
                            .child(axis_row("Z", inst.at[2], "mm", 2, false, step_mm, inst.fixed))
                            .child(axis_row("RX", inst.deg[0], "°", 0, true, step_deg, inst.fixed))
                            .child(axis_row("RY", inst.deg[1], "°", 1, true, step_deg, inst.fixed))
                            .child(axis_row("RZ", inst.deg[2], "°", 2, true, step_deg, inst.fixed));
                    }

                    panel = panel.child(
                        details.child(
                            div()
                                .pt_1()
                                .text_size(px(10.))
                                .text_color(t.faint())
                                .child(SharedString::from(format!("PCB: {}", inst.pcb))),
                        ),
                    );
                }
                panel
            }
            InspectorTab::Mates => {
                let selected_mate = self.editor.selected_mate.clone();
                let mate_rows: Vec<_> = self
                    .editor
                    .assembly
                    .mates
                    .iter()
                    .enumerate()
                    .map(|(i, m)| {
                        let id = m.id.clone();
                        let is_sel = selected_mate.as_deref() == Some(m.id.as_str());
                        let pair = format!(
                            "{}:{} ↔ {}:{}",
                            m.from_instance, m.from_connector, m.to_instance, m.to_connector
                        );
                        let meta = format!(
                            "standoff {} mm · {} · {}°",
                            fmt_val(m.standoff),
                            if m.flip { "flipped" } else { "upright" },
                            fmt_val(m.deg)
                        );
                        div()
                            .id(("mate-row", i))
                            .w_full()
                            .px_2()
                            .py(px(5.))
                            .flex()
                            .flex_col()
                            .cursor_pointer()
                            .bg(if is_sel { t.active() } else { t.bg() })
                            .border_b_1()
                            .border_color(t.line())
                            .hover(move |s| s.bg(t.hover()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window);
                                this.editor.selected_mate = Some(id.clone());
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(t.text())
                                    .child(SharedString::from(pair)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(t.faint())
                                    .child(SharedString::from(meta)),
                            )
                    })
                    .collect();

                let sel_mate = selected_mate
                    .as_deref()
                    .and_then(|id| self.editor.assembly.mate_index(id))
                    .map(|idx| self.editor.assembly.mates[idx].clone());

                let mut panel = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children(mate_rows);

                if let Some(mate) = sel_mate {
                    panel = panel.child(
                        div()
                            .p_2()
                            .bg(t.panel())
                            .border_t_1()
                            .border_color(t.line())
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(t.dim())
                                            .child("Standoff"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id("standoff-minus")
                                                    .px(px(7.))
                                                    .py(px(1.))
                                                    .bg(t.raise())
                                                    .border_1()
                                                    .border_color(t.line())
                                                    .cursor_pointer()
                                                    .child("-")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.nudge_selected_standoff(-step_mm, cx);
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .w(px(72.))
                                                    .text_size(px(11.))
                                                    .child(SharedString::from(format!(
                                                        "{} mm",
                                                        fmt_val(mate.standoff)
                                                    ))),
                                            )
                                            .child(
                                                div()
                                                    .id("standoff-plus")
                                                    .px(px(7.))
                                                    .py(px(1.))
                                                    .bg(t.raise())
                                                    .border_1()
                                                    .border_color(t.line())
                                                    .cursor_pointer()
                                                    .child("+")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.nudge_selected_standoff(step_mm, cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(t.dim())
                                            .child("Offset X"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id("mate-ox-minus")
                                                    .px(px(7.))
                                                    .py(px(1.))
                                                    .bg(t.raise())
                                                    .border_1()
                                                    .border_color(t.line())
                                                    .cursor_pointer()
                                                    .child("-")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.nudge_selected_mate_offset(
                                                            0, -step_mm, cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .w(px(72.))
                                                    .text_size(px(11.))
                                                    .child(SharedString::from(format!(
                                                        "{} mm",
                                                        fmt_val(mate.offset[0])
                                                    ))),
                                            )
                                            .child(
                                                div()
                                                    .id("mate-ox-plus")
                                                    .px(px(7.))
                                                    .py(px(1.))
                                                    .bg(t.raise())
                                                    .border_1()
                                                    .border_color(t.line())
                                                    .cursor_pointer()
                                                    .child("+")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.nudge_selected_mate_offset(
                                                            0, step_mm, cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(t.dim())
                                            .child("Offset Y"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id("mate-oy-minus")
                                                    .px(px(7.))
                                                    .py(px(1.))
                                                    .bg(t.raise())
                                                    .border_1()
                                                    .border_color(t.line())
                                                    .cursor_pointer()
                                                    .child("-")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.nudge_selected_mate_offset(
                                                            1, -step_mm, cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .w(px(72.))
                                                    .text_size(px(11.))
                                                    .child(SharedString::from(format!(
                                                        "{} mm",
                                                        fmt_val(mate.offset[1])
                                                    ))),
                                            )
                                            .child(
                                                div()
                                                    .id("mate-oy-plus")
                                                    .px(px(7.))
                                                    .py(px(1.))
                                                    .bg(t.raise())
                                                    .border_1()
                                                    .border_color(t.line())
                                                    .cursor_pointer()
                                                    .child("+")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.nudge_selected_mate_offset(
                                                            1, step_mm, cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(t.dim())
                                            .child("Rotate"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id("mate-rot-minus")
                                                    .px(px(7.))
                                                    .py(px(1.))
                                                    .bg(t.raise())
                                                    .border_1()
                                                    .border_color(t.line())
                                                    .cursor_pointer()
                                                    .child("-")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.nudge_selected_mate_rotate(
                                                            -step_deg, cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .w(px(72.))
                                                    .text_size(px(11.))
                                                    .child(SharedString::from(format!(
                                                        "{} °",
                                                        fmt_val(mate.deg)
                                                    ))),
                                            )
                                            .child(
                                                div()
                                                    .id("mate-rot-plus")
                                                    .px(px(7.))
                                                    .py(px(1.))
                                                    .bg(t.raise())
                                                    .border_1()
                                                    .border_color(t.line())
                                                    .cursor_pointer()
                                                    .child("+")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.nudge_selected_mate_rotate(
                                                            step_deg, cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(t.dim())
                                            .child("Orientation"),
                                    )
                                    .child(
                                        div()
                                            .id("mate-flip")
                                            .px_2()
                                            .py(px(2.))
                                            .bg(t.raise())
                                            .border_1()
                                            .border_color(t.line())
                                            .cursor_pointer()
                                            .text_size(px(10.))
                                            .child(if mate.flip {
                                                "Flipped (face-to-face)"
                                            } else {
                                                "Upright"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_selected_mate_flip(cx);
                                            })),
                                    ),
                            ),
                    );
                }
                panel
            }
            InspectorTab::Checks => {
                let mut panel = div().p_2().flex().flex_col().gap_2().flex_1().min_h_0();
                if self.checking {
                    panel = panel.child(
                        div()
                            .text_size(px(11.))
                            .text_color(t.dim())
                            .child("Checking 3D clearances and mated pin alignment…"),
                    );
                } else if let Some(report) = &self.editor.collisions {
                    let status_color = if report.has_violations { t.warn() } else { t.accent() };
                    panel = panel
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(11.))
                                .text_color(status_color)
                                .child(
                                    icon(if report.has_violations {
                                        Icon::Warning
                                    } else {
                                        Icon::Check
                                    })
                                    .size(px(13.))
                                    .text_color(status_color),
                                )
                                .child(SharedString::from(format!(
                                    "Pins aligned: {}/{} (max {:.3} mm)",
                                    report.aligned_pins,
                                    report.total_pins,
                                    report.max_lateral_error_mm
                                ))),
                        )
                        .children(report.collisions.iter().map(|c| {
                            div()
                                .p_1()
                                .bg(t.raise())
                                .border_1()
                                .border_color(t.warn())
                                .text_size(px(10.))
                                .text_color(t.warn())
                                .child(SharedString::from(format!(
                                    "{}:{} ↔ {}:{} ({:.2} mm)",
                                    c.first_instance,
                                    c.first_component,
                                    c.second_instance,
                                    c.second_component,
                                    c.clearance_mm
                                )))
                        }))
                        .children(report.solid_interferences.iter().map(|line| {
                            let line = match line.strip_prefix("Assembly collision:") {
                                Some(pair) if report.mated_contacts.contains(line) => {
                                    format!("Mated connectors touch, as meant: {}", pair.split('(').next().unwrap_or(pair).trim())
                                }
                                _ => line.clone(),
                            };
                            div()
                                .p_1()
                                .bg(t.raise())
                                .border_1()
                                .border_color(t.line())
                                .text_size(px(10.))
                                .text_color(t.dim())
                                .child(SharedString::from(line))
                        }));
                } else {
                    panel = panel.child(
                        div()
                            .text_size(px(11.))
                            .text_color(t.faint())
                            .child("Run Collisions to inspect 3D clearances and mated pin alignment."),
                    );
                }
                panel
            }
        };

        let narrow = self.narrow;
        let me = cx.weak_entity();
        let measure = canvas(
            move |b, _, cx| {
                let now = f32::from(b.size.width) < NARROW;
                if now != narrow {
                    cx.defer(move |cx| {
                        let _ = me.update(cx, |this, cx| {
                            this.narrow = now;
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        );

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg())
            .text_color(t.text())
            .text_size(px(12.))
            .child(measure.absolute().size_full())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .bg(t.panel())
                    .border_b_1()
                    .border_color(t.line())
                    .child(icon(Icon::View3d).size(px(14.)).text_color(t.accent()))
                    .child(SharedString::from(title))
                    .child(div().flex_1())
                    .child(
                        tool_btn("asm-save", Icon::Save, "Save".into(), "Save Assembly", Some("Ctrl+S"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Err(e) = this.save(cx) {
                                    this.message = Some(e);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        tool_btn("asm-undo", Icon::Undo, "Undo".into(), "Undo", Some("Ctrl+Z"))
                            .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                    )
                    .child(
                        tool_btn("asm-redo", Icon::Redo, "Redo".into(), "Redo", Some("Ctrl+Y"))
                            .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
                    )
                    .child(
                        tool_btn(
                            "asm-step-mm",
                            Icon::Refresh,
                            format!("Δ{}mm", fmt_val(step_mm)),
                            "Cycle translation step",
                            None,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step_mm_idx = next_step(this.step_mm_idx, MM_STEPS);
                            cx.notify();
                        })),
                    )
                    .child(
                        tool_btn(
                            "asm-step-deg",
                            Icon::Refresh,
                            format!("Δ{}°", fmt_val(step_deg)),
                            "Cycle rotation step",
                            None,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step_deg_idx = next_step(this.step_deg_idx, DEG_STEPS);
                            cx.notify();
                        })),
                    )
                    .child(
                        tool_btn(
                            "asm-check",
                            Icon::Drc,
                            "Collisions".into(),
                            "Run 3D collision & pin alignment check",
                            None,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.run_collision_check(cx))),
                    )
                    .when(has_schematic, |d| {
                        d.child(
                            tool_btn(
                                "asm-open-mbsch",
                                Icon::Hierarchy,
                                "Schematic".into(),
                                "Open linked multi-board schematic beside",
                                None,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_linked_schematic(true, cx);
                            })),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .map(|d| if narrow { d.flex_col() } else { d.flex_row() })
                    .child(div().flex_1().min_w_0().min_h_0().child(self.viewer3d.clone()))
                    .child(
                        div()
                            .map(|d| if narrow { d.w_full().h(relative(0.45)).border_t_1() } else { d.w(px(300.)).border_l_1() })
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .bg(t.bg())
                            .border_color(t.line())
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .child(tab_btn(
                                        "tab-instances",
                                        "Boards",
                                        self.tab == InspectorTab::Instances,
                                        InspectorTab::Instances,
                                    ))
                                    .child(tab_btn(
                                        "tab-mates",
                                        "Mates",
                                        self.tab == InspectorTab::Mates,
                                        InspectorTab::Mates,
                                    ))
                                    .child(tab_btn(
                                        "tab-checks",
                                        "Checks",
                                        self.tab == InspectorTab::Checks,
                                        InspectorTab::Checks,
                                    )),
                            )
                            .child(div().id("asm-inspector").flex_1().min_h_0().overflow_y_scroll().child(inspector_body)),
                    ),
            )
            .when_some(self.message.clone(), |d, msg| {
                d.child(
                    div()
                        .px_3()
                        .py_1()
                        .bg(t.panel())
                        .border_t_1()
                        .border_color(t.line())
                        .text_size(px(11.))
                        .text_color(t.dim())
                        .child(SharedString::from(msg)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::multiboard::{MbInstance, read_assembly};

    #[test]
    fn assembly_with_resolved_paths_turns_relative_entries_into_absolute() {
        let mut asm = MbAssembly {
            name: "Stack".into(),
            schematic: "sys.kicad_mbsch".into(),
            base: PathBuf::from("/workspace/proj"),
            instances: vec![MbInstance {
                id: "main".into(),
                pcb: "boards/main.kicad_pcb".into(),
                ..MbInstance::default()
            }],
            ..MbAssembly::default()
        };
        let resolved = assembly_with_resolved_paths(&asm);
        assert_eq!(
            PathBuf::from(&resolved.schematic),
            PathBuf::from("/workspace/proj/sys.kicad_mbsch")
        );
        assert_eq!(
            PathBuf::from(&resolved.instances[0].pcb),
            PathBuf::from("/workspace/proj/boards/main.kicad_pcb")
        );
        // Round-trip through S-expr preserves the resolved paths for CLI collision checks.
        let reparsed = read_assembly(&resolved.to_sexpr_text()).unwrap();
        assert_eq!(reparsed.instances[0].pcb, resolved.instances[0].pcb);

        // Title falls back to file stem when name is blank.
        assert_eq!(assembly_title(&asm, Path::new("/workspace/proj/stack.kicad_mbasm")), "Stack");
        asm.name.clear();
        assert_eq!(assembly_title(&asm, Path::new("/workspace/proj/stack.kicad_mbasm")), "stack");
    }

    #[test]
    fn summary_for_assembly_marks_multiboard_and_steps_wrap() {
        let dir = std::env::temp_dir().join(format!("kb-asm-view-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("demo.kicad_mbasm");
        std::fs::write(
            &path,
            "(kicad_mbasm\n  (version 20261208)\n  (name \"Demo\")\n  (board_instance \"b1\"\n    (pcb \"b1.kicad_pcb\")\n    (fixed no)\n    (translation 0 0 0)\n    (rotation 0 0 0)\n  )\n)\n",
        )
        .unwrap();

        let ed = MbAssemblyEditor::open(path).unwrap();
        let summary = summary_for_assembly(&ed);
        assert!(summary.is_multiboard_assembly());
        assert_eq!(next_step(MM_STEPS.len() - 1, MM_STEPS), 0);
        assert_eq!(next_step(DEG_STEPS.len() - 1, DEG_STEPS), 0);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_slow_old_search_does_not_replace_newer_poses() {
        // The same assembly asked twice, as its board's file changed in between.
        let at = |x: f64| {
            let mut asm = MbAssembly::default();
            asm.instances.push(MbInstance { at: [x, 0., 0.], ..MbInstance::default() });
            Some(asm)
        };
        let mut poses = None;
        assert!(take_poses(2, 2, &mut poses, at(20.)));
        assert!(!take_poses(2, 1, &mut poses, at(10.)));
        assert_eq!(poses.unwrap().instances[0].at[0], 20.);
    }

    #[test]
    fn geometry_change_invalidates_inflight_and_completed_collision_reports() {
        let mut seq = 1u64;
        let mut checking = true;
        let mut report: Option<MbCollisionReport> = None;
        let mut msg: Option<String> = Some("Running 3D collision & pin alignment check…".into());

        // Board nudged into collision while seq=1 check is still running.
        invalidate_check_state(&mut seq, &mut checking, &mut report);
        assert_eq!(seq, 2);
        assert!(!checking);
        assert!(report.is_none());

        // Delayed Clean result from seq=1 must be discarded.
        let clean = MbCollisionReport {
            aligned_pins: 4,
            total_pins: 4,
            has_violations: false,
            ..MbCollisionReport::default()
        };
        assert!(!finish_check_state(seq, 1, &mut checking, &mut report, &mut msg, Ok(clean)));
        assert!(report.is_none());

        // Fresh collision result for seq=2 is accepted, then cleared on next geometry change.
        let dirty = MbCollisionReport {
            aligned_pins: 2,
            total_pins: 4,
            has_violations: true,
            ..MbCollisionReport::default()
        };
        assert!(finish_check_state(seq, 2, &mut checking, &mut report, &mut msg, Ok(dirty)));
        assert!(report.as_ref().is_some_and(|r| r.has_violations));

        invalidate_check_state(&mut seq, &mut checking, &mut report);
        assert_eq!(seq, 3);
        assert!(report.is_none());
    }

    #[test]
    fn public_sample_standoff_and_offset_edits_update_inspector_and_preview() {
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../examples/multiboard_sample/system.kicad_mbasm");
        if !sample.is_file() {
            return;
        }
        let mut ed = MbAssemblyEditor::open(sample).unwrap();
        let before = summary_for_assembly(&ed);
        // daughter is driven by MATE_J1; nudging Z updates standoff and changes preview summary.
        ed.nudge_instance_translation("daughter", 2, 2.5).unwrap();
        assert!((ed.assembly.mates[0].standoff - 12.5).abs() < 1e-9);
        let after = summary_for_assembly(&ed);
        assert_ne!(before, after);
        assert!(ed.assembly.to_sexpr_text().contains("(standoff 12.5)"));
    }

    #[test]
    fn public_sample_detach_freezes_solved_pose_and_declines_when_unresolvable() {
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../examples/multiboard_sample/system.kicad_mbasm");
        if !sample.is_file() {
            return;
        }
        let mut ed = MbAssemblyEditor::open(sample).unwrap();
        // Change standoff from 10 to 12 on daughter, then detach via the UI button's helper.
        ed.nudge_instance_translation("daughter", 2, 2.0).unwrap();
        assert!((ed.assembly.mates[0].standoff - 12.0).abs() < 1e-9);
        let removed = ed.detach_instance_resolved("daughter").unwrap();
        assert_eq!(removed, 1);
        assert!(ed.assembly.mates.is_empty());
        // Carrier thickness 1.6 + standoff 12.0 = 13.6 mm (not stored Z=10).
        let daughter = &ed.assembly.instances[1];
        assert!((daughter.at[0] - 15.0).abs() < 1e-6);
        assert!((daughter.at[1] - (-10.0)).abs() < 1e-6);
        assert!((daughter.at[2] - 13.6).abs() < 1e-6);

        // Single Undo restores both the original stored Z=10 and MATE_J1.
        assert!(ed.undo());
        assert_eq!(ed.assembly.mates.len(), 1);
        assert!((ed.assembly.instances[1].at[2] - 10.0).abs() < 1e-6);

        // Unresolvable PCB declines Detach without dropping the mate.
        ed.assembly.instances[1].pcb = "missing/board.kicad_pcb".into();
        assert!(ed.detach_instance_resolved("daughter").is_err());
        assert_eq!(ed.assembly.mates.len(), 1);
    }
}
