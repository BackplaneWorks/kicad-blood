//! GPUI Multi-Board 3D Assembly view (`.kicad_mbasm`): embeds SexyRendr (`Viewer3dView`)
//! beside an inspector for board instances, 3D placement/rotation transforms, fixed locks,
//! connector mates/standoffs, live collision & pin-alignment checks, undo/redo/save,
//! and jumping straight into any child board's PCB or linked `.kicad_mbsch`.

use super::multiboard::{
    MbAssembly, MbAssemblyEditor, MbCollisionReport, MbInstance, MbMate, MbValue, export_mb_step, find_blood_cli, mate_connectors,
    new_mate, resolve_rel, run_mb_collisions_for_mates,
};
use super::board_setup::{Clip, TextBox};
use super::multiboard_view::{lit, typed};
use super::pane::live_probe::ProbeEvent;
use crate::{
    theme::Theme,
    ui::{Icon, icon, tooltip},
    viewer3d::{bridge::Board3dSummary, view::Viewer3dView},
};
use gpui::{
    App, ClipboardItem, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, Render, SharedString,
    PathPromptOptions, Stateful, Div, Window, canvas, div, prelude::*, px, relative,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// Events emitted by [`AssemblyView`] to its host pane or split container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssemblyEvent {
    /// Open a child `.kicad_pcb` or linked `.kicad_mbsch` (in a split pane when `beside` is true).
    Open { path: PathBuf, beside: bool },
    /// A mate or a collision was chosen: these are its parts on the boards. Nothing, when it no longer is.
    Probe { events: Vec<ProbeEvent> },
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
    typing: Option<(MbValue, TextBox)>,
    mating: Option<Mating>,
    exporting: bool,
    /// What is chosen here and what another view points at, on the boards.
    own: Vec<ProbeEvent>,
    /// The mate that `own` is about.
    own_mate: Option<String>,
    heard: Option<(EntityId, Vec<ProbeEvent>)>,
    lit: Lit,
    ime_marked_utf16: usize,
}

/// The boards and mates, by their places in the assembly, that are pointed at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Lit {
    boards: BTreeSet<usize>,
    mates: BTreeSet<usize>,
}

/// What `events` are about: a board by anything on it, a mate by one of its connectors.
fn lit_by<'a>(a: &MbAssembly, events: impl IntoIterator<Item = &'a ProbeEvent>) -> Lit {
    let mut out = Lit::default();
    for e in events {
        for (i, inst) in a.instances.iter().enumerate().filter(|(_, i)| lit::about(e, &a.base, &[&i.pcb])) {
            out.boards.insert(i);
            let on = |part: &String| e.references.contains(part) || e.pins.iter().any(|p| p.0 == *part);
            let ends = |m: &MbMate| (m.from_instance == inst.id && on(&m.from_connector)) || (m.to_instance == inst.id && on(&m.to_connector));
            out.mates.extend(a.mates.iter().enumerate().filter(|(_, m)| ends(m)).map(|(k, _)| k));
        }
    }
    out
}

/// Both connectors of a mate, unless it is gone.
fn of_mate(a: &MbAssembly, id: Option<&str>) -> Vec<ProbeEvent> {
    let mate = id.and_then(|m| a.mate_index(m)).map(|i| &a.mates[i]);
    mate.map_or(vec![], |m| point_out(a, &[(&m.from_instance, &m.from_connector), (&m.to_instance, &m.to_connector)]))
}

/// The event for each board of these parts, given as the board and the reference.
fn point_out(a: &MbAssembly, parts: &[(&str, &str)]) -> Vec<ProbeEvent> {
    let mut events = vec![];
    for (board, part) in parts {
        if let Some(i) = a.instance_index(board) {
            lit::add(&mut events, &a.base, &[&a.instances[i].pcb], &[part], &[]);
        }
    }
    events
}

/// A mate being made: one connector is chosen after the other.
#[derive(Default)]
struct Mating {
    /// The boards and their connectors, once the boards are read.
    offers: Option<Vec<(String, Vec<String>)>>,
    first: Option<(String, String)>,
}

