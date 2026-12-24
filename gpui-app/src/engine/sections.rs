//! The parts of a board file that are not items: `general`, `layers` and `setup`.
use super::*;
use crate::editors::sexpr::Sexpr;

/// The engine's fixed id of a section, as `kicad_doc.section_id` makes it.
fn section_id(name: &str) -> (u64, u64) {
    let fnv = |seed: u64| {
        let h = name.bytes().fold(seed, |h, c| (h ^ u64::from(c)).wrapping_mul(1_099_511_628_211));
        let h = (h ^ (h >> 32)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^ (h >> 29)
    };
    let hi = (fnv(11_400_714_819_323_198_485) & !0xf000) | 0x8000;
    let lo = (fnv(14_029_467_366_897_019_727) & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    (hi, lo)
}

/// Laid out as KiCad has it inside a board, so that a comparison shows only what changed.
fn as_filed(section: &Sexpr) -> String {
    let file = sexpr::list("kicad_pcb", [section.clone()]).to_file();
    file.trim_start_matches("(kicad_pcb\n\t").trim_end_matches("\n)\n").to_owned()
}

impl Doc {
    pub(super) fn section(&self, name: &str) -> R<Sexpr> {
        let (hi, lo) = section_id(name);
        let raw = read(4096, |p, n, r| unsafe { api().kb_item_sexpr(self.h, 0, hi, lo, p, n, r) })?;
        let node = sexpr::parse(&decode_snapshot(raw)?).map_err(|e| format!("The board's {name}: {e}"))?;
        if node.key() == name { Ok(node) } else { Err(format!("The board has no {name} section")) }
    }
    /// All of them in one undo step.
    pub(super) fn put_sections(&mut self, actor: &str, label: &str, sections: &[Sexpr]) -> R<()> {
        let keys = sections.iter().map(|s| section_id(s.key())).collect();
        self.commit_keyed(actor, label, Batch { put: sections.to_vec(), ..Default::default() }, keys, as_filed).map(|_| ())
    }
}
