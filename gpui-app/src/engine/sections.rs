//! The parts of a board file that are not items: `general`, `layers` and `setup`.
use super::*;
use crate::editors::sexpr::Sexpr;

/// The engine's fixed id of a section.
pub(super) fn section_id(name: &str) -> R<(u64, u64)> {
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

/// Keep a footprint's fields and geometry on separate lines when editing
/// just one of them. Leave the fast compact writer for tracks and pours.
pub(super) fn board_item(item: &Sexpr) -> String {
    match item.key() {
        "footprint" | "module" => as_filed(item),
        _ => item.compact(),
    }
}

#[test]
fn footprint_layout_keeps_field_lines() {
    let item = sexpr::parse(r#"(footprint "A:B" (layer "F.Cu") (property "Reference" "R1" (at 2 1) (layer "F.SilkS")))"#).unwrap();
    let text = board_item(&item);
    assert!(text.contains("\n\t\t(property \"Reference\" \"R1\"\n\t\t\t(at 2 1)"));
    assert_eq!(sexpr::parse(&text).unwrap(), item);
}

#[test]
#[ignore = "KICAD_TEST_BOARD and the Blood engine, in memory only"]
fn footprint_layout_on_board() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let before = doc.text().unwrap();
    let tree = sexpr::parse(&before).unwrap();
    let mut parts = Vec::new();
    for mut part in tree.all("footprint").cloned() {
        let Some(at) = part.items_mut().iter_mut()
            .find(|n| n.key() == "property" && n.arg(0) == "Reference")
            .and_then(|n| n.get_mut("at")) else { continue };
        at.items_mut()[1] = sexpr::atom("23.456789");
        parts.push(part);
    }
    assert!(!parts.is_empty());
    doc.rewrite("Move reference fields", &parts).unwrap();
    let after = doc.text().unwrap();
    let mut edits = 0;
    for (old, new) in before.lines().zip(after.lines()) {
        if old == new { continue; }
        assert!(new.trim_start().starts_with("(at 23.456789 "), "unexpected change: {old:?} -> {new:?}");
        edits += 1;
    }
    assert_eq!(after.lines().count(), before.lines().count());
    assert_eq!(edits, parts.len());
    eprintln!("{edits} edited positions");
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}
