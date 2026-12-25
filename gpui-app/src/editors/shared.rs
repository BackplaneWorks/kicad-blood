//! One document edited by the person and any number of agents at once: who may change what, what
//! has changed since an agent last looked, and what the canvas shows of the others.
//!
//! The person is never locked out. Starting an edit inside an agent's region takes the region
//! over, and the agent hears of it as a `takeover` event. Agents are refused only where the
//! person is in the middle of an edit, or inside another agent's region.
use super::tools::{Edit, Graphic};
use crate::canvas::{Presence, Rect, XY};
use crate::coedit::{ActorPresence, CoeditState, HUMAN_ACTOR_ID, TakeoverNotice, actor_color_rgb};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// An agent that has gone quiet loses its regions.
pub const LEASE: Duration = Duration::from_secs(30);
/// How long a finished edit stays marked on the canvas.
pub const MARK: Duration = Duration::from_secs(2);
/// An area nothing overlaps, for items guarded by id alone.
pub const NOWHERE: Rect = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
const EVENTS: usize = 4096;

struct Event {
    seq: u64,
    actor: String,
    op: String,
    ids: Vec<u64>,
}

#[derive(Default)]
pub struct Shared {
    pub coedit: CoeditState,
    seq: u64,
    events: VecDeque<Event>,
    marks: Vec<(String, Rect, Instant)>,
    /// The person has an operation in hand, not just a selection.
    editing: bool,
}

