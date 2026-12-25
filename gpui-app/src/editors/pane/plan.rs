//! The routing plan in the PCB editor: shown while its panel is open, and steered in plan view.
//! Decisions come from the person's clicks and keys alone.
#[path = "plan/run.rs"]
mod run;

use super::*;
use crate::canvas::plan::{fit_beside, note_at, overview_at};
use crate::plan::{Board, Change, Decision, Draft, For, PlanFile, View, matching};
use std::{
    collections::{BTreeSet, HashSet},
    sync::Arc,
};

/// What a plan is checked against, as it was at a revision of the board.
pub(super) struct Planned {
    revision: u64,
    nets: HashSet<String>,
    pitch: f64,
    /// The parts whose pads `board` has.
    parts: BTreeSet<String>,
    board: Arc<Board>,
}
/// What the mouse is doing to the plan.
pub(super) enum Hand {
    /// Pressed on an item, and how far it was dragged from there, once it was.
    Hold { id: String, corner: Option<usize>, from: XY, by: Option<XY>, only: bool },
    Draw { layer: String, draft: Draft },
}
impl Hand {
    fn change(&self, picked: &BTreeSet<String>) -> Option<Change> {
        match self {
            Self::Hold { id, corner: Some(corner), by: Some(by), .. } => Some(Change::Bend { id: id.clone(), corner: *corner, by: *by }),
            Self::Hold { by: Some(by), .. } => Some(Change::Move { ids: picked.clone(), by: *by }),
            _ => None,
        }
    }
}

/// The room one net takes by the project's default net class: its track and its clearance.
fn pitch(board: &Path) -> f64 {
    let read = || -> Option<f64> {
        let project: serde_json::Value = serde_json::from_slice(&std::fs::read(board.with_extension("kicad_pro")).ok()?).ok()?;
        let class = project["net_settings"]["classes"].as_array()?.iter().find(|c| c["name"] == "Default")?;
        Some(class["track_width"].as_f64()? + class["clearance"].as_f64()?)
    };
    read().filter(|p| *p > 0.).unwrap_or(0.3)
}

impl Sheet {
    /// Looks at the plan file, and works out again what is wrong with a plan that changed.
    /// A new plan can be drawn where there is none, with `blank`.
    fn read_plan(&mut self, shown: Option<&Arc<View>>, blank: bool, alone: bool, backdrop: u32) -> Result<Option<Arc<View>>, String> {
        if self.plan.path() != self.doc.path().with_extension("kicad_plan") {
            self.plan = PlanFile::beside(self.doc.path());
        }
        let changed = self.plan.refresh();
        let none = self.plan.plan.is_none().then(|| self.plan.blank()).filter(|_| blank && self.plan.error.is_none());
        let Some(plan) = self.plan.plan.as_ref().or(none.as_ref()) else { return Ok(None) };
        let revision = self.doc.revision();
        let known = self.planned.as_ref().is_some_and(|p| p.revision == revision);
        let fresh = shown.filter(|v| !changed && known && v.plan == *plan);
        let problems = match fresh {
            Some(v) if v.layer == self.tools.layer && v.alone == alone && v.backdrop == backdrop => return Ok(Some(v.clone())),
            Some(v) => v.problems.clone(),
            None => {
                // Moving the mouse does not wait for an agent, so this is looked at again later.
                let parts = plan.parts();
                let known = known && self.planned.as_ref().is_some_and(|p| p.parts == parts);
                if !known && self.doc.turn_now().is_some() {
                    let nets = self.doc.nets()?.into_iter().map(|n| n.0).collect();
                    let edge = self.layers.iter().find(|l| l.name == "Edge.Cuts").map(|l| l.id);
                    let outline: Vec<_> = self.scene.items().iter().filter(|i| Some(i.layer) == edge).collect();
                    let bounds = outline.iter().map(|i| i.bounds()).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
                    let board = Arc::new(Board {
                        outline: outline.into_iter().map(|i| i.shape.clone()).collect(),
                        bounds,
                        stack: self.layers.iter().filter(|l| l.copper).map(|l| l.name.clone()).collect(),
                        pads: self.doc.pads_of(&parts)?,
                    });
                    self.planned = Some(Planned { revision, nets, pitch: pitch(self.doc.path()), parts, board });
                }
                self.planned.as_ref().map(|p| plan.problems(&p.nets, p.pitch)).unwrap_or_default()
            }
        };
        let plan = plan.clone();
        let selected: BTreeSet<String> = shown.into_iter().flat_map(|v| &v.selected).filter(|id| plan.has(id)).cloned().collect();
        let corner = shown.and_then(|v| v.corner.clone()).filter(|c| selected.contains(&c.0) && c.1 < plan.corners(&c.0).len());
        let board = self.planned.as_ref().map(|p| p.board.clone()).unwrap_or_default();
        let lengths = plan.lengths(&board.pads);
        Ok(Some(Arc::new(View { plan, board, lengths, problems, layer: self.tools.layer.clone(), selected, corner, draft: None, alone, backdrop, steps: self.plan.steps() })))
    }
}

