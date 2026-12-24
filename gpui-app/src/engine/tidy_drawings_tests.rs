use super::*;
use crate::editors::tools::Edit;
use crate::engine::Document;
use std::path::PathBuf;

fn drawings(all: &[&str]) -> Drawings {
    Drawings(all.iter().enumerate().map(|(i, s)| (i as u64, crate::editors::sexpr::parse(s).unwrap())).collect())
}
fn line(a: [f64; 2], b: [f64; 2]) -> String {
    format!(r#"(gr_line (start {} {}) (end {} {}) (stroke (width 0.1) (type solid)) (layer "F.SilkS"))"#, a[0], a[1], b[0], b[1])
}
const ALL: Tidying = Tidying { redundant: true, rectangles: true, outline: None };

#[test]
fn nothings_and_doubles_go() {
    let of = |s: &str, w: &str, layer: &str| format!("({s} (stroke (width {w}) (type solid)) (fill no) (layer {layer:?}))");
    let circle = "gr_circle (center 5 5) (end 6 5)";
    let all = [
        line([0., 0.], [1., 1.]),
        line([0.0004, 0.], [1., 1.0004]),
        // The other way round it is not a double in KiCad either.
        line([1., 1.], [0., 0.]),
        line([3., 3.], [3.0004, 3.]),
        of(circle, "0.1", "F.SilkS"),
        of(circle, "0.2", "F.SilkS"),
        of(circle, "0.1", "B.SilkS"),
        of(circle, "0.1", "F.SilkS"),
        of(circle, "0.1", "F.SilkS").replace("fill no", "fill yes"),
        of("gr_circle (center 7 7) (end 7 7)", "0.1", "F.SilkS"),
        of("gr_curve (pts (xy 0 0) (xy 5 0) (xy 0 5) (xy 0 0))", "0.1", "F.SilkS"),
    ];
    let found = drawings(&all.each_ref().map(String::as_str)).clean(ALL);
    assert_eq!((found.nothing, found.twice), (vec![3, 9], vec![1, 7]));
}
#[test]
fn four_lines_are_a_rectangle() {
    let ([a, b], [c, d]) = ([[1., 1.], [5., 1.]], [[5., 4.], [1., 4.]]);
    // Drawn round and round, as a person does it.
    let all = [line(a, b), line(b, c), line(c, d), line(d, a), line(a, [1., 9.])];
    let found = drawings(&all.each_ref().map(String::as_str)).clean(ALL);
    let [(four, n)] = &found.rectangles[..] else { panic!("{found:?}") };
    assert_eq!((four, n.xy("start"), n.xy("end")), (&[3, 0, 1, 2], Some(a), Some(c)));
    assert_eq!(n.items().iter().map(|c| c.key().to_owned()).collect::<Vec<_>>()[1..6], ["start", "end", "stroke", "fill", "layer"]);
    let open = drawings(&all.each_ref().map(String::as_str)[1..]).clean(ALL);
    assert_eq!(open, Tidied::default());
}
#[test]
fn a_mended_outline_becomes_a_rectangle() {
    let edge = |a, b| line(a, b).replace("F.SilkS", "Edge.Cuts");
    let all = [edge([0., 0.], [9.9, 0.]), edge([10., 0.], [10., 8.]), edge([10., 8.], [0., 8.]), edge([0., 8.], [0., 0.1])];
    let all = drawings(&all.each_ref().map(String::as_str));
    assert_eq!(all.clean(ALL), Tidied::default());
    let found = all.clean(Tidying { outline: Some(0.5), ..ALL });
    assert!(found.moved.is_empty());
    assert_eq!((found.rectangles[0].1.xy("start"), found.rectangles[0].1.xy("end")), (Some([0., 0.]), Some([10., 8.])));
}

/// On KICAD_TEST_BOARD: everything cleaned up in one step, then undone. KICAD_TEST_OUT gets the board.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn drawings_of_a_real_board() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let outline = std::env::var("KICAD_TEST_GAP").ok().map(|g| g.parse().unwrap());
    let how = Tidying { outline, ..ALL };
    let began = std::time::Instant::now();
    let all = doc.drawings().unwrap();
    let found = all.clean(how);
    let ms = began.elapsed().as_secs_f64() * 1e3;
    println!("result: {} drawings, {} nothing, {} twice, {} rectangles, {} moved, {ms:.0} ms", all.0.len(), found.nothing.len(), found.twice.len(), found.rectangles.len(), found.moved.len());
    let ids = found.touched();
    if ids.is_empty() {
        assert!(doc.apply(&Edit::TidyDrawings { ids, how }).is_err());
        return;
    }
    doc.apply(&Edit::TidyDrawings { ids, how }).unwrap();
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        std::fs::write(out, doc.text().unwrap()).unwrap();
    }
    let again = doc.drawings().unwrap().clean(Tidying { outline: None, ..ALL });
    assert_eq!((again.nothing.len(), again.twice.len(), again.rectangles.len()), (0, 0, 0));
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}
