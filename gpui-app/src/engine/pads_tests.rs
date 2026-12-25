use super::{Face, Finish, ALL, APERTURE, BOTH, CHAMFERED, CIRCLE, CUSTOM, CUSTOM_RECT, Document, EDGE, ENDS, Edit, FREE, HOLE, Look, MIXED, NONE, PathBuf, Place, Push, ROUNDED, SMD, THROUGH, TRAPEZOID, USED, fs, like, sexpr};

const TWO: [&str; 2] = ["F.Cu", "B.Cu"];
fn copper(n: &[&str]) -> Vec<String> {
    n.iter().map(|s| s.to_string()).collect()
}
fn part(turn: f64) -> Place {
    Place { at: [10., 20.], turn, scale: [1.; 2] }
}
/// The pad after a change to what it reads as.
fn after(text: &str, turn: f64, change: impl FnOnce(&mut Look)) -> String {
    let mut n = sexpr::parse(text).unwrap();
    let was = Look::read(&n, &part(turn), &copper(&TWO));
    let mut now = was.clone();
    change(&mut now);
    now.write(&was, &mut n, &part(turn), &copper(&TWO));
    n.compact()
}
const PAD: &str = r#"(pad "1" smd roundrect (at 1 0 90) (size 1 2) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25) (net "A") (pintype "passive") (uuid "a"))"#;

