use super::*;
use core::prelude::v1::test;

const M: f64 = 1e6;

#[test]
fn a_fillet_touches_both_lines() {
    // A right angle: the arc starts and ends its radius from the corner.
    let c = cut([0., 0.], [10. * M, 0.], [0., 10. * M], Corner::Fillet { radius: 2. }).unwrap();
    assert_eq!(c.ends, [[2. * M, 0.], [0., 2. * M]]);
    let mid = c.piece.1.unwrap();
    let from = 2. * M * (1. - 0.5f64.sqrt());
    assert!((mid[0] - from).abs() <= 1. && (mid[1] - from).abs() <= 1., "{mid:?}");
    // Narrow corners reach further, and too far.
    assert!(cut([0., 0.], [3. * M, 0.], [3. * M, M], Corner::Fillet { radius: 1. }).is_none());
}
#[test]
fn a_chamfer_goes_as_far_along_each() {
    let how = Corner::Chamfer { setback: 1. };
    let c = cut([0., 0.], [10. * M, 0.], [6. * M, 8. * M], how).unwrap();
    assert_eq!(c.ends, [[M, 0.], [0.6 * M, 0.8 * M]]);
    // All of a line of that length goes.
    assert_eq!(cut([0., 0.], [M, 0.], [0., 5. * M], how).unwrap().ends[0], [M, 0.]);
    assert!(cut([0., 0.], [0.9 * M, 0.], [0., 5. * M], how).is_none());
}
#[test]
fn a_dogbone_goes_through_the_corner() {
    let how = Corner::Dogbone { radius: 1. };
    let c = cut([0., 0.], [10. * M, 0.], [0., 10. * M], how).unwrap();
    let root = (2f64.sqrt() * M).round();
    assert_eq!((c.piece.1, c.slots.len()), (Some([0., 0.]), 0));
    assert!((c.ends[0][0] - root).abs() <= 2. && c.ends[0][1].abs() <= 1.);
    // Narrower than a right angle it opens only half round and goes on straight.
    let c = cut([0., 0.], [10. * M, 0.], [10. * M, 6. * M], how).unwrap();
    assert_eq!(c.slots.len(), 2);
    let open = len(sub(c.piece.0, c.piece.2));
    assert!((open - 2. * M).abs() < 4.);
    assert!(c.slots.iter().zip(c.ends).all(|(s, e)| s[1] == e) && c.ends[0][1] == 0.);
}
#[test]
fn lines_are_drawn_on_until_they_meet() {
    let (a, b) = ([[0., 0.], [4., 0.]], [[9., 3.], [9., 7.]]);
    assert_eq!(extended(a, b), Some([[[0., 0.], [9., 0.]], [[9., 7.], [9., 0.]]]));
    // One that reaches the other already stays.
    assert_eq!(extended([[0., 0.], [20., 0.]], b), Some([[[0., 0.], [20., 0.]], [[9., 7.], [9., 0.]]]));
    assert_eq!(extended(a, [[0., 5.], [4., 5.]]), None);
    assert_eq!(extended([[0., 0.], [20., 0.]], [[9., -3.], [9., 7.]]), None);
}
#[test]
fn a_hole_is_cut_into_the_outline() {
    let ring = |v: [[f64; 2]; 4]| v.map(|p| super::super::zone_shapes::point(p).unwrap()).to_vec();
    let v = joined(vec![ring([[0., 0.], [9., 0.], [9., 9.], [0., 9.]]), ring([[2., 2.], [2., 4.], [4., 4.], [4., 2.]])]);
    let area = |v: &[XY]| (0..v.len()).map(|i| cross(v[i], v[(i + 1) % v.len()])).sum::<f64>().abs() / 2e12;
    assert_eq!((v.len(), area(&v)), (11, 81. - 4.));
}

