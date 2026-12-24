use super::*;
use crate::engine::Document;

fn node(id: u64, kind: Kind, net: u32, at: [XY; 2], w: f64, on: &[i32]) -> Node {
    let shape = if kind == Kind::Track { Shape::Line(at[0], at[1], w) } else { Shape::Circle(at[0], w * 0.5, 0.) };
    let solids = on.iter().map(|l| (*l, Solid::of(&shape).unwrap())).collect();
    let layers = if on.len() > 1 { "F.Cu B.Cu" } else { "F.Cu" }.to_owned();
    Node { id, kind, net, locked: false, free: false, ends: at.map(nm_of), width: (w * 1e6) as i64, layers, first: on[0], solids, pours: vec![], outline: vec![] }
}
fn track(id: u64, net: u32, a: XY, b: XY) -> Node {
    node(id, Kind::Track, net, [a, b], 0.2, &[0])
}
fn pad(id: u64, net: u32, at: XY) -> Node {
    node(id, Kind::Pad, net, [at; 2], 1., &[0])
}
fn via(id: u64, net: u32, at: XY) -> Node {
    node(id, Kind::Via, net, [at; 2], 0.6, &[0, 2])
}
fn all() -> Options {
    Options { shorts: true, vias: true, merge: true, loose_tracks: true, loose_vias: true, in_pads: true }
}
fn clean(nodes: Vec<Node>, options: Options) -> Outcome {
    Copper::new(nodes).clean(options, &|_| false)
}

#[test]
fn tracks_in_line_become_one() {
    let line = |mid: Vec<Node>| [pad(1, 1, [0., 0.]), track(2, 1, [0., 0.], [3., 0.]), track(3, 1, [5., 0.], [3., 0.]), track(4, 1, [5., 0.], [9., 0.]), pad(5, 1, [9., 0.])].into_iter().chain(mid).collect::<Vec<_>>();
    let merge = Options { merge: true, ..Options::default() };
    let out = clean(line(vec![]), merge);
    assert_eq!(out.gone, [(Why::Joined, 3), (Why::Joined, 4)]);
    assert_eq!(out.grown, [(2, [[0., 0.], [9., 0.]])]);
    // Not over a point where something else ends, nor beside a neck, nor when one is locked.
    let out = clean(line(vec![track(6, 1, [3., 0.], [3., 4.])]), merge);
    assert_eq!((out.gone, out.grown), (vec![(Why::Joined, 4)], vec![(3, [[3., 0.], [9., 0.]])]));
    assert_eq!(clean(line(vec![via(6, 1, [3., 0.]), via(7, 1, [5., 0.])]), merge), Outcome::default());
    let mut locked = line(vec![]);
    locked[2].locked = true;
    assert_eq!(clean(locked, merge), Outcome::default());
    let mut neck = line(vec![]);
    neck[3] = node(4, Kind::Track, 1, [[5., 0.], [9., 0.]], 0.4, &[0]);
    assert_eq!(clean(neck, merge).gone, [(Why::Joined, 3)]);
}

#[test]
fn loose_ends_go_one_after_the_other() {
    let board = || vec![pad(1, 1, [0., 0.]), track(2, 1, [0., 0.], [3., 0.]), track(3, 1, [3., 0.], [3., 4.]), via(4, 1, [3., 4.]), track(5, 1, [0., 0.], [0., 5.]), pad(6, 1, [0., 5.])];
    let out = clean(board(), Options { loose_tracks: true, ..Options::default() });
    // The via still holds the corner.
    assert_eq!(out, Outcome::default());
    let out = clean(board(), Options { loose_vias: true, ..Options::default() });
    assert_eq!(out.gone, [(Why::LooseVia, 4)]);
    let mut gone: Vec<u64> = clean(board(), all()).gone.into_iter().map(|g| g.1).collect();
    gone.sort_unstable();
    assert_eq!(gone, [2, 3, 4]);
    // A short stub that touches one thing with both ends is loose too, one between two is not.
    let stub = |to: XY| vec![pad(1, 1, [0., 0.]), track(2, 1, [0., 0.], [0.45, 0.]), pad(3, 1, to)];
    assert_eq!(clean(stub([9., 0.]), Options { loose_tracks: true, ..Options::default() }).gone, [(Why::LooseTrack, 2)]);
    assert_eq!(clean(stub([0.9, 0.]), Options { loose_tracks: true, ..Options::default() }).gone, []);
}

#[test]
fn a_stub_beside_a_joined_track_is_loose() {
    // Both its ends touch the via and the track that runs past. While that track was two, they met
    // where the stub starts.
    let board = vec![
        pad(1, 1, [0., 0.]),
        track(2, 1, [0., 0.], [5., 0.]),
        track(3, 1, [5., 0.], [9., 0.]),
        pad(4, 1, [9., 0.]),
        track(5, 1, [5.04, 0.03], [5.05, 0.1]),
        via(6, 1, [5.05, 0.1]),
    ];
    let out = clean(board, Options { merge: true, loose_tracks: true, ..Options::default() });
    assert_eq!(out.gone, [(Why::Joined, 3), (Why::LooseTrack, 5)]);
}

#[test]
fn what_is_there_twice_goes_once() {
    let board = vec![
        pad(1, 1, [0., 0.]),
        track(2, 1, [0., 0.], [3., 0.]),
        track(3, 1, [3., 0.], [0., 0.]),
        track(4, 1, [3., 0.], [3., 0.]),
        via(5, 1, [3., 0.]),
        via(6, 1, [3., 0.]),
        node(7, Kind::Pad, 1, [[8., 0.]; 2], 1.5, &[0, 2]),
        via(8, 1, [8., 0.1]),
        track(9, 1, [7.8, 0.], [8.2, 0.]),
    ];
    let out = clean(board, Options { vias: true, merge: true, in_pads: true, ..Options::default() });
    assert_eq!(out.gone, [(Why::DoubleTrack, 2), (Why::NoLength, 4), (Why::DoubleVia, 5), (Why::DoubleVia, 8), (Why::InPad, 9)]);
}

