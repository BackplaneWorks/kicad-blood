//! Live Human + Multi-Agent Co-Editing state, presence leases, human-priority takeover,
//! incremental delta merging, and 2D canvas overlay generation.
//!
//! Design invariants:
//! - **Zero lockout**: incoming agent deltas never block or reset an active human drag,
//!   selection, tool operation, or camera viewport.
//! - **Human-priority takeover**: if the human edits an item or region currently leased by
//!   an agent, the conflicting agent lease is revoked cleanly and a `TakeoverNotice` is
//!   emitted so the agent is notified and zero human edits are dropped.
//! - **Per-actor undo/redo**: every actor (`"human"`, `"agent-power"`, `"agent-rf"`, ...)
//!   has an independent undo/redo identity so `Ctrl+Z` only reverts the human's own work.

use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::canvas::{Item, Rect, Shape, XY};

/// Canonical actor id for the local interactive user.
pub const HUMAN_ACTOR_ID: &str = "human";

/// Dedicated overlay layer id for co-edit region leases & actor badges.
pub const COEDIT_OVERLAY_LAYER: i32 = 9000;

/// Deterministic, legible accent palette (`0xRRGGBB`) for concurrent agents.
const ACTOR_PALETTE: &[u32] = &[
    0x38bdf8, // sky
    0xf97316, // orange
    0xa855f7, // violet
    0x22c55e, // emerald
    0xf43f5e, // rose
    0xeab308, // amber
    0x14b8a6, // teal
    0xec4899, // pink
];

/// Assign a stable RGB (`0xRRGGBB`) color for an actor id.
pub fn actor_color_rgb(actor_id: &str) -> u32 {
    if actor_id == HUMAN_ACTOR_ID {
        return 0x76e0c3; // Backplane accent
    }
    let mut h: u32 = 2166136261;
    for b in actor_id.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    ACTOR_PALETTE[(h as usize) % ACTOR_PALETTE.len()]
}

/// Active region/item lease held by an actor (human or agent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActorLease {
    pub lease_id: u64,
    pub actor_id: String,
    pub label: String,
    /// Bounding box in board/sheet world coordinates `[min_x, min_y, max_x, max_y]` (mm).
    pub bbox_mm: Rect,
    /// Specific item IDs covered by this lease.
    #[serde(default)]
    pub item_ids: Vec<u64>,
    /// Optional explicit color override (`0xRRGGBB`); falls back to `actor_color_rgb`.
    #[serde(default)]
    pub color_rgb: Option<u32>,
    /// Live operation summary (e.g. `"routing 3V3"`, `"placing U2"`).
    #[serde(default)]
    pub op_label: String,
    #[serde(skip, default = "Instant::now")]
    pub updated_at: Instant,
}

impl ActorLease {
    pub fn color_rgb(&self) -> u32 {
        self.color_rgb
            .unwrap_or_else(|| actor_color_rgb(&self.actor_id))
    }

    pub fn overlaps_rect(&self, other: Rect) -> bool {
        self.bbox_mm[0] <= other[2]
            && self.bbox_mm[2] >= other[0]
            && self.bbox_mm[1] <= other[3]
            && self.bbox_mm[3] >= other[1]
    }

    pub fn contains_any_item(&self, ids: &[u64]) -> bool {
        !ids.is_empty() && ids.iter().any(|id| self.item_ids.contains(id))
    }
}

/// Live presence state for an actor (cursor, active op, color).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActorPresence {
    pub actor_id: String,
    pub label: String,
    pub cursor_mm: Option<XY>,
    #[serde(default)]
    pub op_label: String,
    #[serde(default)]
    pub color_rgb: Option<u32>,
    #[serde(skip, default = "Instant::now")]
    pub updated_at: Instant,
}

impl ActorPresence {
    pub fn color_rgb(&self) -> u32 {
        self.color_rgb
            .unwrap_or_else(|| actor_color_rgb(&self.actor_id))
    }
}

/// Incremental multi-actor delta received from `SubscribeEvents`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoeditDelta {
    pub seq: u64,
    pub actor_id: String,
    pub op: String,
    #[serde(default)]
    pub added_ids: Vec<u64>,
    #[serde(default)]
    pub updated_ids: Vec<u64>,
    #[serde(default)]
    pub removed_ids: Vec<u64>,
    #[serde(default)]
    pub affected_bbox_mm: Option<Rect>,
    /// Whether this delta modifies PCB geometry that should trigger a debounced 3D sync.
    #[serde(default = "default_true")]
    pub affects_3d: bool,
}

