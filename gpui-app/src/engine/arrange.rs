//! Items put exactly somewhere, and copies of them in a pattern: KiCad's Move Exactly, Position
//! Relative and Create Array, each one step of the history. Also what a part still has to be
//! joined to.
use super::board_edits::Batch;
use super::*;
use crate::editors::{
    sexpr::{Sexpr, list, num, quote},
    tools::Place,
};
use std::collections::{BTreeSet, HashSet};

/// Where an item is, by the point that KiCad calls its position.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub id: u64,
    pub at: XY,
    /// Footprints only.
    pub reference: Option<String>,
    /// For footprint child pieces (texts, fields, pads) on a board: `(parent_footprint_id, parent_at)`.
    pub owner: Option<(u64, XY)>,
}

/// Where a point goes with an item that is put in this place. Without a point to turn about, each
/// item turns about its own.
fn moved(place: &Place) -> impl Fn(XY) -> XY + use<> {
    let (delta, turn) = (place.delta, place.about.map(|c| super::board_edits::rotate_ccw(c, place.degrees)));
    move |p| {
        let p = [p[0] + delta[0], p[1] + delta[1]];
        turn.as_ref().map_or(p, |t| t(p))
    }
}

/// The centre of the circle through three points, or their middle when they are on a line.
fn centre(a: XY, b: XY, c: XY) -> XY {
    let (bx, by, cx, cy) = (b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]);
    let d = 2. * (bx * cy - by * cx);
    if d.abs() < 1e-12 {
        return [(a[0] + c[0]) / 2., (a[1] + c[1]) / 2.];
    }
    let (p, q) = (bx * bx + by * by, cx * cx + cy * cy);
    [a[0] + (cy * p - by * q) / d, a[1] + (bx * q - cx * p) / d]
}

/// The point KiCad moves an item by.
fn position(n: &Sexpr) -> Option<XY> {
    let own = n.get("transform").and_then(|t| t.xy("translate")).or_else(|| n.xy("at")).or_else(|| n.xy("center"));
    let three = || Some(centre(n.xy("start")?, n.xy("mid")?, n.xy("end")?));
    // The first corner of an outline. One of arcs starts with the first arc's start.
    let corner = |n: &Sexpr| n.get("pts").and_then(|p| p.items().get(1)?.xy("start").or_else(|| p.xy("xy")));
    own.or_else(three).or_else(|| n.xy("start")).or_else(|| corner(n)).or_else(|| corner(n.get("polygon")?)).or_else(|| {
        let cell = n.at(&["cells", "table_cell"])?;
        cell.xy("start").or_else(|| corner(cell))
    })
}

/// `C7` as `C` and 7. KiCad counts a name without a number from 1.
fn split(reference: &str) -> (&str, u64) {
    let stem = reference.trim_end_matches(|c: char| c.is_ascii_digit());
    (stem, reference[stem.len()..].parse().unwrap_or(0))
}
/// The next name after `reference` that nothing has, taken at once.
fn next_free(reference: &str, taken: &mut HashSet<String>) -> String {
    let (stem, mut n) = split(reference);
    loop {
        n += 1;
        let name = format!("{stem}{n}");
        if taken.insert(name.clone()) {
            return name;
        }
    }
}

pub(super) fn reference(n: &Sexpr) -> Option<String> {
    n.all("property").find(|p| p.arg(0) == "Reference").map(|p| p.arg(1))
}

/// Resolve footprint child pieces (texts, fields, pads) in a `Create Array` call to their parent
/// footprint, matching KiCad's `ARRAY_TOOL::CreateArray` (`pcbnew/tools/array_tool.cpp:253-270`).
/// When multiple children (or a child and its parent footprint) are selected together, pick one
/// canonical source ID per parent footprint (preferring the footprint itself if selected) so each
/// footprint is copied/moved once per array slot even when non-rotating circular deltas differ.
fn resolve_array_targets(
    moves: &[(u64, Place)],
    copies: &[(u64, Place)],
    mut owner_of: impl FnMut(u64) -> R<u64>,
) -> R<(Vec<(u64, Place)>, Vec<(u64, Place)>)> {
    if copies.is_empty() {
        return Ok((moves.to_vec(), vec![]));
    }
    let mut canonical: HashMap<u64, u64> = HashMap::new();
    for &(id, _) in copies {
        let owner = if pieces::is_piece(id) { owner_of(id)? } else { id };
        let entry = canonical.entry(owner).or_insert(id);
        if id == owner {
            *entry = owner;
        }
    }
    let mut resolved_copies = Vec::with_capacity(copies.len());
    for &(id, place) in copies {
        let owner = if pieces::is_piece(id) { owner_of(id)? } else { id };
        if canonical.get(&owner) == Some(&id) {
            resolved_copies.push((owner, place));
        }
    }
    let mut resolved_moves = Vec::with_capacity(moves.len());
    for &(id, place) in moves {
        let owner = if pieces::is_piece(id) { owner_of(id)? } else { id };
        if let Some(&canon) = canonical.get(&owner) {
            if id == canon {
                resolved_moves.push((owner, place));
            }
        } else {
            resolved_moves.push((id, place));
        }
    }
    Ok((resolved_moves, resolved_copies))
}