/// What was typed for a value: a length in mm or with its unit, or an angle in degrees.
fn number(text: &str, angle: bool) -> Result<f64, String> {
    let text = text.trim().replace('−', "-");
    if !angle {
        return crate::engine::length(&text);
    }
    let v = text.trim_end_matches('°').trim().parse().ok().filter(|v: &f64| v.is_finite());
    v.ok_or_else(|| format!("{text} is not an angle"))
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

/// How a file is named in a file that lies in `base`: with `/`, and `..` where needed. Both are absolute.
fn seen_from(base: &Path, path: &Path) -> String {
    let (a, b): (Vec<_>, Vec<_>) = (path.components().collect(), base.components().collect());
    let same = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    if same == 0 {
        return path.to_string_lossy().into_owned();
    }
    let up = b[same..].iter().map(|_| "..".to_owned());
    let down = a[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned());
    up.chain(down).collect::<Vec<_>>().join("/")
}

/// Where the arc from `a` over `m` to `b` reaches farthest right, up, left and down, if it does so between its ends.
fn arc_reach([a, m, b]: [[f64; 2]; 3]) -> Vec<[f64; 2]> {
    // Seen from `a`, which keeps the numbers small.
    let ([mx, my], [bx, by]) = ([m[0] - a[0], m[1] - a[1]], [b[0] - a[0], b[1] - a[1]]);
    let d = 2. * (mx * by - my * bx);
    if d.abs() < 1e-9 {
        return vec![];
    }
    let (mm, bb) = (mx * mx + my * my, bx * bx + by * by);
    let (cx, cy) = ((by * mm - my * bb) / d, (mx * bb - bx * mm) / d);
    let r = cx.hypot(cy);
    // A point of the circle is on the arc when it lies on the same side of the chord as `m`.
    let side = |x: f64, y: f64| bx * y - by * x;
    [[r, 0.], [0., r], [-r, 0.], [0., -r]]
        .into_iter()
        .map(|[x, y]| [cx + x, cy + y])
        .filter(|&[x, y]| side(x, y) * side(mx, my) > 0.)
        .map(|[x, y]| [a[0] + x, a[1] + y])
        .collect()
}

/// The box around a board's outline, as left, top, right and bottom on the board.
fn outline(pcb: &Path) -> Result<Option<[f64; 4]>, String> {
    let text = std::fs::read_to_string(pcb).map_err(|e| format!("Cannot read {}: {e}", pcb.display()))?;
    let root = super::sexpr::parse(&text).map_err(|e| format!("Cannot read {}: {e}", pcb.display()))?;
    if root.key() != "kicad_pcb" {
        return Err(format!("{} is not a board", pcb.display()));
    }
    let mut points = vec![];
    for shape in root.items().iter().filter(|s| s.key().starts_with("gr_") && s.get("layer").is_some_and(|l| l.arg(0) == "Edge.Cuts")) {
        if let (Some(c), Some(e)) = (shape.xy("center"), shape.xy("end")) {
            let r = (e[0] - c[0]).hypot(e[1] - c[1]);
            points.extend([[c[0] - r, c[1] - r], [c[0] + r, c[1] + r]]);
            continue;
        }
        // The corners of an outline drawn as one shape can be arcs too.
        let pts = shape.get("pts");
        for part in std::iter::once(shape).chain(pts.into_iter().flat_map(|p| p.all("arc"))) {
            let on = ["start", "mid", "end"].map(|k| part.xy(k));
            points.extend(on.iter().flatten());
            if let [Some(a), Some(m), Some(b)] = on {
                points.extend(arc_reach([a, m, b]));
            }
        }
        let corners = pts.into_iter().flat_map(|p| p.all("xy"));
        points.extend(corners.filter_map(|p| Some([p.num(0)?, p.num(1)?])));
    }
    Ok(points.into_iter().map(|[x, y]| [x, y, x, y]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]))
}

/// Where a new board goes: right of all others, its lower edge in line with theirs.
fn free_place(asm: &MbAssembly, new: Option<[f64; 4]>) -> [f64; 3] {
    let (mut right, mut low) = (f64::NEG_INFINITY, f64::INFINITY);
    for inst in &asm.instances {
        let Ok(Some([x0, y0, x1, y1])) = outline(&resolve_rel(&asm.base, &inst.pcb)) else { continue };
        let m = super::multiboard::world_transform_rows(inst);
        // Up is positive here and negative on a board.
        for (x, y) in [(x0, -y0), (x1, -y0), (x0, -y1), (x1, -y1)] {
            right = right.max(m[0][0] * x + m[0][1] * y + m[0][3]);
            low = low.min(m[1][0] * x + m[1][1] * y + m[1][3]);
        }
    }
    let round = |v: f64| (v * 100.).round() / 100. + 0.;
    match new {
        Some([x0, _, _, y1]) if right.is_finite() => [round(right + 10. - x0), round(low + y1), 0.],
        Some([x0, _, _, y1]) => [round(-x0), round(y1), 0.],
        None => [if right.is_finite() { round(right + 10.) } else { 0. }, 0., 0.],
    }
}