#[test]
fn a_pad_reads_as_kicad_shows_it() {
    let v = Look::read(&sexpr::parse(PAD).unwrap(), &part(90.), &copper(&TWO));
    // Turned with its part, by a quarter to the left.
    assert_eq!((v.at, v.angle, v.kind, v.shape), ([10., 19.], 0., SMD, ROUNDED));
    assert_eq!((v.copper.as_str(), v.net.as_str(), v.spoke_angle), ("F.Cu", "A", 90.));
    assert!(v.on("F.Mask") && v.on("F.Paste") && !v.on("B.Mask"));
    let read = |t: &str| Look::read(&sexpr::parse(t).unwrap(), &part(0.), &copper(&TWO));
    assert_eq!(read(r#"(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Paste"))"#).kind, APERTURE);
    let hole = read(r#"(pad "" np_thru_hole circle (at 0 0) (size 3 3) (drill 3) (layers "*.Cu" "*.Mask"))"#);
    assert_eq!((hole.kind, hole.copper.as_str(), hole.hole, hole.spoke_angle), (HOLE, BOTH, [3.; 2], 45.));
    let slot = read(r#"(pad "1" thru_hole oval (at 0 0) (size 3 2) (drill oval 2 1 (offset 0.5 0)) (layers "*.Cu") (remove_unused_layers yes) (keep_end_layers yes))"#);
    assert_eq!((slot.slot, slot.hole, slot.offset, slot.copper.as_str()), (true, [2., 1.], [0.5, 0.], ENDS));
    let old = read(r#"(pad 1 thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers *.Cu *.Mask) (net 3 "GND"))"#);
    assert_eq!((old.net.as_str(), old.copper.as_str(), old.number.as_str()), ("GND", ALL, "1"));
}

#[test]
fn only_what_changed_is_written_and_in_its_place() {
    assert_eq!(after(PAD, 90., |_| {}), PAD);
    assert_eq!(after(PAD, 90., |v| v.clearance = Some(0.3)), PAD.replace("(uuid", "(clearance 0.3) (uuid"));
    assert_eq!(after(PAD, 90., |v| v.at = [10., 18.]), PAD.replace("(at 1 0 90)", "(at 2 0 90)"));
    assert_eq!(after(PAD, 90., |v| v.angle = -90.), PAD.replace("(at 1 0 90)", "(at 1 0)"));
    assert_eq!(after(PAD, 90., |v| v.net = String::new()), PAD.replace(r#"(net "A") "#, ""));
    assert_eq!(after(PAD, 90., |v| v.offset = [0.1, 0.]), PAD.replace("(layers", "(drill (offset 0.1 0)) (layers"));
    assert_eq!(after(PAD, 90., |v| v.copper = "B.Cu".into()), PAD.replace(r#""F.Cu" "F.Mask""#, r#""F.Mask" "B.Cu""#));
    let cut = after(PAD, 90., |v| (v.shape, v.corners) = (MIXED, [true, false, false, true]));
    assert_eq!(cut, PAD.replace("(net", "(chamfer_ratio 0.2) (chamfer top_left bottom_right) (net"));
    let cut = after(PAD, 90., |v| (v.shape, v.corners) = (CHAMFERED, [true; 4]));
    assert!(cut.contains("(roundrect_rratio 0) (chamfer_ratio 0.2)"));
    // A circle has other spokes and one size.
    let round = after(PAD, 90., |v| v.shape = CIRCLE);
    assert!(round.contains("smd circle") && round.contains("(size 1 1)") && round.contains("(thermal_bridge_angle 90)") && !round.contains("rratio"));
}

#[test]
fn another_type_brings_its_layers_and_hole() {
    let through = after(PAD, 90., |v| *v = v.of_kind(THROUGH, false));
    assert!(through.contains(r#"(drill 0.8) (layers "*.Cu" "*.Mask") (remove_unused_layers no) (roundrect"#), "{through}");
    let hole = after(PAD, 90., |v| *v = v.of_kind(HOLE, false));
    assert!(hole.starts_with(r#"(pad "" np_thru_hole"#) && !hole.contains("(net") && !hole.contains("remove_unused"), "{hole}");
    let back = after(PAD, 90., |v| *v = v.of_kind(EDGE, true));
    assert!(back.contains(r#"connect roundrect"#) && back.contains(r#"(layers "B.Cu" "B.Mask")"#), "{back}");
    let less = after(PAD, 90., |v| {
        *v = v.of_kind(THROUGH, false);
        v.copper = USED.into();
    });
    assert!(less.contains("(remove_unused_layers yes) (keep_end_layers no) (zone_layer_connections)"), "{less}");
}

#[test]
fn a_stack_has_the_same_thermals_on_all_layers() {
    let pad = r#"(pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu") (uuid "a") (padstack (mode front_inner_back) (layer "Inner" (shape rect) (size 1 1)) (layer "B.Cu" (shape circle) (size 2 2))))"#;
    let new = after(pad, 0., |v| (v.gap, v.join) = (Some(0.4), Some(2)));
    assert_eq!(new.matches("(thermal_gap 0.4)").count(), 3);
    assert!(new.contains(r#"(layer "Inner" (shape rect) (size 1 1) (thermal_gap 0.4) (zone_connect 2))"#), "{new}");
}

#[test]
fn what_cannot_be_is_refused_and_what_is_odd_is_told() {
    let v = Look::read(&sexpr::parse(PAD).unwrap(), &part(0.), &copper(&TWO));
    assert_eq!(v.check().unwrap(), Vec::<&str>::new());
    let with = |f: &dyn Fn(&mut Look)| {
        let mut v = v.clone();
        f(&mut v);
        v.check()
    };
    assert!(with(&|v| v.size = [0., 1.]).is_err());
    assert!(with(&|v| v.kind = THROUGH).is_err());
    assert!(with(&|v| v.hole = [0.5; 2]).is_err());
    assert!(with(&|v| v.radius = 0.6).is_err());
    assert!(with(&|v| (v.shape, v.delta) = (TRAPEZOID, [2.1, 0.])).is_err());
    assert!(with(&|v| (v.kind, v.copper) = (FREE, "In1.Cu".into())).is_err());
    assert_eq!(with(&|v| v.clearance = Some(-0.1)).unwrap().len(), 1);
    assert_eq!(with(&|v| *v = Look { hole: [3.; 2], ..v.of_kind(THROUGH, false) }).unwrap(), ["the hole leaves no copper"]);
    assert_eq!(with(&|v| *v = Look { hole: [1.5; 2], ..v.of_kind(THROUGH, false) }).unwrap(), ["the hole reaches out of the copper"]);
    assert_eq!(with(&|v| v.copper = "B.Cu".into()).unwrap().len(), 2);
}

#[test]
fn a_pad_takes_settings_but_not_the_net_of_another() {
    let from = sexpr::parse(PAD).unwrap();
    let to = sexpr::parse(r#"(pad "7" smd rect (at 3 4 45) (size 9 9) (layers "F.Cu") (net "B") (uuid "b"))"#).unwrap();
    let new = like(&from, &to, -90., None).compact();
    assert_eq!(new, r#"(pad "7" smd roundrect (at 3 4) (size 1 2) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25) (net "B") (uuid "b"))"#);
    let new = like(&from, &to, 180., Some(2)).compact();
    assert!(new.contains(r#"(at 3 4 90)"#) && new.contains(r#"(layers "B.Cu" "B.Mask" "B.Paste")"#), "{new}");
}

#[test]
fn a_custom_pad_has_a_round_or_a_rectangular_base() {
    let read = |t: &str| Look::read(&sexpr::parse(t).unwrap(), &part(0.), &copper(&TWO));
    // KiCad writes both of these, also when nothing is drawn yet.
    let round = after(PAD, 90., |v| (v.shape, v.spoke_angle) = (CUSTOM, 45.));
    assert_eq!(round, r#"(pad "1" smd custom (at 1 0 90) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste") (net "A") (pintype "passive") (options (clearance outline) (anchor circle)) (primitives) (uuid "a"))"#);
    let hull = after(PAD, 90., |v| (v.shape, v.hull) = (CUSTOM_RECT, true));
    assert!(hull.contains("(size 1 2)") && hull.contains("(options (clearance convexhull) (anchor rect)) (primitives) (uuid") && !hull.contains("spoke") && !hull.contains("thermal"), "{hull}");
    assert_eq!(after(&hull, 0., |v| v.shape = super::RECT), PAD.replace("roundrect (", "rect (").replace(" (roundrect_rratio 0.25)", ""));

    // What is drawn stays with another base. The spokes are as they are shown, whether that is usual for the base or not.
    let drawn = "(primitives (gr_circle (center 2 0) (end 2.5 0) (width 0) (fill yes)))";
    let own = hull.replace("(primitives)", drawn);
    assert_eq!((read(&own).shape, read(&own).spoke_angle, read(&own).drawn, read(&hull).drawn), (CUSTOM_RECT, 90., true, false));
    assert_eq!(after(&own, 0., |_| {}), own);
    for (angle, written) in [(45., false), (90., true), (30., true)] {
        let new = after(&own, 0., |v| (v.shape, v.spoke_angle) = (CUSTOM, angle));
        assert!(new.contains(drawn) && new.contains("(clearance convexhull) (anchor circle)"), "{new}");
        assert_eq!((read(&new).shape, read(&new).spoke_angle, new.contains("thermal_bridge_angle")), (CUSTOM, angle, written));
        let back = after(&new, 0., |v| (v.shape, v.spoke_angle) = (CUSTOM_RECT, 90.));
        assert_eq!((read(&back).spoke_angle, back.contains("thermal_bridge_angle")), (90., false));
    }

    // Each layer of a stack has a base of its own.
    let hole = r#"(pad "1" thru_hole custom (at 0 0) (size 2 2) (drill 1) (layers "*.Cu") (options (clearance outline) (anchor circle)) (primitives) (uuid "a") (padstack (mode front_inner_back) (layer "Inner" (shape custom) (size 2 2) (options (clearance outline) (anchor circle)) DRAWN) (layer "B.Cu" (shape rect) (size 2 2))))"#.replace("DRAWN", drawn);
    let new = after(&hole, 0., |v| {
        v.layers[0].1.shape = CUSTOM_RECT;
        v.layers[1].1.shape = CUSTOM;
        v.hull = true;
    });
    let v = read(&new);
    assert_eq!((v.shape, v.layers[0].1.shape, v.layers[1].1.shape, v.hull, v.spoke_angle), (CUSTOM, CUSTOM_RECT, CUSTOM, true, 45.));
    assert_eq!((new.matches(drawn).count(), new.matches("(clearance convexhull)").count()), (1, 3), "{new}");
    // KiCad forgets the hull when the front is an ordinary one.
    let inner = after(&new, 0., |v| v.shape = CIRCLE);
    assert!(!read(&inner).hull && !inner.contains("convexhull") && inner.contains("(clearance outline)") && inner.contains("thru_hole circle"), "{inner}");
    let none = after(&inner, 0., |v| (v.layers[0].1.shape, v.layers[1].1.shape) = (CIRCLE, CIRCLE));
    assert!(!none.contains("options") && !none.contains("primitives"), "{none}");
    // The angle shown is for all layers, so it is written where it is not the usual one.
    assert_eq!(new.matches("(thermal_bridge_angle 45)").count(), 1, "{new}");
}

#[test]
fn a_bare_base_is_checked_as_the_copper_it_is() {
    let pad = r#"(pad "1" thru_hole rect (at 0 0) (size 2 4) (drill 0.6 (offset 0 1.4)) (layers "*.Cu"))"#;
    let mut v = Look::read(&sexpr::parse(pad).unwrap(), &part(0.), &copper(&TWO));
    assert!(v.check().unwrap().is_empty());
    v.shape = CUSTOM_RECT;
    assert!(v.check().unwrap().is_empty());
    v.shape = CUSTOM;
    assert_eq!(v.check().unwrap(), ["the hole reaches out of the copper"]);
    // What is drawn may lie around it.
    v.drawn = true;
    assert!(v.check().unwrap().is_empty());
    (v.drawn, v.size) = (false, [0.; 2]);
    assert!(v.check().is_err());
}

type Change = fn(&mut Look, &[String]);
const CHANGES: [Change; 36] = [
    |v, _| v.clearance = Some(0.31),
    |v, _| (v.mask, v.paste, v.paste_share) = (Some(0.05), Some(-0.02), Some(-0.1)),
    |v, _| (v.join, v.gap, v.spoke, v.spoke_angle) = (Some(1), Some(0.4), Some(0.35), 30.),
    |v, _| v.join = Some(2),
    |v, _| v.at = [v.at[0] + 0.1, v.at[1] - 0.2],
    |v, _| v.angle += 30.,
    |v, _| v.size = [1.3, 0.9],
    |v, _| (v.shape, v.size, v.delta) = (TRAPEZOID, [1.4, 1.2], [0.3, 0.]),
    |v, _| (v.shape, v.radius) = (ROUNDED, 0.1),
    |v, _| (v.shape, v.chamfer, v.corners) = (CHAMFERED, 0.3, [true, false, true, false]),
    |v, _| (v.shape, v.chamfer, v.radius, v.corners) = (MIXED, 0.2, 0.15, [false, true, false, true]),
    |v, _| v.shape = CIRCLE,
    |v, _| v.offset = [0.1, -0.2],
    |v, _| *v = v.of_kind(THROUGH, false),
    |v, _| *v = Look { copper: ENDS.into(), hole: [0.6, 1.1], slot: true, size: [2., 2.5], ..v.of_kind(THROUGH, false) },
    |v, _| *v = Look { copper: USED.into(), size: [2.; 2], ..v.of_kind(THROUGH, false) },
    |v, _| *v = v.of_kind(SMD, false),
    |v, _| *v = v.of_kind(SMD, true),
    |v, _| *v = v.of_kind(EDGE, false),
    |v, _| *v = v.of_kind(HOLE, false),
    |v, _| *v = v.of_kind(APERTURE, false),
    |v, _| (v.net, v.number) = (String::new(), "X9".into()),
    |v, _| (v.die, v.delay, v.property, v.simulated) = (0.7, 12.5, 4, 1),
    |v, _| (v.drops.on, v.drops.length, v.others) = (true, 0.4, [true, false, true, false, false, true, true, false, true, true, false]),
    // Copper that differs, backdrills and finishes.
    |v, all| *v = Look { size: [2.; 2], ..v.of_kind(THROUGH, false).stacked(1, all) },
    |v, all| {
        *v = Look { shape: ROUNDED, size: [2., 3.], radius: 0.2, join: Some(1), gap: Some(0.3), spoke_angle: 45., ..v.of_kind(THROUGH, false) }.stacked(2, all);
        let other = Face { shape: CIRCLE, size: [1.8; 2], offset: [0.1, 0.], ..v.face(1) };
        v.set_face(1, other);
    },
    |v, all| {
        *v = Look { shape: CIRCLE, size: [2.; 2], ..v.of_kind(THROUGH, false) }.stacked(1, all);
        let cut = Face { shape: CHAMFERED, size: [1.5, 1.7], chamfer: 0.25, corners: [true, true, false, false], ..v.face(1) };
        v.set_face(1, cut);
        let slanted = Face { shape: TRAPEZOID, size: [2.5, 2.], delta: [0., 0.4], ..v.face(2) };
        v.set_face(2, slanted);
    },
    |v, _| *v = v.stacked(0, &[]),
    |v, _| {
        *v = v.of_kind(THROUGH, false);
        v.machining.drills[0] = Some((super::rounded(v.hole[0].max(v.hole[1]) + 0.2), "F.Cu".into()));
    },
    |v, all| {
        *v = v.of_kind(THROUGH, false);
        let hole = v.hole[0].max(v.hole[1]);
        v.machining.drills = [Some((super::rounded(hole + 0.1), all[all.len() / 2].clone())), Some((super::rounded(hole + 0.3), "B.Cu".into()))];
        v.machining.ends[1] = Some(Finish { bore: true, size: super::rounded(hole * 3.), depth: 0.35, angle: 0. });
    },
    |v, _| {
        *v = v.of_kind(THROUGH, false);
        v.machining.drills[1] = Some((super::rounded(v.hole[0].max(v.hole[1]) + 0.2), "B.Cu".into()));
        v.machining.ends[0] = Some(Finish { bore: false, size: super::rounded(v.hole[0].max(v.hole[1]) * 2.5), depth: 0., angle: 90.5 });
    },
    |v, _| v.machining = Default::default(),
    // Bases of custom ones.
    |v, _| (v.shape, v.spoke_angle) = (CUSTOM, 45.),
    |v, _| (v.shape, v.hull, v.size) = (CUSTOM_RECT, true, [1.2, 0.8]),
    |v, all| {
        *v = Look { shape: CUSTOM_RECT, size: [2., 2.5], hull: true, ..v.of_kind(THROUGH, false) }.stacked(2, all);
        let other = Face { shape: CUSTOM, size: [1.8; 2], drawn: false, ..v.face(1) };
        v.set_face(1, other);
    },
    |v, all| {
        *v = Look { shape: ROUNDED, size: [2., 2.5], radius: 0.2, ..v.of_kind(THROUGH, false) }.stacked(1, all);
        let other = Face { shape: CUSTOM_RECT, drawn: false, ..v.face(1) };
        v.set_face(1, other);
    },
];

/// `KICAD_TEST_BOARDS`, `:` between them: each kind of change on pads all over the board, undone to
/// the byte, and saved into `KICAD_TEST_OUT` for `KiCad` to write again.
#[test]
#[ignore = "the Blood engine, KICAD_TEST_BOARDS and KICAD_TEST_OUT"]
fn pads_of_boards() {
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    for path in std::env::var("KICAD_TEST_BOARDS").unwrap().split(':').map(PathBuf::from) {
        let mut doc = Document::open(&path).unwrap();
        let before = doc.text().unwrap();
        let mut copper: Vec<String> = doc.layers().unwrap().iter().filter(|l| l.copper).map(|l| l.name.clone()).collect();
        copper.sort_by_key(|l| super::board_edits::depth(l));
        let mut parts: Vec<u64> = doc.drop_sites().unwrap().into_iter().filter(|s| s.pad.is_some()).map(|s| s.id).collect();
        parts.dedup();
        let (mut done, mut same, mut others, mut refused) = (0, 0, 0, vec![]);
        let every = (parts.len() / 72).max(1);
        for (i, id) in parts.iter().step_by(every).enumerate() {
            let (looks, _) = doc.looks(*id).unwrap();
            let pad = i % looks.len();
            // A pad is where the engine finds it.
            let (at, here) = (looks[pad].at, |l: &Look| (l.at, l.offset) == (looks[pad].at, [0.; 2]));
            if looks.iter().filter(|l| here(l)).count() == 1 && !super::custom(looks[pad].shape) && looks[pad].copper != NONE {
                let layer = if looks[pad].copper == "B.Cu" { "B.Cu" } else { "F.Cu" };
                let (of, n) = doc.pad_at(at, 0.001, layer).unwrap().unwrap();
                if (of, n) != (*id, pad) {
                    // Parts may lie on each other. Then it is one that is here, too.
                    let l = &doc.looks(of).unwrap().0[n];
                    assert!((l.at[0] - at[0]).hypot(l.at[1] - at[1]) <= l.size[0].hypot(l.size[1]) / 2. + 0.001, "{}", path.display());
                    others += 1;
                }
            }
            let mut to = looks[pad].clone();
            CHANGES[i % CHANGES.len()](&mut to, &copper);
            let push = (i % 5 == 0).then_some(Push { everywhere: i % 2 == 0, shape: true, size: true, angle: false, layers: true, kind: true });
            match doc.apply(&Edit::Pad { id: *id, pad, to: Box::new(to.clone()), push }) {
                Ok(made) if made.is_empty() => same += 1,
                Ok(_) => {
                    let new = doc.looks(*id).unwrap().0.swap_remove(pad);
                    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 2e-6;
                    assert!(near(new.at, to.at), "{} {:?} {:?}", path.display(), new.at, to.at);
                    let (mut new, mut to) = (new, to.tidied());
                    (new.at, new.angle, to.at, to.angle) = ([0.; 2], super::turned(new.angle - to.angle), [0.; 2], 0.);
                    // What a shape does not have is not written.
                    for v in [&mut new, &mut to] {
                        if !matches!(v.shape, ROUNDED | MIXED) { v.radius = 0. }
                        if !matches!(v.shape, CHAMFERED | MIXED) { (v.chamfer, v.corners) = (0., [false; 4]) }
                        for f in v.layers.iter_mut().map(|l| &mut l.1) {
                            if !matches!(f.shape, ROUNDED | MIXED) { f.radius = 0. }
                            if !matches!(f.shape, CHAMFERED | MIXED) { (f.chamfer, f.corners) = (0., [false; 4]) }
                        }
                    }
                    assert_eq!(new, to, "{} change {}", path.display(), i % CHANGES.len());
                    done += 1;
                }
                Err(e) => refused.push(format!("{e} (change {})", i % CHANGES.len())),
            }
        }
        fs::write(out.join(path.file_name().unwrap()), doc.text().unwrap()).unwrap();
        for _ in 0..done {
            doc.undo().unwrap();
        }
        assert!(doc.text().unwrap() == before, "{}: undoing does not bring the file back", path.display());
        refused.sort();
        refused.dedup();
        eprintln!("{}: {done} changed, {same} as they were, {others} under another part, refused {refused:?}", path.file_name().unwrap().to_string_lossy());
    }
}

#[test]
fn a_front_named_in_the_stack_gives_way_to_the_pads_own() {
    let pad = r#"(pad "1" thru_hole rect (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu") (padstack (mode custom) (layer "F.Cu" (shape rect) (size 1 1)) (layer "B.Cu" (shape rect) (size 2 2))))"#;
    assert_eq!(after(pad, 0., |_| {}), pad);
    let new = after(pad, 0., |v| {
        assert_eq!(v.layers.len(), 1);
        v.size = [3.; 2];
    });
    assert_eq!(new, pad.replace("(size 1 1) (drill", "(size 3 3) (drill").replace(r#"(layer "F.Cu" (shape rect) (size 1 1)) "#, ""));
}

#[test]
fn pads_of_scaled_footprints_round_trip_like_kicad() {
    let zero = sexpr::parse(r#"(footprint "R" (transform (translate 10 20) (rotate 0) (scale 0 1)))"#).unwrap();
    assert!(Place::of(&zero).is_err());

    // Non-uniform scale (2, 4) on a 90-degree footprint; pad at (1, 2) with 0 relative angle (at 1 2 90).
    let fp = sexpr::parse(r#"(footprint "R" (transform (translate 10 20) (rotate 90) (scale 2 4)))"#).unwrap();
    let place = Place::of(&fp).unwrap();
    let mut rect = sexpr::parse(r#"(pad "1" thru_hole rect (at 1 2 90) (size 1 2) (drill oval 0.5 1 (offset 0.25 0.5)) (layers "*.Cu") (padstack (mode custom) (layer "B.Cu" (shape rect) (size 1.5 1))))"#).unwrap();
    let was = Look::read(&rect, &place, &copper(&TWO));
    // Scaled local (2, 8) rotated +90 deg CCW (x' = x*c + y*s = 8, y' = -x*s + y*c = -2) around (10, 20).
    assert_eq!(was.at, [18., 18.]);
    assert_eq!(was.angle, 0.);
    assert_eq!(was.size, [2., 8.]);
    assert_eq!(was.hole, [1., 4.]);
    assert_eq!(was.offset, [0.5, 2.]);
    assert_eq!(was.layers[0].1.size, [3., 4.]);
    // Unchanged write preserves exact bytes.
    let before = rect.compact();
    was.write(&was, &mut rect, &place, &copper(&TWO));
    assert_eq!(rect.compact(), before);
    // Edit position, size, oval drill, offset, and back padstack face; verify inverse lib values.
    let mut now = was.clone();
    now.at = [14., 16.]; // delta (4, -4) -> unrotated (4, 4) -> unscaled (2, 1)
    now.size = [4., 12.]; // -> lib (2, 3)
    now.hole = [2., 6.]; // -> lib (1, 1.5)
    now.offset = [1., 1.]; // -> lib (0.5, 0.25)
    now.layers[0].1.size = [5., 8.]; // -> lib (2.5, 2)
    now.write(&was, &mut rect, &place, &copper(&TWO));
    let out = rect.compact();
    assert!(out.contains("(at 2 1 90)"), "{out}");
    assert!(out.contains("(size 2 3)"), "{out}");
    assert!(out.contains("(drill oval 1 1.5 (offset 0.5 0.25))"), "{out}");
    assert!(out.contains(r#"(layer "B.Cu" (shape rect) (size 2.5 2))"#), "{out}");

    // 90-degree pad relative angle on scale (2, 4): scaleInChildFrame swaps axes to (4, 2).
    let flat = Place { at: [0., 0.], turn: 0., scale: [2., 4.] };
    let mut turned_pad = sexpr::parse(r#"(pad "2" thru_hole rect (at 0 0 90) (size 1 2) (drill oval 0.5 1 (offset 0.25 0.5)) (layers "*.Cu"))"#).unwrap();
    let was = Look::read(&turned_pad, &flat, &copper(&TWO));
    assert_eq!(was.size, [4., 4.]);
    assert_eq!(was.hole, [2., 2.]);
    assert_eq!(was.offset, [1., 1.]);
    let mut now = was.clone();
    now.size = [8., 6.]; // -> lib (2, 3)
    now.write(&was, &mut turned_pad, &flat, &copper(&TWO));
    assert!(turned_pad.compact().contains("(size 2 3)"), "{}", turned_pad.compact());

    // Circular pad and circular drill use the uniform mean (|2| + |4|) / 2 = 3.
    let mut round = sexpr::parse(r#"(pad "3" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu"))"#).unwrap();
    let was = Look::read(&round, &flat, &copper(&TWO));
    assert_eq!(was.size, [3., 3.]);
    assert_eq!(was.hole, [1.5, 1.5]);
    let mut now = was.clone();
    now.size = [6., 6.];
    now.hole = [3., 3.];
    now.write(&was, &mut round, &flat, &copper(&TWO));
    let out = round.compact();
    assert!(out.contains("(size 2 2)") && out.contains("(drill 1)"), "{out}");

    // Switching circle <-> non-circle without changing displayed size rewrites lib size on non-uniform scale.
    let asym = Place { at: [0., 0.], turn: 0., scale: [2., 1.] };
    let mut flip_shape = sexpr::parse(r#"(pad "4" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu") (padstack (mode custom) (layer "B.Cu" (shape circle) (size 2 2))))"#).unwrap();
    let was = Look::read(&flip_shape, &asym, &copper(&TWO));
    assert_eq!(was.size, [3., 3.]);
    assert_eq!(was.layers[0].1.size, [3., 3.]);
    let mut to_rect = was.clone();
    to_rect.shape = 2; // rect, keeping displayed size (3, 3)
    to_rect.layers[0].1.shape = 2;
    to_rect.write(&was, &mut flip_shape, &asym, &copper(&TWO));
    let out = flip_shape.compact();
    assert!(out.contains("(size 1.5 3)"), "{out}");
    assert!(out.contains(r#"(layer "B.Cu" (shape rect) (size 1.5 3)"#), "{out}");
    let reopened = Look::read(&flip_shape, &asym, &copper(&TWO));
    assert_eq!(reopened.size, [3., 3.]);
    assert_eq!(reopened.layers[0].1.size, [3., 3.]);
    let mut back_to_circle = reopened.clone();
    back_to_circle.shape = CIRCLE;
    back_to_circle.layers[0].1.shape = CIRCLE;
    back_to_circle.write(&reopened, &mut flip_shape, &asym, &copper(&TWO));
    let out = flip_shape.compact();
    assert!(out.contains("(size 2 2)"), "{out}");
    assert!(out.contains(r#"(layer "B.Cu" (shape circle) (size 2 2)"#), "{out}");
}