impl Doc {
    /// Where these items are, and all footprints when `parts`.
    pub(super) fn spots(&self, ids: &[u64], parts: bool) -> R<Vec<Spot>> {
        let wanted: BTreeSet<u64> = ids.iter().copied().collect();
        let (mut seen, mut out) = (HashSet::new(), vec![]);
        for (t, &id) in self.items.iter().zip(&self.ids) {
            let part = t.kind == KB_ITEM_FOOTPRINT;
            if !(wanted.contains(&id) || parts && part) || !seen.insert(id) {
                continue;
            }
            let n = self.expression(self.get(id)?)?;
            let Some(at) = position(&n) else { continue };
            out.push(Spot { id, at, reference: reference(&n).filter(|_| n.key() == "footprint"), owner: None });
        }
        // Texts of footprints by themselves, and pads, on the board.
        for id in wanted.into_iter().filter(|id| pieces::is_piece(*id)) {
            let owner_id = self.owner(id)?;
            let owner_at = position(&self.expression(self.get(owner_id)?)?);
            let at = if pieces::is_pad(id) {
                let (_, place, fp) = self.pad_in_file(self.piece_at(id)?)?;
                let at = fp.all("pad").nth(place).and_then(|p| p.xy("at")).ok_or("The pad has no position")?;
                Some(pads::Place::of(&fp)?.out(at))
            } else {
                position(&self.node_of(id)?)
            };
            out.extend(at.map(|at| Spot { id, at, reference: None, owner: owner_at.map(|p| (owner_id, p)) }));
        }
        Ok(out)
    }