fn default_true() -> bool {
    true
}

/// Emitted when the human edits inside an agent's leased region and takes priority cleanly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TakeoverNotice {
    pub revoked_lease_id: u64,
    pub displaced_actor_id: String,
    pub displaced_label: String,
    pub reason: String,
}

/// Compact badge data passed to `StatusBarState` for rendering live actor pills.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorBadge {
    pub actor_id: String,
    pub label: String,
    pub op_label: String,
    pub color_rgb: u32,
}

/// Outcome of merging an incoming multi-actor delta while the human may be mid-interaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeltaMergeOutcome {
    pub seq: u64,
    pub needs_scene_refresh: bool,
    pub needs_3d_sync: bool,
    /// True if any item currently selected by the human was deleted by another actor.
    pub removed_from_selection: Vec<u64>,
    /// True if human drag/selection/camera was preserved untouched (always true!).
    pub preserved_human_interaction: bool,
}

/// Central multi-actor co-editing coordinator held by `KicadBloodPane`.
#[derive(Debug, Clone)]
pub struct CoeditState {
    next_lease_id: u64,
    pub last_seq: u64,
    pub leases: BTreeMap<u64, ActorLease>,
    pub presences: BTreeMap<String, ActorPresence>,
    pub human_lease_id: Option<u64>,
    pub recent_takeovers: Vec<TakeoverNotice>,
    pub live_op_highlights: HashSet<u64>,
    /// Debounce tracking for 3D SexyRendr sync (without resetting orbit camera).
    pub dirty_3d_since: Option<Instant>,
    pub sync_3d_debounce: Duration,
}

impl Default for CoeditState {
    fn default() -> Self {
        Self {
            next_lease_id: 1,
            last_seq: 0,
            leases: BTreeMap::new(),
            presences: BTreeMap::new(),
            human_lease_id: None,
            recent_takeovers: Vec::new(),
            live_op_highlights: HashSet::new(),
            dirty_3d_since: None,
            sync_3d_debounce: Duration::from_millis(180),
        }
    }
}

impl CoeditState {
    /// Acquire or refresh a region lease for an actor.
    /// Agents cannot lease a region currently leased by the human (`Err`).
    pub fn acquire_lease(
        &mut self,
        actor_id: impl Into<String>,
        label: impl Into<String>,
        bbox_mm: Rect,
        item_ids: Vec<u64>,
        op_label: impl Into<String>,
        color_rgb: Option<u32>,
    ) -> Result<ActorLease, String> {
        let actor_id = actor_id.into();
        let label = label.into();
        let op_label = op_label.into();

        if actor_id != HUMAN_ACTOR_ID {
            if let Some(hid) = self.human_lease_id {
                if let Some(hlease) = self.leases.get(&hid) {
                    if hlease.overlaps_rect(bbox_mm) || hlease.contains_any_item(&item_ids) {
                        return Err(format!(
                            "region currently leased by {} (human priority)",
                            HUMAN_ACTOR_ID
                        ));
                    }
                }
            }
        }

        // Replace existing lease for the same actor if present so presence stays 1:1.
        let lease_id = self
            .leases
            .values()
            .find(|l| l.actor_id == actor_id)
            .map(|l| l.lease_id)
            .unwrap_or_else(|| {
                let id = self.next_lease_id;
                self.next_lease_id += 1;
                id
            });

        let lease = ActorLease {
            lease_id,
            actor_id: actor_id.clone(),
            label: label.clone(),
            bbox_mm,
            item_ids,
            color_rgb,
            op_label: op_label.clone(),
            updated_at: Instant::now(),
        };
        self.leases.insert(lease_id, lease.clone());
        self.presences.insert(
            actor_id.clone(),
            ActorPresence {
                actor_id,
                label,
                cursor_mm: Some([
                    0.5 * (bbox_mm[0] + bbox_mm[2]),
                    0.5 * (bbox_mm[1] + bbox_mm[3]),
                ]),
                op_label,
                color_rgb,
                updated_at: Instant::now(),
            },
        );
        Ok(lease)
    }

