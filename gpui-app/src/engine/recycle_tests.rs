//! A scene made from the one before it is the scene drawn as a whole.
use super::*;

/// Two parts, one of them with a variable, tracks on three layers, a pour, a dimension and a group.
const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
	(general (thickness 1.6)) (paper "A4") (title_block (title "One"))
	(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user))
	(setup (pad_to_mask_clearance 0))
	(footprint "R" (layer "F.Cu") (uuid "20000000-0000-4000-8000-000000000001") (at 10 10) (property "Reference" "R1" (at 0 -2) (layer "F.SilkS") (uuid "20000000-0000-4000-8000-000000000002") (effects (font (size 1 1) (thickness 0.15)))) (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu") (net "A")) (pad "2" thru_hole circle (at 1 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net "B")))
	(footprint "C" (layer "B.Cu") (uuid "20000000-0000-4000-8000-000000000003") (at 20 10 90) (property "Reference" "C1" (at 0 -2 90) (layer "B.SilkS") (uuid "20000000-0000-4000-8000-000000000004") (effects (font (size 1 1) (thickness 0.15)) (justify mirror))) (fp_text user "${REFERENCE}" (at 0 2 90) (layer "B.SilkS") (uuid "20000000-0000-4000-8000-000000000005") (effects (font (size 1 1) (thickness 0.15)))) (pad "1" smd rect (at -1 0 90) (size 1 1) (layers "B.Cu") (net "A")))
	(gr_rect (start 0 0) (end 40 30) (stroke (width 0.1) (type default)) (fill no) (layer "Edge.Cuts") (uuid "20000000-0000-4000-8000-000000000006"))
	(gr_text "${TITLE}" (at 5 25) (layer "F.SilkS") (uuid "20000000-0000-4000-8000-000000000007") (effects (font (size 1 1) (thickness 0.15))))
	(segment (start 9 10) (end 5 10) (width 0.2) (layer "F.Cu") (net "A") (uuid "20000000-0000-4000-8000-000000000008"))
	(segment (start 5 10) (end 5 15) (width 0.2) (layer "In1.Cu") (net "A") (uuid "20000000-0000-4000-8000-000000000009"))
	(segment (start 5 15) (end 20 11) (width 0.2) (layer "B.Cu") (net "A") (uuid "20000000-0000-4000-8000-000000000010"))
	(via (at 5 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "A") (uuid "20000000-0000-4000-8000-000000000011"))
	(zone (net "B") (layer "B.Cu") (uuid "20000000-0000-4000-8000-000000000012") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes (thermal_gap 0.2) (thermal_bridge_width 0.3)) (polygon (pts (xy 25 5) (xy 35 5) (xy 35 25) (xy 25 25))) (filled_polygon (layer "B.Cu") (pts (xy 25 5) (xy 35 5) (xy 35 25) (xy 25 25))))
	(gr_line (start 1 1) (end 9 1) (stroke (width 0.1) (type dash)) (layer "F.SilkS") (uuid "20000000-0000-4000-8000-000000000013"))
	(group "both" (uuid "20000000-0000-4000-8000-000000000014") (members "20000000-0000-4000-8000-000000000008" "20000000-0000-4000-8000-000000000011"))
)"#;

fn same(doc: &mut Doc, what: &str) {
    let (scene, owners, ids, index) = (doc.scene.clone().unwrap(), doc.owners.clone(), doc.ids.clone(), doc.index.clone());
    let pieces = doc.pieces.of.clone();
    // Nothing new to tell, so this one is drawn as a whole.
    doc.refresh().unwrap();
    let whole = doc.scene.as_ref().unwrap();
    assert!(ids == doc.ids && index == doc.index, "{what}: numbers");
    assert!(owners == doc.owners, "{what}: owners");
    assert!(scene.items() == whole.items(), "{what}: shapes");
    assert!(scene.boxes() == whole.boxes() && scene.bounds() == whole.bounds(), "{what}: bounds");
    assert!(scene.nets == whole.nets && scene.classes == whole.classes, "{what}: nets and classes");
    assert!(pieces == doc.pieces.of && scene.pieces == whole.pieces, "{what}: pieces");
    assert!(scene.tethers == whole.tethers, "{what}: tethers");
}

