//! What can be picked by itself though it belongs to something else: the texts and pads of a footprint on a board, and the
//! pins and the fields of what is on a schematic. Pins of symbols, and pads, are only chosen, for what is done on them.
//! A piece has a number of its own beside that of its owner. What a scene draws keeps the owner's, so that a
//! whole part is still one item. `Doc::get` knows no pieces, so an edit that was not made for them refuses them.
use super::board_edits::{self, identity};
use super::pads::Place;
use super::*;
use crate::editors::sexpr::{Sexpr, atom, num};
use std::collections::HashSet;
use crate::editors::{pad_shapes, tools::Edit};

/// High enough for no item to have it, low enough for a number in JSON.
const FIRST: u64 = 1 << 51;
pub fn is_piece(id: u64) -> bool {
    id >> 51 == 1
}

/// In the number of a field on a schematic beside `FIRST`.
const FIELD: u64 = 1 << 50;
pub fn is_sheet_field(id: u64) -> bool {
    is_piece(id) && id & FIELD != 0
}

/// In the number of a pad on a board beside `FIRST`.
const PAD: u64 = 1 << 49;
pub fn is_pad(id: u64) -> bool {
    is_piece(id) && id & (FIELD | PAD) == PAD
}

fn is_piece_ref(id: &u64) -> bool {
    is_piece(*id)
}

/// Whose it is, its kind, its UUID, and which of those that share all this: pins may share theirs.
type Name = (u64, u32, (u64, u64), u32);
#[derive(Default, Clone)]
pub(super) struct Pieces {
    /// Those handed out so far, 0 for what only looks like a text. One that is gone comes back with its
    /// number when that is undone.
    numbers: HashMap<Name, u64>,
    places: HashMap<u64, usize>,
    /// The number of each item, 0 for what is none.
    pub of: Vec<u64>,
}

enum Texts {
    All,
    These(HashSet<(u64, u64)>),
}
fn is_text(n: &Sexpr) -> bool {
    matches!(n.key(), "fp_text" | "property")
}

const REFUSED: &str = "This works on a whole footprint, not on one of its texts";
pub(super) const PIN: &str = "This works on a whole symbol or sheet, not on one of its pins";