    /// Move and turn items, and put copies of them, each as its `Place` says from where the item
    /// is now.
    pub(super) fn arrange(&mut self, actor: &str, moves: &[(u64, Place)], copies: &[(u64, Place)], renumber: bool) -> R<Vec<u64>> {
        if self.kind != KB_DOC_BOARD {
            return Err("This works on a board".into());
        }
        if moves.is_empty() && copies.is_empty() {
            return Err("Nothing would move".into());
        }
        let (resolved_moves, resolved_copies) =
            resolve_array_targets(moves, copies, |id| self.owner(id))?;
        let moves = &resolved_moves[..];
        let copies = &resolved_copies[..];
        // One whose footprint moves goes along with it.
        let ids: Vec<u64> = moves.iter().map(|m| m.0).collect();
        let (alone, _) = self.split_pieces(&ids)?;
        let texts: HashMap<u64, Place> = moves.iter().filter(|m| alone.contains(&m.0)).copied().collect();
        let whole: Vec<(u64, Place)> = moves.iter().filter(|m| !pieces::is_piece(m.0)).copied().collect();
        let moves = &whole[..];
        let mut taken: HashSet<String> = HashSet::new();
        if renumber && !copies.is_empty() {
            taken = self.spots(&[], true)?.into_iter().filter_map(|s| s.reference).collect();
        }
        // What is written anew before it is put in place, and all places by UUID.
        let (mut batch, mut places) = (Batch::default(), vec![]);
        let (mut together, mut done) = (vec![], HashSet::new());
        for (list, copy) in [(copies, true), (moves, false)] {
            for (id, place) in list {
                let t = self.get(*id)?;
                let mut n = self.expression(t)?;
                if copy && n.key() == "group" {
                    return Err("Copy the group's items, not the group".into());
                }
                let at = position(&n).ok_or("One of the items has no position")?;
                if copy {
                    placement::renew(&mut n);
                    if n.key() == "footprint" {
                        // The copy is no longer the part the schematic knows.
                        n.items_mut().retain(|c| !matches!(c.key(), "path" | "sheetname" | "sheetfile"));
                        let old = reference(&n).filter(|r| renumber && !r.is_empty());
                        if let Some(name) = old.map(|r| next_free(&r, &mut taken)) {
                            let field = n.items_mut().iter_mut().find(|c| c.key() == "property" && c.arg(0) == "Reference");
                            *field.and_then(|f| f.items_mut().get_mut(2)).ok_or("Missing property value")? = quote(&name);
                        }
                    }
                }
                let key = uuid_words(&super::board_edits::identity(&n).ok_or("The item has no UUID")?.arg(0)).ok_or("Invalid item UUID")?;
                // The engine leaves a picture's own angle alone.
                let pictured = pictures::is(&n) && place.degrees != 0.;
                if pictured {
                    let about = place.about.map_or(at, |c| [c[0] - place.delta[0], c[1] - place.delta[1]]);
                    pictures::turn(&mut n, about, place.degrees)?;
                }
                if copy {
                    let old = (t.uuid_hi, t.uuid_lo);
                    // Copies in the same place of the array belong together.
                    match together.iter_mut().find(|g: &&mut (Place, Vec<u64>, HashMap<_, _>)| g.0 == *place && !g.2.contains_key(&old)) {
                        Some(g) => { g.1.push(*id); g.2.insert(old, super::board_edits::identity(&n).map(|u| u.arg(0)).unwrap_or_default()); }
                        None => together.push((*place, vec![*id], HashMap::from([(old, super::board_edits::identity(&n).map(|u| u.arg(0)).unwrap_or_default())]))),
                    }
                }
                places.push((key, at, place, pictured));
                if copy || pictured {
                    batch.put.push(n);
                }
            }
        }
        batch.put.extend(self.each_owner(&alone, &mut |owner, ids| ids.iter().try_for_each(|id| {
            let place = texts[id];
            self.change_piece(owner, *id, &mut |n| {
                if place.delta != [0.; 2] {
                    super::board_edits::shift(n, place.delta);
                }
                let own = position(n).ok_or("The text has no position")?;
                if place.degrees % 360. != 0. { super::board_edits::turn_text(n, place.about.unwrap_or(own), place.degrees) } else { Ok(()) }
            })
        }))?);
        // What holds a microvia stack together, for those whose vias all go the same way.
        let mut held = vec![];
        for (place, ids, new) in &together {
            held.extend(self.stacks_copied(ids, new, &moved(place))?);
        }
        while let Some((_, place)) = moves.iter().find(|m| !done.contains(&m.0)) {
            let ids: Vec<u64> = moves.iter().filter(|m| m.1 == *place).map(|m| m.0).collect();
            held.extend(self.stacks_moved(&ids, &moved(place))?);
            done.extend(ids);
        }
        let label = if copies.is_empty() { "Move exactly" } else { "Create array" };
        let a = api();
        let mut tx = 0;
        status("begin", unsafe { a.kb_tx_begin(self.h, actor.as_ptr(), actor.len(), label.as_ptr(), label.len(), &mut tx) })?;
        let staged = (|| {
            batch.put.iter().try_for_each(|n| self.stage_node(tx, n))?;
            for &((hi, lo), at, place, turned) in &places {
                let [dx, dy] = [units(place.delta[0])?, units(place.delta[1])?];
                if (dx, dy) != (0, 0) {
                    status("move", unsafe { a.kb_tx_move(self.h, tx, hi, lo, dx, dy) })?;
                }
                let turn = units(place.degrees)? % 360_000_000;
                if turn != 0 && !turned {
                    let [x, y] = place.about.unwrap_or([at[0] + place.delta[0], at[1] + place.delta[1]]);
                    status("turn", unsafe { a.kb_tx_rotate(self.h, tx, hi, lo, turn, units(x)?, units(y)?) })?;
                }
            }
            held.iter().try_for_each(|n| self.stage_node(tx, n))?;
            self.stage_drops(tx)?;
            status("commit", unsafe { a.kb_tx_commit(self.h, tx, &mut self.rev) })
        })();
        if let Err(e) = staged {
            // A refused commit leaves the transaction open; one that failed may already have closed it.
            unsafe { a.kb_tx_rollback(self.h, tx) };
            return Err(e);
        }
        held.iter().for_each(|n| self.stacks.wrote(n));
        self.refresh()?;
        let mut made: Vec<u64> = places.iter().filter_map(|p| self.stable.get(&p.0).copied()).collect();
        made.extend(alone);
        // What was copied is part of the array, moved or not.
        for (id, _) in copies {
            if !made.contains(id) {
                made.push(*id);
            }
        }
        Ok(made)
    }

