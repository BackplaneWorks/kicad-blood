//! Routing the plan and comparing it with the board. The engine's server does both, as it does for
//! agents, but what it draws here is the person's own edit.
use super::*;
use crate::engine::agents;
use crate::plan::{Checked, Found, Run, Status};
use crate::ui::plan_panel::Running;
use std::collections::BTreeMap;

const ROUTE: &str = "kiapi.backplane.plan.RoutePlan";
const VERIFY: &str = "kiapi.backplane.plan.VerifyPlan";
/// Nets of one step. The board waits for a step, so it is KiCad's own small number.
const NETS: u8 = 4;

/// One step of the routing.
#[derive(Debug, Default, PartialEq)]
struct Step {
    done: bool,
    corridor: String,
    routed: u64,
    total: u64,
    failed: u64,
    /// What it drew.
    made: usize,
}
impl Step {
    fn read(b: &[u8]) -> Self {
        let n = |field| agents::number(b, field);
        let corridor = agents::texts(b, 3).pop().unwrap_or_default();
        Self { done: n(1) != 0, corridor, routed: n(4), total: n(5), failed: n(6), made: agents::texts(b, 7).len() }
    }
}
/// What was routed so far: the last count of each corridor, and the planes.
#[derive(Debug, Default)]
struct Tally {
    corridors: BTreeMap<String, (u64, u64)>,
    planes: usize,
    made: usize,
}
/// What follows a step.
enum Next {
    Step,
    /// The zones give way to what was drawn. Then this is said.
    Fill(String),
    End,
}
impl Tally {
    fn add(&mut self, step: &Step) {
        self.made += step.made;
        if !step.corridor.is_empty() {
            self.corridors.insert(step.corridor.clone(), (step.routed, step.total));
        } else if step.done {
            self.planes += step.made;
        }
    }
    fn say(&self, stopped: bool) -> String {
        let (routed, total) = self.corridors.values().fold((0, 0), |a, c| (a.0 + c.0, a.1 + c.1));
        let mut parts = vec![];
        if !self.corridors.is_empty() {
            parts.push(format!("{routed} of {total} nets are routed"));
        }
        if self.planes > 0 {
            parts.push(if self.planes == 1 { "1 plane is poured".into() } else { format!("{} planes are poured", self.planes) });
        }
        if parts.is_empty() {
            return if stopped { "Stopped".into() } else { "Nothing was routed. Its layer or group may be rejected".into() };
        }
        format!("{}{}", if stopped { "Stopped. " } else { "" }, parts.join(", "))
    }
}
/// The report of a check, by group.
fn found(b: &[u8]) -> Result<HashMap<String, Found>, String> {
    let report = agents::texts(b, 2).pop().unwrap_or_default();
    let report: HashMap<String, Value> = serde_json::from_str(&report).map_err(|e| format!("Cannot read the check of the plan: {e}"))?;
    let one = |v: &Value| {
        let mm = |k: &str| v[k].as_f64().unwrap_or(0.);
        Found { ok: v["ok"] == true, open: v["unrouted"].as_i64().unwrap_or(0), errors: v["drc"].as_i64().unwrap_or(0), low: mm("min_length"), high: mm("max_length") }
    };
    Ok(report.iter().map(|(id, v)| (id.clone(), one(v))).collect())
}
/// `planes` are those that were poured, `lost` those of them that could not be confirmed.
fn verdict(found: &HashMap<String, Found>, planes: usize, lost: usize) -> String {
    let count = |groups: usize, planes: usize| {
        let some = |n: usize, one: &str| (n > 0).then(|| format!("{n} {one}{}", if n == 1 { "" } else { "s" }));
        [some(groups, "group"), some(planes, "plane")].into_iter().flatten().collect::<Vec<_>>().join(" and ")
    };
    let bad = found.values().filter(|f| !f.ok).count();
    let all = count(found.len(), planes);
    match bad + lost {
        _ if all.is_empty() => "The plan has nothing to check yet".into(),
        0 => format!("Checked {all}. The board is as planned"),
        1 => format!("Checked {all}. {} is not as planned yet", count(bad, lost)),
        _ => format!("Checked {all}. {} are not as planned yet", count(bad, lost)),
    }
}
/// Why the check left poured planes unconfirmed. It confirms a plane whose zone is there and whose net has no errors.
fn unconfirmed(plan: &crate::plan::Plan, present: &HashSet<String>) -> HashMap<String, &'static str> {
    let why = |id: &String| if present.contains(id) { "Rule errors on its net" } else { "Its zone is not on the board" };
    plan.planes.iter().filter(|p| p.status == Status::Routed).map(|p| (p.id.clone(), why(&p.id))).collect()
}

