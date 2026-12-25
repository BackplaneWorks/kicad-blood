//! What a command about whole parts works on when only a text, a field or a pad of one is selected.
use super::*;

impl Sheet {
    /// The items selected, first chosen first, each once. A piece stands for what it belongs to.
    pub(super) fn whole_selection(&self) -> Vec<u64> {
        owners(self.tools.ordered().into_iter(), &|id| self.doc.owner(id).unwrap_or(id))
    }
    /// These and the parts of which another program has selected a pin or a pad.
    pub(super) fn whole_parts(&self) -> Vec<u64> {
        let all = self.tools.ordered().into_iter().chain(self.children.iter().map(|c| c.parent));
        owners(all, &|id| self.doc.owner(id).unwrap_or(id))
    }
    /// For pads their footprints are selected, before what works on whole ones.
    pub(super) fn for_pads_their_parts(&mut self) -> Result<(), String> {
        if self.tools.selection.iter().any(|id| crate::engine::is_pad(*id)) {
            let ids = self.tools.ordered();
            let ids = self.doc.in_place_of_pins(&ids)?;
            self.tools.choose(&ids);
        }
        Ok(())
    }
}
fn owners(ids: impl Iterator<Item = u64>, owner: &dyn Fn(u64) -> u64) -> Vec<u64> {
    let mut seen = std::collections::HashSet::new();
    ids.map(owner).filter(|id| seen.insert(*id)).collect()
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    #[test]
    fn pieces_and_their_part_are_one() {
        // 7 with two of its pieces, a piece of 5 alone, and 9.
        let owner = |id: u64| match id { 71 | 72 => 7, 51 => 5, id => id };
        assert_eq!(super::owners([71, 7, 51, 9, 72, 5].into_iter(), &owner), [7, 5, 9]);
    }
}
