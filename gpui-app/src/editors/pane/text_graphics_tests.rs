use super::{BTreeSet, Form, Ink, Kind, Manner, Sexpr, Thing, sexpr, visit};
use super::super::tests::{blank, set};

fn form(text: &str, board: bool) -> (Form, Sexpr) {
    let mut tree = sexpr::parse(text).unwrap();
    let kept = tree.clone();
    let mut ink = Ink { manners: vec![Manner::of(&tree, board)], ..Ink::default() };
    ink.defaults = serde_json::json!({"silk_text_size_h": 0.8, "silk_text_size_v": 0.9, "silk_text_thickness": 0.12, "silk_line_width": 0.11, "silk_text_italic": true});
    for item in tree.items_mut() {
        visit(item, board, &mut |about, n| ink.things.push(Thing { about, node: n.clone(), file: 0 }));
    }
    let mut f = Form { ink, ..blank(Kind::Ink) };
    f.lay_out_ink(&[("F.Cu".into(), true), ("F.SilkS".into(), false), ("F.Fab".into(), false)]);
    (f, kept)
}
/// Every item that changes, as it is written.
fn written(f: &mut Form, tree: &Sexpr) -> Vec<String> {
    f.settle();
    let items = f.inked(&mut tree.clone(), 0).unwrap();
    assert_eq!(f.outcome().is_ok(), !items.is_empty(), "{:?}", f.outcome());
    items.iter().map(Sexpr::compact).collect()
}

const BOARD: &str = r#"(kicad_pcb (version 20260101)
    (footprint "L:R_0603" (layer "F.Cu") (uuid "f1")
        (property "Reference" "R1" (at 0 0 0) (layer "F.SilkS") (uuid "p1") (effects (font (size 1 1) (thickness 0.15))))
        (property "Value" "1k" (at 0 0 0) (layer "F.Fab") (hide yes) (uuid "p2") (effects (font (size 1 1) (thickness 0.15))))
        (fp_text user "${REFERENCE}" (at 0 0 0 unlocked) (layer "F.Fab") (uuid "t1") (effects (font (size 1 1))))
        (fp_line (start 0 0) (end 1 1) (stroke (width 0.1) (type solid)) (layer "F.SilkS") (uuid "l1")))
    (gr_text "A" (at 0 0 0) (layer "F.SilkS") (uuid "g1") (effects (font (face "X") (size 2 1) (thickness 0.2)) (justify left)) (render_cache "A" 0))
    (gr_line (start 0 0) (end 1 1) (stroke (width 0.1) (type solid)) (layer "F.SilkS") (uuid "g2")))"#;

