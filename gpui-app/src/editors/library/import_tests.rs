use super::{FootprintKind, Import, Kind, LibDoc, SymbolKind, Unit, insert};
use std::path::Path;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="4mm" viewBox="0 0 10 4"><path d="M0 0h10v4z" fill="red"/><path d="M0 4h5" stroke="black" stroke-width="0.2" fill="none"/></svg>"#;
const UNIT: Unit = Unit { number: 1, style: 1 };

fn form(symbols: bool) -> (tempfile::TempDir, Import) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.svg");
    std::fs::write(&file, SVG).unwrap();
    let mut form = Import::new(symbols, "F.Fab");
    assert!(form.outcome.is_err() && form.nodes().is_err());
    form.set(0, &file.display().to_string());
    (dir, form)
}

#[test]
fn a_symbol_has_up_the_other_way() {
    let (_dir, form) = form(true);
    assert!(form.outcome.as_ref().unwrap().contains("10 × 4 mm"), "{:?}", form.outcome);
    let (nodes, _) = form.nodes().unwrap();
    assert!(!form.ghost.is_empty() && nodes.iter().all(|n| n.key() == "polyline" && n.get("uuid").is_none()));
    // About the middle, the file's lower left corner is below and left of 0, 0.
    let line = nodes.iter().find(|n| n.get("pts").unwrap().items().len() == 3).unwrap();
    assert_eq!(line.get("pts").unwrap().compact(), "(pts (xy -5 -2) (xy 0 -2))");
    let text = r#"(kicad_symbol_lib (version 20251024) (generator "t") (symbol "A" (symbol "A_1_1" (rectangle (start 0 0) (end 1 1)) (pin input line (at 0 0 0) (length 2)))))"#;
    let mut doc = LibDoc::from_text(Path::new("t.kicad_sym"), text).unwrap();
    let i = doc.parts()[0].0;
    let n = nodes.len();
    let made = doc.edit(&SymbolKind, i, |cell| {
        let outer = SymbolKind.holder(cell, UNIT);
        Ok(insert(cell, outer, nodes))
    }).unwrap();
    assert_eq!(made.len(), n);
    let unit = doc.cell(i).unwrap().get("symbol").unwrap();
    assert_eq!(unit.items().last().unwrap().key(), "pin");
}

#[test]
fn a_footprint_gets_its_own_items_on_the_layer() {
    let (_dir, mut form) = form(false);
    let at = |form: &Import, label: &str| form.rows().iter().position(|f| f.label == label).unwrap();
    let (wide, x) = (at(&form, "Or this wide"), at(&form, "X"));
    form.set(wide, "20");
    form.set(x, "3");
    let (nodes, say) = form.nodes().unwrap();
    assert!(say.contains("20 × 8 mm"), "{say}");
    assert!(nodes.iter().all(|n| n.key().starts_with("fp_") && n.get("layer").unwrap().arg(0) == "F.Fab"));
    let line = nodes.iter().find(|n| n.key() == "fp_line").unwrap();
    assert_eq!([line.xy("start"), line.xy("end")], [Some([-7., 4.]), Some([3., 4.])]);
    let text = r#"(footprint "T" (version 20260206) (layer "F.Cu") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))"#;
    let mut doc = LibDoc::from_text(Path::new("t.kicad_mod"), text).unwrap();
    let i = doc.parts()[0].0;
    doc.edit(&FootprintKind, i, |cell| Ok(insert(cell, 0, nodes))).unwrap();
    assert_eq!(doc.cell(i).unwrap().items().last().unwrap().key(), "pad");
    doc.undo();
    assert_eq!(doc.cell(i).unwrap().all("fp_line").count(), 0);
    form.set(wide, "-1");
    assert!(form.outcome.is_err() && form.ghost.is_empty());
}

/// Areas and lines with colours of their own are drawn in them, areas first.
#[test]
fn a_symbol_shows_its_own_colours() {
    let text = r#"(kicad_symbol_lib (version 20251024) (generator "t") (symbol "A" (symbol "A_1_1"
        (circle (center 9 0) (radius 1) (stroke (width 0) (type default)) (fill (type none)))
        (circle (center 0 0) (radius 1) (stroke (width 0) (type default) (color 0 200 0 1)) (fill (type color) (color 200 200 0 1))))))"#;
    let doc = LibDoc::from_text(Path::new("t.kicad_sym"), text).unwrap();
    let items = SymbolKind.draw(&doc, doc.cell(doc.parts()[0].0).unwrap(), UNIT);
    let colors: Vec<u32> = items.iter().map(|i| i.color).collect();
    assert_eq!(colors[..2], [0xc8c800ff, 0x00c800ff]);
    assert!(colors[2] != colors[1]);
}
