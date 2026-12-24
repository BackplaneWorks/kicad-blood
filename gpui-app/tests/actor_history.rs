//! Exercise GPUI's real document and actor histories in memory. Never save.
use kicad_blood_gpui::{editors::tools::Edit, engine::Document};
use std::path::PathBuf;

#[test]
#[ignore = "requires KICAD_BLOOD_LIB, KB_TEST_SHEET and KB_TEST_REFS (two distinct movable symbols, e.g. R1,R2)"]
fn actor_history_on_one_sheet() {
    let path = PathBuf::from(std::env::var_os("KB_TEST_SHEET").unwrap());
    let refs = std::env::var("KB_TEST_REFS").unwrap();
    let (a, b) = refs.split_once(',').unwrap();
    let mut doc = Document::open(&path).unwrap();
    let first = doc.find(a).unwrap();
    let other = doc.find(b).unwrap();
    assert_ne!(first, other);
    let movement = |id, delta| Edit::Move {
        ids: vec![id],
        delta,
    };
    let agent = "agent-layout";
    let original = doc.text().unwrap();

    doc.apply(&movement(first, [1.27, 0.])).unwrap();
    let mine = doc.text().unwrap();
    assert_ne!(mine, original);
    doc.undo().unwrap();
    doc.apply_actor(agent, &movement(other, [0., 1.27]))
        .unwrap();
    assert_eq!(doc.steps(), (false, true));
    doc.redo().unwrap();
    doc.undo_actor(agent).unwrap();
    assert_eq!(doc.text().unwrap(), mine);

    // Blood requires the dependent edit to be undone by its actor first.
    // A failed request must not consume the person's history or change the sheet.
    let overlap = movement(first, [0., 2.54]);
    doc.apply_actor(agent, &overlap).unwrap();
    let both = doc.text().unwrap();
    let error = doc.undo().unwrap_err();
    assert!(error.contains(agent), "{error}");
    assert_eq!(doc.text().unwrap(), both);
    assert_eq!(doc.steps(), (true, false));
    doc.undo_actor(agent).unwrap();
    assert_eq!(doc.text().unwrap(), mine);
    doc.undo().unwrap();
    assert_eq!(doc.text().unwrap(), original);

    doc.apply_actor(agent, &overlap).unwrap();
    let theirs = doc.text().unwrap();
    let error = doc.redo().unwrap_err();
    assert!(error.contains(agent), "{error}");
    assert_eq!(doc.steps(), (false, true));
    assert_eq!(doc.text().unwrap(), theirs);
    doc.undo_actor(agent).unwrap();
    assert_eq!(doc.text().unwrap(), original);
    doc.redo().unwrap();
    assert_eq!(doc.text().unwrap(), mine);
}