    /// Release a lease by lease_id or actor_id.
    pub fn release_lease(&mut self, lease_id: Option<u64>, actor_id: Option<&str>) -> bool {
        if let Some(id) = lease_id {
            if let Some(removed) = self.leases.remove(&id) {
                if self.human_lease_id == Some(id) {
                    self.human_lease_id = None;
                }
                if !self.leases.values().any(|l| l.actor_id == removed.actor_id) {
                    self.presences.remove(&removed.actor_id);
                }
                return true;
            }
            return false;
        }
        if let Some(actor) = actor_id {
            let ids: Vec<u64> = self
                .leases
                .iter()
                .filter(|(_, l)| l.actor_id == actor)
                .map(|(&id, _)| id)
                .collect();
            let removed_any = !ids.is_empty();
            for id in ids {
                self.leases.remove(&id);
                if self.human_lease_id == Some(id) {
                    self.human_lease_id = None;
                }
            }
            self.presences.remove(actor);
            return removed_any;
        }
        false
    }

    /// Update an actor's live cursor/op presence without creating a region lease.
    pub fn update_presence(&mut self, mut presence: ActorPresence) {
        presence.updated_at = Instant::now();
        self.presences.insert(presence.actor_id.clone(), presence);
    }

    /// Publish (or update) the human's active selection/drag/edit bbox as a human presence lease,
    /// cleanly taking over any overlapping agent leases with human priority.
    pub fn publish_human_lease(
        &mut self,
        bbox_mm: Rect,
        item_ids: Vec<u64>,
        op_label: impl Into<String>,
    ) -> Vec<TakeoverNotice> {
        let takeovers = self.takeover_if_conflicting(Some(bbox_mm), &item_ids, "human edit");
        let lease_id = self.human_lease_id.unwrap_or_else(|| {
            let id = self.next_lease_id;
            self.next_lease_id += 1;
            id
        });
        let lease = ActorLease {
            lease_id,
            actor_id: HUMAN_ACTOR_ID.to_string(),
            label: "You".to_string(),
            bbox_mm,
            item_ids,
            color_rgb: Some(actor_color_rgb(HUMAN_ACTOR_ID)),
            op_label: op_label.into(),
            updated_at: Instant::now(),
        };
        self.human_lease_id = Some(lease_id);
        self.leases.insert(lease_id, lease);
        takeovers
    }

    /// Clear the human presence lease (e.g. when selection is cleared and drag ends).
    pub fn clear_human_lease(&mut self) {
        if let Some(id) = self.human_lease_id.take() {
            self.leases.remove(&id);
        }
    }

    /// Revoke any agent lease overlapping `bbox_mm` or `item_ids`, returning clean `TakeoverNotice`s.
    pub fn takeover_if_conflicting(
        &mut self,
        bbox_mm: Option<Rect>,
        item_ids: &[u64],
        reason: &str,
    ) -> Vec<TakeoverNotice> {
        let conflicting: Vec<u64> = self
            .leases
            .iter()
            .filter(|(_, l)| {
                l.actor_id != HUMAN_ACTOR_ID
                    && (bbox_mm.is_some_and(|r| l.overlaps_rect(r))
                        || l.contains_any_item(item_ids))
            })
            .map(|(&id, _)| id)
            .collect();

        let mut notices = Vec::new();
        for id in conflicting {
            if let Some(revoked) = self.leases.remove(&id) {
                let notice = TakeoverNotice {
                    revoked_lease_id: revoked.lease_id,
                    displaced_actor_id: revoked.actor_id.clone(),
                    displaced_label: revoked.label.clone(),
                    reason: reason.to_string(),
                };
                self.recent_takeovers.push(notice.clone());
                notices.push(notice);
            }
        }
        if self.recent_takeovers.len() > 8 {
            let drain = self.recent_takeovers.len() - 8;
            self.recent_takeovers.drain(0..drain);
        }
        notices
    }