/// A new instance of the board `chosen` (or the board of that project). It reads all boards of the assembly.
fn new_instance(asm: &MbAssembly, chosen: &Path) -> Result<MbInstance, String> {
    if chosen.extension().is_none_or(|e| e != "kicad_pcb" && e != "kicad_pro") {
        return Err("Choose a board (.kicad_pcb) or a project (.kicad_pro)".into());
    }
    let pcb = chosen.with_extension("kicad_pcb");
    if !pcb.is_file() {
        return Err(format!("{} has no board", chosen.display()));
    }
    let shape = outline(&pcb)?;
    // The linked schematic knows the board under a name; the engine looks parts up by it.
    let same = |a: &Path| matches!((a.canonicalize(), pcb.canonicalize()), (Ok(a), Ok(b)) if a == b);
    let linked = (!asm.schematic.is_empty()).then(|| super::multiboard::load_schematic(&resolve_rel(&asm.base, &asm.schematic)).ok()).flatten();
    let module = linked.and_then(|s| s.modules.iter().find(|m| !m.pcb.is_empty() && same(&resolve_rel(&s.base, &m.pcb))).map(|m| m.id.clone()));
    let stem = module.clone().unwrap_or_else(|| pcb.file_stem().unwrap_or_default().to_string_lossy().into_owned());
    // One board can be in an assembly more than once.
    let id = (1..).map(|n| if n == 1 { stem.clone() } else { format!("{stem}_{n}") }).find(|id| asm.instance_index(id).is_none()).unwrap_or_default();
    Ok(MbInstance { id, module: module.unwrap_or_default(), pcb: seen_from(&asm.base, &pcb), at: free_place(asm, shape), ..MbInstance::default() })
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
        editor.select_what_is_there();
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
            typing: None,
            mating: None,
            exporting: false,
            own: vec![],
            own_mate: None,
            heard: None,
            lit: Lit::default(),
            ime_marked_utf16: 0,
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
        self.commit(cx)?;
        self.editor.save()?;
        self.seen = written(&self.editor.path);
        self.message = Some(format!("Saved {}", self.editor.path.display()));
        cx.notify();
        Ok(())
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let unsaved = self.editor.dirty;
        self.editor.reload()?;
        (self.typing, self.mating) = (None, None);
        self.seen = written(&self.editor.path);
        self.sync_viewer(cx);
        // A board may have changed while the assembly's own text did not.
        self.viewer3d.update(cx, |v, cx| v.refresh(cx));
        self.message = Some(if unsaved { "Reloaded from disk. Undo brings back the changes that were not saved" } else { "Reloaded from disk" }.into());
        cx.notify();
        Ok(())
    }

    fn sync_viewer(&mut self, cx: &mut Context<Self>) {
        self.editor.select_what_is_there();
        self.point_again(cx);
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
        self.typing = None;
        if self.editor.undo() {
            self.message = None;
            self.sync_viewer(cx);
            cx.notify();
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        if self.editor.redo() {
            self.message = None;
            self.sync_viewer(cx);
            cx.notify();
        }
    }

    /// Points at these parts and pins in the views of their boards.
    fn point_at(&mut self, events: Vec<ProbeEvent>, cx: &mut Context<Self>) {
        self.own_mate = None;
        if events.is_empty() && self.own.is_empty() {
            return;
        }
        self.own = events;
        self.relight();
        cx.emit(AssemblyEvent::Probe { events: self.own.clone() });
        cx.notify();
    }

    /// What is chosen here, for a view that comes up later.
    pub fn pointed_at(&self) -> &[ProbeEvent] {
        &self.own
    }

    /// Another view points at something. Only the one that did so last can take it back.
    pub fn receive_probe(&mut self, source: EntityId, events: &[ProbeEvent], cx: &mut Context<Self>) {
        let nothing = events.iter().all(|e| e.references.is_empty() && e.pins.is_empty() && e.nets.is_empty());
        if nothing && self.heard.as_ref().is_none_or(|h| h.0 != source) {
            return;
        }
        self.heard = (!nothing).then(|| (source, events.to_vec()));
        if self.relight() {
            cx.notify();
        }
    }

    fn relight(&mut self) -> bool {
        let new = lit_by(&self.editor.assembly, self.own.iter().chain(self.heard.iter().flat_map(|h| &h.1)));
        std::mem::replace(&mut self.lit, new) != self.lit
    }

    fn point_at_mate(&mut self, cx: &mut Context<Self>) {
        let mate = self.editor.selected_mate.clone();
        self.point_at(of_mate(&self.editor.assembly, mate.as_deref()), cx);
        self.own_mate = mate;
    }

    /// After an edit a mate that is gone is no longer pointed at, nor what a check found before it.
    fn point_again(&mut self, cx: &mut Context<Self>) {
        let mate = self.own_mate.take();
        let events = of_mate(&self.editor.assembly, mate.as_deref());
        if events != self.own {
            self.point_at(events, cx);
        }
        self.own_mate = mate;
        self.relight();
    }

    /// Shows what an edit did, or why it was refused.
    fn edited(&mut self, r: Result<bool, String>, cx: &mut Context<Self>) {
        match r {
            Ok(changed) => {
                self.message = None;
                if changed {
                    self.sync_viewer(cx);
                }
            }
            Err(e) => self.message = Some(e),
        }
        cx.notify();
    }

    fn nudge(&mut self, of: &MbValue, by: f64, cx: &mut Context<Self>) {
        if self.commit(cx).is_ok() {
            let r = self.editor.nudge(of, by);
            self.edited(r, cx);
        }
    }

    fn begin(&mut self, of: MbValue, cx: &mut Context<Self>) {
        if self.typing.as_ref().is_some_and(|t| t.0 == of) || self.commit(cx).is_err() {
            return;
        }
        let Some(v) = self.editor.value(&of) else { return };
        // All decimals the file has, where the list shows two.
        let shown = (v * 10_000.).round() / 10_000. + 0.;
        self.typing = Some((of, TextBox::line(shown.to_string())));
        cx.notify();
    }

    /// Takes what is being typed. What cannot be taken stays as it was typed, and the reason is shown.
    fn commit(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let Some((of, text)) = &self.typing else { return Ok(()) };
        let r = number(&text.text, of.is_angle()).and_then(|v| self.editor.set(of, v));
        let done = r.as_ref().map(drop).map_err(String::clone);
        // Its board or mate can be gone since.
        if r.is_ok() || self.editor.value(of).is_none() {
            self.typing = None;
        }
        self.edited(r, cx);
        done
    }

    /// The values on show, from the top.
    fn shown_values(&self) -> Vec<MbValue> {
        let mate = match self.tab {
            InspectorTab::Checks => return vec![],
            InspectorTab::Mates => self.editor.selected_mate.clone().filter(|m| self.editor.assembly.mate_index(m).is_some()),
            InspectorTab::Instances => self.editor.selected_instance.as_deref().and_then(|i| self.editor.driving_mate(i)).map(|m| m.id.clone()),
        };
        if let Some(m) = mate {
            return vec![MbValue::Offset(m.clone(), 0), MbValue::Offset(m.clone(), 1), MbValue::Standoff(m.clone()), MbValue::Turn(m)];
        }
        let board = self.editor.selected_instance.clone().filter(|i| self.tab == InspectorTab::Instances && self.editor.assembly.instance_index(i).is_some());
        board.map_or(vec![], |i| (0..3).map(|a| MbValue::At(i.clone(), a)).chain((0..3).map(|a| MbValue::Deg(i.clone(), a))).collect())
    }

    fn type_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let Some((of, text)) = &mut self.typing else { return };
        let ctrl = k.modifiers.secondary();
        match k.key.as_str() {
            "enter" => drop(self.commit(cx)),
            "tab" => {
                let of = of.clone();
                if self.commit(cx).is_ok() {
                    let all = self.shown_values();
                    let at = all.iter().position(|v| *v == of);
                    let step = if k.modifiers.shift { all.len().saturating_sub(1) } else { 1 };
                    if let Some(next) = at.map(|i| all[(i + step) % all.len()].clone()) {
                        self.begin(next, cx);
                    }
                }
            }
            "escape" => (self.typing, self.message) = (None, None),
            key => match text.key(key, ctrl, k.modifiers.shift, k.key_char.as_deref().filter(|_| !ctrl)) {
                Some(Clip::Copy(t)) => cx.write_to_clipboard(ClipboardItem::new_string(t)),
                Some(Clip::Paste) => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        text.insert(&t);
                    }
                }
                None => {}
            },
        }
        cx.notify();
    }

    fn start_mating(&mut self, cx: &mut Context<Self>) {
        if self.commit(cx).is_err() {
            return;
        }
        self.message = None;
        self.mating = Some(Mating::default());
        cx.notify();
        let asked = self.editor.assembly.clone();
        let work = cx.background_executor().spawn(async move { mate_connectors(&asked) });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                match (found, &mut this.mating) {
                    (Ok(found), Some(m)) => m.offers = Some(found),
                    (Err(e), Some(_)) => (this.mating, this.message) = (None, Some(e)),
                    (_, None) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_connector(&mut self, chosen: (String, String), cx: &mut Context<Self>) {
        let Some(mating) = &mut self.mating else { return };
        let Some(first) = mating.first.clone() else {
            mating.first = Some(chosen);
            return cx.notify();
        };
        self.mating = None;
        let asked = self.editor.assembly.clone();
        let work = cx.background_executor().spawn(async move { (new_mate(&asked, &first, &chosen), asked) });
        cx.spawn(async move |this, cx| {
            let (made, asked) = work.await;
            let _ = this.update(cx, |this, cx| {
                let r = if this.editor.assembly == asked { made } else { Err("The assembly has changed. Add the mate again".into()) };
                let r = r.and_then(|mate| this.editor.add_mate(mate)).map(|()| true);
                this.edited(r, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The board that followed the mate stays where it is.
    fn remove_mate(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.editor.selected_mate.clone() else { return };
        self.typing = None;
        let Some(to) = self.editor.assembly.mate_index(&id).map(|i| self.editor.assembly.mates[i].to_instance.clone()) else { return };
        let alone = self.editor.assembly.mates.iter().filter(|m| m.to_instance == to).count() == 1;
        // Where the mates do not work out there is no place to keep.
        let r = if alone && self.editor.detach_instance_resolved(&to).is_ok() { Ok(true) } else { Ok(self.editor.remove_mate(&id)) };
        self.edited(r, cx);
        self.message = Some(format!("Removed {id}. {to} stays where it is"));
    }

    /// Writes all boards as one STEP file, with the changes that are not saved yet.
    fn export_step(&mut self, cx: &mut Context<Self>) {
        if self.exporting || self.commit(cx).is_err() {
            return;
        }
        let Some(cli) = find_blood_cli() else {
            self.message = Some("blood-kicad-cli not found beside the editor (set KICAD_BLOOD_CLI)".into());
            return cx.notify();
        };
        let name = format!("{}.step", assembly_title(&self.editor.assembly, &self.editor.path).replace(['/', '\\'], "_"));
        let answer = cx.prompt_for_new_path(self.editor.path.parent().unwrap_or(Path::new(".")), Some(&name));
        let text = assembly_with_resolved_paths(&self.editor.assembly).to_sexpr_text();
        self.exporting = true;
        cx.spawn(async move |this, cx| {
            let r = match answer.await {
                Ok(Ok(Some(mut to))) => {
                    if to.extension().is_none_or(|e| !e.eq_ignore_ascii_case("step") && !e.eq_ignore_ascii_case("stp")) {
                        to.as_mut_os_string().push(".step");
                    }
                    let _ = this.update(cx, |this, cx| {
                        this.message = Some(format!("Writing {}…", to.display()));
                        cx.notify();
                    });
                    let work = cx.background_executor().spawn(async move {
                        let tmp = tempfile::Builder::new().prefix("kb-mbasm-step-").suffix(".kicad_mbasm").tempfile();
                        let tmp = tmp.map_err(|e| format!("Cannot create temp assembly file: {e}"))?;
                        std::fs::write(tmp.path(), text).map_err(|e| format!("Cannot write temp assembly file: {e}"))?;
                        export_mb_step(&cli, tmp.path(), &to, false)?;
                        if to.is_file() { Ok(Some(format!("Exported {}", to.display()))) } else { Err(format!("{} was not written", to.display())) }
                    });
                    work.await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err("No file chooser is available".to_owned()),
            };
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                match r {
                    Ok(None) => {}
                    Ok(said) => this.message = said,
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn detach_selected_instance(&mut self, cx: &mut Context<Self>) {
        if self.commit(cx).is_err() {
            return;
        }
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

    pub fn toggle_selected_fixed(&mut self, cx: &mut Context<Self>) {
        if self.commit(cx).is_err() {
            return;
        }
        let Some(id) = self.editor.selected_instance.clone() else { return };
        let Some(idx) = self.editor.assembly.instance_index(&id) else { return };
        let next = !self.editor.assembly.instances[idx].fixed;
        self.editor.set_instance_fixed(&id, next);
        self.message = None;
        // A fixed board is one the mates start from.
        self.sync_viewer(cx);
        cx.notify();
    }

    pub fn toggle_selected_mate_flip(&mut self, cx: &mut Context<Self>) {
        if self.commit(cx).is_err() {
            return;
        }
        let Some(id) = self.editor.selected_mate.clone() else { return };
        let Some(idx) = self.editor.assembly.mate_index(&id) else { return };
        let next = !self.editor.assembly.mates[idx].flip;
        if self.editor.set_mate_flip(&id, next) {
            self.message = None;
            self.sync_viewer(cx);
            cx.notify();
        }
    }

    fn choose_board(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Add board".into()) };
        let answer = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let chosen = answer.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.add_board(path, cx);
                    }
                }
                Ok(Ok(None)) => {}
                _ => {
                    this.message = Some("No file chooser is available".into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Puts a board beside the others. The boards are read in the background.
    pub fn add_board(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.message = Some("Reading the board…".into());
        cx.notify();
        // Mated boards stand where the mates put them.
        let was = self.editor.assembly.clone();
        let asked = was.clone();
        let work = cx.background_executor().spawn(async move {
            let placed = crate::editors::multiboard::resolve_assembly_poses(&asked).unwrap_or(asked);
            new_instance(&placed, &path)
        });
        cx.spawn(async move |this, cx| {
            let made = work.await;
            let _ = this.update(cx, |this, cx| {
                let done = made.and_then(|new| {
                    if this.editor.assembly != was {
                        return Err("The assembly changed meanwhile. Try again".into());
                    }
                    let id = new.id.clone();
                    this.editor.add_instance(new).map(|_| id)
                });
                match done {
                    Ok(id) => {
                        this.tab = InspectorTab::Instances;
                        this.sync_viewer(cx);
                        this.message = Some(format!("Added {id}"));
                    }
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_selected(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        let Some(id) = self.editor.selected_instance.clone() else { return };
        let mates = self.editor.assembly.mates.iter().filter(|m| m.from_instance == id || m.to_instance == id).count();
        if self.editor.remove_instance(&id) {
            self.sync_viewer(cx);
            self.message = Some(match mates {
                0 => format!("Removed {id} from the assembly. Its files stay"),
                n => format!("Removed {id} and {n} mate{} from the assembly. Its files stay", if n == 1 { "" } else { "s" }),
            });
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
        if self.commit(cx).is_err() {
            return;
        }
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
        // Saving takes what is being typed along.
        if self.typing.is_some() && !(ctrl && k.key == "s") {
            self.type_key(e, cx);
            return cx.stop_propagation();
        }
        match k.key.as_str() {
            "escape" => {
                self.mating = None;
                self.point_at(vec![], cx);
                cx.notify();
            }
            "delete" if self.tab == InspectorTab::Mates && self.mating.is_none() => self.remove_mate(cx),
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

impl AssemblyView {
    fn steps(&self) -> [f64; 2] {
        [MM_STEPS[self.step_mm_idx], DEG_STEPS[self.step_deg_idx]]
    }

    /// A value with its name, which a click lets type, between the buttons that change it by a step.
    fn value_row(&self, of: &MbValue, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let [mm, deg] = self.steps();
        let (label, unit, step) = match of {
            MbValue::At(_, a) => (["X", "Y", "Z"][*a], "mm", mm),
            MbValue::Deg(_, a) => (["RX", "RY", "RZ"][*a], "°", deg),
            MbValue::Offset(_, a) => (["Offset X", "Offset Y"][*a], "mm", mm),
            MbValue::Standoff(_) => ("Standoff", "mm", mm),
            MbValue::Turn(_) => ("Rotate", "°", deg),
        };
        let button = |sign: &'static str, by: f64| {
            let of = of.clone();
            div()
                .id(sign)
                .px(px(7.))
                .py(px(1.))
                .bg(t.raise())
                .border_1()
                .border_color(t.line())
                .cursor_pointer()
                .hover(move |s| s.bg(t.hover()))
                .child(sign)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window);
                    this.nudge(&of, by, cx);
                }))
        };
        let now = self.typing.as_ref().filter(|x| x.0 == *of).map(|x| typed(&x.1, &t));
        let shown = format!("{} {unit}", fmt_val(self.editor.value(of).unwrap_or(0.)));
        let value = div()
            .id("value")
            .w(px(86.))
            .h(px(20.))
            .px_1()
            .flex()
            .items_center()
            .bg(t.bg())
            .border_1()
            .border_color(if now.is_some() { t.accent() } else { t.line() })
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener({
                let of = of.clone();
                move |this, _, window, cx| {
                    this.focus.focus(window);
                    this.begin(of.clone(), cx);
                }
            }))
            .child(now.unwrap_or_else(|| div().child(shown)));
        div()
            .id(label)
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(11.))
            .child(div().text_color(t.dim()).child(label))
            .child(div().flex().items_center().gap_1().child(button("-", -step)).child(value).child(button("+", step)))
    }

    /// The connectors to choose from for a new mate.
    fn render_mating(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut panel = div().flex().flex_col().flex_1().min_h_0().text_size(px(11.));
        let Some(mating) = &self.mating else { return panel };
        let ask = match &mating.first {
            None => "Choose the connector on the board that stays".to_owned(),
            Some((board, part)) => format!("Choose what goes to {board}:{part}"),
        };
        panel = panel.child(
            div().p_2().flex().items_center().justify_between().gap_2().child(div().min_w_0().child(ask)).child(
                div()
                    .id("mating-cancel")
                    .px_2()
                    .py(px(2.))
                    .cursor_pointer()
                    .bg(t.raise())
                    .border_1()
                    .border_color(t.line())
                    .child("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mating = None;
                        cx.notify();
                    })),
            ),
        );
        let Some(offers) = &mating.offers else { return panel.child(div().px_2().text_color(t.dim()).child("Reading the boards…")) };
        for (b, (board, parts)) in offers.iter().enumerate().filter(|(_, o)| mating.first.as_ref().is_none_or(|f| f.0 != o.0)) {
            panel = panel.child(div().px_2().pt_2().text_color(t.dim()).child(SharedString::from(board.clone())));
            if parts.is_empty() {
                panel = panel.child(div().px_4().py_1().text_color(t.faint()).child("No connectors"));
            }
            for (i, part) in parts.iter().enumerate() {
                let chosen = (board.clone(), part.clone());
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!("connector-{b}-{i}")))
                        .px_4()
                        .py_1()
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.hover()))
                        .child(SharedString::from(part.clone()))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_connector(chosen.clone(), cx))),
                );
            }
        }
        panel
    }
}

fn apply_ime_commit(tb: &mut TextBox, range_utf16: Option<std::ops::Range<usize>>, raw: &str) -> bool {
    let clean: String = raw.chars().filter(|c| !c.is_control()).collect();
    if !raw.is_empty() && clean.is_empty() {
        return false;
    }
    if clean.is_empty() && range_utf16.is_none() {
        return false;
    }
    tb.replace_utf16_range(range_utf16, &clean);
    true
}

impl gpui::EntityInputHandler for AssemblyView {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (_, tb) = self.typing.as_ref()?;
        let (text, adj) = tb.text_for_utf16_range(range_utf16);
        *adjusted_range = Some(adj);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        self.typing.as_ref().map(|(_, tb)| tb.utf16_selection())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        (self.typing.is_some() && self.ime_marked_utf16 > 0).then_some(0..self.ime_marked_utf16)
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
        self.ime_marked_utf16 = 0;
        if let Some((_, tb)) = &mut self.typing
            && apply_ime_commit(tb, range_utf16, text)
        {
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
        self.ime_marked_utf16 = if self.typing.is_some() {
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

impl Render for AssemblyView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let [step_mm, step_deg] = self.steps();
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
                .when(!label.is_empty(), |d| d.child(SharedString::from(label)))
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
                    if this.commit(cx).is_err() {
                        return;
                    }
                    (this.tab, this.mating) = (target, None);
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
                            .relative()
                            .border_b_1()
                            .border_color(t.line())
                            .when(self.lit.boards.contains(&i), |d| d.child(div().absolute().left_0().top_0().bottom_0().w(px(4.)).bg(t.accent())))
                            .hover(move |s| s.bg(t.hover()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window);
                                if this.commit(cx).is_err() {
                                    return;
                                }
                                this.editor.selected_instance = Some(id.clone());
                                this.point_at(vec![], cx);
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
                    .children(list_rows)
                    .child(
                        div().p_2().flex().child(
                            tool_btn("asm-add", Icon::Plus, "Add board…".into(), "Add a board or project to the assembly", None)
                                .on_click(cx.listener(|this, _, _, cx| this.choose_board(cx))),
                        ),
                    );

                if let Some(inst) = selected_inst {
                    let driving_mate = self.editor.driving_mate(&inst.id).cloned();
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
                                    div().flex().gap_1().child(
                                        div()
                                            .id("remove-instance")
                                            .px_2()
                                            .py(px(2.))
                                            .cursor_pointer()
                                            .bg(t.raise())
                                            .border_1()
                                            .border_color(t.line())
                                            .text_size(px(10.))
                                            .child("Remove")
                                            .tooltip(tooltip("Take this board and its mates out of the assembly", None, t))
                                            .on_click(cx.listener(|this, _, _, cx| this.remove_selected(cx))),
                                    ).child(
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
                            );
                    }
                    let rows = self.shown_values();
                    details = details.children(rows.iter().map(|v| self.value_row(v, cx)));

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
            InspectorTab::Mates if self.mating.is_some() => self.render_mating(cx),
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
                            .relative()
                            .border_b_1()
                            .border_color(t.line())
                            .when(self.lit.mates.contains(&i), |d| d.child(div().absolute().left_0().top_0().bottom_0().w(px(4.)).bg(t.accent())))
                            .hover(move |s| s.bg(t.hover()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window);
                                if this.commit(cx).is_err() {
                                    return;
                                }
                                this.editor.selected_mate = Some(id.clone());
                                this.point_at_mate(cx);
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
                    .children(mate_rows)
                    .child(
                        div().p_2().flex().child(
                            tool_btn("asm-add-mate", Icon::Plus, "Add mate…".into(), "Join two boards at their connectors", None)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.focus.focus(window);
                                    this.start_mating(cx);
                                })),
                        ),
                    );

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
                                div().flex().items_center().justify_between().child(SharedString::from(mate.id.clone())).child(
                                    tool_btn("remove-mate", Icon::Delete, "Remove".into(), "Remove this mate. The board stays where it is", Some("Del"))
                                        .on_click(cx.listener(|this, _, _, cx| this.remove_mate(cx))),
                                ),
                            )
                            .children(self.shown_values().iter().map(|v| self.value_row(v, cx)))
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
                        .children(report.collisions.iter().enumerate().map(|(i, c)| {
                            let ends = [&c.first_instance, &c.first_component, &c.second_instance, &c.second_component].map(String::clone);
                            div()
                                .id(("collision", i))
                                .cursor_pointer()
                                .hover(move |s| s.bg(t.hover()))
                                .tooltip(tooltip("Show both parts on their boards", None, t))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.focus.focus(window);
                                    let [a, x, b, y] = &ends;
                                    let events = point_out(&this.editor.assembly, &[(a, x), (b, y)]);
                                    this.point_at(events, cx);
                                }))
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
        );
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg())
            .text_color(t.text())
            .text_size(px(12.))
            .child(ime_hook.absolute().size_full())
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
                        tool_btn("asm-undo", Icon::Undo, String::new(), "Undo", Some("Ctrl+Z"))
                            .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                    )
                    .child(
                        tool_btn("asm-redo", Icon::Redo, String::new(), "Redo", Some("Ctrl+Y"))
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
                    .child(
                        tool_btn("asm-step", Icon::Export, "STEP".into(), "Export all boards as one STEP file", None)
                            .on_click(cx.listener(|this, _, _, cx| this.export_step(cx))),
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
    use crate::editors::multiboard::read_assembly;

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
    fn a_new_board_stands_right_of_the_others_under_a_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        for d in ["sys", "a", "b"] {
            std::fs::create_dir(at(d)).unwrap();
        }
        let line = |a: &str, b: &str| format!(r#"(gr_line (start {a}) (end {b}) (layer "Edge.Cuts"))"#);
        std::fs::write(at("a/a.kicad_pcb"), format!("(kicad_pcb {})", line("100 50", "140 80"))).unwrap();
        std::fs::write(at("b/b.kicad_pcb"), r#"(kicad_pcb (gr_circle (center 20 20) (end 25 20) (layer "Edge.Cuts")) (gr_line (start 0 0) (end 900 0) (layer "F.SilkS")))"#).unwrap();
        std::fs::write(at("b/b.kicad_pro"), "{}").unwrap();
        std::fs::write(at("b/none.kicad_pro"), "{}").unwrap();
        let mut asm = MbAssembly { base: at("sys"), ..MbAssembly::default() };
        let first = new_instance(&asm, &at("a/a.kicad_pcb")).unwrap();
        assert_eq!((first.id.as_str(), first.pcb.as_str(), first.at), ("a", "../a/a.kicad_pcb", [-100., 80., 0.]));
        asm.instances.push(first);
        // The first takes 0..40 to the right and 0..30 up.
        let b = new_instance(&asm, &at("b/b.kicad_pro")).unwrap();
        assert_eq!((b.id.as_str(), b.at), ("b", [40. + 10. - 15., 25., 0.]));
        asm.instances.push(b);
        assert_eq!(new_instance(&asm, &at("b/b.kicad_pcb")).unwrap().id, "b_2");
        assert!(new_instance(&asm, &at("b/none.kicad_pro")).is_err());
        assert!(new_instance(&asm, &at("sys")).is_err());
        assert_eq!(seen_from(Path::new("/x/y"), Path::new("/x/y/c/c.kicad_pcb")), "c/c.kicad_pcb");
    }

    #[test]
    fn an_outline_reaches_as_far_as_its_arcs() {
        let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
        let dir = tempfile::tempdir().unwrap();
        let of = |shape: &str| {
            let file = dir.path().join("a.kicad_pcb");
            std::fs::write(&file, format!("(kicad_pcb {shape})")).unwrap();
            outline(&file).unwrap().unwrap()
        };
        // Half a circle of radius 100 around 0, 0, closed by its chord.
        let half = r#"(gr_arc (start 60 -80) (mid 80 60) (end -60 80) (layer "Edge.Cuts")) (gr_line (start -60 80) (end 60 -80) (layer "Edge.Cuts"))"#;
        assert!(near(of(half), [-60., -80., 100., 100.]));
        // Drawn the other way round it is the same, and the other half reaches the other way.
        assert!(near(of(r#"(gr_arc (start -60 80) (mid 80 60) (end 60 -80) (layer "Edge.Cuts"))"#), [-60., -80., 100., 100.]));
        assert!(near(of(r#"(gr_arc (start 60 -80) (mid -80 -60) (end -60 80) (layer "Edge.Cuts"))"#), [-100., -100., 60., 80.]));
        // More than half a circle, and a rounded corner, which reaches no farther than its ends.
        assert!(near(of(r#"(gr_arc (start 60 80) (mid -100 0) (end 60 -80) (layer "Edge.Cuts"))"#), [-100., -100., 60., 100.]));
        let h = 10. * std::f64::consts::FRAC_1_SQRT_2;
        assert!(near(of(&format!(r#"(gr_arc (start 10 0) (mid {h} {h}) (end 0 10) (layer "Edge.Cuts"))"#)), [0., 0., 10., 10.]));
        assert!(near(of(r#"(gr_poly (pts (xy -60 80) (arc (start 60 -80) (mid 80 60) (end -60 80))) (layer "Edge.Cuts"))"#), [-60., -80., 100., 100.]));
        assert!(near(of(r#"(gr_arc (start 0 0) (mid 5 0) (end 10 0) (layer "Edge.Cuts"))"#), [0., 0., 10., 0.]));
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
        ed.nudge(&MbValue::Standoff("MATE_J1".into()), 2.5).unwrap();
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
        ed.nudge(&MbValue::Standoff("MATE_J1".into()), 2.0).unwrap();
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

    #[test]
    fn typed_values_are_exact_and_refused_with_a_reason() {
        assert_eq!(number(" 2.54 ", false).unwrap(), 2.54);
        assert_eq!(number("100 mil", false).unwrap(), 2.54);
        assert_eq!(number("−3", false).unwrap(), -3.);
        assert_eq!(number("22.5°", true).unwrap(), 22.5);
        assert!(number("", false).is_err() && number("x", false).is_err());
        assert!(number("5 mm", true).is_err() && number("inf", true).is_err());

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.kicad_mbasm");
        std::fs::write(&path, "(kicad_mbasm (version 20261208) (board_instance \"a\" (pcb \"a.kicad_pcb\") (fixed yes) (translation 0 0 0)))").unwrap();
        let mut ed = MbAssemblyEditor::open(path).unwrap();
        let x = MbValue::At("a".into(), 0);
        // A fixed board is only moved on purpose.
        assert!(ed.nudge(&x, 1.).unwrap_err().contains("fixed"));
        assert!(!ed.dirty);
        assert!(ed.set(&x, 0.1 + 0.2).unwrap());
        assert_eq!(ed.assembly.instances[0].at[0], 0.3);
        // The same value again is no step to undo.
        assert!(!ed.set(&x, 0.3).unwrap());
        assert!(ed.undo() && !ed.dirty && !ed.undo());
        // A board that comes back with Undo is selected when nothing else is.
        ed.select_what_is_there();
        assert!(ed.remove_instance("a"));
        ed.select_what_is_there();
        assert_eq!(ed.selected_instance, None);
        assert!(ed.undo());
        ed.select_what_is_there();
        assert_eq!(ed.selected_instance.as_deref(), Some("a"));
        assert!(ed.set(&x, 1e9).is_err() && ed.set(&MbValue::Turn("gone".into()), 1.).is_err());
        assert!(!ed.dirty);
    }

    #[test]
    fn a_new_mate_moves_the_board_that_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let board = |name: &str, layer: &str| {
            let part = |r: &str| format!("(footprint \"Conn:J\" (layer \"{layer}\") (at 10 10) (property \"Reference\" \"{r}\"))");
            let text = format!("(kicad_pcb (general (thickness 1.6)) {} {} (footprint \"R:R\" (layer \"F.Cu\") (at 1 1) (property \"Reference\" \"R1\")))", part("J1"), part("J2"));
            std::fs::write(dir.path().join(format!("{name}.kicad_pcb")), text).unwrap();
        };
        board("a", "F.Cu");
        board("b", "B.Cu");
        board("c", "F.Cu");
        let on = |id: &str, fixed| MbInstance { id: id.into(), pcb: format!("{id}.kicad_pcb"), fixed, ..MbInstance::default() };
        let mut a = MbAssembly { instances: vec![on("a", true), on("b", false), on("c", false)], base: dir.path().into(), ..MbAssembly::default() };
        let parts = mate_connectors(&a).unwrap();
        assert_eq!(parts[0], ("a".into(), vec!["J1".to_owned(), "J2".into()]));
        let at = |i: &str, c: &str| (i.to_owned(), c.to_owned());

        // Chosen in either order, the fixed board stays.
        for (one, two) in [(at("a", "J1"), at("b", "J1")), (at("b", "J1"), at("a", "J1"))] {
            let m = new_mate(&a, &one, &two).unwrap();
            assert_eq!((m.id.as_str(), m.from_instance.as_str(), m.to_instance.as_str(), m.flip), ("MATE_J1_J1", "a", "b", false));
        }
        let m = new_mate(&a, &at("a", "J1"), &at("b", "J1")).unwrap();
        a.mates.push(m);
        // Both on top meet face to face, and the name is a free one.
        let m = new_mate(&a, &at("a", "J1"), &at("c", "J1")).unwrap();
        assert!(m.flip && m.id == "MATE_J1_J1_2");
        let m = new_mate(&a, &at("b", "J2"), &at("c", "J2")).unwrap();
        a.mates.push(m);
        // No board goes to two places, and no ring is made.
        assert!(new_mate(&a, &at("a", "J2"), &at("c", "J1")).is_err());
        assert!(new_mate(&a, &at("a", "J1"), &at("a", "J2")).is_err());
        assert!(new_mate(&a, &at("a", "J1"), &at("b", "R1")).unwrap_err().contains("no connector R1"));
    }

    #[test]
    fn a_mate_is_lit_by_its_connectors() {
        let on = |id: &str| MbInstance { id: id.into(), pcb: format!("{id}/{id}.kicad_pcb"), ..MbInstance::default() };
        let mate = |a: (&str, &str), b: (&str, &str)| MbMate { id: format!("{}{}", a.1, b.1), from_instance: a.0.into(), from_connector: a.1.into(), to_instance: b.0.into(), to_connector: b.1.into(), ..MbMate::default() };
        let a = MbAssembly { instances: vec![on("a"), on("b"), on("c")], mates: vec![mate(("a", "J1"), ("b", "J1")), mate(("a", "J2"), ("c", "J1"))], base: "/sys".into(), ..MbAssembly::default() };
        let events = point_out(&a, &[("a", "J1"), ("b", "J1"), ("gone", "J1")]);
        assert_eq!(events.len(), 2);
        assert_eq!(lit_by(&a, &events), Lit { boards: [0, 1].into(), mates: [0].into() });
        assert_eq!(of_mate(&a, Some("J1J1")), events);
        assert!(of_mate(&a, Some("gone")).is_empty() && of_mate(&a, None).is_empty());
        // Another part of a board lights the board alone.
        assert_eq!(lit_by(&a, &point_out(&a, &[("c", "R7")])), Lit { boards: [2].into(), mates: [].into() });
        assert_eq!(lit_by(&a, &[]), Lit::default());
    }

    #[test]
    fn assembly_ime_commit_rejects_control_only_input_even_with_explicit_range() {
        let mut tb = TextBox::line("A😀B".into());
        assert!(!apply_ime_commit(&mut tb, Some(1..3), "\r"));
        assert_eq!(tb.text, "A😀B");
        assert!(!apply_ime_commit(&mut tb, None, ""));
        assert_eq!(tb.text, "A😀B");
        assert!(apply_ime_commit(&mut tb, Some(1..3), ""));
        assert_eq!(tb.text, "AB");
        assert!(apply_ime_commit(&mut tb, Some(1..1), "2.5"));
        assert_eq!(tb.text, "A2.5B");
    }
}
