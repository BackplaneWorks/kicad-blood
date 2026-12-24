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

    // The second dependency touches only the second item of the first.
    let bridge = Edit::Move {
        ids: vec![first, other],
        delta: [0., 2.54],
    };
    doc.apply_actor(agent, &bridge).unwrap();
    let last = "agent-routing";
    doc.apply_actor(last, &movement(other, [0., 1.27])).unwrap();
    let all = doc.text().unwrap();
    let seq = doc.revision();
    doc.hold(other, true).unwrap();
    assert!(doc.undo().is_err());
    assert_eq!(doc.revision(), seq);
    assert_eq!(doc.text().unwrap(), all);
    doc.hold(other, false).unwrap();
    doc.undo().unwrap();
    assert_eq!(doc.revision(), seq + 3);
    assert_eq!(doc.steps(), (false, true));
    assert_eq!(doc.text().unwrap(), original);
    assert!(!doc.dirty());
    let changes = doc.changes(seq, 3).unwrap();
    for (i, who) in [last, agent, ""].iter().enumerate() {
        assert_eq!(changes["changes"][i]["actor"], *who);
    }
    for (who, rev) in [(agent, seq - 1), (last, seq)] {
        let notices = doc.notices(Some(who), true).unwrap();
        let notice = notices
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["kind"] == "undo_took_back")
            .unwrap();
        assert_eq!(notice["by"], "person");
        assert_eq!(notice["seq"], rev);
        assert!(notice["because"].is_string() && notice["description"].is_string());
    }
    doc.redo_actor(last).unwrap();
    assert_eq!(doc.text().unwrap(), all);
    assert_eq!(doc.steps(), (true, false));
    doc.undo().unwrap();
    assert_eq!(doc.text().unwrap(), original);
    doc.apply_actor(agent, &movement(first, [0., 2.54]))
        .unwrap();
    assert_eq!(doc.steps(), (false, false));
    let theirs = doc.text().unwrap();
    assert!(doc.redo().is_err());
    assert_eq!(doc.text().unwrap(), theirs);
}