impl KicadBloodPane {
    /// Puts the plan on the canvas and in the panel, as long as the panel is open.
    pub(super) fn show_plan(&mut self) {
        let backdrop = u32::from(self.theme.canvas_bg()) >> 8;
        let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb) else {
            (self.ui.plan.view, self.ui.plan.error) = (None, None);
            return;
        };
        if !self.ui.plan.is_open {
            (sheet.scene.plan, self.plan_hand) = (None, None);
            return;
        }
        let blank = matches!(self.plan_hand, Some(Hand::Draw { .. }));
        match sheet.read_plan(self.ui.plan.view.as_ref(), blank, self.ui.plan.alone, backdrop) {
            Ok(view) => {
                sheet.scene.plan = view.as_ref().map(|v| {
                    // What is being dragged or drawn is on the canvas alone until it is let go.
                    let mut made = v.clone();
                    if let Some(Hand::Draw { draft, .. }) = &self.plan_hand {
                        Arc::make_mut(&mut made).draft = Some(draft.clone());
                    }
                    if let Some(change) = self.plan_hand.as_ref().and_then(|h| h.change(&v.selected))
                        && let Ok(plan) = v.plan.decide(&Decision::Shape(change))
                    {
                        let made = Arc::make_mut(&mut made);
                        if let Some(p) = &sheet.planned {
                            made.problems = plan.problems(&p.nets, p.pitch);
                        }
                        made.plan = plan;
                    }
                    made
                });
                // What was measured is no longer so once the board or what was compared with it is another.
                let revision = sheet.doc.revision();
                self.ui.plan.checked.take_if(|c| c.revision != revision || c.board != sheet.doc.path() || view.as_ref().is_none_or(|v| v.plan.subject() != c.about));
                self.ui.plan.alone &= view.is_some();
                (self.ui.plan.view, self.ui.plan.error) = (view, sheet.plan.error.clone());
            }
            Err(e) => self.message = Some(e),
        }
    }
    fn pick_plan(&mut self, picked: BTreeSet<String>, corner: Option<(String, usize)>) {
        if let Some(view) = &mut self.ui.plan.view {
            let view = Arc::make_mut(view);
            (view.selected, view.corner) = (picked, corner);
        }
        self.show_plan();
    }
    /// An agent may write the plan while nobody touches the editor.
    pub(super) fn watch_plan(&mut self, cx: &mut Context<Self>) {
        if !self.ui.plan.is_open || std::mem::replace(&mut self.watching_plan, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(700)).await;
                let on = this.update(cx, |this, cx| {
                    let before = this.ui.plan.view.clone();
                    this.show_plan();
                    let same = match (&before, &this.ui.plan.view) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                        (a, b) => a.is_none() && b.is_none(),
                    };
                    if !same {
                        cx.notify();
                    }
                    this.watching_plan = this.ui.plan.is_open;
                    this.watching_plan
                });
                if !on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }
    /// Says that a board has a plan, which is not shown until it is asked for.
    pub(super) fn announce_plan(&mut self) {
        let Some(sheet) = self.sheets.get(&EditorMode::Pcb) else { return };
        if self.message.is_none() && !self.ui.plan.is_open && sheet.doc.path().with_extension("kicad_plan").is_file() {
            self.message = Some("This board has a routing plan. Ctrl+Shift+R shows it".into());
        }
    }
    pub(super) fn plan_action(&mut self, action: UiAction, cx: &mut Context<Self>) {
        match action {
            UiAction::TogglePlanView => {
                let plan = &mut self.ui.plan;
                plan.alone = !(plan.is_open && plan.alone);
                let opened = !std::mem::replace(&mut plan.is_open, true);
                self.show_plan();
                self.fit_plan(opened);
                if self.ui.plan.view.is_none() && self.ui.plan.error.is_none() {
                    self.message = Some("This board has no routing plan yet".into());
                }
            }
            UiAction::PickPlanItem { id, add } => {
                let Some(view) = self.ui.plan.view.clone() else { return };
                let mut picked = if add { view.selected.clone() } else { BTreeSet::new() };
                if !(add && picked.remove(&id)) {
                    picked.insert(id.clone());
                }
                if let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb) {
                    if let Some(layer) = view.plan.layer_of(&id) {
                        sheet.tools.layer = layer.to_owned();
                    }
                    if let Some([x, y, r, b]) = view.plan.bounds(&id) {
                        let around = ((r - x).max(b - y) * 0.25).max(2.);
                        sheet.view.fit([x - around, y - around, r + around, b + around]);
                    }
                }
                self.pick_plan(picked, None);
            }
            UiAction::DecidePlan(decision) => self.decide_plan(&decision),
            UiAction::DrawPlan { plane } => self.draw_plan(plane),
            UiAction::AddPlanNote => self.note_plan(None),
            UiAction::SplitPlanGroup => {
                let one = self.ui.plan.view.as_ref().and_then(|v| v.selected.first().cloned());
                match one.filter(|id| self.plan_nets(id).len() > 1) {
                    Some(id) => self.ask(Ask::PlanSplit { id }, ""),
                    None => self.message = Some("Its group has only one net".into()),
                }
            }
            UiAction::StepPlan { again } => self.step_plan(again),
            UiAction::RunPlan(run) => self.run_plan(run, cx),
            _ => {}
        }
        self.watch_plan(cx);
        self.sync();
        cx.notify();
    }
    fn decide_plan(&mut self, decision: &Decision) {
        let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb) else { return };
        let done = sheet.plan.decide(decision);
        let say = match decision {
            Decision::Approve(ids) => format!("Approved {}", counted(ids.len())),
            Decision::Reject(ids) => format!("Rejected {}. The agent is asked for something else", counted(ids.len())),
            Decision::Lock(ids) => {
                let plan = sheet.plan.plan.clone().unwrap_or_default();
                let locked = plan.corridors.iter().map(|c| (&c.id, c.locked)).chain(plan.planes.iter().map(|p| (&p.id, p.locked)));
                let on = locked.filter(|l| l.1 && ids.contains(l.0)).count();
                if on == ids.len() { format!("Locked {}", counted(on)) } else if on == 0 { format!("Unlocked {}", counted(ids.len())) } else { format!("{on} of {} now locked", counted(ids.len())) }
            }
            Decision::ApproveLayer(layer) => format!("Approved what is planned on {layer}"),
            Decision::RejectLayer(layer) => format!("Rejected what is planned on {layer}"),
            Decision::Shape(change) => shaped(change),
            Decision::Again(ids) => format!("{} to be routed again", counted(ids.len())),
            Decision::Replan => "Asked for a new plan. Nothing unrouted is approved any more".into(),
        };
        // What was drawn is picked, so that it can be moved right away.
        let made = match (decision, &done, &sheet.plan.plan) {
            (Decision::Shape(Change::Corridor { .. } | Change::Split { .. }), Ok(()), Some(p)) => p.corridors.last().map(|c| c.id.clone()),
            (Decision::Shape(Change::Plane { .. }), Ok(()), Some(p)) => p.planes.last().map(|c| c.id.clone()),
            _ => None,
        };
        self.message = Some(done.map_or_else(|e| e, |()| say));
        self.show_plan();
        if let Some(id) = made {
            self.pick_plan([id].into(), None);
        }
    }
    fn step_plan(&mut self, again: bool) {
        self.plan_hand = None;
        let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb) else { return };
        let done = sheet.plan.step(again);
        self.message = Some(done.map_or_else(|e| e, |()| if again { "Changed the plan again" } else { "Took back the last change of the plan" }.into()));
        self.show_plan();
    }
    fn draw_plan(&mut self, plane: bool) {
        let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb) else { return };
        sheet.tools.set_mode(Mode::Select);
        let layer = sheet.tools.layer.clone();
        if !sheet.layers.iter().any(|l| l.name == layer && l.copper) {
            self.message = Some("Pick a copper layer first".into());
            return;
        }
        self.plan_hand = Some(Hand::Draw { layer, draft: Draft { plane, path: vec![] } });
        (self.ui.plan.is_open, self.ui.plan.alone) = (true, true);
        self.pick_plan(BTreeSet::new(), None);
        if let Some(why) = self.ui.plan.error.clone() {
            (self.plan_hand, self.message) = (None, Some(why));
            return;
        }
        let what = if plane { "plane" } else { "corridor" };
        self.message = Some(format!("Click the corners of the {what}. A double click or Enter ends it, Backspace takes a corner back"));
    }
    fn fit_plan(&mut self, opened: bool) {
        let Some(view) = self.ui.plan.view.as_ref().filter(|v| v.alone) else { return };
        if let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb) {
            fit_beside(view, &mut sheet.view, if opened { ui::plan_panel::HEIGHT.into() } else { 0. });
        }
    }
    /// The corners are done: what are they for?
    fn finish_drawing(&mut self) {
        let Some(Hand::Draw { layer, mut draft }) = self.plan_hand.take() else { return };
        // The last one only follows the mouse.
        draft.path.pop();
        let least = if draft.plane { 3 } else { 2 };
        if draft.path.len() < least {
            self.message = Some(format!("That takes at least {least} corners"));
            return self.show_plan();
        }
        self.message = None;
        let (path, plane) = (draft.path, draft.plane);
        self.ask(if plane { Ask::PlanNet { layer, outline: path } } else { Ask::PlanNets { layer, path } }, "");
        self.show_plan();
    }
    /// The plan's groups by the name they are offered under.
    pub(super) fn plan_groups(&self) -> Vec<(String, String)> {
        let groups = self.ui.plan.view.iter().flat_map(|v| &v.plan.groups);
        groups.map(|g| (format!("{}, {}", g.name, if g.nets.len() == 1 { "1 net".into() } else { format!("{} nets", g.nets.len()) }), g.id.clone())).collect()
    }
    /// The nets a corridor is for.
    pub(super) fn plan_nets(&self, id: &str) -> Vec<String> {
        let plan = self.ui.plan.view.as_ref().map(|v| &v.plan);
        let group = plan.and_then(|p| p.group(&p.corridors.iter().find(|c| c.id == id)?.group));
        group.map(|g| g.nets.clone()).unwrap_or_default()
    }
    pub(super) fn plan_answer(&mut self, ask: Ask, value: String) {
        let change = match ask {
            Ask::PlanNote { layer, at, target } => Change::Note { at, layer, text: value, target },
            Ask::PlanSplit { id } => {
                let nets = matching(&value, self.plan_nets(&id).iter());
                if nets.is_empty() {
                    self.message = Some(format!("No net of this group is called {value}"));
                    return self.ask(Ask::PlanSplit { id }, value);
                }
                Change::Split { id, nets }
            }
            Ask::PlanNet { layer, outline } => {
                if !self.choices("Net").contains(&value) {
                    self.message = Some(format!("There is no net {value} on this board"));
                    return self.ask(Ask::PlanNet { layer, outline }, value);
                }
                Change::Plane { layer, outline, net: value }
            }
            Ask::PlanNets { layer, path } => {
                let group = self.plan_groups().into_iter().find(|g| g.0 == value);
                let nets = match group {
                    Some((_, id)) => For::Group(id),
                    None => {
                        let nets = matching(&value, self.choices("Net").iter());
                        if nets.is_empty() {
                            self.message = Some(format!("No net on this board is called {value}"));
                            return self.ask(Ask::PlanNets { layer, path }, value);
                        }
                        For::Nets(value, nets)
                    }
                };
                let pitch = self.sheets.get(&EditorMode::Pcb).map_or(0.3, |s| pitch(s.doc.path()));
                Change::Corridor { layer, path, nets, pitch }
            }
            _ => return,
        };
        self.ui.plan.alone = true;
        self.decide_plan(&Decision::Shape(change));
    }
    /// A note where the mouse is, or beside what is picked.
    fn note_plan(&mut self, at: Option<XY>) {
        let Some(sheet) = self.sheets.get(&EditorMode::Pcb) else { return };
        let layer = sheet.tools.layer.clone();
        let picked = self.ui.plan.view.as_ref().filter(|v| v.selected.len() == 1).and_then(|v| Some((v, v.selected.first()?)));
        let target = picked.map(|p| p.1.clone()).unwrap_or_default();
        let beside = picked.and_then(|(v, id)| v.plan.corners(id).first().copied());
        self.ask(Ask::PlanNote { layer, at: at.or(beside).unwrap_or(self.plan_at), target }, "");
    }
    /// The mouse moved. `true` when that was about the plan.
    pub(super) fn drag_plan(&mut self, raw: XY, at: XY, threshold: f64, held: bool) -> bool {
        self.plan_at = raw;
        match &mut self.plan_hand {
            None => false,
            // The button came up somewhere else.
            Some(Hand::Hold { .. }) if !held => {
                self.plan_hand = None;
                true
            }
            Some(Hand::Hold { from, by, .. }) => {
                let moved = [raw[0] - from[0], raw[1] - from[1]];
                if by.is_some() || moved[0].hypot(moved[1]) > threshold {
                    *by = Some(moved);
                }
                true
            }
            Some(Hand::Draw { draft, .. }) => {
                match draft.path.last_mut() {
                    Some(last) => *last = at,
                    None => draft.path.push(at),
                }
                true
            }
        }
    }
    /// The button came up. `true` when that was about the plan.
    pub(super) fn drop_plan(&mut self) -> bool {
        let picked = self.ui.plan.view.as_ref().map(|v| v.selected.clone()).unwrap_or_default();
        match &self.plan_hand {
            None => return false,
            Some(Hand::Draw { .. }) => return true,
            Some(_) => {}
        }
        let Some(hand) = self.plan_hand.take() else { return true };
        if let Some(change) = hand.change(&picked) {
            self.decide_plan(&Decision::Shape(change));
        } else if let Hand::Hold { id, corner: None, only: true, .. } = hand {
            // One of several, pressed without dragging them: that one was meant.
            self.pick_plan([id].into(), None);
        }
        true
    }
    /// A click in plan view. `false` leaves it to the board.
    pub(super) fn click_plan(&mut self, raw: XY, at: XY, add: bool, clicks: usize) -> bool {
        let (true, EditorMode::Pcb, Some(view)) = (self.ui.plan.alone, self.mode(), self.ui.plan.view.clone()) else { return false };
        let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb) else { return false };
        // A track that is being drawn goes on.
        if sheet.tools.mode() != &Mode::Select {
            self.plan_hand = None;
            return false;
        }
        self.message = None;
        if let Some(Hand::Draw { draft, .. }) = &mut self.plan_hand {
            draft.path.pop();
            if draft.path.last() != Some(&at) {
                draft.path.push(at);
            }
            draft.path.push(at);
            if clicks > 1 {
                self.finish_drawing();
            }
            return true;
        }
        if let Some(layer) = overview_at(&view, &sheet.view, raw) {
            sheet.tools.layer = layer;
            self.pick_plan(view.selected.clone(), None);
            return true;
        }
        let scale = sheet.view.px_per_mm();
        let reach = 6. / scale;
        let note = note_at(&view, raw, scale);
        let shown = |id: &&String| view.plan.layer_of(id) == Some(&view.layer);
        let corner = view.selected.iter().filter(shown).filter(|_| note.is_none() && !add).find_map(|id| Some((id.clone(), view.plan.corner(id, raw, reach)?)));
        if let Some((id, corner)) = corner {
            self.plan_hand = Some(Hand::Hold { id: id.clone(), corner: Some(corner), from: raw, by: None, only: false });
            self.pick_plan(view.selected.clone(), Some((id, corner)));
            return true;
        }
        let mut hit = note.or_else(|| view.plan.hit(raw, &view.layer, reach));
        // The first of the two clicks has picked it. A plane gets a corner only on its edge.
        if let (Some(id), true) = (hit, clicks == 2 && !add)
            && let Some((corner, far)) = view.plan.between(id, raw)
            && (far <= reach || view.plan.corridors.iter().any(|c| c.id == id))
        {
            let id = id.to_owned();
            self.decide_plan(&Decision::Shape(Change::AddCorner { id: id.clone(), corner, at: raw }));
            self.pick_plan([id.clone()].into(), Some((id, corner)));
            return true;
        }
        if hit.is_none() {
            // What another layer has here. A corridor is meant before the plane it lies on.
            let layers: BTreeSet<&str> = view.plan.corridors.iter().map(|c| c.layer.as_str()).chain(view.plan.planes.iter().map(|p| p.layer.as_str())).collect();
            let found: Vec<&str> = layers.into_iter().filter_map(|l| view.plan.hit(raw, l, reach)).collect();
            hit = found.iter().find(|id| view.plan.corridors.iter().any(|c| c.id == **id)).or(found.first()).copied();
            if let Some(layer) = hit.and_then(|id| view.plan.layer_of(id)) {
                sheet.tools.layer = layer.to_owned();
            }
        }
        // Pressing on one of several may be the beginning of dragging them all.
        let again = !add && hit.is_some_and(|id| view.selected.contains(id));
        let mut picked = if add || again { view.selected.clone() } else { BTreeSet::new() };
        if let Some(id) = hit {
            if !(add && picked.remove(id)) {
                picked.insert(id.to_owned());
                self.plan_hand = Some(Hand::Hold { id: id.to_owned(), corner: None, from: raw, by: None, only: again });
            }
        }
        self.pick_plan(picked, None);
        true
    }
    /// The keys plan view has for itself. `false` leaves one to the editor.
    pub(super) fn plan_key(&mut self, key: &str, cmd: bool, shift: bool, cx: &mut Context<Self>) -> bool {
        let (true, EditorMode::Pcb, Some(view)) = (self.ui.plan.alone, self.mode(), self.ui.plan.view.clone()) else { return false };
        if self.sheets.get(&EditorMode::Pcb).is_none_or(|s| s.tools.mode() != &Mode::Select) {
            return false;
        }
        let picked = view.selected.clone();
        if cmd {
            let again = match (key, shift) {
                ("z", false) => false,
                ("z", true) | ("y", false) => true,
                _ => return false,
            };
            self.plan_action(UiAction::StepPlan { again }, cx);
            return true;
        }
        if let Some(Hand::Draw { draft, .. }) = &mut self.plan_hand {
            match key {
                "escape" => (self.plan_hand, self.message) = (None, None),
                "enter" => self.finish_drawing(),
                "backspace" => {
                    let i = draft.path.len().saturating_sub(2);
                    if i + 1 < draft.path.len() {
                        draft.path.remove(i);
                    }
                }
                _ => return false,
            }
            self.sync();
            return true;
        }
        if key == "escape" && self.plan_hand.take().is_some() {
            self.sync();
            return true;
        }
        if key == "n" && !shift {
            self.note_plan(Some(self.plan_at));
            return true;
        }
        if let ("delete" | "backspace", false, Some((id, corner))) = (key, shift, view.corner.clone()) {
            // The next corner has its number now, and nobody picked that one.
            self.pick_plan(picked, None);
            self.plan_action(UiAction::DecidePlan(Decision::Shape(Change::DropCorner { id, corner })), cx);
            return true;
        }
        let decide: fn(BTreeSet<String>) -> Decision = match key {
            "w" if shift => |ids| Decision::Shape(Change::Widen { ids, by: 1. / 1.2 }),
            _ if shift => return false,
            "w" => |ids| Decision::Shape(Change::Widen { ids, by: 1.2 }),
            "[" => |ids| Decision::Shape(Change::Order { ids, later: false }),
            "]" => |ids| Decision::Shape(Change::Order { ids, later: true }),
            "delete" | "backspace" => |ids| Decision::Shape(Change::Delete(ids)),
            "escape" if !picked.is_empty() => {
                self.pick_plan(BTreeSet::new(), None);
                return true;
            }
            "escape" => {
                self.plan_action(UiAction::TogglePlanView, cx);
                return true;
            }
            "a" => Decision::Approve,
            "r" => Decision::Reject,
            "l" => Decision::Lock,
            _ => return false,
        };
        if picked.is_empty() {
            self.message = Some("Pick a corridor or plane first".into());
        } else {
            self.plan_action(UiAction::DecidePlan(decide(picked)), cx);
        }
        true
    }
}
fn counted(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}
fn shaped(change: &Change) -> String {
    match change {
        Change::Move { ids, .. } => format!("Moved {}", counted(ids.len())),
        Change::Bend { id, .. } => format!("Reshaped {id}"),
        Change::AddCorner { id, .. } => format!("Added a corner to {id}"),
        Change::DropCorner { id, .. } => format!("Removed a corner of {id}"),
        Change::Widen { by, .. } => if *by > 1. { "Made it wider" } else { "Made it narrower" }.into(),
        Change::Order { later, .. } => if *later { "It is routed later" } else { "It is routed earlier" }.into(),
        Change::ToLayer { ids, layer } => format!("Moved {} to {layer}", counted(ids.len())),
        Change::Merge(_) => "Merged the groups. They are routed as one bus".into(),
        Change::Split { nets, .. } => format!("{} of its nets go beside it now", nets.len()),
        Change::Note { .. } => "The agent sees this note with the plan".into(),
        Change::Delete(ids) => format!("Deleted {}. Ctrl+Z brings back what you delete here", counted(ids.len())),
        Change::Corridor { layer, .. } => format!("Added a corridor on {layer}. It is not approved yet"),
        Change::Plane { layer, .. } => format!("Added a plane on {layer}. It is not approved yet"),
    }
}