#[test]
fn a_reference_and_what_repeats_it_change_together() {
    let (mut f, tree) = form(BOARD, true);
    assert!(f.outcome().unwrap_err().contains("Tick"));
    set(&mut f, "Reference designators", "yes");
    f.settle();
    assert!(f.outcome().unwrap_err().contains("Type or choose"));
    set(&mut f, "Text height", "0.8");
    set(&mut f, "Bold", "yes");
    let now = written(&mut f, &tree);
    assert_eq!(f.outcome().unwrap(), "2 items will change");
    // An older file has the wide pen written out.
    assert!(now[0].contains(r#"(uuid "p1") (effects (font (size 0.8 1) (thickness 0.24) (bold yes)))"#), "{}", now[0]);
    assert!(now[0].contains(r#"(uuid "t1") (effects (font (size 0.8 1) (bold yes)))"#));
    assert!(now[0].contains(r#"(uuid "p2") (effects (font (size 1 1) (thickness 0.15)))"#));
    set(&mut f, "Of part (R1*)", "R2*");
    assert!(written(&mut f, &tree).is_empty());
}

#[test]
fn only_a_layer_and_what_is_seen() {
    let (mut f, tree) = form(BOARD, true);
    for name in ["Values", "Footprint texts", "Footprint drawings", "Board drawings"] {
        set(&mut f, name, "yes");
    }
    set(&mut f, "On layer", "F.SilkS");
    set(&mut f, "Line width", "0.2");
    let now = written(&mut f, &tree);
    assert_eq!((now.len(), now.iter().map(|n| n.matches("(width 0.2)").count()).sum::<usize>()), (2, 2));
    set(&mut f, "On layer", "any");
    set(&mut f, "Line width", "");
    set(&mut f, "Visible (fields)", "yes");
    let now = written(&mut f, &tree);
    assert!(now.len() == 1 && !now[0].contains("hide"));
    set(&mut f, "Visible (fields)", "leave as it is");
    set(&mut f, "Keep upright (footprints)", "no");
    let now = written(&mut f, &tree);
    // In a word or a list, once.
    assert!(now[0].contains(r#"(at 0 0 0) (unlocked yes) (layer "F.Fab") (hide yes) (uuid "p2")"#) && now[0].contains(r#"(at 0 0 0) (unlocked yes) (layer "F.Fab") (uuid "t1")"#), "{}", now[0]);
}

#[test]
fn a_layer_has_its_settings_from_the_project() {
    let (mut f, tree) = form(BOARD, true);
    for name in ["Board texts", "Board drawings"] {
        set(&mut f, name, "yes");
    }
    set(&mut f, "Set", "what Board Setup has for the layer");
    let now = written(&mut f, &tree);
    // Letters of other outlines are gone with the old size.
    assert_eq!(now[0], r#"(gr_text "A" (at 0 0 0) (layer "F.SilkS") (uuid "g1") (effects (font (face "X") (size 0.9 0.8) (thickness 0.12) (italic yes)) (justify left)))"#);
    assert!(now[1].contains("(width 0.11)"));
}

const SCHEMATIC: &str = r##"(kicad_sch (version 20260901)
    (symbol (lib_id "D:R") (uuid "s1") (property "Reference" "R1" (at 1 2 0) (effects (font (size 1.27 1.27)))) (property "MPN" "X" (at 1 2 0) (hide yes) (effects (font (size 1.27 1.27)) (justify left bottom))))
    (symbol (lib_id "power:GND") (uuid "s2") (property "Reference" "#PWR1" (at 1 2 0) (effects (font (size 1.27 1.27)))) (property "Value" "GND" (at 1 2 0) (effects (font (size 1.27 1.27)))))
    (wire (pts (xy 0 0) (xy 1 0)) (stroke (width 0) (type default)) (uuid "w1")) (junction (at 0 0) (diameter 0) (color 0 0 0 0) (uuid "j1"))
    (label "A" (at 0 0 0) (effects (font (size 1 1) (color 1 2 3 1))) (uuid "n1")) (label "D[0..3]" (at 0 0 0) (effects (font (size 1 1))) (uuid "n2"))
    (netclass_flag "" (at 0 0 0) (effects (font (size 1 1))) (uuid "c1") (property "Netclass" "Fast" (at 0 0 0) (effects (font (size 1 1)))))
    (rectangle (start 0 0) (end 1 1) (stroke (width 0) (type default)) (fill (type none)) (uuid "r1"))
    (sheet (at 0 0) (size 5 5) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid "h1") (property "Sheetname" "S" (at 0 0 0) (effects (font (size 1 1)))) (pin "P" input (at 0 1 0) (uuid "q") (effects (font (size 1 1))))))"##;

#[test]
fn wires_and_labels_change_and_buses_stay() {
    let (mut f, tree) = form(SCHEMATIC, false);
    set(&mut f, "Wires, junctions and wire labels", "yes");
    set(&mut f, "Line colour (#rrggbb, none)", "#ff8000");
    set(&mut f, "Line style", "dashed");
    set(&mut f, "Junction size (0: by setup)", "1");
    set(&mut f, "Text colour (#rrggbb, none)", "none");
    assert_eq!(written(&mut f, &tree), [
        r#"(wire (pts (xy 0 0) (xy 1 0)) (stroke (width 0) (type dash) (color 255 128 0 1)) (uuid "w1"))"#,
        r#"(junction (at 0 0) (diameter 1) (color 255 128 0 1) (uuid "j1"))"#,
        r#"(label "A" (at 0 0 0) (effects (font (size 1 1))) (uuid "n1"))"#,
    ]);
    set(&mut f, "Line colour (#rrggbb, none)", "red-ish");
    f.settle();
    assert!(f.outcome().unwrap_err().contains("not a colour"));
}

#[test]
fn fields_by_name_and_drawings_with_a_fill() {
    let (mut f, tree) = form(SCHEMATIC, false);
    set(&mut f, "Other symbol fields", "yes");
    set(&mut f, "Field named", "MPN");
    set(&mut f, "Visible (fields)", "yes");
    set(&mut f, "Show the field's name", "yes");
    set(&mut f, "Runs (fields and texts)", "upwards");
    set(&mut f, "Aligned across", "centre");
    let now = written(&mut f, &tree);
    assert!(now[0].ends_with(r#"(property "MPN" "X" (at 1 2 90) (show_name yes) (effects (font (size 1.27 1.27)) (justify bottom))))"#), "{}", now[0]);
    let (mut f, tree) = form(SCHEMATIC, false);
    set(&mut f, "Texts and drawings", "yes");
    set(&mut f, "Sheet frames", "yes");
    set(&mut f, "Fill colour (#rrggbb, none)", "#010203");
    let now = written(&mut f, &tree);
    assert!(now[0].contains("(fill (type color) (color 1 2 3 1))") && now[1].contains("(fill (color 1 2 3 1))"), "{now:?}");
}

#[test]
fn a_class_label_changes_by_its_fields() {
    let (mut f, tree) = form(SCHEMATIC, false);
    set(&mut f, "Label fields", "yes");
    set(&mut f, "Italic", "yes");
    let now = written(&mut f, &tree);
    assert_eq!((now.len(), now[0].matches("(italic yes)").count()), (1, 1));
}

#[test]
fn what_is_selected_and_parts_that_are_not_power() {
    let (mut f, tree) = form(SCHEMATIC, false);
    f.fields.clear();
    f.ink.held = BTreeSet::from(["s2".to_owned()]);
    f.lay_out_ink(&[]);
    set(&mut f, "Reference designators", "yes");
    set(&mut f, "Text size", "2");
    assert!(written(&mut f, &tree)[0].contains("#PWR1"));
    set(&mut f, "Parts", "no power symbols");
    assert!(written(&mut f, &tree).is_empty());
}

#[test]
fn labels_point_the_way_that_is_asked() {
    let (mut f, tree) = form(SCHEMATIC, false);
    set(&mut f, "Wires, junctions and wire labels", "yes");
    set(&mut f, "Labels point", "left");
    assert_eq!(written(&mut f, &tree), [r#"(label "A" (at 0 0 180) (effects (font (size 1 1) (color 1 2 3 1)) (justify right)) (uuid "n1"))"#]);
    let text = r#"(kicad_sch (version 20260901) (global_label "G" (shape input) (at 0 0 180) (effects (font (size 1 1)) (justify right bottom)) (uuid "g")))"#;
    let (mut f, tree) = form(text, false);
    set(&mut f, "Global labels", "yes");
    set(&mut f, "Labels point", "up");
    assert!(written(&mut f, &tree)[0].contains("(at 0 0 90) (effects (font (size 1 1)) (justify left bottom))"));
    set(&mut f, "Labels point", "left");
    assert!(written(&mut f, &tree).is_empty());
}

#[test]
fn only_what_is_on_a_net() {
    let (mut f, tree) = form(SCHEMATIC, false);
    f.ink.nets = Some(vec![[("w1".to_owned(), vec!["/VCC".to_owned()]), ("n1".to_owned(), vec!["/A".to_owned(), "/B/A".to_owned()])].into()]);
    for name in ["Wires, junctions and wire labels", "Reference designators"] {
        set(&mut f, name, "yes");
    }
    set(&mut f, "Bold", "yes");
    set(&mut f, "Line style", "dashed");
    set(&mut f, "On net (/SDA*)", "/v*");
    let now = written(&mut f, &tree);
    assert!(now.len() == 1 && now[0].contains("w1"));
    set(&mut f, "On net (/SDA*)", "/b/*");
    let now = written(&mut f, &tree);
    assert!(now.len() == 1 && now[0].contains("n1"));
}

#[test]
fn texts_go_to_the_middle_of_their_footprint() {
    let text = r#"(kicad_pcb (version 20260901) (footprint "F" (layer "F.Cu") (uuid "f1") (transform (translate 10 20) (rotate 90) (scale 1 1))
        (property "Reference" "R1" (at 0 -2 90) (layer "F.SilkS") (uuid "p1") (effects (font (size 1 1))))
        (fp_line (start 0 0) (end 4 0) (stroke (width 0.2) (type solid)) (layer "F.SilkS") (uuid "l1"))
        (fp_line (start 0 0) (end 9 9) (stroke (width 0.2) (type solid)) (layer "Cmts.User") (uuid "l2"))))"#;
    let (mut f, tree) = form(text, true);
    let boxes = [("F.SilkS".to_owned(), [9.9, 15.9, 10.1, 20.1]), ("Cmts.User".to_owned(), [0., 0., 99., 99.])].into();
    let fp = tree.get("footprint").unwrap();
    // The place is a quarter of a millimetre at least on each side.
    assert_eq!(super::middle(fp, &boxes), Some([1.925, 0.]));
    f.ink.centres = std::rc::Rc::new([("f1".to_owned(), super::middle(fp, &boxes).unwrap())].into());
    set(&mut f, "Reference designators", "yes");
    set(&mut f, "Centre on the footprint", "yes");
    assert!(written(&mut f, &tree)[0].contains(r#"(property "Reference" "R1" (at 1.925 0 90)"#));
}

/// The middle of every footprint of a board, to be laid beside KiCad's.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
fn middles_of_a_board() {
    let env = |name: &str| std::path::PathBuf::from(std::env::var_os(name).unwrap());
    let mut doc = crate::engine::Document::open(&env("KICAD_TEST_BOARD")).unwrap();
    let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
    let scene = doc.scene().unwrap();
    let all = super::middles(&tree, &scene, &doc.layers().unwrap(), &doc);
    let lines: Vec<String> = all.iter().map(|(u, [x, y])| format!("{u} {x} {y}")).collect();
    std::fs::write(env("KICAD_TEST_OUT"), lines.join("\n")).unwrap();
}

/// The nets of every wire and label of a sheet.
#[test]
#[ignore = "requires KICAD_TEST_SHEET and the real Blood library"]
fn nets_of_a_sheet() {
    let sheet = std::path::PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
    let now = std::time::Instant::now();
    let mut doc = crate::engine::Document::open(&sheet).unwrap();
    let nets = doc.item_nets().unwrap();
    println!("note: {} in {:?}", nets.len(), now.elapsed());
    let names: BTreeSet<&str> = nets.iter().map(|n| n.1.as_str()).collect();
    println!("note: {names:?}");
}

/// Everything there is on a real file at once, written, read back and undone to the same bytes.
/// KICAD_TEST_BOARD or a sheet; the changed file is left at KICAD_TEST_OUT for KiCad.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
fn a_whole_file_changes_at_once() {
    let env = |name: &str| std::path::PathBuf::from(std::env::var_os(name).unwrap());
    let path = env("KICAD_TEST_BOARD");
    let board = path.extension().is_some_and(|e| e == "kicad_pcb");
    let mut doc = crate::engine::Document::open(&path).unwrap();
    let before = doc.text().unwrap();
    let now = std::time::Instant::now();
    let (mut f, tree) = form(&before, board);
    println!("note: {} things in {:?}", f.ink.things.len(), now.elapsed());
    let (all, size): (&[&str], _) = if board { (&super::BOARD, "Text height") } else { (&super::SHEET, "Text size") };
    for name in all.iter().filter(|n| f.fields.iter().any(|f| f.name == **n)).copied().collect::<Vec<_>>() {
        set(&mut f, name, "yes");
    }
    set(&mut f, size, "1.111");
    set(&mut f, "Bold", "yes");
    set(&mut f, "Italic", "yes");
    set(&mut f, if board { "Line width" } else { "Line width (0: by class)" }, "0.222");
    let now = std::time::Instant::now();
    f.settle();
    println!("note: {} in {:?}", f.outcome().unwrap(), now.elapsed());
    let now = std::time::Instant::now();
    let items = f.inked(&mut tree.clone(), 0).unwrap();
    doc.rewrite("Edit text and graphics", &items).unwrap();
    println!("note: {} items written in {:?}", items.len(), now.elapsed());
    let after = doc.text().unwrap();
    // The library copies in a schematic keep theirs.
    let count = |t: &str, s: &str| t.matches(s).count();
    println!("note: heights {} before, {} after", count(&before, "(size 1.111"), count(&after, "(size 1.111"));
    std::fs::write(env("KICAD_TEST_OUT"), &after).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before, "undo");
}
