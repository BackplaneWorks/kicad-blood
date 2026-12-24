//! The parts of a board file that are not items: `general`, `layers` and `setup`.
use super::*;
use crate::editors::sexpr::Sexpr;

/// The engine's fixed id of a section.
fn section_id(name: &str) -> R<(u64, u64)> {
    let (mut hi, mut lo) = (0, 0);
    status("section", unsafe { api().kb_section_id(name.as_ptr(), name.len(), &mut hi, &mut lo) })?;
    Ok((hi, lo))
}

/// Laid out as KiCad has it inside a board, so that a comparison shows only what changed.
pub(super) fn as_filed(section: &Sexpr) -> String {
    let file = sexpr::list("kicad_pcb", [section.clone()]).to_file();
    file.trim_start_matches("(kicad_pcb\n\t").trim_end_matches("\n)\n").to_owned()
}

impl Doc {
    pub(super) fn section(&self, name: &str) -> R<Sexpr> {
        let (hi, lo) = section_id(name)?;
        let raw = read(4096, |p, n, r| unsafe { api().kb_item_sexpr(self.h, 0, hi, lo, p, n, r) })?;
        let node = sexpr::parse(&decode_snapshot(raw)?).map_err(|e| format!("The board's {name}: {e}"))?;
        if node.key() == name { Ok(node) } else { Err(format!("The board has no {name} section")) }
    }
    /// All of them in one undo step.
    pub(super) fn put_sections(&mut self, actor: &str, label: &str, sections: &[Sexpr]) -> R<()> {
        let keys = sections.iter().map(|s| section_id(s.key())).collect::<R<_>>()?;
        self.commit_keyed(actor, label, Batch { put: sections.to_vec(), ..Default::default() }, keys, as_filed).map(|_| ())
    }
}
