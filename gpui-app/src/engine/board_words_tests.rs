use super::*;
use crate::editors::sexpr::parse;
use core::prelude::v1::test;

const NEW: i64 = PLAIN_PEN as i64;
fn text(font: &str, rest: &str) -> Sexpr {
    parse(&format!(r#"(gr_text "locked" (at 1 2 0) (layer "F.SilkS") (uuid "u") (effects (font (size 2 1){font}){rest}))"#)).unwrap()
}
fn of(n: &Sexpr, version: i64, key: &str) -> String {
    properties(n, version).into_iter().find(|p| p.0 == key).unwrap_or_else(|| panic!("no {key}")).1
}
fn after(mut n: Sexpr, version: i64, changes: &[(&str, &str)]) -> String {
    for (k, v) in changes {
        assert!(set(&mut n, k, v, version).unwrap(), "{k}");
    }
    n.get("effects").unwrap().compact()
}

/// The numbers follow `EDA_TEXT::GetEffectiveTextPenWidth`, `SetAutoThickness` and `MigrateLegacyBoldStrokeWidth`.
#[test]
fn letters_are_as_kicad_reads_and_writes_them() {
    let plain = text("", "");
    let all: Vec<String> = ["Font", "Text width", "Text height", "Auto thickness", "Thickness", "Bold", "Aligned across", "Aligned along", "Knockout"].map(|k| of(&plain, NEW, k)).to_vec();
    assert_eq!(all, ["KiCad Font", "1", "2", "yes", "0.125", "no", "centre", "centre", "no"]);
    assert!(properties(&plain, NEW).iter().all(|p| !matches!(&*p.0, "Visible" | "Keep upright")));
    assert_eq!(of(&text(" (bold yes)", ""), NEW, "Thickness"), "0.2");
    // Old files keep the wide pen of bold letters, new ones that of plain letters.
    let bold = text(" (thickness 0.32) (bold yes)", "");
    assert_eq!([of(&bold, NEW, "Thickness"), of(&bold, 20241229, "Thickness")], ["0.32", "0.2"]);
    assert_eq!(after(bold.clone(), 20241229, &[("Thickness", "0.1")]), "(effects (font (size 2 1) (thickness 0.16) (bold yes)))");
    assert_eq!(after(bold.clone(), 20241229, &[("Bold", "no")]), "(effects (font (size 2 1) (thickness 0.2)))");
    assert_eq!(after(bold.clone(), NEW, &[("Bold", "no")]), "(effects (font (size 2 1) (thickness 0.32)))");
    assert_eq!(after(bold, NEW, &[("Auto thickness", "yes"), ("Italic", "yes")]), "(effects (font (size 2 1) (bold yes) (italic yes)))");
    assert_eq!(after(plain.clone(), NEW, &[("Auto thickness", "no")]), "(effects (font (size 2 1) (thickness 0.125)))");
    // Each by itself.
    assert_eq!(after(plain.clone(), NEW, &[("Text width", "3"), ("Font", "Noto Sans")]), r#"(effects (font (face "Noto Sans") (size 2 3)))"#);
    assert_eq!(after(plain.clone(), NEW, &[("Aligned along", "top"), ("Mirrored", "yes"), ("Aligned across", "right")]), "(effects (font (size 2 1)) (justify right top mirror))");
    assert_eq!(after(text("", " (justify left bottom mirror)"), NEW, &[("Aligned across", "center"), ("Mirrored", "no")]), "(effects (font (size 2 1)) (justify bottom))");
    for (k, v) in [("Text width", "0"), ("Text height", "251"), ("Thickness", "-1"), ("Aligned across", "top"), ("Bold", "maybe"), ("Font", " ")] {
        let mut n = plain.clone();
        assert!(set(&mut n, k, v, NEW).is_err() && n == plain, "{k} {v}");
    }
}

#[test]
fn a_block_is_cut_out_and_only_texts_of_parts_hide_or_stay_upright() {
    let mut n = text("", "");
    set(&mut n, "Knockout", "yes", NEW).unwrap();
    assert_eq!(n.get("layer").unwrap().compact(), r#"(layer "F.SilkS" knockout)"#);
    set(&mut n, "Knockout", "no", NEW).unwrap();
    assert!(n == text("", ""));
    assert!(!set(&mut n, "Visible", "no", NEW).unwrap() && !set(&mut n, "Keep upright", "no", NEW).unwrap());
    // The old way of saying that it turns on its head, inside the place.
    let mut n = parse(r#"(gr_text "unlocked" (at 1 2 120 unlocked) (layer "F.Fab") (effects (font (size 1 1)) hide))"#).unwrap();
    own(&mut n, "property");
    assert_eq!([of(&n, 20200101, "Keep upright"), of(&n, 20200101, "Visible")], ["no", "no"]);
    set(&mut n, "Keep upright", "yes", 20200101).unwrap();
    set(&mut n, "Visible", "yes", 20200101).unwrap();
    disown(&mut n);
    assert_eq!(n.compact(), r#"(gr_text "unlocked" (at 1 2 120) (layer "F.Fab") (effects (font (size 1 1))))"#);
    own(&mut n, "fp_text");
    assert!(properties(&n, NEW).iter().all(|p| p.0 != "Visible"));
    set(&mut n, "Keep upright", "no", NEW).unwrap();
    disown(&mut n);
    assert_eq!(n.compact(), r#"(gr_text "unlocked" (at 1 2 120) (unlocked yes) (layer "F.Fab") (effects (font (size 1 1))))"#);
}