/// Keep the request order for layer choice and the reply. The canvas uses a set.
#[derive(Default)]
struct PlanPick {
    selected: Vec<String>,
    missing: Vec<String>,
    layer: Option<String>,
    bounds: Option<[f64; 4]>,
    width: f64,
}

impl PlanPick {
    /// PLAN_TOOL::zoomTo includes the widest corridor, then one third of the span and 2 mm.
    fn frame(&self) -> Option<[f64; 4]> {
        let [x, y, r, b] = self.bounds?;
        let margin = self.width + ((r - x).max(b - y) + 2. * self.width) / 3. + 2.;
        Some([x - margin, y - margin, r + margin, b + margin])
    }
}

fn resolve_pick(plan: &crate::plan::Plan, ids: Vec<String>, copper: impl Fn(&str) -> bool) -> Result<PlanPick, String> {
    let mut picked = PlanPick::default();
    let mut seen = HashSet::new();
    for id in ids {
        if !plan.has(&id) {
            picked.missing.push(id);
            continue;
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        if picked.layer.is_none() {
            picked.layer = plan.layer_of(&id).filter(|l| copper(l)).map(str::to_owned);
        }
        if let Some([l, t, r, b]) = plan.bounds(&id) {
            // Plan::bounds includes the half-width on each side of a corridor.
            let width = plan.corridors.iter().find(|c| c.id == id).map_or(0., |c| c.width);
            picked.width = picked.width.max(width);
            let half = width / 2.;
            let [l, t, r, b] = [l + half, t + half, r - half, b - half];
            let [x, y, u, v] = picked.bounds.unwrap_or([l, t, r, b]);
            picked.bounds = Some([x.min(l), y.min(t), u.max(r), v.max(b)]);
        }
        picked.selected.push(id);
    }
    if picked.selected.is_empty() {
        return Err(if picked.missing.is_empty() { "no ids given".into() }
            else { format!("no plan item has these ids: {}", picked.missing.join(", ")) });
    }
    Ok(picked)
}

impl KicadBloodPane {
    pub(super) fn route_plan(&mut self, request: IpcEnvelope, cx: &mut Context<Self>) {
        let Some(path) = request.document.as_deref() else {
            return request.reply_err("Name the open board");
        };
        let matches = |p: &Self| p.sheets.get(&EditorMode::Pcb).is_some_and(|s| is_file(s.doc.path(), Path::new(path)));
        let local = matches(self);
        if !local || self.mode() != EditorMode::Pcb {
            let peers = self.other_panes();
            let visible = peers.iter().find(|p| p.read(cx).mode() == EditorMode::Pcb && matches(p.read(cx)));
            if let Some(peer) = visible.or_else(|| peers.iter().find(|p| !local && matches(p.read(cx)))) {
                return peer.update(cx, |pane, cx| pane.answer_plan(request, cx));
            }
        }
        if !local {
            return request.reply_err("Board is no longer open");
        }
        self.answer_plan(request, cx);
    }

    fn answer_plan(&mut self, request: IpcEnvelope, cx: &mut Context<Self>) {
        let IpcCommand::Raw { cmd, params } = &request.command else { unreachable!() };
        match self.plan_request(cmd, params, cx) {
            Ok(value) => request.reply_ok(value),
            Err(e) => request.reply_err(e),
        }
    }

    fn plan_request(&mut self, cmd: &str, params: &Value, cx: &mut Context<Self>) -> Result<Value, String> {
        if cmd == "plan.view_state" {
            return Ok(json!({"in_plan_view": self.mode() == EditorMode::Pcb && self.ui.plan.is_open && self.ui.plan.alone}));
        }
        if self.plan_hand.is_some() {
            return Err("Plan tool busy".into());
        }
        let ids = serde_json::from_value(params["ids"].clone()).map_err(|_| "Expected plan item ids")?;
        let backdrop = u32::from(self.theme.canvas_bg()) >> 8;
        let sheet = self.sheets.get_mut(&EditorMode::Pcb).ok_or("No board")?;
        let view = sheet.read_plan(self.ui.plan.view.as_ref(), false, true, backdrop)?.ok_or("No routing plan")?;
        let pick = resolve_pick(&view.plan, ids, |name| sheet.layers.iter().any(|l| l.copper && l.name == name))?;
        if params["zoom"] == true && let Some(frame) = pick.frame() {
            sheet.view.fit(frame);
        }
        if let Some(layer) = pick.layer {
            sheet.tools.layer = layer;
        }
        let active = sheet.tools.layer.clone();
        if self.mode() != EditorMode::Pcb {
            self.enter(EditorMode::Pcb, cx);
        }
        self.ui.layers.active_layer = active.clone();
        self.ui.plan.is_open = true;
        self.ui.plan.alone = true;
        self.ui.plan.view = Some(view);
        self.pick_plan(pick.selected.iter().cloned().collect(), None);
        self.watch_plan(cx);
        cx.notify();
        Ok(json!({"selected":pick.selected,"missing":pick.missing,"active_layer":active,"in_plan_view":true}))
    }
}

#[cfg(test)]
mod selection_tests {
    use super::resolve_pick;

    #[test]
    fn plan_request_keeps_order_and_fits_the_whole_selection() {
        let p = crate::plan::Plan::parse(crate::plan::tests::SAMPLE).unwrap();
        let ids = ["n-1","wrong","s-1","c-1","s-1","p-1"].map(String::from);
        let choice = resolve_pick(&p, ids.into(), |_| true).unwrap();
        assert_eq!(choice.selected, ["n-1","s-1","c-1","p-1"]);
        assert_eq!(choice.missing, ["wrong"]);
        assert_eq!(choice.layer.as_deref(), Some("In4.Cu"));
        let second = resolve_pick(&p, vec!["s-1".into(), "c-1".into()], |name| name == "F.Cu").unwrap();
        assert_eq!(second.layer.as_deref(), Some("F.Cu"));
        assert_eq!(choice.bounds, Some([0.,-5.,20.,20.]));
        let margin = 2.4 + 29.8 / 3. + 2.;
        assert_eq!(choice.frame(), Some([-margin, -5. - margin, 20. + margin, 20. + margin]));
        assert!(resolve_pick(&p, vec!["g-1".into()], |_| true).is_err());
    }
}
