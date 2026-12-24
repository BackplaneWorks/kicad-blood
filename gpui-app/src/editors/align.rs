//! KiCad Align & Distribute operations for selected PCB and Schematic items.
//!
//! Computes exact millimeter translation deltas (`Edit::Move`) from each selected item's
//! bounding box in the current scene, matching KiCad's six Align and two Distribute actions.

use std::collections::HashMap;

use crate::canvas::{Rect, Scene};
use crate::editors::tools::Edit;

/// KiCad's six Align and two Distribute operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlignOp {
    Left,
    Right,
    Top,
    Bottom,
    /// Align items' vertical centers to the selection's horizontal center line (same Y center).
    CenterHorizontal,
    /// Align items' horizontal centers to the selection's vertical center line (same X center).
    CenterVertical,
    /// Evenly space items horizontally by center X between the leftmost and rightmost items.
    DistributeHorizontally,
    /// Evenly space items vertically by center Y between the topmost and bottommost items.
    DistributeVertically,
}

impl AlignOp {
    pub fn min_items(self) -> usize {
        match self {
            Self::DistributeHorizontally | Self::DistributeVertically => 3,
            _ => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Align Left",
            Self::Right => "Align Right",
            Self::Top => "Align Top",
            Self::Bottom => "Align Bottom",
            Self::CenterHorizontal => "Align to Horizontal Center",
            Self::CenterVertical => "Align to Vertical Center",
            Self::DistributeHorizontally => "Distribute Horizontally",
            Self::DistributeVertically => "Distribute Vertically",
        }
    }

    pub fn from_palette_id(id: &str) -> Option<Self> {
        match id {
            "align.left" => Some(Self::Left),
            "align.right" => Some(Self::Right),
            "align.top" => Some(Self::Top),
            "align.bottom" => Some(Self::Bottom),
            "align.center_h" => Some(Self::CenterHorizontal),
            "align.center_v" => Some(Self::CenterVertical),
            "distribute.h" => Some(Self::DistributeHorizontally),
            "distribute.v" => Some(Self::DistributeVertically),
            _ => None,
        }
    }
}

/// Compute combined bounding box `[min_x, min_y, max_x, max_y]` per selected item ID from `scene`.
pub fn item_bounds(scene: &Scene, ids: &[u64]) -> Vec<(u64, Rect)> {
    let mut map: HashMap<u64, Rect> = HashMap::with_capacity(ids.len());
    for &id in ids {
        map.entry(id).or_insert([
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ]);
    }
    for item in scene.items() {
        if let Some(b) = map.get_mut(&item.id) {
            let r = item.bounds();
            b[0] = b[0].min(r[0]);
            b[1] = b[1].min(r[1]);
            b[2] = b[2].max(r[2]);
            b[3] = b[3].max(r[3]);
        }
    }
    ids.iter()
        .filter_map(|&id| {
            let b = *map.get(&id)?;
            b.iter().all(|v| v.is_finite()).then_some((id, b))
        })
        .collect()
}