/// On KICAD_TEST_BOARD: what KICAD_TEST_HOW says, to all there is. The board in KICAD_TEST_OUT is
/// to be compared with what KiCad makes of the same one. Undo gives the same bytes.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_HOW, KICAD_TEST_OUT and the real Blood library"]
fn corners_like_kicads() {
    let env = |k: &str| std::env::var(k).unwrap();
    let mut doc = crate::engine::Document::open(std::path::Path::new(&env("KICAD_TEST_BOARD"))).unwrap();
    let before = doc.text().unwrap();
    let ids: Vec<u64> = doc.lines().unwrap().iter().filter(|l| !l.class.via()).map(|l| l.id).collect();
    let corner = |doc: &mut crate::engine::Document, how| {
        eprintln!("result: {:?}", doc.corners(&ids, how));
        Edit::CutCorners { ids: ids.clone(), how }
    };
    let edit = match env("KICAD_TEST_HOW").as_str() {
        "fillet" | "tracks" => corner(&mut doc, Corner::Fillet { radius: 1. }),
        "chamfer" => corner(&mut doc, Corner::Chamfer { setback: 1. }),
        "dogbone" => corner(&mut doc, Corner::Dogbone { radius: 1. }),
        "extend" => corner(&mut doc, Corner::Extend),
        "merge" => Edit::PutTogether { ids, how: Together::Merge },
        _ => Edit::PutTogether { ids, how: Together::Intersect },
    };
    doc.apply(&edit).unwrap();
    std::fs::write(env("KICAD_TEST_OUT"), doc.text().unwrap()).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}

/// On KICAD_TEST_BOARD: every track and curved track breaks in two that lie where it lay.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn tracks_break_where_they_lie() {
    let mut doc = crate::engine::Document::open(std::path::Path::new(&std::env::var("KICAD_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let all = |text: &str| -> Vec<(f64, Option<(XY, f64)>, [XY; 2])> {
        let board = crate::editors::sexpr::parse(text).unwrap();
        let of = |n: &Sexpr| {
            let p = |k: &str| n.xy(k).unwrap();
            let (a, b) = (p("start"), p("end"));
            if n.key() == "segment" {
                return (len(sub(a, b)), None, [a, b]);
            }
            let c = center([a, p("mid"), b]).unwrap();
            let r = len(sub(a, c));
            let (x, y) = (sub(a, c), sub(p("mid"), c));
            // Twice as far as to the middle.
            (4. * r * (len(sub(x, y)) / (2. * r)).asin(), Some((c, r)), [a, b])
        };
        board.items().iter().filter(|n| matches!(n.key(), "segment" | "arc")).map(of).collect()
    };
    let ids: Vec<u64> = doc.lines().unwrap().iter().filter(|l| l.class == crate::engine::Class::Track).map(|l| l.id).collect();
    let was = all(&before);
    let (whole, mut arcs) = (was.iter().map(|t| t.0).sum::<f64>(), 0);
    let mut done = 0;
    for (k, &id) in ids.iter().enumerate().take(150) {
        // The file mixes straight and curved tracks: this one is what is gone without it.
        doc.apply(&Edit::Delete { ids: vec![id] }).unwrap();
        let mut rest = all(&doc.text().unwrap());
        doc.undo().unwrap();
        let mut gone = was.clone();
        gone.retain(|t| rest.iter().position(|r| r == t).map(|i| rest.swap_remove(i)).is_none());
        assert_eq!(gone.len(), 1);
        let t = &gone[0];
        let [a, b] = t.2;
        let part = [0.5, 0.35, 0.6][k % 3];
        let spot = [a[0] + (b[0] - a[0]) * part, a[1] + (b[1] - a[1]) * part];
        let grid = (k % 2 == 0).then(|| spot.map(|v| (v / 0.1).round() * 0.1));
        match doc.apply(&Edit::BreakTrack { id, at: spot, grid }) {
            Ok(made) => assert!(made.len() == 2 && made.contains(&id)),
            Err(e) => {
                assert!(e.contains("away from its ends"), "{e}");
                continue;
            }
        }
        done += 1;
        let now = all(&doc.text().unwrap());
        assert_eq!(now.len(), was.len() + 1);
        assert!((now.iter().map(|t| t.0).sum::<f64>() - whole).abs() < 2e-5, "{id} {grid:?}");
        for t in now.iter().filter(|t| !was.contains(t)) {
            if let Some((c, r)) = t.1 {
                arcs += 1;
                assert!(was.iter().filter_map(|w| w.1).any(|(d, s)| len(sub(c, d)) < 1e-3 && (r - s).abs() < 1e-3), "{t:?}");
            }
        }
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == before);
    eprintln!("result: {done} of {} broken, {arcs} curved pieces", ids.len().min(150));
}
