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

/// A via is picked before the tracks that end on it, which stay behind it for a caller that wants
/// no vias, and a click beside the via still gets the track.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn vias_are_picked_before_their_tracks() {
    let mut doc = board();
    let scene = doc.scene().unwrap();
    let ids: std::collections::BTreeSet<u64> = scene.items().iter().map(|i| i.id).collect();
    let (mut vias, mut covered, mut tracks) = (0, 0, 0);
    for id in ids {
        if doc.kind(id).unwrap().0 != "via" {
            continue;
        }
        let of = doc.properties(id).unwrap();
        let get = |k: &str| of.iter().find(|p| p.0 == k).and_then(|p| p.1.parse::<f64>().ok()).unwrap();
        let (at, size) = ([get("X"), get("Y")], get("Size"));
        let found = doc.hits_seen(at, 0.1, &scene).unwrap();
        let kinds: Vec<String> = found.iter().map(|&i| doc.kind(i).unwrap().0).collect();
        let (via, track) = (found.iter().position(|&i| i == id).unwrap(), kinds.iter().position(|k| k == "track"));
        assert_eq!(doc.hit_seen(at, 0.1, &scene).unwrap(), found.first().copied());
        vias += 1;
        let Some(track) = track else { continue };
        assert!(via < track, "{at:?} {kinds:?}");
        covered += 1;
        // Beside the via, along the track, though the via is within reach.
        let line = scene.items().iter().filter(|i| i.id == found[track]).find_map(|i| match i.shape {
            Shape::Line(a, b, _) => Some((a, b)),
            _ => None,
        });
        let Some((a, b)) = line else { continue };
        let far = if (a[0] - at[0]).hypot(a[1] - at[1]) < 1e-3 { b } else if (b[0] - at[0]).hypot(b[1] - at[1]) < 1e-3 { a } else { continue };
        let length = (far[0] - at[0]).hypot(far[1] - at[1]);
        let off = size / 2. + 0.05;
        if length > off + 0.5 {
            let near = [0, 1].map(|i| at[i] + (far[i] - at[i]) * off / length);
            let kinds: Vec<String> = doc.hits_seen(near, 0.1, &scene).unwrap().iter().map(|&i| doc.kind(i).unwrap().0).collect();
            assert_ne!(kinds.first().map(String::as_str), Some("via"), "{near:?} {kinds:?}");
            tracks += 1;
        }
    }
    assert!(covered > 0 && tracks > 0);
    eprintln!("fill: picks: {vias} vias, {covered} with tracks on them, {tracks} tracks picked beside theirs");
}

/// What is drawn over a point is told as the engine tells it, without its look at the pours.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn tracks_and_vias_cover_what_the_engine_says() {
    let mut doc = super::super::open_doc(Path::new(&std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    doc.refresh().unwrap();
    let scene = doc.scene.clone().unwrap();
    let copper: Vec<usize> = (0..doc.items.len()).filter(|&i| matches!(doc.items[i].kind, KB_ITEM_TRACK | KB_ITEM_VIA)).collect();
    let (mut over, mut beside, mut slowest) = (0, 0, std::time::Duration::ZERO);
    for (n, &i) in copper.iter().step_by((copper.len() / 300).max(1)).enumerate() {
        let t = doc.items[i];
        let (turn, off) = (n as f64 * 2.4, [0.05, 0.1, 0.2, 0.4][n % 4]);
        let drawn = scene.items().iter().zip(&doc.owners).find(|(_, o)| **o == i as u32).map(|(s, _)| &s.shape);
        let at = match drawn {
            // On its very edge, a nanometre in and out of it, and between two of them.
            Some(Shape::Circle(c, r, w)) if n % 2 == 1 => [c[0] + r + w / 2. + [0., -1e-6, 1e-6, 4e-7][n / 2 % 4], c[1]],
            Some(Shape::Line(a, b, w)) if n % 2 == 1 && a[1] == b[1] => [(a[0] + b[0]) / 2., a[1] + w / 2. + [0., -1e-6, 1e-6, 4e-7][n / 2 % 4]],
            _ => [mm(t.at_x) + off * turn.cos(), mm(t.at_y) + off * turn.sin()].map(|v| (v * 1e6).round() / 1e6),
        };
        let began = std::time::Instant::now();
        let near = doc.hits(at, 0.5).unwrap();
        slowest = slowest.max(began.elapsed());
        let under = doc.hits(at, 0.).unwrap();
        let near: Vec<u32> = near.into_iter().filter(|k| copper.binary_search(&(*k as usize)).is_ok()).collect();
        let covering = doc.covering(&near, at, &scene).unwrap();
        for k in near {
            let ours = covering.contains(&k);
            assert_eq!(ours, under.contains(&k), "{at:?} {:?}", doc.items[k as usize]);
            if ours { over += 1 } else { beside += 1 }
        }
    }
    assert!(over > 20 && beside > 20);
    eprintln!("fill: {over} over the point, {beside} beside it, slowest hit test {slowest:?}");
}