// VerifyPlan compares nanometres. The plan or the raw board polygon can
// repeat the starting vertex, whereas the engine stores an open point list.
fn same_ring(plan: &[[f64; 2]], zone: &[[f64; 2]]) -> bool {
    fn nm(p: &[f64; 2]) -> [f64; 2] {
        p.map(|x| (x * 1_000_000.).round())
    }
    fn vertices(ring: &[[f64; 2]]) -> &[[f64; 2]] {
        if ring.len() > 1 && nm(&ring[0]) == nm(&ring[ring.len() - 1]) {
            &ring[..ring.len() - 1]
        } else {
            ring
        }
    }
    vertices(plan).iter().map(nm).eq(vertices(zone).iter().map(nm))
}

// Names survive net and layer changes. A renamed zone can still be
// recognized by its outline, including any holes.
fn matches_plane(p: &crate::plan::Plane, net: &str, name: &str, zone: &crate::engine::ZoneLine) -> bool {
    p.net == net && zone.layers.contains(&p.layer)
        && ((!p.id.is_empty() && name.strip_prefix("plan:") == Some(p.id.as_str()))
            || (!p.outline.is_empty() && p.outline.len() == zone.outline.len()
                && p.outline.iter().zip(&zone.outline).all(|(a, b)| same_ring(a, b))))
}

/// RoutePlan names each new zone "plan:<plane id>". A zone remains present
/// even when unfilled. Read all its names at one revision, including unsaved edits.
fn poured_planes(doc: &mut Document, plan: &crate::plan::Plan) -> Result<HashSet<String>, String> {
    let _turn = doc.turn()?;
    let mut ids = HashSet::new();
    for zone in doc.zones()?.into_iter().filter(|z| !z.rule) {
        let fields = doc.properties(zone.id)?;
        let name = fields.iter().find(|f| f.0 == "Zone name")
            .ok_or("Cannot check the names of the board's zones")?;
        if let Some(net) = doc.class_net(zone.id)? {
            for p in &plan.planes {
                if matches_plane(p, &net, &name.1, &zone) {
                    ids.insert(p.id.clone());
                }
            }
        }
    }
    Ok(ids)
}