/// Plan `Edit::Move` edits to align or distribute `items` (`(id, [x1, y1, x2, y2])`).
/// Items whose required delta is below `1e-6` mm are omitted.
pub fn plan_align(op: AlignOp, items: &[(u64, Rect)]) -> Result<Vec<Edit>, String> {
    let need = op.min_items();
    if items.len() < need {
        return Err(format!(
            "{} requires at least {} selected items (have {})",
            op.label(),
            need,
            items.len()
        ));
    }

    let cx = |r: Rect| 0.5 * (r[0] + r[2]);
    let cy = |r: Rect| 0.5 * (r[1] + r[3]);
    let eps = 1e-6;
    let mut edits = Vec::new();

    match op {
        AlignOp::Left => {
            let target = items.iter().map(|(_, r)| r[0]).fold(f64::INFINITY, f64::min);
            for &(id, r) in items {
                let dx = target - r[0];
                if dx.abs() > eps {
                    edits.push(Edit::Move { ids: vec![id], delta: [dx, 0.0] });
                }
            }
        }
        AlignOp::Right => {
            let target = items.iter().map(|(_, r)| r[2]).fold(f64::NEG_INFINITY, f64::max);
            for &(id, r) in items {
                let dx = target - r[2];
                if dx.abs() > eps {
                    edits.push(Edit::Move { ids: vec![id], delta: [dx, 0.0] });
                }
            }
        }
        AlignOp::Top => {
            let target = items.iter().map(|(_, r)| r[1]).fold(f64::INFINITY, f64::min);
            for &(id, r) in items {
                let dy = target - r[1];
                if dy.abs() > eps {
                    edits.push(Edit::Move { ids: vec![id], delta: [0.0, dy] });
                }
            }
        }
        AlignOp::Bottom => {
            let target = items.iter().map(|(_, r)| r[3]).fold(f64::NEG_INFINITY, f64::max);
            for &(id, r) in items {
                let dy = target - r[3];
                if dy.abs() > eps {
                    edits.push(Edit::Move { ids: vec![id], delta: [0.0, dy] });
                }
            }
        }
        AlignOp::CenterHorizontal => {
            let min_y = items.iter().map(|(_, r)| r[1]).fold(f64::INFINITY, f64::min);
            let max_y = items.iter().map(|(_, r)| r[3]).fold(f64::NEG_INFINITY, f64::max);
            let target = 0.5 * (min_y + max_y);
            for &(id, r) in items {
                let dy = target - cy(r);
                if dy.abs() > eps {
                    edits.push(Edit::Move { ids: vec![id], delta: [0.0, dy] });
                }
            }
        }
        AlignOp::CenterVertical => {
            let min_x = items.iter().map(|(_, r)| r[0]).fold(f64::INFINITY, f64::min);
            let max_x = items.iter().map(|(_, r)| r[2]).fold(f64::NEG_INFINITY, f64::max);
            let target = 0.5 * (min_x + max_x);
            for &(id, r) in items {
                let dx = target - cx(r);
                if dx.abs() > eps {
                    edits.push(Edit::Move { ids: vec![id], delta: [dx, 0.0] });
                }
            }
        }
        AlignOp::DistributeHorizontally => {
            let mut sorted: Vec<(u64, Rect)> = items.to_vec();
            sorted.sort_by(|a, b| cx(a.1).total_cmp(&cx(b.1)).then_with(|| a.0.cmp(&b.0)));
            let first = cx(sorted[0].1);
            let last = cx(sorted[sorted.len() - 1].1);
            let step = (last - first) / (sorted.len() - 1) as f64;
            for (idx, &(id, r)) in sorted.iter().enumerate().skip(1).take(sorted.len() - 2) {
                let target = first + step * idx as f64;
                let dx = target - cx(r);
                if dx.abs() > eps {
                    edits.push(Edit::Move { ids: vec![id], delta: [dx, 0.0] });
                }
            }
        }
        AlignOp::DistributeVertically => {
            let mut sorted: Vec<(u64, Rect)> = items.to_vec();
            sorted.sort_by(|a, b| cy(a.1).total_cmp(&cy(b.1)).then_with(|| a.0.cmp(&b.0)));
            let first = cy(sorted[0].1);
            let last = cy(sorted[sorted.len() - 1].1);
            let step = (last - first) / (sorted.len() - 1) as f64;
            for (idx, &(id, r)) in sorted.iter().enumerate().skip(1).take(sorted.len() - 2) {
                let target = first + step * idx as f64;
                let dy = target - cy(r);
                if dy.abs() > eps {
                    edits.push(Edit::Move { ids: vec![id], delta: [0.0, dy] });
                }
            }
        }
    }

    Ok(edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_at(x: f64, y: f64, w: f64, h: f64) -> Rect {
        [x, y, x + w, y + h]
    }

    #[test]
    fn align_six_directions_emit_exact_deltas_and_skip_anchored() {
        let items = vec![
            (1, box_at(10.0, 20.0, 4.0, 6.0)),
            (2, box_at(30.0, 40.0, 8.0, 2.0)),
        ];

        assert_eq!(
            plan_align(AlignOp::Left, &items).unwrap(),
            vec![Edit::Move { ids: vec![2], delta: [-20.0, 0.0] }]
        );
        assert_eq!(
            plan_align(AlignOp::Right, &items).unwrap(),
            vec![Edit::Move { ids: vec![1], delta: [24.0, 0.0] }]
        );
        assert_eq!(
            plan_align(AlignOp::Top, &items).unwrap(),
            vec![Edit::Move { ids: vec![2], delta: [0.0, -20.0] }]
        );
        assert_eq!(
            plan_align(AlignOp::Bottom, &items).unwrap(),
            vec![Edit::Move { ids: vec![1], delta: [0.0, 16.0] }]
        );
        // Combined Y span is 20..42 -> mid 31. Item 1 cy=23 (+8), item 2 cy=41 (-10).
        assert_eq!(
            plan_align(AlignOp::CenterHorizontal, &items).unwrap(),
            vec![
                Edit::Move { ids: vec![1], delta: [0.0, 8.0] },
                Edit::Move { ids: vec![2], delta: [0.0, -10.0] },
            ]
        );
        // Combined X span is 10..38 -> mid 24. Item 1 cx=12 (+12), item 2 cx=34 (-10).
        assert_eq!(
            plan_align(AlignOp::CenterVertical, &items).unwrap(),
            vec![
                Edit::Move { ids: vec![1], delta: [12.0, 0.0] },
                Edit::Move { ids: vec![2], delta: [-10.0, 0.0] },
            ]
        );
    }

    #[test]
    fn distribute_horizontally_and_vertically_space_interior_items_evenly() {
        // Centers X: 5, 11, 25 -> evenly spaced should be 5, 15, 25 (item 2 shifts +4).
        let h_items = vec![
            (3, box_at(24.0, 0.0, 2.0, 2.0)),
            (1, box_at(4.0, 0.0, 2.0, 2.0)),
            (2, box_at(10.0, 0.0, 2.0, 2.0)),
        ];
        assert_eq!(
            plan_align(AlignOp::DistributeHorizontally, &h_items).unwrap(),
            vec![Edit::Move { ids: vec![2], delta: [4.0, 0.0] }]
        );

        // Centers Y: 0, 2, 12, 30 -> evenly spaced: 0, 10, 20, 30 (item 2 +8, item 3 +8).
        let v_items = vec![
            (1, box_at(0.0, -1.0, 2.0, 2.0)),
            (2, box_at(0.0, 1.0, 2.0, 2.0)),
            (3, box_at(0.0, 11.0, 2.0, 2.0)),
            (4, box_at(0.0, 29.0, 2.0, 2.0)),
        ];
        assert_eq!(
            plan_align(AlignOp::DistributeVertically, &v_items).unwrap(),
            vec![
                Edit::Move { ids: vec![2], delta: [0.0, 8.0] },
                Edit::Move { ids: vec![3], delta: [0.0, 8.0] },
            ]
        );
    }

    #[test]
    fn refuses_too_few_selected_items() {
        let one = vec![(1, box_at(0.0, 0.0, 2.0, 2.0))];
        let two = vec![
            (1, box_at(0.0, 0.0, 2.0, 2.0)),
            (2, box_at(10.0, 0.0, 2.0, 2.0)),
        ];
        assert!(plan_align(AlignOp::Left, &one).is_err());
        assert!(plan_align(AlignOp::DistributeHorizontally, &two).is_err());
        assert!(plan_align(AlignOp::DistributeVertically, &two).is_err());
    }
}