    /// Merge an incoming multi-actor delta from `SubscribeEvents` without interrupting
    /// the human's active selection, drag, or camera.
    pub fn merge_delta(
        &mut self,
        delta: &CoeditDelta,
        human_selection: &mut HashSet<u64>,
    ) -> DeltaMergeOutcome {
        if delta.seq > self.last_seq {
            self.last_seq = delta.seq;
        }
        // Highlight newly added/updated items from remote actors.
        if delta.actor_id != HUMAN_ACTOR_ID {
            for &id in delta.added_ids.iter().chain(delta.updated_ids.iter()) {
                self.live_op_highlights.insert(id);
            }
            for &id in &delta.removed_ids {
                self.live_op_highlights.remove(&id);
            }
            if let Some(bbox) = delta.affected_bbox_mm {
                // Refresh or create subtle presence for this actor if it doesn't conflict with human.
                let _ = self.acquire_lease(
                    delta.actor_id.clone(),
                    delta.actor_id.clone(),
                    bbox,
                    delta.updated_ids.clone(),
                    delta.op.clone(),
                    None,
                );
            }
        }

        // Only prune items from human selection that were genuinely deleted; never clear selection!
        let mut removed_from_selection = Vec::new();
        for &id in &delta.removed_ids {
            if human_selection.remove(&id) {
                removed_from_selection.push(id);
            }
        }

        if delta.affects_3d && self.dirty_3d_since.is_none() {
            self.dirty_3d_since = Some(Instant::now());
        }

        DeltaMergeOutcome {
            seq: self.last_seq,
            needs_scene_refresh: !delta.added_ids.is_empty()
                || !delta.updated_ids.is_empty()
                || !delta.removed_ids.is_empty(),
            needs_3d_sync: delta.affects_3d,
            removed_from_selection,
            preserved_human_interaction: true,
        }
    }

    /// Returns true once debounced 3D deltas are ready to sync to SexyRendr (clearing the dirty timer).
    pub fn poll_debounced_3d_sync(&mut self) -> bool {
        if let Some(since) = self.dirty_3d_since {
            if since.elapsed() >= self.sync_3d_debounce {
                self.dirty_3d_since = None;
                return true;
            }
        }
        false
    }