pub fn union(a: Rect, b: Rect) -> Rect {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The items an edit changes and the points it draws at.
pub fn touches(edit: &Edit) -> (Vec<u64>, Vec<XY>) {
    match edit {
        Edit::Move { ids, .. }
        | Edit::Drag { ids, .. }
        | Edit::DragTurned { ids, .. }
        | Edit::DragTrack { ids, .. }
        | Edit::Duplicate { ids, .. }
        | Edit::Rotate { ids, .. }
        | Edit::Flip { ids, .. }
        | Edit::RenewFootprints { ids, .. }
        | Edit::Unfill { ids }
        | Edit::MergeZones { ids }
        | Edit::Mend { ids, .. }
        | Edit::Outset { ids, .. }
        | Edit::StackFrom { ids }
        | Edit::TidyDrawings { ids, .. }
        | Edit::Convert { ids, .. }
        | Edit::CutCorners { ids, .. }
        | Edit::BreakWires { ids, .. }
        | Edit::Autoplace { ids }
        | Edit::ChangeText { ids, .. }
        | Edit::SwapPlaces { ids }
        | Edit::PutTogether { ids, .. }
        | Edit::Delete { ids } => (ids.clone(), vec![]),
        Edit::CleanUp { gone, grown } => (gone.iter().copied().chain(grown.iter().map(|g| g.0)).collect(), vec![]),
        Edit::SwapLabels { rows } => (rows.concat(), vec![]),
        Edit::SwapPins { id, .. } | Edit::Pad { id, .. } | Edit::SetProperty { id, .. } | Edit::Redraw { id, .. } | Edit::BreakTrack { id, .. } => (vec![*id], vec![]),
        Edit::Arrange { moves, copies, .. } => (moves.iter().chain(copies).map(|m| m.0).collect::<std::collections::BTreeSet<_>>().into_iter().collect(), vec![]),
        Edit::Teardrops { sites, .. } => (sites.iter().map(|s| s.0).collect::<std::collections::BTreeSet<_>>().into_iter().collect(), vec![]),
        Edit::SetProperties { changes } => (changes.iter().map(|c| c.0).collect(), vec![]),
        Edit::PlaceSymbol { at, .. }
        | Edit::PlaceUnit { at, .. }
        | Edit::PlaceFootprint { at, .. }
        | Edit::Junction { at }
        | Edit::NoConnect { at }
        | Edit::Label { at, .. }
        | Edit::BusEntry { at, .. }
        | Edit::SheetPin { at, .. }
        | Edit::Text { at, .. } => (vec![], vec![*at]),
        Edit::Plate { ends, .. } => (vec![], ends.to_vec()),
        Edit::Sheet { at, size, .. } => (vec![], vec![*at, [at[0] + size[0], at[1] + size[1]]]),
        Edit::SheetPins { id, .. } | Edit::DropPins { id, .. } => (vec![*id], vec![]),
        Edit::Paste { to, .. } => (vec![], vec![*to]),
        Edit::PutOn { spots, .. } => (vec![], spots.iter().map(|s| s.at).collect()),
        Edit::Unfold { at, label, points, .. } => (vec![], [*at, *label].into_iter().chain(points.iter().copied()).collect()),
        Edit::Wire { points, .. } | Edit::Zone { points, .. } => (vec![], points.clone()),
        Edit::Route { legs, vias, .. } => {
            (vec![], legs.iter().flat_map(|l| l.points.iter().copied()).chain(vias.iter().copied()).collect())
        }
        Edit::Reshape { id, points } | Edit::CutZone { id, points } => (vec![*id], points.clone()),
        Edit::CopyZone { id, points, .. } => (vec![*id], points.clone().unwrap_or_default()),
        Edit::ReshapePair { ids, points } => (ids.to_vec(), points.concat()),
        Edit::RoutePair { halves, .. } => {
            let all = halves.iter().flat_map(|h| h.legs.iter().flat_map(|l| l.points.iter().copied()).chain(h.vias.iter().copied()));
            (vec![], all.collect())
        }
        Edit::Stack { stack, ids, .. } => (ids.clone(), stack.hops.clone()),
        Edit::Dimension { shape, .. } => (vec![], shape.grips()),
        Edit::Graphic { shape, .. } => (
            vec![],
            match shape {
                Graphic::Line(a, b) | Graphic::Rect(a, b) => vec![*a, *b],
                Graphic::Arc(a, m, b) => vec![*a, *m, *b],
                Graphic::Circle([x, y], r) => vec![[x - r, y - r], [x + r, y + r]],
                Graphic::Curve(points) => points.to_vec(),
                Graphic::Ellipse(o) => o.line(),
                Graphic::Poly(points) | Graphic::FilledPoly(points) => points.clone(),
            },
        ),
        Edit::Annotate | Edit::FillZones | Edit::SwapLayers { .. } | Edit::UpdateFromSchematic { .. } => (vec![], vec![]),
    }
}

/// The area of an edit: what it draws and, for a move, where the items are and where they go.
pub fn area(edit: &Edit, items: Option<Rect>) -> Option<Rect> {
    let mut out = items;
    if let (Some(r), Edit::Move { delta: d, .. } | Edit::Drag { delta: d, .. } | Edit::DragTurned { delta: d, .. } | Edit::Duplicate { delta: d, .. }) =
        (items, edit)
    {
        out = Some(union(r, [r[0] + d[0], r[1] + d[1], r[2] + d[0], r[3] + d[1]]));
    }
    for [x, y] in touches(edit).1 {
        let point = [x, y, x, y];
        out = Some(out.map_or(point, |r| union(r, point)));
    }
    out
}

impl Shared {
    /// The regions no one else may change now: agents' own, and the person's during an edit.
    pub fn claims(&self) -> impl Iterator<Item = &crate::coedit::ActorLease> {
        self.coedit.leases.values().filter(|l| self.editing || l.actor_id != HUMAN_ACTOR_ID)
    }
    /// Whether an agent may make this change now.
    pub fn allows(&self, actor: &str, ids: &[u64], area: Option<Rect>) -> Result<(), String> {
        for lease in self.coedit.leases.values().filter(|l| l.actor_id != actor) {
            let person = lease.actor_id == HUMAN_ACTOR_ID;
            if person && !self.editing {
                continue;
            }
            if lease.contains_any_item(ids) || area.is_some_and(|a| lease.overlaps_rect(a)) {
                return Err(if person {
                    "The person is editing here; try again shortly".into()
                } else {
                    format!("{} holds this region", lease.actor_id)
                });
            }
        }
        Ok(())
    }

    /// A region for an agent, or a refresh of the one it has.
    pub fn lease(
        &mut self,
        actor: &str,
        label: &str,
        area: Rect,
        ids: Vec<u64>,
        op: &str,
    ) -> Result<u64, String> {
        self.allows(actor, &ids, Some(area))?;
        self.coedit.acquire_lease(actor, label, area, ids, op, None).map(|l| l.lease_id)
    }

    /// The person's selection or operation, for agents to keep clear of. Only an operation takes
    /// an agent's region over; looking at a part does not.
    pub fn person(&mut self, held: Option<(Rect, Vec<u64>)>, editing: bool) -> Vec<TakeoverNotice> {
        self.editing = editing && held.is_some();
        let Some((area, ids)) = held else {
            self.coedit.clear_human_lease();
            return vec![];
        };
        if editing {
            let taken = self.coedit.publish_human_lease(area, ids, "editing");
            return self.tell(taken);
        }
        self.coedit.clear_human_lease();
        if let Ok(lease) = self.coedit.acquire_lease(HUMAN_ACTOR_ID, "You", area, ids, "", None) {
            self.coedit.human_lease_id = Some(lease.lease_id);
        }
        vec![]
    }
    /// The person changed something: agents holding it lose their region.
    pub fn person_edited(&mut self, ids: &[u64], area: Option<Rect>) -> Vec<TakeoverNotice> {
        let taken = self.coedit.takeover_if_conflicting(area, ids, "The person edited here");
        self.tell(taken)
    }
    fn tell(&mut self, taken: Vec<TakeoverNotice>) -> Vec<TakeoverNotice> {
        for notice in &taken {
            self.record(&notice.displaced_actor_id, "takeover", vec![]);
        }
        taken
    }

    pub fn record(&mut self, actor: &str, op: &str, ids: Vec<u64>) {
        self.seq += 1;
        self.events.push_back(Event { seq: self.seq, actor: actor.into(), op: op.into(), ids });
        if self.events.len() > EVENTS {
            self.events.pop_front();
        }
    }
    /// Show where an agent has just worked, and keep its region alive.
    pub fn mark(&mut self, actor: &str, area: Option<Rect>) {
        let now = Instant::now();
        for lease in self.coedit.leases.values_mut().filter(|l| l.actor_id == actor) {
            lease.updated_at = now;
        }
        if let Some(area) = area {
            self.marks.retain(|m| m.0 != actor);
            self.marks.push((actor.into(), area, now));
        }
    }
    /// Everything after `seq`. `lost` means the log no longer reaches back that far: read afresh.
    pub fn since(&self, seq: u64) -> Value {
        let first = self.events.front().map_or(self.seq + 1, |e| e.seq);
        let events: Vec<_> = self
            .events
            .iter()
            .filter(|e| e.seq > seq)
            .map(|e| json!({ "seq": e.seq, "actor": e.actor, "op": e.op, "ids": e.ids }))
            .collect();
        json!({ "seq": self.seq, "lost": seq + 1 < first, "events": events })
    }

    pub fn cursor(&mut self, presence: ActorPresence) {
        self.mark(&presence.actor_id.clone(), None);
        self.coedit.update_presence(presence);
    }
    /// Drop what has run out. True when something did.
    pub fn expire(&mut self, now: Instant) -> bool {
        let old = |at: Instant, limit| now.duration_since(at) >= limit;
        let before = self.coedit.leases.len() + self.coedit.presences.len() + self.marks.len();
        self.coedit.leases.retain(|_, l| l.actor_id == HUMAN_ACTOR_ID || !old(l.updated_at, LEASE));
        let leases = &self.coedit.leases;
        self.coedit
            .presences
            .retain(|id, p| !old(p.updated_at, LEASE) || leases.values().any(|l| &l.actor_id == id));
        self.marks.retain(|m| !old(m.2, MARK));
        before != self.coedit.leases.len() + self.coedit.presences.len() + self.marks.len()
    }
    /// How long until `expire` next has something to do.
    pub fn next_expiry(&self, now: Instant) -> Option<Duration> {
        let leases = self.coedit.leases.values().filter(|l| l.actor_id != HUMAN_ACTOR_ID).map(|l| l.updated_at + LEASE);
        let cursors = self.coedit.presences.values().map(|p| p.updated_at + LEASE);
        // Inside its own region an edit needs no second label.
        let outside = |actor: &str, m: Rect| {
            !self.coedit.leases.values().any(|l| l.actor_id == actor && union(l.bbox_mm, m) == l.bbox_mm)
        };
        let marks = self.marks.iter().filter(move |m| outside(&m.0, m.1)).map(|m| m.2 + MARK);
        let next = leases.chain(cursors).chain(marks).min()?;
        Some(next.saturating_duration_since(now).max(Duration::from_millis(50)))
    }

    /// Agents' regions, and their last edits while marked.
    pub fn presence(&self) -> Vec<Presence> {
        let color = |rgb: u32| (rgb << 8) | 0xff;
        let regions = self.coedit.leases.values().filter(|l| l.actor_id != HUMAN_ACTOR_ID).map(|l| Presence {
            actor: if l.label.is_empty() { l.actor_id.clone() } else { l.label.clone() },
            bounds: l.bbox_mm,
            color: color(l.color_rgb()),
            active: !l.op_label.is_empty(),
        });
        // Inside its own region an edit needs no second label.
        let outside = |actor: &str, m: Rect| {
            !self.coedit.leases.values().any(|l| l.actor_id == actor && union(l.bbox_mm, m) == l.bbox_mm)
        };
        let marks = self.marks.iter().filter(move |m| outside(&m.0, m.1)).map(|(actor, area, _)| Presence {
            actor: actor.clone(),
            bounds: *area,
            color: color(actor_color_rgb(actor)),
            active: true,
        });
        regions.chain(marks).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LEFT: Rect = [0., 0., 10., 10.];
    const RIGHT: Rect = [20., 0., 30., 10.];

    #[test]
    fn agents_work_side_by_side_and_not_in_each_others_region() {
        let mut s = Shared::default();
        s.lease("power", "", LEFT, vec![1], "").unwrap();
        s.lease("rf", "", RIGHT, vec![2], "").unwrap();
        assert!(s.allows("power", &[1], Some(LEFT)).is_ok());
        assert!(s.allows("rf", &[1], None).is_err());
        assert!(s.allows("rf", &[], Some(LEFT)).is_err());
        assert!(s.lease("rf", "", LEFT, vec![], "").is_err());
    }

    #[test]
    fn selecting_leaves_a_region_alone_and_editing_takes_it_over() {
        let mut s = Shared::default();
        s.lease("power", "", LEFT, vec![1], "").unwrap();
        assert!(s.person(Some((LEFT, vec![1])), false).is_empty());
        assert!(s.allows("power", &[1], Some(LEFT)).is_ok());
        assert_eq!(s.person(Some((LEFT, vec![1])), true).len(), 1);
        assert!(s.allows("power", &[1], None).is_err());
        assert!(s.allows("rf", &[2], Some(RIGHT)).is_ok());
        let heard = s.since(0);
        assert_eq!((&heard["events"][0]["op"], &heard["events"][0]["actor"]), (&json!("takeover"), &json!("power")));
        s.person(None, false);
        assert!(s.allows("power", &[1], Some(LEFT)).is_ok());
    }

    #[test]
    fn holding_a_zone_guards_the_zone_and_not_what_is_inside_it() {
        let mut s = Shared::default();
        s.lease("power", "", LEFT, vec![1], "").unwrap();
        assert!(s.person(Some((NOWHERE, vec![9])), true).is_empty());
        assert!(s.allows("power", &[1], Some(LEFT)).is_ok());
        assert!(s.allows("power", &[9], None).is_err());
    }

    #[test]
    fn an_edit_keeps_the_whole_region_and_silence_ends_it() {
        let mut s = Shared::default();
        s.lease("power", "", LEFT, vec![], "").unwrap();
        s.mark("power", Some([1., 1., 2., 2.]));
        assert_eq!(s.presence().len(), 1);
        s.mark("power", Some([20., 1., 22., 2.]));
        assert_eq!(s.presence().len(), 2);
        let now = Instant::now();
        assert!(!s.expire(now));
        assert!(s.expire(now + MARK));
        assert_eq!(s.presence()[0].bounds, LEFT);
        assert!(s.expire(now + LEASE + MARK));
        assert!(s.presence().is_empty());
        assert_eq!(s.next_expiry(now), None);
    }

    #[test]
    fn a_reader_too_far_behind_is_told() {
        let mut s = Shared::default();
        assert_eq!(s.since(0)["lost"], false);
        for _ in 0..EVENTS + 1 {
            s.record("rf", "move", vec![1]);
        }
        assert_eq!(s.since(0)["lost"], true);
        let near = s.since(EVENTS as u64);
        assert_eq!((&near["lost"], near["events"].as_array().unwrap().len()), (&json!(false), 1));
    }

    #[test]
    fn a_move_covers_where_it_goes() {
        let edit = Edit::Move { ids: vec![1], delta: [20., 0.] };
        assert_eq!(area(&edit, Some(LEFT)), Some([0., 0., 30., 10.]));
    }
}
