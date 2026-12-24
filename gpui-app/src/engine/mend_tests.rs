use super::*;

fn parsed(s: &str) -> Sexpr {
    crate::editors::sexpr::parse(s).unwrap()
}
fn piece(s: &str) -> Piece {
    Piece::new(parsed(s)).unwrap()
}
#[test]
fn corners_near_the_line_go_and_arcs_stay() {
    let r = ring(&parsed("(gr_poly (pts (xy 0 0) (xy 5 0.05) (xy 10 0) (xy 10 10) (xy 5 9) (xy 0 10)))")).unwrap();
    let at = |mm: f64| simplified(&r, mm * 1e6).iter().map(|s| mm_of(s.a)).collect::<Vec<_>>();
    assert_eq!(at(0.01).len(), 6);
    assert_eq!(at(0.1), [[0., 0.], [10., 0.], [10., 10.], [5., 9.], [0., 10.]]);
    assert_eq!(at(1.5), [[0., 0.], [10., 0.], [10., 10.], [0., 10.]]);
    let r = ring(&parsed("(gr_poly (pts (xy 0 0) (xy 2 0.01) (arc (start 5 0) (mid 6 1) (end 5 2)) (xy 0 2)))")).unwrap();
    let s = simplified(&r, 1e5);
    assert_eq!((s.len(), s[1].mid), (4, Some([6e6, 1e6])));
    assert!((0..4).all(|i| s[i].b == s[(i + 1) % 4].a));
}
#[test]
fn ends_that_nearly_meet_are_brought_together() {
    // Two lines square to each other go to their corner; the arc keeps its end.
    let mut all = [
        piece("(gr_line (start 0 0) (end 9.9 0))"),
        piece("(gr_line (start 10 0.1) (end 10 5))"),
        piece("(gr_arc (start 10.05 5.05) (mid 9 7) (end 7 8))"),
        piece("(gr_line (start 40 0) (end 50 0))"),
    ];
    healed(&mut all, 5e5);
    assert_eq!(all[0].ends, [[0., 0.], [10e6, 0.]]);
    assert_eq!(all[1].ends, [[10e6, 0.], [10.05e6, 5.05e6]]);
    assert_eq!(all.iter().map(|p| p.changed).collect::<Vec<_>>(), [true, true, false, false]);
    // In line with each other only a hair is closed.
    for (gap, closed) in [(0.005, true), (0.1, false)] {
        let mut all = [piece("(gr_line (start 0 0) (end 5 0))"), piece(&format!("(gr_line (start {} 0) (end 10 0))", 5. + gap))];
        healed(&mut all, 5e5);
        assert_eq!(all[0].ends[1] == all[1].ends[0], closed);
    }
    // Drawn towards each other and nearly in line they would cross 5 m away.
    let mut all = [piece("(gr_line (start 0 0) (end 5 0))"), piece("(gr_line (start 10 0.10005) (end 5 0.1))")];
    healed(&mut all, 5e5);
    assert!(all.iter().all(|p| !p.changed));
}
#[test]
fn an_outline_goes_around() {
    let Some(Around::Ring(r)) = around(&parsed("(gr_line (start 0 0) (end 10 0))"), 1e6, true) else { panic!() };
    assert_eq!(r.iter().map(|s| s.mid).collect::<Vec<_>>(), [None, Some([11e6, 0.]), None, Some([-1e6, 0.])]);
    let Some(Around::Ring(r)) = around(&parsed("(gr_arc (start 5 0) (mid 0 5) (end -5 0))"), 1e6, true) else { panic!() };
    assert!((0..4).all(|i| r[i].b == r[(i + 1) % 4].a), "{r:?}");
    assert_eq!((r[0].mid, r[1].mid, r[2].mid, r[3].mid), (Some([0., 6e6]), Some([-5e6, -1e6]), Some([0., 4e6]), Some([5e6, -1e6])));
    // Inside it, until nothing is left.
    let inside = |by| around(&parsed("(gr_rect (start 0 0) (end 10 4))"), by, true);
    assert!(matches!(inside(-1e6), Some(Around::Rect([1e6, 1e6], [9e6, 3e6]))));
    assert!(inside(-2e6).is_none());
}
/// KICAD_TEST_BOARD with everything on it mended as KICAD_TEST_HOW, for a comparison with KiCad.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_HOW, KICAD_TEST_OUT and the real Blood library"]
fn mended_like_kicad() {
    let env = |k: &str| std::env::var(k).unwrap();
    let mut doc = crate::engine::Document::open(std::path::Path::new(&env("KICAD_TEST_BOARD"))).unwrap();
    let before = doc.text().unwrap();
    let mut ids: Vec<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let how = match env("KICAD_TEST_HOW").as_str() {
        "simplify" => Mend::Simplify { tolerance: 0.5 },
        "heal" => Mend::Heal { tolerance: 0.5 },
        "outset" => Mend::Outset { by: 1., round: true },
        _ => Mend::Outset { by: 1., round: false },
    };
    // Healing depends on which line comes first; KiCad takes them as they lie in memory.
    if let Ok(k) = std::env::var("KICAD_TEST_ORDER").map(|k| k.parse::<u64>().unwrap()) {
        ids.sort_by_key(|i| i.wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(k as u32).wrapping_mul(2 * k + 1));
    }
    let left = doc.mending(&ids, how).unwrap();
    let made = doc.apply(&crate::editors::tools::Edit::Mend { ids, how }).unwrap();
    eprintln!("result: {} made, {left} left out", made.len());
    std::fs::write(env("KICAD_TEST_OUT"), doc.text().unwrap()).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}