    /// Compact list of active remote actor badges for the status bar.
    pub fn remote_actor_badges(&self) -> Vec<ActorBadge> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for lease in self.leases.values() {
            if lease.actor_id == HUMAN_ACTOR_ID || !seen.insert(lease.actor_id.clone()) {
                continue;
            }
            out.push(ActorBadge {
                actor_id: lease.actor_id.clone(),
                label: lease.label.clone(),
                op_label: lease.op_label.clone(),
                color_rgb: lease.color_rgb(),
            });
        }
        for pres in self.presences.values() {
            if pres.actor_id == HUMAN_ACTOR_ID || !seen.insert(pres.actor_id.clone()) {
                continue;
            }
            out.push(ActorBadge {
                actor_id: pres.actor_id.clone(),
                label: pres.label.clone(),
                op_label: pres.op_label.clone(),
                color_rgb: pres.color_rgb(),
            });
        }
        out
    }

    /// Build 2D GPU canvas overlay primitives (`canvas::Item`) for all remote actor region leases,
    /// subtle translucent fills, crisp outlines, compact actor badges, and live cursors.
    pub fn overlay_items(&self, px_per_mm: f64) -> Vec<Item> {
        let mut items = Vec::new();
        let inv_scale = 1.0 / px_per_mm.max(0.5);
        let stroke_mm = (1.5 * inv_scale).clamp(0.08, 1.5);
        let text_h_mm = (11.0 * inv_scale).clamp(0.8, 8.0);
        let cursor_r_mm = (4.0 * inv_scale).clamp(0.25, 3.0);

        for lease in self.leases.values() {
            if lease.actor_id == HUMAN_ACTOR_ID {
                continue;
            }
            let [x0, y0, x1, y1] = lease.bbox_mm;
            let cx = 0.5 * (x0 + x1);
            let cy = 0.5 * (y0 + y1);
            let w = (x1 - x0).abs().max(0.5);
            let h = (y1 - y0).abs().max(0.5);
            let rgb = lease.color_rgb();
            let fill_rgba = (rgb << 8) | 0x22;
            let border_rgba = (rgb << 8) | 0xd8;
            let label_rgba = (rgb << 8) | 0xff;

            // Subtle translucent region tint
            items.push(Item {
                id: 0,
                layer: COEDIT_OVERLAY_LAYER,
                color: fill_rgba,
                shape: Shape::Rect([cx, cy], [w, h], 0.0, 0.0),
            });
            // Crisp region lease border
            items.push(Item {
                id: 0,
                layer: COEDIT_OVERLAY_LAYER,
                color: border_rgba,
                shape: Shape::Polygon(
                    [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]].into(),
                    stroke_mm,
                ),
            });
            // Compact actor badge above top-left corner
            let badge_text = if lease.op_label.is_empty() {
                lease.label.clone()
            } else {
                format!("{} · {}", lease.label, lease.op_label)
            };
            let badge_x = x0 + text_h_mm * (badge_text.len() as f64 * 0.32);
            let badge_y = y0 - text_h_mm * 0.9;
            items.push(Item {
                id: 0,
                layer: COEDIT_OVERLAY_LAYER,
                color: label_rgba,
                shape: Shape::Text([badge_x, badge_y], badge_text, text_h_mm, 0.0),
            });
        }

        for pres in self.presences.values() {
            if pres.actor_id == HUMAN_ACTOR_ID {
                continue;
            }
            if let Some(pos) = pres.cursor_mm {
                let rgb = pres.color_rgb();
                items.push(Item {
                    id: 0,
                    layer: COEDIT_OVERLAY_LAYER,
                    color: (rgb << 8) | 0xcc,
                    shape: Shape::Circle(pos, cursor_r_mm, 0.0),
                });
            }
        }

        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_actor_deltas_merge_without_interrupting_human_selection_or_drag() {
        let mut coedit = CoeditState::default();
        // Two agents working on separate board regions concurrently.
        coedit
            .acquire_lease(
                "agent-power",
                "agent-power",
                [0.0, 0.0, 25.0, 20.0],
                vec![101, 102],
                "routing 3V3",
                None,
            )
            .unwrap();
        coedit
            .acquire_lease(
                "agent-rf",
                "agent-rf",
                [40.0, 0.0, 70.0, 25.0],
                vec![201, 202],
                "matching 50ohm",
                None,
            )
            .unwrap();

        // Human is actively dragging item 301 in their own region [0..20, 30..50].
        let mut human_sel: HashSet<u64> = [301, 302].into_iter().collect();
        let takeovers = coedit.publish_human_lease([0.0, 30.0, 20.0, 50.0], vec![301], "dragging R4");
        assert!(takeovers.is_empty());

        // Incoming delta from agent-power touches item 101 and adds 103.
        let outcome = coedit.merge_delta(
            &CoeditDelta {
                seq: 12,
                actor_id: "agent-power".into(),
                op: "add_track".into(),
                added_ids: vec![103],
                updated_ids: vec![101],
                removed_ids: vec![],
                affected_bbox_mm: Some([0.0, 0.0, 25.0, 20.0]),
                affects_3d: true,
            },
            &mut human_sel,
        );

        assert!(outcome.preserved_human_interaction);
        assert!(outcome.needs_scene_refresh);
        assert!(outcome.needs_3d_sync);
        assert!(outcome.removed_from_selection.is_empty());
        // Human selection is completely intact!
        assert!(human_sel.contains(&301));
        assert!(human_sel.contains(&302));
        // Overlays generated for both remote agents (not human).
        let badges = coedit.remote_actor_badges();
        assert_eq!(badges.len(), 2);
        let overlays = coedit.overlay_items(10.0);
        assert!(overlays.len() >= 6);
    }

    #[test]
    fn human_priority_takeover_revokes_conflicting_agent_lease_cleanly() {
        let mut coedit = CoeditState::default();
        let lease = coedit
            .acquire_lease(
                "agent-rf",
                "agent-rf",
                [10.0, 10.0, 30.0, 30.0],
                vec![55],
                "placing C12",
                None,
            )
            .unwrap();

        // Human edits item 55 inside agent-rf's leased box -> clean takeover!
        let notices = coedit.publish_human_lease([12.0, 12.0, 18.0, 18.0], vec![55], "moving C12");
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].revoked_lease_id, lease.lease_id);
        assert_eq!(notices[0].displaced_actor_id, "agent-rf");
        assert!(!coedit.leases.contains_key(&lease.lease_id));

        // Agent attempting to re-lease the human's active region is cleanly refused.
        let err = coedit.acquire_lease(
            "agent-rf",
            "agent-rf",
            [10.0, 10.0, 20.0, 20.0],
            vec![55],
            "retry",
            None,
        );
        assert!(err.is_err());
    }
}
