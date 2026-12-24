//! What a board's drawing keeps over an edit. Shapes of items that did not change are taken from
//! the last scene, and only the others are made anew.
use super::*;
use std::ops::Range;

/// What was drawn, set aside while the next scene is made.
pub(super) struct Before {
    items: Vec<Raw>,
    owners: Vec<u32>,
    scene: Scene,
    layers: Vec<LayerInfo>,
    keep: Keep,
    /// The items to draw anew, in order: those that changed since, and those with variables, which may
    /// say something else now although the text is the same.
    anew: Vec<(u64, u64)>,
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
    /// The roots with a text that has variables.
    spelled: Vec<(u64, u64)>,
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
    /// The primitives of what is drawn anew.
    pub fresh: Vec<Range<usize>>,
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
        let mut anew = keep.spelled.clone();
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
                anew.push(id);
            }
        }
        anew.sort_unstable();
        Some(Before { items: std::mem::take(&mut self.items), owners: std::mem::take(&mut self.owners), scene, layers: self.layers.clone(), keep, anew })
    }

    /// Whether every item has the place it had, so that the numbers given out still hold.
    pub(super) fn in_place(&self, before: &Before) -> bool {
        self.ids.len() == self.items.len()
            && before.items.len() == self.items.len()
            && before.items.iter().zip(&self.items).all(|(a, b)| (a.uuid_hi, a.uuid_lo, a.parent) == (b.uuid_hi, b.uuid_lo, b.parent))
    }

    /// Match what is unchanged. `None` when the two scenes do not go together, to be drawn as a whole.
    pub(super) fn carry(&self, before: Before, prims: usize) -> Option<Carry> {
        if before.layers != self.layers || before.scene.items().len() != before.owners.len() {
            return None;
        }
        // What the engine says of a dimension is not what is drawn.
        let stays = |t: &Raw| {
            let id = (t.uuid_hi, t.uuid_lo);
            id != (0, 0) && t.kind != KB_ITEM_DIMENSION && before.anew.binary_search(&id).is_err()
        };
        let end = |items: &[Raw], i: usize| items[i + 1..].iter().position(|t| t.parent == KB_NONE).map_or(items.len(), |n| i + 1 + n);
        let mut now = vec![KB_NONE; before.items.len()];
        let mut was = vec![KB_NONE; self.items.len()];
        let mut root = vec![0; self.items.len()];
        let mut fresh: Vec<Range<usize>> = vec![];
        let (mut i, mut o) = (0, 0);
        while i < self.items.len() {
            let (t, next) = (&self.items[i], end(&self.items, i));
            root[i..next].fill(i as u32);
            if !stays(t) {
                let to = self.items.get(next).map_or(prims, |t| t.first_prim as usize);
                fresh.push(t.first_prim as usize..to);
                i = next;
                continue;
            }
            // The one before that stays too comes next, or the two do not go together.
            while !stays(before.items.get(o)?) {
                o = end(&before.items, o);
            }
            let (old, last) = (&before.items[o], end(&before.items, o));
            if (old.uuid_hi, old.uuid_lo, old.kind, old.prim_count, last - o) != (t.uuid_hi, t.uuid_lo, t.kind, t.prim_count, next - i) {
                return None;
            }
            for k in 0..next - i {
                now[o + k] = (i + k) as u32;
                was[i + k] = (o + k) as u32;
            }
            (i, o) = (next, last);
        }
        while o < before.items.len() {
            if stays(&before.items[o]) {
                return None;
            }
            o = end(&before.items, o);
        }
        #[cfg(test)]
        CARRIED.set(true);
        Some(Carry { before, now, was, root, fresh })
    }
}

impl Carry {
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
        let old_items = old.scene.items();
        let old_boxes = old.scene.boxes();
        let mut start = 0;
        for (n, (pass, &end)) in passes.into_iter().zip(&old.keep.ends).enumerate() {
            let place = |item: &Item, owner: u32| (rank(n, item.layer), self.root[owner as usize]);
            let mut fresh = pass.into_iter().peekable();
            for i in start..end {
                let owner = self.now[old.owners[i] as usize];
                if owner == KB_NONE {
                    continue;
                }
                let item = &old_items[i];
                if fresh.peek().is_some() {
                    let at = place(item, owner);
                    while let Some((item, owner)) = fresh.next_if(|(item, owner)| place(item, *owner) < at) {
                        out.push(item, owner);
                    }
                }
                out.items.push(item.clone());
                out.owners.push(owner);
                out.boxes.push(old_boxes[i]);
            }
            fresh.for_each(|(item, owner)| out.push(item, owner));
            out.ends.push(out.items.len());
            start = end;
        }
        out
    }
}

impl Drop for Before {
    /// Freeing the shapes of a large board takes as long as an edit, so it is left to another thread.
    fn drop(&mut self) {
        if self.items.len() > 20_000 {
            let rest = (std::mem::take(&mut self.items), std::mem::take(&mut self.owners), std::mem::take(&mut self.scene), std::mem::take(&mut self.keep));
            std::thread::spawn(move || drop(rest));
        }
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
    pub(super) fn new(rev: u64, ends: Vec<usize>, nets: Vec<u64>, spelled: Vec<(u64, u64)>) -> Self {
        Self { rev, ends, nets, spelled }
    }
}

#[cfg(test)]
#[path = "recycle_tests.rs"]
mod tests;