#[test]
#[ignore = "requires the real Blood library; KICAD_TEST_OUT is a folder, KICAD_TEST_BOARDS may name more boards"]
fn a_scene_goes_on_from_the_last() {
    let folder = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    let small = folder.join("small.kicad_pcb");
    fs::write(&small, BOARD).unwrap();
    let more = std::env::var_os("KICAD_TEST_BOARDS").map(|v| std::env::split_paths(&v).collect::<Vec<_>>()).unwrap_or_default();
    for path in [small].into_iter().chain(more) {
        let mut doc = open_doc(&path).unwrap();
        let mut seed = 7u64;
        let mut dice = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let (mut took, mut done, mut carried) = (vec![], 0, 0);
        for step in 0..40 {
            let live: Vec<u64> = doc.items.iter().zip(&doc.ids).filter(|(t, _)| t.parent == KB_NONE && (t.uuid_hi, t.uuid_lo) != (0, 0)).map(|(_, id)| *id).chain(doc.pieces.of.iter().copied().filter(|p| *p != 0)).collect();
            let ids: Vec<u64> = (0..=dice(3)).map(|_| live[dice(live.len())]).collect::<BTreeSet<_>>().into_iter().collect();
            let center = [10., 10.];
            let edit = match dice(9) {
                0..=2 => Some(Edit::Move { ids, delta: [1.27, dice(5) as f64] }),
                3 => Some(Edit::Rotate { ids, center, degrees: 90. }),
                4 => Some(Edit::Flip { ids, center, mirror: Default::default() }),
                5 => Some(Edit::Delete { ids }),
                6 => Some(Edit::Duplicate { ids, delta: [2., 2.], numbers: None }),
                _ => None,
            };
            let rev = doc.rev;
            let what = format!("{} step {step} {}", path.display(), edit.as_ref().map_or("undo or redo".into(), |e| format!("{e:?}").chars().take(60).collect::<String>()));
            CARRIED.set(false);
            PATCHED.set(0);
            let start = std::time::Instant::now();
            let good = match &edit {
                Some(e) => doc.apply("", e).is_ok(),
                None if dice(3) == 0 => doc.redo("").is_ok(),
                None => doc.undo("").is_ok(),
            };
            if good && doc.rev != rev {
                took.push(start.elapsed());
                done += 1;
                carried += usize::from(CARRIED.get() || PATCHED.take() > 0);
            }
            same(&mut doc, &what);
        }
        took.sort();
        eprintln!("{}: {done} edits, {carried} went on from the last scene, median {:?}, slowest {:?}", path.display(), took[took.len() / 2], took.last().unwrap());
        // One track at a time, as KiCad was measured.
        let tracks: Vec<u64> = doc.items.iter().zip(&doc.ids).filter(|(t, _)| t.kind == KB_ITEM_TRACK && t.uuid_hi | t.uuid_lo != 0).map(|(_, id)| *id).collect();
        PATCHED.set(0);
        // An editor holds the last scene until it has taken the next.
        let mut shown = doc.scene().unwrap();
        let mut taken = vec![];
        let mut took: Vec<_> = tracks.iter().step_by(tracks.len() / 20 + 1).map(|&id| {
            let start = std::time::Instant::now();
            doc.apply("", &Edit::Move { ids: vec![id], delta: [0.1, 0.] }).unwrap();
            let edit = start.elapsed();
            shown.refresh_from(doc.scene().unwrap());
            taken.push(start.elapsed() - edit);
            edit
        }).collect();
        eprintln!("{}: {} items, {} shapes, {} roots with variables, {} without a name", path.display(), doc.items.len(), shown.items().len(), doc.keep.as_ref().map_or(0, |k| k.spelled.len()), doc.items.iter().filter(|t| t.parent == KB_NONE && t.uuid_hi | t.uuid_lo == 0).count());
        eprintln!("{}: {} of {} changed in place", path.display(), PATCHED.get(), taken.len());
        assert!(shown.items() == doc.scene().unwrap().items() && shown.boxes() == doc.scene().unwrap().boxes(), "{}: shown", path.display());
        taken.sort();
        eprintln!("{}: taking the scene over, median {:?}, slowest {:?}", path.display(), taken[taken.len() / 2], taken.last().unwrap());
        same(&mut doc, "track moves");
        took.sort();
        eprintln!("{}: track moves, median {:?}, slowest {:?}", path.display(), took[took.len() / 2], took.last().unwrap());
        // Older engines move new items about in the file, and charts want the whole board.
        assert!(carried * 2 > done || !path.starts_with(&folder));
    }
}

#[test]
fn polygon_shares_vertices_on_clone() {
    let poly = Shape::Polygon([[0., 0.], [1., 0.], [1., 1.]].into(), 0.);
    let copy = poly.clone();
    match (&poly, &copy) {
        (Shape::Polygon(a, _), Shape::Polygon(b, _)) => assert!(std::sync::Arc::ptr_eq(a, b)),
        _ => unreachable!(),
    }
}
