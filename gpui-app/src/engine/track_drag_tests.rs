//! Runs of tracks on small nets, then drags on a real board, for KiCad's rules check to judge.
use super::*;

fn piece(id: u64, a: XY, b: XY) -> Piece {
    Piece { id, ends: [a, b], width: 0.2 }
}

#[test]
fn a_run_goes_from_joint_to_joint() {
    // Four tracks in a row; a branch at the last joint but one, a pad at the start.
    let all = [piece(1, [0., 0.], [1., 0.]), piece(2, [2., 1.], [1., 0.]), piece(3, [2., 1.], [4., 1.]), piece(4, [4., 1.], [5., 0.]), piece(5, [4., 1.], [4., 3.])];
    let (points, ids, at) = run(&all, &HashSet::from([key([0., 0.])]), 2);
    assert_eq!((points, ids, at), (vec![[0., 0.], [1., 0.], [2., 1.], [4., 1.]], vec![0, 1, 2], 2));
    let (points, ids, at) = run(&all, &HashSet::from([key([1., 0.])]), 1);
    assert_eq!((points, ids, at), (vec![[4., 1.], [2., 1.], [1., 0.]], vec![2, 1], 1));
    // Another width is another run.
    let mut two = all[..2].to_vec();
    two[1].width = 0.3;
    assert_eq!(run(&two, &HashSet::new(), 0).0.len(), 2);
    assert!(inside([1., 1.], [0., 0.], [2., 2.]) && !inside([0., 0.], [0., 0.], [2., 2.]) && !inside([1., 1.1], [0., 0.], [2., 2.]));
}

#[test]
fn ends_beside_the_middle_hold_on_too() {
    // One ends on the copper of the other, 0.05 mm beside its middle line; one is only near.
    let tracks = vec![piece(1, [0., 0.], [4., 0.]), piece(2, [2., 0.05], [2., 3.]), piece(3, [3., 0.2], [3., 3.])];
    let ends = tracks.iter().flat_map(|t| t.ends).collect();
    let mut stops = HashSet::new();
    let out = split(tracks, ends, &mut stops);
    let ids: Vec<(u64, [XY; 2])> = out.iter().map(|p| (p.id, p.ends)).collect();
    assert_eq!(ids, [(1, [[0., 0.], [2., 0.]]), (1, [[2., 0.], [4., 0.]]), (2, [[2., 0.05], [2., 3.]]), (3, [[3., 0.2], [3., 3.]])]);
    assert_eq!(stops, HashSet::from([key([2., 0.]), key([2., 0.05])]));
    // A short track in a corner is joined at its end, and holds nothing else.
    let tracks = vec![piece(1, [0., 0.], [4., 0.]), piece(2, [4., 0.], [4.05, 0.05]), piece(3, [4.05, 0.05], [4.05, 3.])];
    let ends = tracks.iter().flat_map(|t| t.ends).collect();
    let mut stops = HashSet::new();
    assert_eq!(split(tracks, ends, &mut stops).len(), 3);
    assert!(stops.is_empty(), "{stops:?}");
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library; KICAD_TEST_OUT gets the board after"]
fn drags_on_a_real_board() {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let way = if std::env::var_os("KICAD_TEST_SHOVE").is_some() { Way::Shove } else { Way::Walk };
    let most: usize = std::env::var("KICAD_TEST_DRAGS").ok().and_then(|n| n.parse().ok()).unwrap_or(30);
    let mut doc = Document::open(&board).unwrap();
    let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
    let pick = |kind: &str| {
        let all: Vec<_> = tree.all(kind).filter(|n| n.get("net").is_some_and(|n| !n.arg(0).is_empty())).collect();
        let step = all.len() / most + 1;
        let first: usize = std::env::var("KICAD_TEST_FIRST").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
        all.into_iter().skip(first).step_by(step).filter_map(|n| {
            let at = n.xy("at").or_else(|| n.xy("start").zip(n.xy("end")).map(|(a, b)| [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]))?;
            Some((kind.to_owned(), n.get("uuid")?.arg(0), at))
        }).collect::<Vec<_>>()
    };
    let all = [pick("segment"), pick("via")].concat();
    let (mut count, mut slow, mut first) = (BTreeMap::<String, usize>::new(), vec![], vec![]);
    for (i, (kind, uuid, at)) in all.iter().enumerate() {
        let mut say = |what: &str| *count.entry(format!("{kind} {what}")).or_default() += 1;
        // One that an earlier drag wrote anew.
        let Ok(id) = doc.find(uuid) else { say("gone"); continue };
        let d = [[0.3, 0.2], [-0.2, 0.3], [0.1, -0.4], [-0.5, -0.1]][i % 4];
        let began = std::time::Instant::now();
        let held = match doc.hold_track(id, *at) {
            Ok(Some(held)) => held,
            Ok(None) => { say("not dragged"); continue }
            Err(why) => { println!("refused: {uuid} {at:?} {why}"); say("refused"); continue }
        };
        let to = [at[0] + d[0], at[1] + d[1]];
        let lead = doc.drag_lead(&held, to, way).unwrap();
        first.push(began.elapsed().as_secs_f64() * 1e3);
        // The mouse moves on: the board is read already.
        let clock = std::time::Instant::now();
        doc.drag_lead(&held, [to[0] + 0.01, to[1]], way).unwrap();
        slow.push(clock.elapsed().as_secs_f64() * 1e3);
        let edit = Edit::DragTrack { id, from: *at, to, way };
        if !lead.clear {
            say("without room");
            assert!(doc.apply(&edit).is_err());
            continue;
        }
        say(if lead.routed { "by the router" } else if lead.pushed.is_empty() { "free" } else { "pushing" });
        if lead.routed && lead.vias.len() > 1 {
            say("with other vias");
        }
        if lead.routed {
            println!("routed: {uuid} {at:?} {to:?} {} vias", lead.vias.len());
        }
        if i % 5 == 0 {
            let was = doc.text().unwrap();
            doc.apply(&edit).unwrap();
            doc.undo().unwrap();
            let now = doc.text().unwrap();
            // Tracks made earlier in this session may come back in another order.
            let sorted = |t: &str| { let mut l: Vec<String> = t.lines().map(str::to_owned).collect(); l.sort(); l };
            assert!(sorted(&now) == sorted(&was), "{kind} {i}: undo gives the same board");
        }
        let made = doc.apply(&edit).unwrap_or_else(|e| panic!("{kind} {uuid} {to:?}: {e}"));
        assert!(made == [id] || lead.runs.iter().all(|r| r.2 == held.runs[0].points), "{kind} {uuid}: {made:?} is held after, not {id}");
    }
    slow.sort_by(f64::total_cmp);
    first.sort_by(f64::total_cmp);
    println!("note: {count:?}; taking hold {:.0} ms at most, then per move {:.0} middle, {:.0} most", first[first.len() - 1], slow[slow.len() / 2], slow[slow.len() - 1]);
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        std::fs::write(out, doc.text().unwrap()).unwrap();
    }
}
