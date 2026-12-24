//! Check the final serialized glyphs across the native and GPUI edit paths.
//! The source board stays on disk untouched.
use kicad_blood_gpui::{
    editors::{sexpr::parse, tools::Edit},
    engine::Document,
};
use std::path::PathBuf;

fn badge(text: &str) -> (String, f64, Vec<[f64; 2]>) {
    let tree = parse(text).unwrap();
    for part in tree.all("footprint") {
        let Some(label) = part.all("fp_text").find(|n| n.arg(1) == "ES0000??") else {
            continue;
        };
        let cache = label.get("render_cache").expect("missing badge outline");
        let points = cache
            .all("polygon")
            .flat_map(|polygon| polygon.get("pts").unwrap().all("xy"))
            .map(|xy| [xy.num(0).unwrap(), xy.num(1).unwrap()])
            .collect();
        return (
            part.get("uuid").unwrap().arg(0),
            cache.num(1).unwrap(),
            points,
        );
    }
    panic!("expected the Tiny Tapeout OSHW badge");
}

#[test]
#[ignore = "requires KICAD_BLOOD_LIB and KB_TEST_BOARD pointing to tinytapeout-demo.kicad_pcb"]
fn outline_tracks_footprint_in_board_space() {
    let path = PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let original = doc.text().unwrap();
    let (uuid, angle, pts) = badge(&original);
    assert!(!pts.is_empty());
    let id = doc.find(&uuid).unwrap();
    let center = [140., 110.];
    let edits = [
        Edit::Move {
            ids: vec![id],
            delta: [3., 0.],
        },
        Edit::Rotate {
            ids: vec![id],
            center,
            degrees: 45.,
        },
        Edit::Flip {
            ids: vec![id],
            center,
            mirror: Default::default(),
        },
    ];
    for edit in edits {
        doc.apply(&edit).unwrap();
        let (after, rotation, vertices) = badge(&doc.text().unwrap());
        assert_eq!(uuid, after);
        assert_eq!(pts.len(), vertices.len());
        let expected_angle = match edit {
            Edit::Rotate { degrees, .. } => angle + degrees,
            Edit::Flip { .. } => -angle,
            _ => angle,
        };
        assert!((rotation - expected_angle).to_radians().sin().abs() < 1e-8);
        assert!((rotation - expected_angle).to_radians().cos() > 0.);
        for (&[x, y], [u, v]) in pts.iter().zip(vertices) {
            let [a, b] = match edit {
                Edit::Move { .. } => [x + 3., y],
                Edit::Rotate { .. } => {
                    let k = std::f64::consts::FRAC_1_SQRT_2;
                    [
                        140. + (x - 140. + y - 110.) * k,
                        110. + (y - 110. - x + 140.) * k,
                    ]
                }
                Edit::Flip { .. } => [280. - x, y],
                _ => unreachable!(),
            };
            assert!(
                (a - u).hypot(b - v) < 1e-6,
                "{edit:?}: expected ({a}, {b}), got ({u}, {v})"
            );
        }
        doc.undo().unwrap();
        assert!(
            doc.text().unwrap() == original,
            "{edit:?}: undo changed the board"
        );
        eprintln!("{edit:?}: {} vertices and byte-exact undo", pts.len());
    }
}
