//! The routing plan panel: every corridor and plane, how far it is and what is wrong with it, and
//! the buttons with which the person approves or rejects.
use std::{collections::BTreeSet, sync::Arc};

use gpui::{MouseButton, SharedString, div, prelude::*, px, rgb, uniform_list};

use crate::plan::{Change, Checked, Decision, Run, Status, View, pick, problems_of};
use crate::theme::Theme;
use crate::ui::{Icon, PanelId, UiAction, UiCallback, icon, tooltip};

pub const HEIGHT: f32 = 230.;

#[derive(Debug, Clone, Default)]
pub struct PlanPanelState {
    pub is_open: bool,
    pub hide_done: bool,
    /// Plan view: the board steps back and the plan takes the clicks.
    pub alone: bool,
    pub view: Option<Arc<View>>,
    /// Why the board's plan cannot be shown.
    pub error: Option<String>,
    pub run: Option<Running>,
    pub checked: Option<Arc<Checked>>,
}
/// The plan is being routed or compared with the board.
#[derive(Debug, Clone)]
pub struct Running {
    pub what: Run,
    /// The person wants it to end. The step under way is finished first.
    pub stop: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    id: String,
    order: String,
    color: u32,
    name: String,
    layer: String,
    state: &'static str,
    status: Status,
    locked: bool,
    progress: String,
    /// The likely lengths of its nets, and by how much they differ. True for more than the group may.
    length: (String, bool),
    skew: (String, bool),
    problems: usize,
    why: String,
}

fn rows(view: &View, checked: Option<&Checked>, hide_done: bool) -> Vec<Row> {
    let plan = &view.plan;
    let found = |group: &str| checked.and_then(|c| c.found.get(group)).copied();
    let state = |s: Status, edited: bool| if s == Status::Proposed && edited { "edited" } else { s.name() };
    let trouble = |ids: &[&str]| {
        let all: Vec<_> = problems_of(&view.problems, ids).map(|p| p.text.clone()).collect();
        (all.len(), all.join("; "))
    };
    let measure = |c: &crate::plan::Corridor| {
        let measured = found(&c.group).filter(|f| f.high > 0.).map(|f| (f.low, f.high));
        let (low, high) = measured.or_else(|| view.lengths.get(&c.group).copied())?;
        Some((plan.group(&c.group)?, low, high))
    };
    let mut corridors: Vec<_> = plan.corridors.iter().collect();
    corridors.sort_by_key(|c| c.order);
    let mut out: Vec<Row> = corridors
        .into_iter()
        .map(|c| {
            let nets = plan.group(&c.group).map_or(0, |g| g.nets.len());
            let (mut problems, mut why) = trouble(&[&c.id, &c.group]);
            if let Some(f) = found(&c.group) {
                let said = [(f.open, "net not routed", "nets not routed"), (f.errors, "rule error", "rule errors")];
                let mut all: Vec<_> = said.iter().filter(|s| s.0 > 0).map(|&(n, one, more)| format!("{n} {}", if n == 1 { one } else { more })).collect();
                problems += all.len();
                all.extend((!why.is_empty()).then_some(why));
                why = all.join("; ");
            }
            Row {
                id: c.id.clone(),
                order: if c.order > 0 { c.order.to_string() } else { String::new() },
                color: plan.corridor_color(c),
                name: if nets > 0 { format!("{} ({nets})", plan.name(c)) } else { plan.name(c).to_owned() },
                layer: c.layer.clone(),
                state: state(c.status, c.edited),
                status: c.status,
                locked: c.locked,
                progress: if c.total > 0 { format!("{}/{}", c.routed, c.total) } else { String::new() },
                length: measure(c).map_or_else(Default::default, |(g, low, high)| {
                    let text = if high - low < 0.05 { format!("{high:.1}") } else { format!("{low:.1} to {high:.1}") };
                    (text, g.max_length > 0. && high > g.max_length)
                }),
                skew: measure(c).map_or_else(Default::default, |(g, low, high)| (format!("{:.2}", high - low), g.max_skew > 0. && high - low > g.max_skew)),
                problems,
                why,
            }
        })
        .collect();
    out.extend(plan.planes.iter().map(|p| {
        let (mut problems, mut why) = trouble(&[&p.id]);
        if let Some(lost) = checked.and_then(|c| c.planes.get(&p.id)).filter(|_| p.status == Status::Routed) {
            problems += 1;
            why = if why.is_empty() { lost.to_string() } else { format!("{lost}; {why}") };
        }
        Row {
            id: p.id.clone(),
            order: String::new(),
            color: p.color.unwrap_or_else(|| pick(&p.net)),
            name: format!("{} plane", crate::engine::net_shown(&p.net)),
            layer: p.layer.clone(),
            state: state(p.status, p.edited),
            status: p.status,
            locked: p.locked,
            progress: String::new(),
            length: Default::default(),
            skew: Default::default(),
            problems,
            why,
        }
    }));
    out.retain(|r| !hide_done || r.status != Status::Verified);
    out
}