    /// The footprints that these still have to be joined to, by the lines of the ratsnest.
    pub(super) fn nearest_open(&mut self, ids: &[u64]) -> R<Vec<u64>> {
        let from: HashSet<u64> = ids.iter().copied().collect();
        let copper = |t: &Raw| matches!(t.kind, KB_ITEM_PAD | KB_ITEM_TRACK | KB_ITEM_VIA) && t.net_len > 0;
        let sources: Vec<u32> = (0..self.items.len()).filter(|&i| self.means(&from, i) && copper(&self.items[i])).map(|i| i as u32).collect();
        let mut nets = HashSet::new();
        for &i in &sources {
            let t = self.items[i as usize];
            nets.insert(self.text_at(t.net_off, t.net_len)?.to_owned());
        }
        // What is at both ends of each open connection on these nets, and how long it is.
        let mut lines: Vec<([Vec<u32>; 2], f64)> = vec![];
        for open in self.unrouted()?.into_iter().filter(|o| nets.contains(&o.net)) {
            for [a, b] in open.lines {
                let mut ends = [vec![], vec![]];
                for (end, p) in ends.iter_mut().zip([a, b]) {
                    for i in self.hits(p, 0.0005)? {
                        let t = self.items.get(i as usize).ok_or("Invalid hit")?;
                        if copper(t) && self.text_at(t.net_off, t.net_len)? == open.net {
                            end.push(i);
                        }
                    }
                }
                lines.push((ends, (a[0] - b[0]).hypot(a[1] - b[1])));
            }
        }
        lines.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut out = vec![];
        for own in self.joined_to(&sources)? {
            let part = lines.iter().find_map(|(ends, _)| {
                let [a, b] = [0, 1].map(|k| ends[k].iter().any(|i| own.contains(i)));
                let there = &ends[if a == b { return None } else { usize::from(a) }];
                let pad = there.iter().find(|i| self.items[**i as usize].kind == KB_ITEM_PAD)?;
                Some(self.ids[*pad as usize]).filter(|id| !from.contains(id))
            });
            out.extend(part.filter(|id| !out.contains(id)));
        }
        Ok(out)
    }
    pub(super) fn facing(&mut self, ids: &[u64]) -> R<Vec<u64>> {
        let from: HashSet<u64> = ids.iter().copied().collect();
        let mut out = BTreeSet::new();
        for open in self.unrouted()? {
            let parts = |p: XY| -> R<Vec<(bool, u64)>> {
                let mut found = vec![];
                for i in self.hits(p, 0.0005)? {
                    let t = self.items.get(i as usize).ok_or("Invalid hit")?;
                    if t.kind == KB_ITEM_PAD && self.text_at(t.net_off, t.net_len)? == open.net {
                        found.push((self.means(&from, i as usize), self.ids[i as usize]));
                    }
                }
                Ok(found)
            };
            for [a, b] in &open.lines {
                let (a, b) = (parts(*a)?, parts(*b)?);
                for (here, there) in [(&a, &b), (&b, &a)] {
                    if here.iter().any(|h| h.0) {
                        out.extend(there.iter().filter(|t| !t.0).map(|t| t.1));
                    }
                }
            }
        }
        Ok(out.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> XY {
        position(&sexpr::parse(text).unwrap()).unwrap().map(|v| (v * 1e6).round() / 1e6)
    }

    #[test]
    fn an_item_is_where_kicad_says() {
        assert_eq!(at(r#"(footprint "R" (at 3 4 90) (pad "1" smd rect (at 1 0)))"#), [3., 4.]);
        assert_eq!(at("(segment (start 1 2) (end 5 6))"), [1., 2.]);
        assert_eq!(at("(gr_circle (center 1 2) (end 3 2))"), [1., 2.]);
        // An arc goes by its centre, on copper or not.
        assert_eq!(at("(arc (start 1 0) (mid 0 1) (end -1 0))"), [0., 0.]);
        assert_eq!(at("(gr_poly (pts (xy 7 8) (xy 9 9)))"), [7., 8.]);
        assert_eq!(at("(zone (polygon (pts (arc (start 5 5) (mid 6 6) (end 7 5)) (xy 9 9))) (filled_polygon (pts (xy 0 0))))"), [5., 5.]);
        // A table goes by the first corner of its first cell, turned or not.
        assert_eq!(at("(table (column_widths 4) (cells (table_cell \"A\" (start 2 3) (end 6 5)) (table_cell \"B\" (start 6 3) (end 9 5))))"), [2., 3.]);
        assert_eq!(at("(table (cells (table_cell \"A\" (pts (xy 4 5) (xy 7 6) (xy 6 8) (xy 3 7)) (angle 20))))"), [4., 5.]);
    }
    #[test]
    fn copies_take_the_next_free_names() {
        let mut taken: HashSet<String> = ["R1", "R2", "R4", "LOGO"].map(String::from).into();
        assert_eq!([(); 3].map(|_| next_free("R1", &mut taken)), ["R3", "R5", "R6"]);
        assert_eq!(next_free("LOGO", &mut taken), "LOGO1");
    }

    #[test]
    fn array_resolves_footprint_pieces_to_parent_and_deduplicates_per_slot() {
        let part = 10u64;
        let text1 = (1u64 << 51) + 1;
        let text2 = (1u64 << 51) + 2;
        let pad = (1u64 << 51) | (1u64 << 49) | 3;
        let p = |dx, dy| Place { delta: [dx, dy], degrees: 0., about: None };
        let owner = |id: u64| -> R<u64> {
            Ok(if id == text1 || id == text2 || id == pad { part } else { id })
        };

        // Single footprint text in a 3-slot array (with shifted k=0) resolves to parent footprint.
        let (m, c) = resolve_array_targets(
            &[(text1, p(-5., 0.))],
            &[(text1, p(0., 0.)), (text1, p(5., 0.))],
            owner,
        )
        .unwrap();
        assert_eq!(m, vec![(part, p(-5., 0.))]);
        assert_eq!(c, vec![(part, p(0., 0.)), (part, p(5., 0.))]);

        // Selecting text + parent footprint prefers the parent's exact deltas and copies once per slot.
        let (m, c) = resolve_array_targets(
            &[(text1, p(1., 2.)), (part, p(1.5, 2.5))],
            &[(text1, p(10., 0.)), (part, p(10.5, 0.5))],
            owner,
        )
        .unwrap();
        assert_eq!(m, vec![(part, p(1.5, 2.5))]);
        assert_eq!(c, vec![(part, p(10.5, 0.5))]);

        // Selecting two texts + a pad of the same footprint duplicates the parent footprint once per slot.
        let (_, c) = resolve_array_targets(
            &[],
            &[(text1, p(5., 0.)), (text2, p(5.1, 0.)), (pad, p(5.2, 0.))],
            owner,
        )
        .unwrap();
        assert_eq!(c, vec![(part, p(5., 0.))]);

        // Pure move (no copies) keeps pieces untouched so Move Exactly still moves a single text.
        let (m, c) = resolve_array_targets(&[(text1, p(2., 3.))], &[], owner).unwrap();
        assert_eq!(m, vec![(text1, p(2., 3.))]);
        assert!(c.is_empty());
    }

    /// On KICAD_TEST_BOARD, best without its tracks: a part's nearest open neighbours are the
    /// other ends of the shortest line at each of its pads.
    #[test]
    #[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
    fn the_nearest_open_parts_on_a_real_board() {
        let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
        let bare = !doc.lines().unwrap().iter().any(|l| matches!(l.class, Class::Track | Class::Through));
        let parts = doc.spots(&[], true).unwrap();
        let (mut all, mut some) = (0, 0);
        for part in &parts {
            let near = doc.nearest_open(&[part.id]).unwrap();
            let facing = doc.facing(&[part.id]).unwrap();
            assert!(!near.contains(&part.id));
            if bare {
                assert!(near.iter().all(|id| facing.contains(id)), "{:?}", part.reference);
                assert_eq!(near.is_empty(), facing.is_empty(), "{:?}", part.reference);
            }
            all += near.len();
            some += usize::from(!near.is_empty());
            let name = |id: &u64| parts.iter().find(|p| p.id == *id).and_then(|p| p.reference.clone()).unwrap_or_default();
            eprintln!("{} {:.3} {:.3}: {}", name(&part.id), part.at[0], part.at[1], near.iter().map(name).collect::<Vec<_>>().join(" "));
        }
        eprintln!("result: {some} of {} parts have {all} open neighbours, bare {bare}", parts.len());
    }
    /// On KICAD_TEST_BOARD: a ring of copies of everything of a kind, then moves with a turn, and
    /// undo to the byte. The board in KICAD_TEST_OUT is for KiCad to read.
    #[test]
    #[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
    fn copies_and_turns_on_a_real_board() {
        let env = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
        let mut doc = Document::open(&env("KICAD_TEST_BOARD")).unwrap();
        let before = doc.text().unwrap();
        let lines = doc.lines().unwrap();
        let mut ids: Vec<u64> = vec![];
        for class in [Class::Track, Class::Through, Class::Zone, Class::Shape, Class::Text, Class::Footprint] {
            ids.extend(lines.iter().filter(|l| l.class == class).take(6).map(|l| l.id));
        }
        let spots = doc.spots(&ids, false).unwrap();
        assert_eq!(spots.len(), ids.len());
        let ring = |k: usize| Place { delta: [0.; 2], degrees: 30. * k as f64, about: Some([100., 100.]) };
        let copies: Vec<(u64, Place)> = (1..4).flat_map(|k| ids.iter().map(move |id| (*id, ring(k)))).collect();
        doc.apply(&Edit::Arrange { moves: vec![], copies: copies.clone(), renumber: true }).unwrap();
        let after = doc.lines().unwrap();
        // Copies of tracks and pads bring their own teardrops.
        let own = |all: &[crate::engine::Line]| all.iter().filter(|l| l.class != Class::Teardrop).count();
        assert_eq!(own(&after), own(&lines) + copies.len());
        let names = |doc: &mut Document| doc.spots(&[], true).unwrap().into_iter().filter_map(|s| s.reference).collect::<Vec<_>>();
        let (had, has) = (lines.iter().filter(|l| l.class == Class::Footprint).count(), names(&mut doc));
        assert_eq!(has.len(), had + 18);
        std::fs::write(env("KICAD_TEST_OUT").join("ring.kicad_pcb"), doc.text().unwrap()).unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
        let moves = spots.iter().map(|s| (s.id, Place { delta: [1.5, -2.25], degrees: 45., about: None })).collect();
        doc.apply(&Edit::Arrange { moves, copies: vec![], renumber: false }).unwrap();
        for (old, new) in spots.iter().zip(doc.spots(&ids, false).unwrap()) {
            // Turned about its own position, so that is where the move puts it. An arc's centre is
            // worked out from rounded points. A round-cornered rectangle becomes an outline, which
            // goes by another point.
            let shape = lines.iter().any(|l| l.id == old.id && l.class == Class::Shape);
            assert!(shape || (new.at[0] - old.at[0] - 1.5).hypot(new.at[1] - old.at[1] + 2.25) < 1e-3, "{old:?} {new:?}");
        }
        std::fs::write(env("KICAD_TEST_OUT").join("moved.kicad_pcb"), doc.text().unwrap()).unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
        // Without copper but the pads, a part faces parts that it shares a net with, each both ways.
        let bare = lines.iter().filter(|l| l.class != Class::Footprint && l.class != Class::Shape && l.class != Class::Text).map(|l| l.id).collect();
        doc.apply(&Edit::Delete { ids: bare }).unwrap();
        let parts: Vec<u64> = lines.iter().filter(|l| l.class == Class::Footprint).map(|l| l.id).collect();
        let faced: Vec<(u64, Vec<u64>)> = parts.iter().take(25).map(|id| (*id, doc.facing(&[*id]).unwrap())).collect();
        assert!(faced.iter().any(|f| !f.1.is_empty()));
        for (id, there) in &faced {
            assert!(!there.contains(id));
            for other in there.iter().take(2) {
                assert!(doc.facing(&[*other]).unwrap().contains(id));
            }
        }
        eprintln!("result: 25 parts face {}", faced.iter().map(|f| f.1.len()).sum::<usize>());
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
        let start = std::time::Instant::now();
        let all = doc.spots(&[], true).unwrap();
        eprintln!("result: {} parts read in {:?}", all.len(), start.elapsed());
    }
}