#[test]
fn copper_between_two_nets_goes() {
    let board = || vec![pad(1, 1, [0., 0.]), track(2, 1, [0., 0.], [3., 0.]), track(3, 2, [3., 0.], [6., 0.]), pad(4, 2, [6., 0.]), track(5, 2, [6., 0.], [6., 3.])];
    assert_eq!(clean(board(), Options { shorts: true, ..Options::default() }).gone, [(Why::Short, 2), (Why::Short, 3)]);
    // They are in line, but joining them would give one net the other's copper.
    assert_eq!(clean(board(), Options { merge: true, ..Options::default() }), Outcome::default());
}

#[test]
fn a_pour_holds_what_ends_in_it() {
    let mut zone = node(1, Kind::Zone, 1, [[0., 0.]; 2], 0.1, &[0]);
    zone.solids.clear();
    let square = vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
    zone.pours = vec![(0, Pour::new(square.clone()))];
    zone.outline = vec![square];
    let board = vec![zone, track(2, 1, [5., 5.], [15., 5.]), via(3, 1, [15., 5.]), track(4, 1, [2., 2.], [4., 2.]), via(5, 1, [5., 5.])];
    let out = clean(board, Options { loose_tracks: true, loose_vias: true, ..Options::default() });
    // The via at the far end hangs on one layer. Then the track to it is loose, and the via in
    // the pour only ever met the front.
    assert_eq!(out.gone, [(Why::LooseVia, 3), (Why::LooseVia, 5), (Why::LooseTrack, 2)]);
}

/// KICAD_TEST_BOARD is cleaned with all options, or those in KICAD_TEST_CLEAN, and written to
/// KICAD_TEST_OUT, to compare with the board that KiCad cleaned.
#[test]
#[ignore]
fn a_real_board_is_cleaned() {
    let env = |k: &str| std::env::var_os(k).map(std::path::PathBuf::from);
    let mut doc = Document::open(&env("KICAD_TEST_BOARD").unwrap()).unwrap();
    let before = doc.text().unwrap();
    let on = std::env::var("KICAD_TEST_CLEAN").unwrap_or("svmtlp".into());
    let on = |c: char| on.contains(c);
    let options = Options { shorts: on('s'), vias: on('v'), merge: on('m'), loose_tracks: on('t'), loose_vias: on('l'), in_pads: on('p') };
    if std::env::var("KICAD_TEST_NETS").is_ok() {
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        doc.lines().unwrap().iter().filter(|l| l.class == crate::engine::Class::Track).for_each(|l| *names.entry(l.net.clone()).or_default() += 1);
        eprintln!("result: track nets {:?}", names.iter().take(12).collect::<Vec<_>>());
        eprintln!("result: unrouted {}", doc.unrouted().unwrap().iter().map(|u| u.lines.len()).sum::<usize>());
    }
    let start = std::time::Instant::now();
    let copper = doc.copper().unwrap();
    let read = start.elapsed();
    let out = copper.clean(options, &|_| false);
    let mut counts = BTreeMap::new();
    out.gone.iter().for_each(|g| *counts.entry(g.0).or_insert(0) += 1);
    eprintln!("result: {} pieces, {counts:?}, {} grown, read in {read:?}, cleaned in {:?}", copper.nodes.len(), out.grown.len(), start.elapsed() - read);
    if !out.gone.is_empty() {
        doc.apply(&Edit::CleanUp { gone: out.gone.iter().map(|g| g.1).collect(), grown: out.grown }).unwrap();
        let again = doc.copper().unwrap().clean(options, &|_| false);
        assert_eq!(again, Outcome::default(), "a clean board stays as it is");
    }
    std::fs::write(env("KICAD_TEST_OUT").unwrap().join("clean.kicad_pcb"), doc.text().unwrap()).unwrap();
    if !out.gone.is_empty() {
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
    }
}

/// Makes a board untidy with the app's own edits: every so many tracks and vias go, some are there
/// twice and some beside their place.
#[test]
#[ignore]
fn a_real_board_is_made_untidy() {
    let env = |k: &str| std::env::var_os(k).map(std::path::PathBuf::from).unwrap();
    let mut doc = Document::open(&env("KICAD_TEST_BOARD")).unwrap();
    let ids = |doc: &mut Document, via: bool| -> Vec<u64> {
        let all = doc.lines().unwrap().into_iter().filter(|l| !l.locked && if via { l.class.via() } else { l.class == crate::engine::Class::Track });
        all.map(|l| l.id).collect()
    };
    let (tracks, vias) = (ids(&mut doc, false), ids(&mut doc, true));
    let some = |all: &[u64], every: usize, from: usize| -> Vec<u64> { all.iter().copied().skip(from).step_by((all.len() / every).max(1)).collect() };
    let mut twice = some(&tracks, 25, 3);
    twice.extend(some(&vias, 12, 2));
    doc.apply(&Edit::Duplicate { ids: twice, delta: [0., 0.], numbers: None }).unwrap();
    doc.apply(&Edit::Duplicate { ids: some(&tracks, 12, 7), delta: [0.31, 0.17], numbers: None }).unwrap();
    doc.apply(&Edit::Delete { ids: some(&tracks, 60, 1).into_iter().chain(some(&vias, 15, 1)).collect() }).unwrap();
    std::fs::write(env("KICAD_TEST_OUT").join("untidy.kicad_pcb"), doc.text().unwrap()).unwrap();
}
