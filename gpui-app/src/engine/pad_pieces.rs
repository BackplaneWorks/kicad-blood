//! One pad of a footprint on a board, picked by itself. As in KiCad it is only chosen, for its net, its settings and
//! to copy it: what moves, turns, flips or deletes takes its footprint.
use super::pads::{self, Place};
use super::*;
use crate::editors::sexpr::{Sexpr, num, quote};
use std::collections::HashSet;

#[path = "pad_rows.rs"]
pub mod rows;

impl Doc {
    /// Whether these ids mean this item: itself, what it belongs to, or it alone among the pieces of that.
    pub(super) fn means(&self, ids: &HashSet<u64>, i: usize) -> bool {
        ids.contains(&self.ids[i]) || self.pieces.of.get(i).is_some_and(|p| *p != 0 && ids.contains(p))
    }
    /// For pads their footprints, each once, and the others as they are.
    pub(super) fn in_place_of_pads(&self, ids: &[u64]) -> R<Vec<u64>> {
        let mut out = vec![];
        for &id in ids {
            let id = if pieces::is_pad(id) { self.owner(id)? } else { id };
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }
    /// The footprint of a pad, and which of its pads in the file it is.
    pub(super) fn pad_place(&self, id: u64) -> R<(u64, usize)> {
        let i = self.piece_at(id)?;
        if self.items[i].kind != KB_ITEM_PAD {
            return Err("This is no pad".into());
        }
        self.pad_in_file(i).map(|(owner, place, _)| (owner, place))
    }
    /// The same for the item at `i`, with the footprint as its file has it.
    pub(super) fn pad_in_file(&self, i: usize) -> R<(u64, usize, Sexpr)> {
        let raw = self.items[i];
        let owner = *self.ids.get(raw.parent as usize).ok_or("This pad has no footprint")?;
        let (_, fp) = self.pad_part(owner)?;
        // By its name when it has one. Otherwise the engine lists them as the file does.
        let own = |p: &Sexpr| p.get("uuid").and_then(|u| uuid_words(&u.arg(0))) == Some((raw.uuid_hi, raw.uuid_lo));
        let named = if raw.uuid_hi | raw.uuid_lo == 0 { None } else { fp.all("pad").position(own) };
        let place = named.unwrap_or_else(|| self.items[..i].iter().filter(|r| r.kind == KB_ITEM_PAD && r.parent == raw.parent).count());
        Ok((owner, place, fp))
    }
    /// What the panel shows.
    pub(super) fn pad_properties(&self, id: u64) -> R<Properties> {
        self.preview_pad_properties(id, &[])
    }
    /// The item form tries changes on a private footprint. Position edits move the
    /// whole footprint, so read the resulting pad through its updated transform.
    pub(super) fn preview_pad_properties(&self, id: u64, changes: &[(String, String)]) -> R<Properties> {
        let (_, at, mut fp) = self.pad_in_file(self.piece_at(id)?)?;
        for (key, value) in changes {
            self.set_pad_row(&mut fp, at, key, value)?;
        }
        let pad = fp.all("pad").nth(at).ok_or("The pad is not in its footprint")?;
        let place = Place::of(&fp)?;
        let look = pads::Look::read(pad, &place, &self.copper_names());
        let mut out: Properties = vec![("Kind".into(), "pad".into(), false), ("Footprint".into(), arrange::reference(&fp).unwrap_or_default(), false)];
        out.extend(rows::rows(pad, &look, place.turn));
        Ok(out)
    }
    /// In a footprint of its own, which has its place at the pad. This one is turned as its old one was and lies on the
    /// same side, where KiCad begins one that is not: the pad is the same either way, as its numbers are beside that.
    pub(super) fn copied_pad(&self, id: u64) -> R<Sexpr> {
        let (_, place, mut fp) = self.pad_in_file(self.piece_at(id)?)?;
        let mut pad = fp.all("pad").nth(place).cloned().ok_or("The pad is not in its footprint")?;
        let at = pad.xy("at").unwrap_or_default();
        let on_board = Place::of(&fp)?.out(at);
        if let Some(own) = pad.get_mut("at") {
            own.items_mut()[1..3].clone_from_slice(&[0.; 2].map(num));
        }
        if let Some(name) = fp.items_mut().get_mut(1).filter(|n| matches!(n, Sexpr::Atom(_))) {
            *name = quote("");
        }
        fp.items_mut().retain(|c| matches!(c, Sexpr::Atom(_)) || matches!(c.key(), "layer" | "at" | "transform"));
        let put = |n: &mut Sexpr| n.items_mut()[1..3].clone_from_slice(&on_board.map(num));
        match fp.get_mut("transform").and_then(|t| t.get_mut("translate")) {
            Some(n) => put(n),
            None => put(fp.get_mut("at").ok_or("The footprint has no place")?),
        }
        fp.items_mut().push(placement::fresh());
        fp.items_mut().push(pad);
        Ok(fp)
    }
}

#[cfg(test)]
#[path = "pad_pieces_tests.rs"]
mod tests;