impl KicadBloodPane {
    pub(super) fn run_plan(&mut self, run: Run, cx: &mut Context<Self>) {
        if let Some(on) = &mut self.ui.plan.run {
            on.stop |= run == Run::Stop;
            return;
        }
        let started = match run {
            Run::Stop => return,
            Run::Route => self.route_plan_items(cx),
            Run::Check => self.check_plan(cx),
        };
        if let Err(e) = started {
            self.message = Some(e);
        }
    }
    fn route_plan_items(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.plan_hand.is_some() {
            return Err("Finish what you are drawing first".into());
        }
        let view = self.ui.plan.view.clone().ok_or("This board has no routing plan")?;
        let picked: BTreeSet<String> = view.selected.iter().filter(|id| view.plan.layer_of(id).is_some()).cloned().collect();
        let sheet = self.sheets.get_mut(&EditorMode::Pcb).ok_or("No board is open")?;
        let (anew, ids) = if view.plan.planes.iter().any(|p| picked.is_empty() || picked.contains(&p.id)) {
            let present = poured_planes(&mut sheet.doc, &view.plan)?;
            view.plan.to_route_on(&picked, |p| present.contains(&p.id))?
        } else {
            view.plan.to_route(&picked)?
        };
        if !anew.is_empty() {
            sheet.plan.decide(&Decision::Again(anew))?;
        }
        let path = sheet.doc.path().to_owned();
        let mut body = agents::field(1, &agents::board_spec(&path));
        ids.iter().for_each(|id| body.extend(agents::field(2, id.as_bytes())));
        body.extend([3 << 3, NETS]);
        self.ui.plan.run = Some(Running { what: Run::Route, stop: false, text: "Routing".into() });
        self.message = None;
        self.show_plan();
        cx.spawn(async move |this, cx| {
            let mut tally = Tally::default();
            loop {
                let ask = body.clone();
                let step = cx.background_executor().spawn(async move { agents::person_call(ROUTE, &ask) }).await;
                let next = this.update(cx, |this, cx| {
                    let next = this.plan_routed(&path, step.map(|b| Step::read(&b)), &mut tally);
                    this.sync();
                    cx.notify();
                    next
                });
                match next {
                    Ok(Next::Step) => {}
                    Ok(Next::Fill(say)) => return Self::fill_after_plan(this, path, say, cx).await,
                    Ok(Next::End) | Err(_) => return,
                }
            }
        })
        .detach();
        Ok(())
    }
    /// Tracks cross the zones that were there, so these are poured anew, as one step of their own.
    async fn fill_after_plan(this: gpui::WeakEntity<Self>, path: PathBuf, say: String, cx: &mut gpui::AsyncApp) {
        let mut result = Ok(());
        // Someone may edit meanwhile. Then what the board is now is poured.
        for _ in 0..4 {
            let start = this.update(cx, |this, _| {
                let sheet = this.sheets.get_mut(&EditorMode::Pcb).filter(|s| s.doc.path() == path).ok_or("The board was closed")?;
                if this.filling {
                    return Err("They were being filled already".into());
                }
                let fill = sheet.doc.start_fill()?;
                this.filling = true;
                Ok::<_, String>(fill)
            });
            let Ok(start) = start else { return };
            let fill = match start {
                Ok(fill) => fill,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            };
            let filled = cx.background_executor().spawn(async move { fill.run() }).await;
            let done = this.update(cx, |this, _| {
                this.filling = false;
                let sheet = this.sheets.get_mut(&EditorMode::Pcb).filter(|s| s.doc.path() == path).ok_or("The board was closed")?;
                let made = sheet.doc.finish_fill(None, filled?)?;
                sheet.shared.record(HUMAN_ACTOR_ID, "fill_zones", made);
                this.refresh(EditorMode::Pcb)
            });
            let Ok(done) = done else { return };
            result = done;
            if result.as_ref().err().is_none_or(|e| e != FILL_STALE) {
                break;
            }
        }
        let _ = this.update(cx, |this, cx| {
            this.ui.plan.run = None;
            this.message = Some(match result {
                Ok(()) => format!("{say}. The zones are filled again"),
                Err(e) => format!("{say}. Fill the zones before you check: {e}"),
            });
            this.show_plan();
            this.sync();
            cx.notify();
        });
    }
    /// Shows a step of the routing.
    fn plan_routed(&mut self, path: &Path, step: Result<Step, String>, tally: &mut Tally) -> Next {
        let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb).filter(|s| s.doc.path() == path) else {
            self.ui.plan.run = None;
            return Next::End;
        };
        let step = sheet.catch_up().and(step);
        let stop = self.ui.plan.run.as_ref().is_none_or(|r| r.stop);
        let ended = match step {
            Err(e) => Some(e),
            Ok(step) => {
                tally.add(&step);
                let name = self.ui.plan.view.as_ref().and_then(|v| Some(v.plan.name(v.plan.corridors.iter().find(|c| c.id == step.corridor)?).to_owned()));
                if let (Some(run), Some(name)) = (&mut self.ui.plan.run, name) {
                    run.text = format!("{name}: {} of {} nets", step.routed, step.total);
                }
                (step.done || stop).then(|| tally.say(!step.done))
            }
        };
        let zones = tally.made > 0 && self.sheets.get_mut(&EditorMode::Pcb).is_some_and(|s| s.doc.zones().is_ok_and(|z| !z.is_empty()));
        let next = match (ended, &mut self.ui.plan.run) {
            (None, _) => Next::Step,
            (Some(say), Some(run)) if zones => {
                (run.stop, run.text) = (true, "Filling the zones".into());
                Next::Fill(say)
            }
            (ended, _) => {
                (self.ui.plan.run, self.message) = (None, ended);
                Next::End
            }
        };
        self.show_plan();
        next
    }
    fn check_plan(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        // The report is about the groups and planes as they are now. Someone may change them meanwhile.
        let about = self.ui.plan.view.as_ref().ok_or("This board has no routing plan")?.plan.subject();
        let sheet = self.sheets.get_mut(&EditorMode::Pcb).ok_or("No board is open")?;
        let (path, revision) = (sheet.doc.path().to_owned(), sheet.doc.revision());
        let body = agents::field(1, &agents::board_spec(&path));
        self.ui.plan.run = Some(Running { what: Run::Check, stop: false, text: "Checking the plan against the board".into() });
        self.message = None;
        let report = cx.background_executor().spawn(async move { found(&agents::person_call(VERIFY, &body)?) });
        cx.spawn(async move |this, cx| {
            let report = report.await;
            let _ = this.update(cx, |this, cx| {
                this.ui.plan.run = None;
                // The plan has its new states now.
                this.show_plan();
                let Some(sheet) = this.sheets.get_mut(&EditorMode::Pcb).filter(|s| s.doc.path() == path) else { return cx.notify() };
                this.message = Some(match report {
                    Err(e) => e,
                    Ok(_) if sheet.doc.revision() != revision => "The board changed while it was being checked. Check again".into(),
                    Ok(_) if this.ui.plan.view.as_ref().is_none_or(|v| v.plan.subject() != about) => "The plan changed while it was being checked. Check again".into(),
                    Ok(found) => match this.ui.plan.view.as_ref().map(|v| Ok((v, poured_planes(&mut sheet.doc, &v.plan)?))).transpose() {
                        Err(e) => e,
                        Ok(now) => {
                            let planes = now.as_ref().map(|(v, present)| unconfirmed(&v.plan, present)).unwrap_or_default();
                            let poured = now.map_or(0, |(v, _)| v.plan.planes.iter().filter(|p| p.status.done()).count());
                            let say = verdict(&found, poured, planes.len());
                            this.ui.plan.checked = Some(Arc::new(Checked { board: path, revision, about, found, planes }));
                            say
                        }
                    },
                });
                this.sync();
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Found, Step, Tally, agents, found, verdict};

    #[test]
    fn plane_identity_requires_net_and_layer_even_when_named() {
        let plan = crate::plan::Plan::parse(crate::plan::tests::SAMPLE).unwrap();
        let p = &plan.planes[0];
        let mut zone = crate::engine::ZoneLine {
            id: 1, priority: 0, layers: vec![p.layer.clone()], outline: p.outline.clone(),
            rule: false, filled: false,
        };
        assert!(!super::matches_plane(p, "+3V3", "plan:p-1", &zone));
        zone.layers = vec!["F.Cu".into()];
        assert!(!super::matches_plane(p, &p.net, "plan:p-1", &zone));
        zone.layers.push(p.layer.clone());
        assert!(super::matches_plane(p, &p.net, "renamed", &zone));
        zone.outline[0][0][0] += 1.;
        assert!(!super::matches_plane(p, &p.net, "plan:p-2", &zone));
        assert!(super::matches_plane(p, &p.net, "plan:p-1", &zone));
    }

    #[test]
    fn renamed_plane_matches_closed_rings_at_board_precision() {
        let mut plan = crate::plan::Plan::parse(crate::plan::tests::SAMPLE).unwrap();
        let p = &mut plan.planes[0];
        p.outline.push(vec![[2., 2.], [4., 2.], [4., 4.]]);
        let mut zone = crate::engine::ZoneLine {
            id: 1, priority: 0, layers: vec![p.layer.clone()], outline: p.outline.clone(),
            rule: false, filled: false,
        };
        for ring in &mut p.outline {
            ring.push(ring[0]);
        }
        p.outline[0][0][0] -= 0.0000004;
        zone.outline[1][1][0] += 0.0000004;
        assert!(super::matches_plane(p, &p.net, "renamed", &zone));
        zone.outline[1][1][0] += 0.0000002;
        assert!(!super::matches_plane(p, &p.net, "renamed", &zone));
        zone.outline.pop();
        assert!(!super::matches_plane(p, &p.net, "renamed", &zone));
    }

    #[test]
    #[ignore = "requires Blood and a board with a RoutePlan zone"]
    fn live_plan_zone_prevents_duplicate_pour() {
        let board = std::path::PathBuf::from(std::env::var_os("PLAN_BOARD").unwrap());
        let mut doc = crate::engine::Document::open(&board).unwrap();
        let source = std::fs::read_to_string(board.with_extension("kicad_plan")).unwrap();
        let mut plan = crate::plan::Plan::parse(&source).unwrap();
        let present = super::poured_planes(&mut doc, &plan).unwrap();
        let plane = plan.planes.iter().find(|p| present.contains(&p.id)).unwrap();
        let mut renamed = plane.clone();
        let picked = [plane.id.clone()].into_iter().collect();
        assert!(plan.to_route_on(&picked, |p| present.contains(&p.id)).unwrap_err().contains("already"));
        renamed.id = "other-name".into();
        plan.planes = vec![renamed];
        assert!(super::poured_planes(&mut doc, &plan).unwrap().contains("other-name"));
        for ring in &mut plan.planes[0].outline {
            if ring.first() != ring.last() {
                ring.push(ring[0]);
            }
        }
        assert!(super::poured_planes(&mut doc, &plan).unwrap().contains("other-name"));
        plan.planes[0].outline[0][0][0] += 1.;
        assert!(!super::poured_planes(&mut doc, &plan).unwrap().contains("other-name"));
    }

    #[test]
    fn answers_are_read_and_said() {
        let number = |field: u8, n: u8| vec![field << 3, n];
        let step = [agents::field(3, b"c-1"), number(4, 3), number(5, 8), number(6, 1), agents::field(7, b"a"), agents::field(7, b"b")].concat();
        let step = Step::read(&step);
        assert_eq!(step, Step { done: false, corridor: "c-1".into(), routed: 3, total: 8, failed: 1, made: 2 });
        let mut tally = Tally::default();
        assert_eq!(tally.say(true), "Stopped");
        assert!(tally.say(false).starts_with("Nothing was routed"));
        tally.add(&step);
        tally.add(&Step { routed: 7, ..step });
        assert_eq!(tally.say(true), "Stopped. 7 of 8 nets are routed");
        tally.add(&Step::read(&[number(1, 1), agents::field(7, b"z")].concat()));
        assert_eq!(tally.say(false), "7 of 8 nets are routed, 1 plane is poured");

        let report = br#"{"g-1":{"drc":0,"max_length":12.5,"min_length":11,"ok":true,"skew":1.5,"unrouted":0},"g-2":{"drc":2,"max_length":0,"min_length":0,"ok":false,"skew":0,"unrouted":1}}"#;
        let found = found(&agents::field(2, report)).unwrap();
        assert_eq!(found["g-1"], Found { ok: true, open: 0, errors: 0, low: 11., high: 12.5 });
        assert_eq!((found["g-2"].open, found["g-2"].errors), (1, 2));
        // The check itself moves a plane between routed and verified. Anything else about it makes the report an old one.
        let mut plan = crate::plan::Plan::parse(crate::plan::tests::SAMPLE).unwrap();
        plan.planes[0].status = crate::plan::Status::Routed;
        let about = plan.subject();
        plan.planes[0].status = crate::plan::Status::Verified;
        assert_eq!(plan.subject(), about);
        let changes: [fn(&mut crate::plan::Plane); 4] = [|p| p.layer = "B.Cu".into(), |p| p.net = "other".into(), |p| p.outline[0][0][0] += 1., |p| p.status = crate::plan::Status::Proposed];
        for change in changes {
            let mut other = plan.clone();
            change(&mut other.planes[0]);
            assert_ne!(other.subject(), about);
        }
        assert_eq!(verdict(&found, 0, 0), "Checked 2 groups. 1 group is not as planned yet");
        assert_eq!(verdict(&found, 3, 2), "Checked 2 groups and 3 planes. 1 group and 2 planes are not as planned yet");
        assert_eq!(verdict(&Default::default(), 1, 0), "Checked 1 plane. The board is as planned");
        assert_eq!(verdict(&Default::default(), 0, 0), "The plan has nothing to check yet");
        assert!(super::found(b"").is_err());
    }
}
