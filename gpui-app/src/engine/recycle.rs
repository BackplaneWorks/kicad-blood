//! What a board's drawing keeps over an edit. Shapes of items that did not change are taken from
//! the last scene, and only the others are made anew.
use super::*;
use std::collections::HashSet;

/// What was drawn, set aside while the next scene is made.
pub(super) struct Before {
    items: Vec<Raw>,
    owners: Vec<u32>,
    scene: Scene,
    layers: Vec<LayerInfo>,
    keep: Keep,
    /// The items that changed since.
    changed: HashSet<(u64, u64)>,
}

/// What belongs to the scene of a board for the next one to be made from.
#[derive(Clone, Default)]
pub(super) struct Keep {
    /// The revision it shows. A commit moves that of the document before the scene is made.
    rev: u64,
    /// Where each paint pass ends.
    ends: Vec<usize>,
    /// The net of each item, by `net_key`.
    nets: Vec<u64>,
}

/// How the items of two scenes belong together.
pub(super) struct Carry {
    before: Before,
    /// Where an item is now, or `KB_NONE` for one that is gone or drawn anew.
    now: Vec<u32>,
    /// Where an item was, likewise.
    was: Vec<u32>,
    /// The root each item is in.
    root: Vec<u32>,
}

#[cfg(test)]
thread_local!(static CARRIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

type Entry = (Item, u32);

/// The whole list of what is drawn, with the box of each.
pub(super) struct Merged {
    pub items: Vec<Item>,
    pub owners: Vec<u32>,
    pub boxes: Vec<[f64; 4]>,
    pub ends: Vec<usize>,
}

/// The first item of each root, and the count of all.
fn roots(items: &[Raw]) -> Vec<usize> {
    let first = items.iter().enumerate().filter(|(_, t)| t.parent == KB_NONE).map(|(i, _)| i);
    first.chain([items.len()]).collect()
}

impl Doc {
    /// Set the last scene aside if the engine can tell what changed since, and it can be told by item.
    /// Goes before the items are read anew.
    pub(super) fn set_aside(&mut self, kind: u32, revision: u64) -> Option<Before> {
        let keep = self.keep.take();
        let scene = self.scene.take();
        let (keep, scene) = (keep?, scene?);
        if kind != KB_DOC_BOARD || self.kind != kind || keep.rev >= revision {
            return None;
        }
        let list = self.changes(keep.rev, 4096).ok()?;
        if list["lost"] != false || list["revision"] != revision {
            return None;
        }
        let rows = list["changes"].as_array()?;
        if rows.last()?["revision"] != revision {
            return None;
        }
        let drops = sections::section_id("teardrops").ok()?;
        let mut changed = HashSet::new();
        for id in rows.iter().flat_map(|c| ["created", "modified", "deleted"].map(|k| &c[k])) {
            for id in id.as_array()? {
                let id = uuid_words(id.as_str()?)?;
                // Teardrops have no ids, and what has none is always drawn anew.
                if id == drops {
                    continue;
                }
                // A section of the file is version 8 and may say how anything is drawn. A stamp of
                // KiCad 5 is another number in the scene.
                if id.0 >> 12 & 15 == 8 || id.0 == 0 {
                    return None;
                }
                changed.insert(id);
            }
        }
        Some(Before { items: std::mem::take(&mut self.items), owners: std::mem::take(&mut self.owners), scene, layers: self.layers.clone(), keep, changed })
    }

    /// Whether every item has the place it had, so that the numbers given out still hold.
    pub(super) fn in_place(&self, before: &Before) -> bool {
        self.ids.len() == self.items.len()
            && before.items.len() == self.items.len()
            && before.items.iter().zip(&self.items).all(|(a, b)| (a.uuid_hi, a.uuid_lo, a.parent) == (b.uuid_hi, b.uuid_lo, b.parent))
    }

    /// Match what is unchanged. `None` when the two scenes do not go together, to be drawn as a whole.
    pub(super) fn carry(&self, before: Before, prims: &[kicad_scene_Prim]) -> Option<Carry> {
        if before.layers != self.layers || before.scene.items().len() != before.owners.len() {
            return None;
        }
        let mut anew = vec![false; self.items.len()];
        let mut root = vec![0; self.items.len()];
        let firsts = roots(&self.items);
        for w in firsts.windows(2) {
            root[w[0]..w[1]].fill(w[0] as u32);
            let t = &self.items[w[0]];
            // What the engine says of a dimension is not what is drawn.
            anew[w[0]] = (t.uuid_hi, t.uuid_lo) == (0, 0) || t.kind == KB_ITEM_DIMENSION || before.changed.contains(&(t.uuid_hi, t.uuid_lo));
        }
        let mut now = vec![KB_NONE; before.items.len()];
        let mut was = vec![KB_NONE; self.items.len()];
        let olds = roots(&before.items);
        let mut old = olds.windows(2).filter(|w| {
            let t = &before.items[w[0]];
            (t.uuid_hi, t.uuid_lo) != (0, 0) && t.kind != KB_ITEM_DIMENSION && !before.changed.contains(&(t.uuid_hi, t.uuid_lo))
        });
        // Variables may say something else now although the text is the same.
        let mut spelled = HashSet::new();
        for p in prims.iter().filter(|p| p.kind == KB_PRIM_TEXT) {
            let text = slice(&self.strings, p.first, p.count).ok()?;
            if text.windows(2).any(|w| w == b"${" || w == b"@{") {
                spelled.insert(*root.get(p.item as usize)?);
            }
        }
        for w in firsts.windows(2).filter(|w| !anew[w[0]]).collect::<Vec<_>>() {
            let o = old.next()?;
            let (a, b) = (&before.items[o[0]], &self.items[w[0]]);
            if (a.uuid_hi, a.uuid_lo, a.kind, a.prim_count, o[1] - o[0]) != (b.uuid_hi, b.uuid_lo, b.kind, b.prim_count, w[1] - w[0]) {
                return None;
            }
            if spelled.contains(&(w[0] as u32)) {
                continue;
            }
            for k in 0..w[1] - w[0] {
                now[o[0] + k] = (w[0] + k) as u32;
                was[w[0] + k] = (o[0] + k) as u32;
            }
        }
        if old.next().is_some() {
            return None;
        }
        drop(old);
        #[cfg(test)]
        CARRIED.set(true);
        Some(Carry { before, now, was, root })
    }
}

impl Carry {
    /// Whether an item's shapes are those it had.
    pub(super) fn keeps(&self, item: u32) -> bool {
        self.was[item as usize] != KB_NONE
    }
    pub(super) fn net(&self, item: usize) -> Option<u64> {
        self.before.keep.nets.get(*self.was.get(item)? as usize).copied()
    }
    /// Put the new shapes among the kept ones, each pass in the order of `rank` and of the items.
    pub(super) fn merge(&self, passes: [Vec<Entry>; 9], rank: impl Fn(usize, i32) -> usize) -> Merged {
        let old = &self.before;
        let count = old.owners.len() + passes.iter().map(Vec::len).sum::<usize>();
        let mut out = Merged {
            items: Vec::with_capacity(count),
            owners: Vec::with_capacity(count),
            boxes: Vec::with_capacity(count),
            ends: vec![],
        };
        let mut start = 0;
        for (n, (pass, &end)) in passes.into_iter().zip(&old.keep.ends).enumerate() {
            let place = |item: &Item, owner: u32| (rank(n, item.layer), self.root[owner as usize]);
            let mut fresh = pass.into_iter().peekable();
            for i in start..end {
                let owner = self.now[old.owners[i] as usize];
                if owner == KB_NONE {
                    continue;
                }
                let item = &old.scene.items()[i];
                let at = place(item, owner);
                while let Some((item, owner)) = fresh.next_if(|(item, owner)| place(item, *owner) < at) {
                    out.push(item, owner);
                }
                out.items.push(item.clone());
                out.owners.push(owner);
                out.boxes.push(old.scene.boxes()[i]);
            }
            fresh.for_each(|(item, owner)| out.push(item, owner));
            out.ends.push(out.items.len());
            start = end;
        }
        out
    }
}

impl Merged {
    fn push(&mut self, item: Item, owner: u32) {
        self.boxes.push(item.bounds());
        self.items.push(item);
        self.owners.push(owner);
    }
    /// The passes of a scene that is drawn as a whole.
    pub(super) fn whole(passes: [Vec<Entry>; 9]) -> Self {
        let count = passes.iter().map(Vec::len).sum();
        let mut out = Self { items: Vec::with_capacity(count), owners: Vec::with_capacity(count), boxes: Vec::with_capacity(count), ends: vec![] };
        for pass in passes {
            pass.into_iter().for_each(|(item, owner)| out.push(item, owner));
            out.ends.push(out.items.len());
        }
        out
    }
}

impl Keep {
    pub(super) fn new(rev: u64, ends: Vec<usize>, nets: Vec<u64>) -> Self {
        Self { rev, ends, nets }
    }
}

#[cfg(test)]
#[path = "recycle_tests.rs"]
mod tests;
