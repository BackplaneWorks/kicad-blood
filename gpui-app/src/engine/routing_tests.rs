//! Routes drawn on real boards. Each test writes a board for KiCad's own rules check to judge.
use super::*;
use std::path::PathBuf;
use std::time::Instant;

fn routes(way: Way, name: &str) {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let mut doc = Document::open(&board).unwrap();
    let before = doc.text().unwrap();
    // Every pad on the front with a net, by net.
    let layers = doc.layers().unwrap();
    let front = layers.iter().find(|l| l.name == "F.Cu").unwrap().id;
    let mut pads: std::collections::BTreeMap<String, Vec<XY>> = Default::default();
    let places: std::collections::BTreeSet<[i64; 2]> = doc
        .scene()
        .unwrap()
        .items()
        .iter()
        .filter(|i| i.layer == front)
        .map(|i| i.bounds())
        .filter(|b| b[2] - b[0] < 4. && b[3] - b[1] < 4.)
        .map(|b| [((b[0] + b[2]) * 5e2) as i64, ((b[1] + b[3]) * 5e2) as i64])
        .collect();
    for [x, y] in places {
        if let Ok(s) = doc.route_start([x as f64 / 1e3, y as f64 / 1e3], "F.Cu", 0.01) {
            let known = pads.entry(s.net).or_default();
            if s.layer == "F.Cu" && !known.contains(&s.at) {
                known.push(s.at);
            }
        }
    }
    let (mut tried, mut clear, mut pushed, mut slow) = (0, 0, 0, vec![]);
    'nets: for ends in pads.values().filter(|p| p.len() > 1) {
        for pair in ends.windows(2).take(3) {
            let (a, b) = (pair[0], pair[1]);
            let far = (a[0] - b[0]).hypot(a[1] - b[1]);
            if !(1.0..15.).contains(&far) {
                continue;
            }
            if tried >= 60 {
                break 'nets;
            }
            tried += 1;
            let s = doc.route_start(a, "F.Cu", 0.01).unwrap();
            let sizes = [s.width.unwrap_or(0.2), s.via_size.unwrap_or(0.6), s.via_drill.unwrap_or(0.3)];
            let began = Instant::now();
            let lead = doc.route_lead(&s.net, "F.Cu", sizes, s.at, b, b, true, way, 0.01).unwrap();
            slow.push(began.elapsed().as_secs_f64() * 1e3);
            // The next question about the same board, as when the mouse moves on.
            let began = Instant::now();
            doc.route_lead(&s.net, "F.Cu", sizes, s.at, b, b, true, way, 0.01).unwrap();
            slow.push(began.elapsed().as_secs_f64() * 1e3);
            if !lead.clear {
                continue;
            }
            assert!(lead.joined);
            clear += 1;
            pushed += usize::from(!lead.pushed.is_empty());
            let mut points = vec![s.at];
            points.extend(lead.points);
            let leg = Leg { layer: "F.Cu".into(), points };
            let edit = Edit::Route {
                legs: vec![leg],
                vias: vec![],
                width: sizes[0],
                via_size: sizes[1],
                via_drill: sizes[2],
                shove: way == Way::Shove,
            };
            doc.apply(&edit).unwrap_or_else(|e| panic!("{} from {a:?} to {b:?}: {e}", s.net));
        }
    }
    let warm: Vec<f64> = slow.iter().skip(1).step_by(2).copied().collect();
    let cold: Vec<f64> = slow.iter().step_by(2).copied().collect();
    let mid = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() - 1])
    };
    println!("fill: {name}: {clear} of {tried} clear, {pushed} pushing; first ms {:.1?}, again ms {:.1?}", mid(cold), mid(warm));
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        std::fs::write(PathBuf::from(out).join(format!("{name}.kicad_pcb")), doc.text().unwrap()).unwrap();
    }
    for _ in 0..clear {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == before);
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn routes_go_round() {
    routes(Way::Walk, "walk");
}
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn routes_push_aside() {
    routes(Way::Shove, "shove");
}