pub fn render_plan_panel(state: &PlanPanelState, theme: &Theme, on_action: &UiCallback) -> impl IntoElement + use<> {
    let t = *theme;
    let press = |action: UiAction| {
        let on = on_action.clone();
        move |_: &gpui::MouseDownEvent, window: &mut gpui::Window, cx: &mut gpui::App| on(action.clone(), window, cx)
    };
    let button = |id: &'static str, label: String, hint: &'static str, on: bool, action: Option<UiAction>| {
        div()
            .id(id)
            .h(px(22.))
            .px_2()
            .flex()
            .items_center()
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_size(px(11.))
            .bg(if on { t.active() } else { t.bg() })
            .border_1()
            .border_color(if on { t.accent() } else { t.line() })
            .text_color(if action.is_some() { t.text() } else { t.faint() })
            .tooltip(tooltip(hint, None, t))
            .child(SharedString::from(label))
            .when_some(action, |d, action| d.cursor_pointer().hover(move |s| s.bg(t.hover())).on_mouse_down(MouseButton::Left, press(action)))
    };
    let view = state.view.clone();
    let chosen: BTreeSet<String> = view.as_ref().map(|v| v.selected.clone()).unwrap_or_default();
    let decide = |d: fn(BTreeSet<String>) -> Decision| (!chosen.is_empty()).then(|| UiAction::DecidePlan(d(chosen.clone())));
    let layer = view.as_ref().map(|v| v.layer.clone()).unwrap_or_default();
    let planned = view.as_ref().is_some_and(|v| v.plan.corridors.iter().any(|c| c.layer == layer) || v.plan.planes.iter().any(|p| p.layer == layer));
    let on_layer = |d: fn(String) -> Decision| planned.then(|| UiAction::DecidePlan(d(layer.clone())));
    let bar = div()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .bg(t.raise())
        .border_b_1()
        .border_color(t.line())
        .child(icon(Icon::Floorplan).size(px(13.)).text_color(t.accent()))
        .child(div().pr_2().whitespace_nowrap().child("Routing Plan"))
        .when(view.is_some(), |d| {
            d.child(button("plan-view", "Plan view".into(), "Dim the board and pick plan items on the canvas (Ctrl+Shift+R)", state.alone, Some(UiAction::TogglePlanView)))
                .child(div().w(px(8.)))
                .child(button("plan-approve", "Approve".into(), "Approve the picked items (A in plan view)", false, decide(Decision::Approve)))
                .child(button("plan-reject", "Reject".into(), "Reject the picked items (R in plan view)", false, decide(Decision::Reject)))
                .child(button("plan-lock", "Lock".into(), "Keep agents from changing the picked items, or let them again (L in plan view)", false, decide(Decision::Lock)))
                .child(div().w(px(8.)))
                .child(button("plan-approve-layer", format!("Approve {layer}"), "Approve all that is planned on the active layer", false, on_layer(Decision::ApproveLayer)))
                .child(button("plan-reject-layer", format!("Reject {layer}"), "Reject all that is planned on the active layer", false, on_layer(Decision::RejectLayer)))
                .child(button("plan-again", "Ask for a new plan".into(), "Take back every approval that is not routed yet, so that the agent plans anew", false, Some(UiAction::DecidePlan(Decision::Replan))))
                .child(div().w(px(8.)))
                .child(button("plan-hide", "Hide verified".into(), "Leave out what is routed and checked", state.hide_done, Some(UiAction::HidePlanDone)))
        })
        .child(div().flex_1())
        .child(
            div()
                .id("plan-close")
                .p(px(3.))
                .cursor_pointer()
                .bg(t.bg())
                .border_1()
                .border_color(t.line())
                .hover(move |s| s.bg(t.hover()))
                .tooltip(tooltip("Close Routing Plan", None, t))
                .on_mouse_down(MouseButton::Left, press(UiAction::TogglePanel(PanelId::Plan)))
                .child(icon(Icon::Close).size(px(12.)).text_color(t.dim())),
        );
    let shape = |some: bool, d: &dyn Fn(BTreeSet<String>) -> Change| (some && !chosen.is_empty()).then(|| UiAction::DecidePlan(Decision::Shape(d(chosen.clone()))));
    let (corridors, elsewhere) = view.as_ref().map_or((0, false), |v| {
        let n = v.plan.corridors.iter().filter(|c| chosen.contains(&c.id)).count();
        (n, chosen.iter().any(|id| v.plan.layer_of(id).is_some_and(|l| l != layer)))
    });
    let some = corridors > 0;
    let steps = view.as_ref().map_or((false, false), |v| v.steps);
    let tools = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .bg(t.raise())
        .border_b_1()
        .border_color(t.line())
        .child(button("plan-corridor", "Draw corridor".into(), "Draw the way a group of nets goes, on the active layer (Ctrl+Shift+B)", false, Some(UiAction::DrawPlan { plane: false })))
        .child(button("plan-plane", "Draw plane".into(), "Draw a plane region on the active layer (Ctrl+Shift+N)", false, Some(UiAction::DrawPlan { plane: true })))
        .child(button("plan-note", "Note".into(), "Write a note for the agent (N in plan view)", false, Some(UiAction::AddPlanNote)))
        .when(view.is_some(), |d| {
            // Stop has a place of its own: a second click on Route is not one on it.
            let start = |run| state.run.is_none().then_some(UiAction::RunPlan(run));
            d.child(div().w(px(8.)))
                .child(button("plan-route", "Route".into(), "Route what is approved, or only the picked items. Undo on the board takes a step back", false, start(Run::Route)))
                .child(button("plan-check", "Check".into(), "Compare the plan with the board: connections, design rules, length and skew", false, start(Run::Check)))
                .when_some(state.run.clone(), |d, run| {
                    d.when(run.what == Run::Route, |d| {
                        d.child(button("plan-stop", "Stop".into(), "End after the step under way. Route goes on from there", !run.stop, (!run.stop).then_some(UiAction::RunPlan(Run::Stop))))
                    })
                    .child(div().text_size(px(11.)).text_color(t.dim()).whitespace_nowrap().child(SharedString::from(run.text)))
                })
        })
        .when(view.is_some(), |d| {
            d.child(div().w(px(8.)))
                .child(button("plan-earlier", "Earlier".into(), "Route the picked corridors earlier ([ in plan view)", false, shape(some, &|ids| Change::Order { ids, later: false })))
                .child(button("plan-later", "Later".into(), "Route the picked corridors later (] in plan view)", false, shape(some, &|ids| Change::Order { ids, later: true })))
                .child(button("plan-wider", "Wider".into(), "Widen the picked corridors (W in plan view)", false, shape(some, &|ids| Change::Widen { ids, by: 1.2 })))
                .child(button("plan-narrower", "Narrower".into(), "Narrow the picked corridors (Shift+W in plan view)", false, shape(some, &|ids| Change::Widen { ids, by: 1. / 1.2 })))
                .child(button("plan-layer", format!("Move to {layer}"), "Move the picked items to the active layer", false, shape(elsewhere, &|ids| Change::ToLayer { ids, layer: layer.clone() })))
                .child(button("plan-merge", "Merge".into(), "Route the groups of the picked corridors as one bus", false, shape(corridors > 1, &Change::Merge)))
                .child(button("plan-split", "Split".into(), "Move some nets of the picked corridor into a corridor of their own", false, (corridors == 1 && chosen.len() == 1).then_some(UiAction::SplitPlanGroup)))
                .child(button("plan-delete", "Delete".into(), "Delete the picked items (Delete in plan view)", false, shape(true, &Change::Delete)))
                .child(div().w(px(8.)))
                .child(button("plan-undo", "Undo".into(), "Take back your last change of the plan (Ctrl+Z in plan view)", false, steps.0.then_some(UiAction::StepPlan { again: false })))
                .child(button("plan-redo", "Redo".into(), "Make it again (Ctrl+Shift+Z in plan view)", false, steps.1.then_some(UiAction::StepPlan { again: true })))
        });
    let cell = |w: f32| div().w(px(w)).flex_shrink_0().overflow_hidden().whitespace_nowrap();
    let head = div()
        .h(px(24.))
        .flex_shrink_0()
        .px_2()
        .gap_3()
        .flex()
        .items_center()
        .text_size(px(11.))
        .text_color(t.dim())
        .border_b_1()
        .border_color(t.line())
        .child(cell(40.).child("Order"))
        .child(cell(240.).child("Group"))
        .child(cell(64.).child("Layer"))
        .child(cell(90.).child("State"))
        .child(cell(60.).child("Routed"))
        .child(cell(104.).id("plan-length").child("Length, mm").tooltip(tooltip("Of the tracks once the plan was checked. Before, an estimate: along the corridor, then straight to the nearest pads. Red is longer than the group may be", None, t)))
        .child(cell(64.).id("plan-skew").child("Skew, mm").tooltip(tooltip("Between the shortest and the longest net. Red is more than the group may have", None, t)))
        .child(div().flex_1().child("Problems"));
    let shown = Arc::new(view.as_ref().map(|v| rows(v, state.checked.as_deref(), state.hide_done)).unwrap_or_default());
    let empty = match (&state.error, &view) {
        (Some(e), _) => Some(e.clone()),
        (None, None) => Some("This board has no routing plan yet. Draw a corridor or a plane, or let an agent propose one".into()),
        _ if shown.is_empty() => Some("Nothing to show".into()),
        _ => None,
    };
    let (on, count) = (on_action.clone(), shown.len());
    let list = uniform_list("plan-rows", count, move |range, _, _| {
        range
            .map(|i| {
                let r = &shown[i];
                let (id, on, picked) = (r.id.clone(), on.clone(), chosen.contains(&r.id));
                let state = match r.status {
                    Status::Verified => t.ok(),
                    Status::Rejected | Status::Failed => t.danger(),
                    Status::Approved | Status::Routing | Status::Routed => t.text(),
                    Status::Proposed => t.dim(),
                };
                div()
                    .id(i)
                    .w_full()
                    .h(px(22.))
                    .px_2()
                    .gap_3()
                    .flex()
                    .items_center()
                    .text_size(px(11.))
                    .cursor_pointer()
                    .bg(if picked { t.active() } else { t.panel() })
                    .hover(move |s| s.bg(t.hover()))
                    .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                        on(UiAction::PickPlanItem { id: id.clone(), add: e.modifiers.shift }, window, cx)
                    })
                    .child(cell(40.).text_color(t.dim()).child(SharedString::from(r.order.clone())))
                    .child(
                        cell(240.)
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(9.)).flex_shrink_0().bg(rgb(r.color)))
                            .child(SharedString::from(r.name.clone()))
                            .when(r.locked, |d| d.child(icon(Icon::Lock).size(px(11.)).text_color(t.dim()))),
                    )
                    .child(cell(64.).text_color(t.dim()).child(SharedString::from(r.layer.clone())))
                    .child(cell(90.).text_color(state).child(r.state))
                    .child(cell(60.).text_color(t.dim()).child(SharedString::from(r.progress.clone())))
                    .children([(104., &r.length), (64., &r.skew)].map(|(w, (text, over))| {
                        cell(w).text_color(if *over { t.danger() } else { t.dim() }).child(SharedString::from(text.clone()))
                    }))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_color(t.warn()).child(SharedString::from(r.why.clone())))
            })
            .collect()
    });
    div()
        .id("plan-panel")
        .h(px(HEIGHT))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(t.panel())
        .border_t_1()
        .border_color(t.line())
        .child(bar)
        .when(state.error.is_none(), |d| d.child(tools))
        .when(view.is_some(), |d| d.child(head))
        .when_some(empty, |d, why| d.child(div().px_2().py_2().text_size(px(11.)).text_color(t.dim()).child(SharedString::from(why))))
        .child(list.flex_1().min_h_0())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{Plan, tests::SAMPLE};

    #[test]
    fn rows_go_by_order_and_say_what_is_wrong() {
        let plan = Plan::parse(SAMPLE).unwrap();
        let problems = plan.problems(&Default::default(), 0.1);
        let lengths = [("g-1".to_string(), (20.5, 24.))].into();
        let view = View { plan, problems, lengths, layer: "F.Cu".into(), ..View::default() };
        let all = rows(&view, None, false);
        let seen: Vec<_> = all.iter().map(|r| (r.name.as_str(), r.state, r.progress.as_str(), r.problems)).collect();
        assert_eq!(seen, [("DDR (2)", "proposed", "", 3), ("c-2", "routed", "3/4", 1), ("+1V8 plane", "approved", "", 0)]);
        assert_eq!((&all[0].length, &all[0].skew), (&("20.5 to 24.0".into(), false), &("3.50".into(), true)));
        assert!(all[0].why.starts_with("DDR crosses c-2 on F.Cu; "));
        // What was measured on the board goes before what was estimated.
        let found = crate::plan::Found { open: 1, errors: 2, low: 10., high: 10.5, ok: false };
        let checked = Checked { found: [("g-1".to_string(), found)].into(), ..Checked::default() };
        let all = rows(&view, Some(&checked), false);
        assert_eq!((all[0].length.0.as_str(), all[0].skew.0.as_str(), all[0].problems), ("10.0 to 10.5", "0.50", 5));
        assert!(all[0].why.starts_with("1 net not routed; 2 rule errors; DDR crosses"));
        // A plane that was undone still counts as routed in the plan.
        let mut view = view;
        let id = view.plan.planes[0].id.clone();
        let checked = Checked { planes: [(id, "Its zone is not on the board")].into(), ..Checked::default() };
        assert_eq!(rows(&view, Some(&checked), false)[2].problems, 0, "it is only approved");
        view.plan.planes[0].status = Status::Routed;
        let all = rows(&view, Some(&checked), false);
        assert_eq!((all[2].problems, all[2].why.as_str()), (1, "Its zone is not on the board"));
    }
}
