//! Several views of one open document.
use super::*;
use crate::editors::tools::Edit;

fn sheet(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kb-views-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.kicad_sch");
    std::fs::write(&file, r#"(kicad_sch (version 20250114) (generator "eeschema") (generator_version "9.0") (uuid "10000000-0000-4000-8000-000000000001") (paper "A4") (lib_symbols)
	(text "one" (exclude_from_sim no) (at 50 50 0) (effects (font (size 1.27 1.27))) (uuid "10000000-0000-4000-8000-000000000002"))
	(text "two" (exclude_from_sim no) (at 80 50 0) (effects (font (size 1.27 1.27))) (uuid "10000000-0000-4000-8000-000000000003"))
	(sheet_instances (path "/" (page "1"))) (embedded_fonts no))
"#).unwrap();
    file
}
fn left(doc: &mut Document) -> Vec<f64> {
    let _turn = doc.turn().unwrap();
    let mut all: Vec<f64> = doc.scene().unwrap().items().iter().filter(|i| i.shape.is_text()).map(|i| i.bounds()[0].round()).collect();
    all.sort_by(f64::total_cmp);
    all.dedup();
    all
}
fn moved(doc: &mut Document, at: XY, by: XY) {
    let id = doc.hit(at, 1.).unwrap().unwrap();
    doc.apply(&Edit::Move { ids: vec![id], delta: by }).unwrap();
}

#[test]
#[ignore = "requires the real Blood library"]
fn what_one_view_changes_all_views_have() {
    let file = sheet("edit");
    let mut a = Document::open(&file).unwrap();
    let mut b = a.beside().unwrap();
    assert!(a.same_as(&b));
    let was = left(&mut a);
    assert_eq!(was, left(&mut b));
    assert!(!a.dirty() && !b.dirty());

    moved(&mut a, [51., 49.5], [0., 10.]);
    assert!(b.behind().unwrap() && b.dirty());
    assert_eq!(left(&mut a), left(&mut b));
    assert_eq!((a.steps(), b.steps()), ((true, false), (true, false)));
    assert_eq!(a.history().last(), b.history().last(), "one step has one number");

    // Undone in the other view, and done again in the first.
    b.undo().unwrap();
    left(&mut a);
    assert_eq!((a.steps(), b.steps()), ((false, true), (false, true)));
    assert!(!a.dirty() && !b.dirty());
    a.redo().unwrap();
    left(&mut b);
    assert_eq!((a.steps(), b.steps()), ((true, false), (true, false)));

    // Saved in one, saved in all.
    b.save().unwrap();
    assert!(!a.dirty() && !b.dirty() && !a.written_elsewhere() && !b.written_elsewhere());
    moved(&mut b, [81., 49.5], [0., 10.]);
    assert!(a.dirty());
    a.save().unwrap();
    assert!(!b.dirty());
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text.matches("60 0)").count(), 2, "{text}");
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
#[ignore = "requires the real Blood library"]
fn a_document_stays_open_until_its_last_view_is_gone() {
    let file = sheet("close");
    let mut a = Document::open(&file).unwrap();
    let mut b = a.beside().unwrap();
    moved(&mut a, [51., 49.5], [0., 10.]);
    a.withdraw();
    drop(a);
    assert!(b.dirty());
    moved(&mut b, [81., 49.5], [0., 10.]);
    let new = file.with_file_name("b.kicad_sch");
    let mut c = b.beside().unwrap();
    b.save_as(&new).unwrap();
    left(&mut c);
    assert_eq!(c.path(), new);
    assert!(!c.dirty());
    c.undo().unwrap();
    c.save().unwrap();
    left(&mut b);
    assert!(!b.dirty());
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

/// A change that was refused, and so taken back at once, is offered for redoing in no view.
#[test]
#[ignore = "requires the real Blood library"]
fn a_refused_change_is_offered_nowhere() {
    let file = sheet("refused");
    let mut a = Document::open(&file).unwrap();
    let mut b = a.beside().unwrap();
    moved(&mut a, [51., 49.5], [0., 10.]);
    a.take_back().unwrap();
    left(&mut b);
    assert_eq!((a.steps(), b.steps()), ((false, false), (false, false)));
    // Several files changed as one stay one step in the other view.
    let other = sheet("refused-2");
    let mut o = Document::open(&other).unwrap();
    steps::together(|| {
        moved(&mut a, [51., 49.5], [0., 10.]);
        moved(&mut o, [51., 49.5], [0., 10.]);
    });
    left(&mut b);
    assert_eq!(b.history().last(), o.history().last());
    for f in [file, other] {
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }
}