impl Doc {
    /// Which items can be picked beside what they belong to.
    fn may_stand_alone(&self, t: &Raw) -> bool {
        let Some(owner) = self.items.get(t.parent as usize).filter(|_| t.parent != KB_NONE) else { return false };
        if self.kind == KB_DOC_SCHEMATIC {
            let fields = matches!(owner.kind, KB_ITEM_SYMBOL | KB_ITEM_SHEET | KB_ITEM_LABEL) && (owner.uuid_hi, owner.uuid_lo) != (0, 0);
            return fields && t.kind == KB_ITEM_FIELD || matches!((owner.kind, t.kind), (KB_ITEM_SYMBOL, KB_ITEM_PIN) | (KB_ITEM_SHEET, KB_ITEM_SHEET_PIN));
        }
        let known = t.kind == KB_ITEM_PAD || matches!(t.kind, KB_ITEM_TEXT | KB_ITEM_FIELD) && (t.uuid_hi, t.uuid_lo) != (0, 0);
        self.kind == KB_DOC_BOARD && owner.kind == KB_ITEM_FOOTPRINT && known
    }
    /// Which children of a footprint are texts. Boxes and tables are drawn alike, but have no single place,
    /// and in KiCad they are not picked by themselves either.
    fn texts_of(&self, owner: Raw) -> Texts {
        let Ok(source) = self.source(owner) else { return Texts::These(HashSet::new()) };
        if !["(fp_text_box", "(table", "(drill_chart", "(stackup_table"].iter().any(|k| source.contains(k)) {
            return Texts::All;
        }
        let owner = crate::editors::sexpr::parse(&source).unwrap_or_else(|_| atom(""));
        Texts::These(owner.items().iter().filter(|n| is_text(n)).filter_map(|n| uuid_words(&identity(n)?.arg(0))).collect())
    }
    pub(super) fn read_pieces(&mut self) {
        let mut pieces = std::mem::take(&mut self.pieces);
        pieces.places.clear();
        pieces.of.clear();
        pieces.of.resize(self.items.len(), 0);
        let mut seen: HashMap<Name, u32> = HashMap::new();
        let mut texts: HashMap<u32, Texts> = HashMap::new();
        for (i, t) in self.items.iter().enumerate().filter(|(_, t)| self.may_stand_alone(t)) {
            let field = self.kind == KB_DOC_SCHEMATIC && t.kind == KB_ITEM_FIELD;
            // One of a schematic has no UUID and goes by its name.
            let uuid = if field { sheet_fields::key_of(self.text_at(t.name_off, t.name_len).unwrap_or_default()) } else { (t.uuid_hi, t.uuid_lo) };
            let mut name = (self.ids[i], t.kind, uuid, 0);
            let nth = seen.entry(name).or_default();
            name.3 = *nth;
            *nth += 1;
            let next = FIRST + pieces.numbers.len() as u64 + if field { FIELD } else if t.kind == KB_ITEM_PAD { PAD } else { 0 };
            let id = *pieces.numbers.entry(name).or_insert_with(|| {
                let real = t.kind != KB_ITEM_TEXT || match texts.entry(t.parent).or_insert_with(|| self.texts_of(self.items[t.parent as usize])) {
                    Texts::All => true,
                    Texts::These(ids) => ids.contains(&(t.uuid_hi, t.uuid_lo)),
                };
                if real { next } else { 0 }
            });
            if id == 0 {
                continue;
            }
            pieces.places.insert(id, i);
            pieces.of[i] = id;
        }
        self.pieces = pieces;
    }
    /// The pieces among what a scene draws.
    pub(super) fn drawn_pieces(&self) -> std::sync::Arc<[(u32, u64)]> {
        let of = |(i, owner): (usize, &u32)| self.pieces.of.get(*owner as usize).filter(|p| **p != 0).map(|p| (i as u32, *p));
        self.owners.iter().enumerate().filter_map(of).collect()
    }
    /// The texts among what a scene draws that belong to a footprint.
    pub(super) fn drawn_tethers(&self) -> std::sync::Arc<[crate::canvas::Tether]> {
        let (mut out, mut last) = (vec![], KB_NONE);
        for (shape, &i) in self.owners.iter().enumerate() {
            if std::mem::replace(&mut last, i) == i || self.pieces.of.get(i as usize).is_none_or(|p| *p == 0 || is_pad(*p)) {
                continue;
            }
            let t = &self.items[i as usize];
            let Some(home) = self.items.get(t.parent as usize) else { continue };
            out.push(crate::canvas::Tether { shape: shape as u32, text: [mm(t.at_x), mm(t.at_y)], home: [mm(home.at_x), mm(home.at_y)] });
        }
        out.into()
    }
    pub(super) fn piece_at(&self, id: u64) -> R<usize> {
        self.pieces.places.get(&id).copied().ok_or_else(|| format!("Unknown item {id}"))
    }
    /// The piece with this UUID, if there is one and only one. Pads are pointed out by `find_child`.
    pub(super) fn piece_named(&self, uuid: (u64, u64)) -> Option<u64> {
        let mut all = self.pieces.places.iter().filter(|(id, _)| !is_pad(**id)).filter(|(_, i)| (self.items[**i].uuid_hi, self.items[**i].uuid_lo) == uuid);
        all.next().filter(|_| all.next().is_none()).map(|(id, _)| *id)
    }
    /// An item, or a piece of one.
    pub(super) fn raw(&self, id: u64) -> R<Raw> {
        if is_piece(id) { Ok(self.items[self.piece_at(id)?]) } else { self.get(id) }
    }
    /// The item that a piece belongs to, or the item itself.
    pub(super) fn owner(&self, id: u64) -> R<u64> {
        if is_piece(id) { Ok(self.ids[self.piece_at(id)?]) } else { Ok(id) }
    }
    /// What was hit at `at`, as KiCad has it: pins right under it before all else, then fields. Other pins are only
    /// near and wait their turn before what they belong to. One that is not drawn is not there. Fields that are only
    /// near are taken out and given back, as they count when nothing else does.
    pub(super) fn pins_first(&self, at: XY, found: &mut Vec<u64>) -> R<Vec<u64>> {
        let pin = |id: &u64| self.pieces.places.get(id).copied();
        if !found.iter().any(is_piece_ref) {
            return Ok(vec![]);
        }
        let under = self.hits(at, 0.16)?;
        found.retain(|id| pin(id).is_none_or(|i| self.owners.contains(&(i as u32))));
        let exact = |id: &u64| pin(id).is_some_and(|i| under.contains(&(i as u32)));
        let near = found.extract_if(.., |id| is_sheet_field(*id) && !exact(id)).collect();
        found.sort_by_key(|id| if !exact(id) { 2 } else { is_sheet_field(*id) as u8 });
        Ok(near)
    }
    /// What an edit of whole items takes when these are chosen: one pin stands for its symbol, several for nothing.
    /// Fields stand for themselves, and so do texts on a board, where a pad stands for its footprint.
    pub(super) fn in_place_of_pins(&self, ids: &[u64]) -> R<Vec<u64>> {
        if self.kind != KB_DOC_SCHEMATIC {
            return self.in_place_of_pads(ids);
        }
        let (pins, whole): (Vec<u64>, Vec<u64>) = ids.iter().partition(|id| is_piece(**id) && !is_sheet_field(**id));
        match pins[..] {
            // Those of a sheet can go by themselves.
            _ if whole.is_empty() && self.are_sheet_pins(&pins) => Ok(pins),
            [one] if whole.is_empty() => Ok(vec![self.owner(one)?]),
            _ => Ok(whole),
        }
    }
    /// The number of a piece in the node of its owner.
    pub(super) fn place_in(&self, owner: &Sexpr, id: u64) -> R<usize> {
        let t = self.raw(id)?;
        if matches!(t.kind, KB_ITEM_PIN | KB_ITEM_SHEET_PIN) {
            return Err(PIN.into());
        }
        let same = |n: &Sexpr| identity(n).and_then(|u| uuid_words(&u.arg(0))) == Some((t.uuid_hi, t.uuid_lo));
        let mut all = owner.items().iter().enumerate().filter(|(_, n)| same(n)).map(|(i, _)| i);
        match (all.next(), all.next()) {
            (Some(i), None) if is_text(&owner.items()[i]) => Ok(i),
            (Some(_), None) => Err(REFUSED.into()),
            (None, _) => Err("This text has no id in the file".into()),
            _ => Err("Two texts of this footprint have the same id".into()),
        }
    }
    /// An item as its file has it. A text of a footprint is given as one that lies on the board.
    pub(super) fn node_of(&self, id: u64) -> R<Sexpr> {
        if !is_piece(id) {
            return self.expression(self.get(id)?);
        }
        if is_sheet_field(id) {
            return self.field_node(id);
        }
        let owner = self.expression(self.get(self.owner(id)?)?)?;
        let at = self.place_in(&owner, id)?;
        Ok(lifted(&owner.items()[at], &Place::of(&owner)?))
    }
    /// Change a text in the node of its footprint as if it lay on the board.
    pub(super) fn change_piece(&self, owner: &mut Sexpr, id: u64, f: &mut dyn FnMut(&mut Sexpr) -> R<()>) -> R<()> {
        let at = self.place_in(owner, id)?;
        let place = Place::of(owner)?;
        let was = &owner.items()[at];
        let mut n = lifted(was, &place);
        f(&mut n)?;
        let n = lowered(n, was, &place);
        owner.items_mut()[at] = n;
        Ok(())
    }
    /// The pieces among these whose owner is not there too, and the others.
    pub(super) fn split_pieces(&self, ids: &[u64]) -> R<(Vec<u64>, Vec<u64>)> {
        let (pieces, whole): (Vec<u64>, Vec<u64>) = ids.iter().partition(|id| is_piece(**id));
        let mut alone = vec![];
        for id in pieces {
            if !whole.contains(&self.owner(id)?) && !alone.contains(&id) {
                alone.push(id);
            }
        }
        Ok((alone, whole))
    }
    /// The footprints of these pieces, each once, with a change to every piece.
    pub(super) fn with_pieces(&self, pieces: &[u64], f: &mut dyn FnMut(&mut Sexpr) -> R<()>) -> R<Vec<Sexpr>> {
        self.each_owner(pieces, &mut |owner, ids| ids.iter().try_for_each(|id| self.change_piece(owner, *id, f)))
    }
    /// The footprints of these texts without them. What every footprint has is only hidden.
    pub(super) fn without_pieces(&self, pieces: &[u64]) -> R<Vec<Sexpr>> {
        self.each_owner(pieces, &mut |owner, ids| {
            let places = ids.iter().map(|id| self.place_in(owner, *id)).collect::<R<Vec<_>>>()?;
            pad_shapes::remove(owner, &places);
            Ok(())
        })
    }
    pub(super) fn each_owner(&self, pieces: &[u64], f: &mut dyn FnMut(&mut Sexpr, &[u64]) -> R<()>) -> R<Vec<Sexpr>> {
        let mut by: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for id in pieces {
            by.entry(self.owner(*id)?).or_default().push(*id);
        }
        by.into_iter().map(|(owner, ids)| {
            let mut n = self.expression(self.get(owner)?)?;
            f(&mut n, &ids)?;
            Ok(n)
        }).collect()
    }
    /// What moving, turning or deleting makes of these pieces.
    pub(super) fn staged_pieces(&self, pieces: &[u64], edit: &Edit) -> R<Vec<Sexpr>> {
        match edit {
            _ if pieces.is_empty() => Ok(vec![]),
            _ if pieces.iter().all(|id| is_sheet_field(*id)) => self.staged_fields(pieces, edit),
            _ if self.are_sheet_pins(pieces) => self.staged_pins(pieces, edit),
            Edit::Move { delta, .. } | Edit::Drag { delta, .. } => self.with_pieces(pieces, &mut |n| {
                board_edits::shift(n, *delta);
                Ok(())
            }),
            Edit::Rotate { center, degrees, .. } => self.with_pieces(pieces, &mut |n| board_edits::turn_text(n, *center, *degrees)),
            Edit::Delete { .. } => self.without_pieces(pieces),
            _ => Err(REFUSED.into()),
        }
    }
    /// Whether this edit knows what to do with pieces.
    pub(super) fn takes_pieces(&self, edit: &Edit) -> R<()> {
        let fine = matches!(edit, Edit::Move { .. } | Edit::Drag { .. } | Edit::Rotate { .. } | Edit::Delete { .. } | Edit::Flip { .. } | Edit::SetProperty { .. } | Edit::SetProperties { .. } | Edit::Convert { .. } | Edit::Arrange { .. });
        let board = self.kind == KB_DOC_BOARD;
        if !board {
            let ids: Vec<u64> = crate::editors::shared::touches(edit).0.into_iter().filter(|id| is_piece(*id)).collect();
            if !ids.is_empty() && ids.iter().all(|id| is_sheet_field(*id)) {
                let turns = matches!(edit, Edit::Move { .. } | Edit::Drag { .. } | Edit::DragTurned { .. } | Edit::Rotate { .. } | Edit::Flip { .. } | Edit::Delete { .. });
                return if turns || matches!(edit, Edit::SetProperty { .. } | Edit::SetProperties { .. }) { Ok(()) } else { Err(Self::not_a_field().into()) };
            }
        }
        let along = matches!(edit, Edit::Move { .. } | Edit::Drag { .. } | Edit::Rotate { .. } | Edit::Flip { .. });
        if along && self.are_sheet_pins(&crate::editors::shared::touches(edit).0) {
            return Ok(());
        }
        if fine && board || !crate::editors::shared::touches(edit).0.into_iter().any(is_piece) { Ok(()) } else { Err(if board { REFUSED } else { PIN }.into()) }
    }
}

