//! Nets made longer on real boards. KiCad's own length rule says how long they became.
use super::*;
use std::time::Instant;

#[test]
fn an_arc_is_measured_along_its_curve() {
    let r = 2f64.sqrt() / 2.;
    assert!((arc([1., 0.], [r, r], [0., 1.]) - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert!((arc([1., 0.], [-r, r], [0., -1.]) - 1.5 * std::f64::consts::PI).abs() < 1e-9);
    assert_eq!(arc([0., 0.], [1., 0.], [3., 0.]), 3.);
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn nets_are_made_longer() {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let mut doc = Document::open(&board).unwrap();
    let before = doc.text().unwrap();
    let whole = sexpr::parse(&before).unwrap();
    // The longest straight track of each net.
    let mut runs: BTreeMap<String, (f64, XY, String)> = BTreeMap::new();
    for s in whole.all("segment") {
        let Some([a, b]) = ends(s) else { continue };
        let net = s.get("net").map(|n| n.arg(0)).unwrap_or_default();
        let long = span(&[a, b]);
        if !net.is_empty() && runs.get(&net).is_none_or(|r| r.0 < long) {
            runs.insert(net, (long, [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.], s.get("layer").unwrap().arg(0)));
        }
    }
    let mut runs: Vec<_> = runs.into_iter().filter(|r| r.1.0 > 4.).collect();
    runs.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    let (mut whole_ones, mut part, mut none, mut edits, mut slow) = (0, 0, 0, 0, vec![]);
    let mut report = String::new();
    for (net, (_, at, layer)) in runs.iter().take(40) {
        let mut spec = TuneSpec { target: 1000., ..TuneSpec::default() };
        let now = doc.tune_lead(*at, layer, 0.01, &spec).unwrap().unwrap();
        assert_eq!(&now.net, net);
        spec.target = now.now + 2.5;
        let began = Instant::now();
        let lead = doc.tune_lead(*at, layer, 0.01, &spec).unwrap().unwrap();
        slow.push(began.elapsed().as_secs_f64() * 1e3);
        if lead.points.is_empty() {
            none += 1;
            continue;
        }
        if lead.reached() { whole_ones += 1 } else { part += 1 }
        doc.apply(&Edit::Reshape { id: lead.track, points: lead.points.clone() }).unwrap();
        edits += 1;
        let after = doc.tune_lead(*at, layer, 3., &TuneSpec { target: lead.then, ..spec }).unwrap().unwrap();
        if after.net == *net {
            assert!((after.now - lead.then).abs() < 2e-5, "{net}: {} not {}", after.now, lead.then);
        }
        report += &format!("{net}\t{:.6}\t{:.6}\n", lead.now, lead.then);
    }
    slow.sort_by(f64::total_cmp);
    println!("fill: tune: {whole_ones} whole, {part} in part, {none} without room; ms {:.0} middle, {:.0} most", slow[slow.len() / 2], slow[slow.len() - 1]);
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT").map(PathBuf::from) {
        std::fs::write(out.join("tune.kicad_pcb"), doc.text().unwrap()).unwrap();
        std::fs::write(out.join("tune.lengths"), report).unwrap();
    }
    for _ in 0..edits {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == before);
}
