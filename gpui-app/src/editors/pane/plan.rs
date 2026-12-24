//! The routing plan in the PCB editor: shown while its panel is open, and steered in plan view.
//! Decisions come from the person's clicks and keys alone.
use super::*;
use crate::plan::{Decision, PlanFile, View};
use std::{collections::BTreeSet, sync::Arc};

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
    fn read_plan(&mut self, picked: BTreeSet<String>, alone: bool, backdrop: u32) -> Result<Option<Arc<View>>, String> {
        if self.plan.path() != self.doc.path().with_extension("kicad_plan") {
            self.plan = PlanFile::beside(self.doc.path());
        }
        let changed = self.plan.refresh();
        let Some(plan) = &self.plan.plan else { return Ok(None) };
        let revision = self.doc.revision();
        let shown = self.scene.plan.as_ref();
        let fresh = shown.filter(|v| !changed && self.planned == Some(revision) && v.plan == *plan);
        let problems = match fresh {
            Some(v) if v.layer == self.tools.layer && v.selected == picked && v.alone == alone && v.backdrop == backdrop => {
                return Ok(Some(v.clone()));
            }
            Some(v) => v.problems.clone(),
            // Moving the mouse does not wait for an agent, so this is looked at again later.
            None if self.doc.turn_now().is_none() => {
                self.planned = None;
                shown.map(|v| v.problems.clone()).unwrap_or_default()
            }
            None => {
                let plan = plan.clone();
                let nets = self.doc.nets()?.into_iter().map(|n| n.0).collect();
                self.planned = Some(revision);
                plan.problems(&nets, pitch(self.doc.path()))
            }
        };
        let plan = self.plan.plan.clone().unwrap_or_default();
        let selected = picked.into_iter().filter(|id| plan.layer_of(id).is_some()).collect();
        Ok(Some(Arc::new(View { plan, problems, layer: self.tools.layer.clone(), selected, alone, backdrop })))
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
            sheet.scene.plan = None;
            return;
        }
        let picked = self.ui.plan.view.as_ref().map(|v| v.selected.clone()).unwrap_or_default();
        match sheet.read_plan(picked, self.ui.plan.alone, backdrop) {
            Ok(view) => {
                sheet.scene.plan = view.clone();
                self.ui.plan.alone &= view.is_some();
                (self.ui.plan.view, self.ui.plan.error) = (view, sheet.plan.error.clone());
            }
            Err(e) => self.message = Some(e),
        }
    }
    fn pick_plan(&mut self, picked: BTreeSet<String>) {
        if let Some(view) = &mut self.ui.plan.view {
            Arc::make_mut(view).selected = picked;
        }
        // The canvas has the picture from before, so this counts as a change.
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
                plan.is_open = true;
                self.show_plan();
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
                self.pick_plan(picked);
            }
            UiAction::DecidePlan(decision) => self.decide_plan(&decision),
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
            Decision::Replan => "Asked for a new plan. Nothing unrouted is approved any more".into(),
        };
        self.message = Some(done.map_or_else(|e| e, |()| say));
        self.show_plan();
    }
    /// A click in plan view. `false` leaves it to the board.
    pub(super) fn click_plan(&mut self, raw: XY, add: bool) -> bool {
        let (true, EditorMode::Pcb, Some(view)) = (self.ui.plan.alone, self.mode(), self.ui.plan.view.clone()) else { return false };
        let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb) else { return false };
        // A track that is being drawn goes on.
        if sheet.tools.mode() != &Mode::Select {
            return false;
        }
        let reach = 6. / sheet.view.px_per_mm();
        let mut hit = view.plan.hit(raw, &view.layer, reach);
        if hit.is_none() {
            // What another layer has here. A corridor is meant before the plane it lies on.
            let layers: BTreeSet<&str> = view.plan.corridors.iter().map(|c| c.layer.as_str()).chain(view.plan.planes.iter().map(|p| p.layer.as_str())).collect();
            let found: Vec<&str> = layers.into_iter().filter_map(|l| view.plan.hit(raw, l, reach)).collect();
            hit = found.iter().find(|id| view.plan.corridors.iter().any(|c| c.id == **id)).or(found.first()).copied();
            if let Some(layer) = hit.and_then(|id| view.plan.layer_of(id)) {
                sheet.tools.layer = layer.to_owned();
            }
        }
        let mut picked = if add { view.selected.clone() } else { BTreeSet::new() };
        if let Some(id) = hit {
            if !(add && picked.remove(id)) {
                picked.insert(id.to_owned());
            }
        }
        self.pick_plan(picked);
        true
    }
    /// The keys plan view has for itself. `false` leaves one to the editor.
    pub(super) fn plan_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let (true, EditorMode::Pcb, Some(view)) = (self.ui.plan.alone, self.mode(), self.ui.plan.view.clone()) else { return false };
        if self.sheets.get(&EditorMode::Pcb).is_none_or(|s| s.tools.mode() != &Mode::Select) {
            return false;
        }
        let picked = view.selected.clone();
        let decide: fn(BTreeSet<String>) -> Decision = match key {
            "escape" if !picked.is_empty() => {
                self.pick_plan(BTreeSet::new());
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