/// How many items of a text come before its place: its kind, its name if it has one, and its words.
fn words(n: &Sexpr) -> usize {
    if n.key() == "gr_text" { 2 } else { 3 }
}
/// A text of a footprint as one on the board.
fn lifted(n: &Sexpr, place: &Place) -> Sexpr {
    let mut out = n.clone();
    let (skip, said) = (words(n), n.items().get(2).cloned());
    out.items_mut().splice(..skip.min(n.items().len()), std::iter::once(atom("gr_text")).chain(said));
    if let (Some(p), Some(at)) = (n.xy("at"), out.get_mut("at")) {
        let p = place.out(p);
        at.items_mut()[1..3].clone_from_slice(&p.map(num));
    }
    // Older files have the reference and the value as texts, but they are fields.
    let field = n.key() == "property" || matches!(n.arg(0).as_str(), "reference" | "value");
    plates::words::own(&mut out, if field { "property" } else { "fp_text" });
    out
}
/// And back, with the kind and the name that it had.
fn lowered(mut n: Sexpr, was: &Sexpr, place: &Place) -> Sexpr {
    plates::words::disown(&mut n);
    let said = n.items().get(1).cloned();
    let had = words(&n).min(n.items().len());
    n.items_mut().splice(..had, was.items()[..2].iter().cloned().chain(said));
    if let (Some(p), Some(old), Some(at)) = (n.xy("at"), was.get("at"), n.get_mut("at")) {
        // One that is where it was keeps its numbers, which a turned footprint would round.
        let stays = was.xy("at").is_some_and(|q| place.out(q) == p);
        let new = if stays { old.items()[1..3].to_vec() } else { Place::into(place, p).map(num).to_vec() };
        at.items_mut()[1..3].clone_from_slice(&new);
    }
    n
}

#[cfg(test)]
#[path = "pieces_tests.rs"]
mod tests;
