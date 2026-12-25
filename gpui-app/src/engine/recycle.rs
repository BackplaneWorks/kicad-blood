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
    /// The scene before this one, for its memory.
    older: Option<Scene>,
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
thread_local! {
    static CARRIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PATCHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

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

    /// When every item has the place it had and only some changed: which, so that the rest need not be looked at again.
    /// `prims` is how many primitives there are.
    pub(super) fn steady(&self, before: Before, prims: usize) -> Result<Steady, Before> {
        if self.ids.len() != self.items.len() || before.items.len() != self.items.len() || before.scene.items().len() != before.owners.len() {
            return Err(before);
        }
        let mut steady = Steady { items: vec![], fresh: vec![], kinds: BTreeSet::new(), before };
        let mut open = None;
        let (mut good, mut first) = (true, 0);
        for (i, (a, b)) in steady.before.items.iter().zip(&self.items).enumerate() {
            good = (a.uuid_hi, a.uuid_lo, a.parent, a.kind) == (b.uuid_hi, b.uuid_lo, b.parent, b.kind);
            if b.parent == KB_NONE {
                if let Some(start) = open.take() {
                    steady.items.push(start..i);
                    steady.fresh.push(first..b.first_prim as usize);
                }
                if !steady.before.stays(b) {
                    (open, first) = (Some(i), b.first_prim as usize);
                }
            }
            if open.is_some() {
                steady.kinds.insert(b.kind);
            } else {
                good &= a.prim_count == b.prim_count;
            }
            if !good {
                break;
            }
        }
        if !good {
            return Err(steady.before);
        }
        if let Some(start) = open {
            steady.items.push(start..self.items.len());
            steady.fresh.push(first..prims);
        }
        Ok(steady)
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
        let stays = |t: &Raw| before.stays(t);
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

/// A scene to be made from the last by changing some shapes where they are.
pub(super) struct Steady {
    before: Before,
    /// The items that changed, whole roots, in order.
    items: Vec<Range<usize>>,
    /// Their primitives.
    pub fresh: Vec<Range<usize>>,
    /// The kinds among them.
    pub kinds: BTreeSet<u32>,
}

/// What `Steady::patch` made.
pub(super) struct Patched {
    pub scene: Scene,
    pub owners: Vec<u32>,
    pub keep: Keep,
    /// The last list of items, whose memory the next can have.
    pub spare: Vec<Raw>,
    /// Items whose net or class may be another now.
    pub nets: bool,
    pub classes: bool,
    /// Those that the last scene had. They hold while the classes do.
    pub pieces: std::sync::Arc<[(u32, u64)]>,
}

impl Before {
    /// Whether an item is drawn as it was. What the engine says of a dimension is not what is drawn.
    fn stays(&self, t: &Raw) -> bool {
        let id = (t.uuid_hi, t.uuid_lo);
        id != (0, 0) && t.kind != KB_ITEM_DIMENSION && self.anew.binary_search(&id).is_err()
    }
    pub(super) fn same_layers(&self, now: &[LayerInfo]) -> bool {
        self.layers == now
    }
    pub(super) fn has_pictures(&self) -> bool {
        !self.scene.pictures.is_empty()
    }
}

impl Steady {
    pub(super) fn before(&self) -> &Before {
        &self.before
    }
    /// The items that changed.
    pub(super) fn changed<'a>(&'a self, items: &'a [Raw]) -> impl Iterator<Item = &'a Raw> {
        self.items.iter().flat_map(|r| &items[r.clone()])
    }
    /// Put each new shape in the place of an old one. When they do not go one for one, everything is given back.
    pub(super) fn patch(self, doc: &Doc, passes: [Vec<Entry>; 9], rank: impl Fn(usize, i32) -> usize) -> Result<Patched, (Before, [Vec<Entry>; 9])> {
        let mut old = self.before;
        let (Some(low), Some(high)) = (self.items.first().map(|r| r.start as u32), self.items.last().map(|r| r.end as u32)) else {
            return Err((old, passes));
        };
        let changed = |item: u32| {
            (low..high).contains(&item) && {
                let next = self.items.partition_point(|r| r.end <= item as usize);
                self.items.get(next).is_some_and(|r| r.contains(&(item as usize)))
            }
        };
        let root = |mut item: u32| {
            while doc.items[item as usize].parent != KB_NONE {
                item = doc.items[item as usize].parent;
            }
            item
        };
        let mut places = vec![];
        let mut start = 0;
        for (n, (pass, &end)) in passes.iter().zip(&old.keep.ends).enumerate() {
            let first = places.len();
            places.extend((start..end).filter(|&i| changed(old.owners[i])));
            let was = places[first..].iter().map(|&i| (rank(n, old.scene.items()[i].layer), root(old.owners[i])));
            if !was.eq(pass.iter().map(|(item, owner)| (rank(n, item.layer), root(*owner)))) {
                return Err((old, passes));
            }
            start = end;
        }
        #[cfg(test)]
        PATCHED.set(PATCHED.get() + 1);
        let mut owners = std::mem::take(&mut old.owners);
        let mut changes = Vec::with_capacity(places.len());
        let mut moved = false;
        for (place, (item, owner)) in places.into_iter().zip(passes.into_iter().flatten()) {
            // Another child of the same root may be of another net or class.
            moved |= std::mem::replace(&mut owners[place], owner) != owner;
            changes.push((place, item));
        }
        let mut classes = moved;
        for i in self.items.iter().cloned().flatten() {
            classes |= doc.items[i].kind == KB_ITEM_FIELD || doc.items[i].layer != old.items[i].layer;
        }
        let mut keep = std::mem::take(&mut old.keep);
        let mut nets = moved;
        for i in self.items.iter().cloned().flatten() {
            let t = &doc.items[i];
            // (a name that cannot be read is refused where all are read)
            let key = if t.net_len == 0 { 0 } else { doc.text_at(t.net_off, t.net_len).map_or(0, crate::canvas::net_key) };
            nets |= std::mem::replace(&mut keep.nets[i], key) != key;
        }
        let pieces = old.scene.pieces.clone();
        let scene = old.scene.patched(changes, keep.older.take());
        keep.older = Some(std::mem::take(&mut old.scene));
        Ok(Patched { scene, owners, keep, spare: std::mem::take(&mut old.items), nets, classes, pieces })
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
        Self { rev, ends, nets, spelled, older: None }
    }
    /// The same places at a later revision.
    pub(super) fn at(self, rev: u64, spelled: Vec<(u64, u64)>) -> Self {
        Self { rev, spelled, ..self }
    }
    pub(super) fn nets(&self) -> &[u64] {
        &self.nets
    }
}

#[cfg(test)]
#[path = "recycle_tests.rs"]
mod tests;
