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

#[test]
#[ignore = "requires KICAD_BLOOD_LIB, KB_TEST_SHEET and KB_TEST_REFS"]
fn agent_replay_skips_a_newer_person_step() {
    let path = PathBuf::from(std::env::var_os("KB_TEST_SHEET").unwrap());
    let refs = std::env::var("KB_TEST_REFS").unwrap();
    let (a, b) = refs.split_once(',').unwrap();
    let mut doc = Document::open(&path).unwrap();
    let first = doc.find(a).unwrap();
    let other = doc.find(b).unwrap();
    let movement = |id| Edit::Move {
        ids: vec![id],
        delta: [0., 1.27],
    };
    let before = doc.text().unwrap();
    let agent = "agent-layout";
    doc.apply_actor(agent, &movement(first)).unwrap();
    doc.apply(&movement(first)).unwrap();
    let dependent = doc.history().last();
    doc.apply(&movement(other)).unwrap();
    let independent = doc.history().last();
    let all = doc.text().unwrap();
    assert_ne!(dependent, independent);

    doc.undo_actor(agent).unwrap();
    assert_eq!(doc.history().last(), independent);
    assert_eq!(doc.history().at(true), dependent);
    assert!(doc.dirty());
    doc.undo().unwrap();
    assert_eq!(doc.text().unwrap(), before);
    assert!(!doc.dirty());
    assert_eq!(doc.history().at(true), independent);

    // Redo the older group and its dependency before the newer personal edit.
    doc.redo_actor(agent).unwrap();
    doc.redo().unwrap();
    assert_eq!(doc.history().last(), independent);
    assert_eq!(doc.history().at(true), dependent);
    doc.redo().unwrap();
    assert_eq!(doc.text().unwrap(), all);
    assert_eq!(doc.history().last(), dependent);
    doc.undo_actor(agent).unwrap();
    assert_eq!(doc.history().last(), independent);
    doc.undo().unwrap();
    assert_eq!(doc.text().unwrap(), before);
    assert!(!doc.dirty());
}

#[test]
#[ignore = "requires two sheets with KB_TEST_SHEET, KB_TEST_REFS, KB_TEST_OTHER and KB_TEST_OTHER_REF"]
fn overlapping_agent_edit_cannot_leave_half_a_group_to_redo() {
    use kicad_blood_gpui::engine::steps::{due, together};
    let open = |var| Document::open(&PathBuf::from(std::env::var_os(var).unwrap())).unwrap();
    let mut a = open("KB_TEST_SHEET");
    let mut b = open("KB_TEST_OTHER");
    let refs = std::env::var("KB_TEST_REFS").unwrap();
    let (first, other) = refs.split_once(',').unwrap();
    let movement = |id| Edit::Move {
        ids: vec![id],
        delta: [0., 1.27],
    };
    let left = movement(a.find(first).unwrap());
    let independent = movement(a.find(other).unwrap());
    let right = movement(
        b.find(&std::env::var("KB_TEST_OTHER_REF").unwrap())
            .unwrap(),
    );
    let original = b.text().unwrap();
    together(|| {
        a.apply(&left).unwrap();
        b.apply(&right).unwrap();
    });
    let group = a.history().last();
    assert!(group.is_some());
    assert_eq!(group, b.history().last());
    a.undo().unwrap();
    b.undo().unwrap();
    let redo = |a: &Document, b: &Document| due([a.history(), b.history()].into_iter(), true);
    a.apply_actor("agent-layout", &independent).unwrap();
    assert_eq!(redo(&a, &b), group);
    a.apply_actor("agent-layout", &left).unwrap();
    assert_eq!(a.history().at(true), None);
    assert_eq!(redo(&a, &b), None);
    assert_eq!(b.history().at(true), None);
    assert_eq!(b.text().unwrap(), original);
}
