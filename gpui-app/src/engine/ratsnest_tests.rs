//! Needs the real Blood library and a real board, so it runs on request.
use super::*;
use crate::canvas::class;

fn board() -> Document {
    Document::open(std::path::Path::new(&std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap()
}
fn count(all: &[Unrouted]) -> usize {
    all.iter().map(|u| u.lines.len()).sum()
}

/// Lists the open connections of the board and of copies with ever fewer tracks, for `rats.py` to
/// compare with KiCad.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
fn missing_connections_are_listed() {
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    let mut doc = board();
    let start = std::time::Instant::now();
    let whole = count(&doc.unrouted().unwrap());
    eprintln!("fill: rats: {whole} open at first, {} nets in {:?}", doc.nets().unwrap().len(), start.elapsed());
    for (name, every) in [("rats40", 40), ("rats5", 5), ("rats1", 1)] {
        let ids: Vec<u64> = doc.nets().unwrap().iter().flat_map(|n| doc.net_items(&n.0).unwrap()).collect();
        let mut tracks: Vec<u64> = ids.into_iter().filter(|&id| matches!(doc.kind(id).unwrap().0.as_str(), "track" | "via")).collect();
        tracks.sort_unstable();
        tracks.dedup();
        doc.apply(&Edit::Delete { ids: tracks.into_iter().step_by(every).collect() }).unwrap();
        let start = std::time::Instant::now();
        let open = doc.unrouted().unwrap();
        let took = start.elapsed();
        let start = std::time::Instant::now();
        assert_eq!(doc.unrouted().unwrap(), open);
        eprintln!("fill: rats: {name} {} open in {took:?}, again {:?}", count(&open), start.elapsed());
        doc.save_as(&out.join(format!("{name}.kicad_pcb"))).unwrap();
        let rows: Vec<String> = open.iter().map(|u| format!("{}\t{}", u.lines.len(), u.net)).collect();
        std::fs::write(out.join(format!("{name}.open")), rows.join("\n")).unwrap();
    }
}

/// The first two fields of every footprint are its reference and value, which is how they are told
/// apart, and what is hidden is not picked.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn hidden_things_are_left_alone() {
    let mut doc = board();
    let mut scene = doc.scene().unwrap();
    let ids: Vec<u64> = scene.items().iter().map(|i| i.id).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let mut names = HashMap::new();
    for &id in ids.iter().filter(|&&id| doc.kind(id).unwrap().0 == "footprint").collect::<Vec<_>>() {
        let p = doc.properties(id).unwrap();
        let get = |k: &str| p.iter().find(|p| p.0 == k).map(|p| p.1.clone()).unwrap_or_default();
        names.insert(id, (get("Reference"), get("Value")));
    }
    let (mut refs, mut values) = (0, 0);
    for (item, &c) in scene.items().iter().zip(scene.classes.iter()) {
        let (Shape::Strokes(.., text), Some((reference, value))) = (&item.shape, names.get(&item.id)) else { continue };
        if c & class::REFERENCES != 0 {
            assert_eq!(text, reference, "{:?}", (reference, value));
            refs += 1;
        } else if c & class::VALUES != 0 {
            assert_eq!(text, value, "{:?}", (reference, value));
            values += 1;
        }
    }
    assert!(names.len() > 20 && refs + values > 20, "{refs} references, {values} values");
    // A track that is alone under its middle.
    let track = scene.items().iter().zip(scene.classes.iter()).find_map(|(i, &c)| match i.shape {
        Shape::Line(a, b, _) if c == class::TRACKS => {
            let at = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
            (doc.hit_seen(at, 0., &scene).unwrap() == Some(i.id)).then_some((at, i.id))
        }
        _ => None,
    });
    let (at, id) = track.unwrap();
    scene.veiled = class::TRACKS;
    assert_ne!(doc.hit_seen(at, 0., &scene).unwrap(), Some(id));
    scene.veiled = 0;
    scene.hidden = doc.layers().unwrap().iter().map(|l| l.id).collect();
    assert_ne!(doc.hit_seen(at, 0., &scene).unwrap(), Some(id));
    eprintln!("fill: classes: {} footprints, {refs} references, {values} values", names.len());
}
