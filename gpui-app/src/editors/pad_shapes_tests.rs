use super::*;
use crate::editors::sexpr::parse;

fn cell(pad: &str, drawings: &str) -> Sexpr {
    parse(&format!(r#"(footprint "T" (version 20260206) (layer "F.Cu") {drawings} {pad} (group "g" (uuid "g") (members "a" "z")))"#)).unwrap()
}
fn pad(c: &Sexpr) -> &Sexpr {
    c.get("pad").unwrap()
}
fn apart(pad: &str) -> Apart {
    Apart { pad: pad.into(), own: vec![] }
}
fn line(from: XY, to: XY, layer: &str, id: &str) -> String {
    format!(r#"(fp_line (start {} {}) (end {} {}) (stroke (width 0.2) (type solid)) (layer "{layer}") (uuid "{id}"))"#, from[0], from[1], to[0], to[1])
}

#[test]
fn drawings_that_touch_a_pad_become_its_shapes() {
    let draw = [line([1., 2.], [3., 2.], "F.Cu", "a"), line([3., 2.], [3., 5.], "F.Cu", "b"), line([9., 9.], [8., 9.], "F.Cu", "far"), line([1., 2.], [3., 2.], "F.Mask", "mask")].concat();
    let mut c = cell(r#"(pad "1" smd rect (at 1 2 90) (size 1 0.5) (layers "F.Cu" "F.Mask") (uuid "p"))"#, &draw);
    // The second only reaches the first, not the pad.
    assert_eq!(put_together(&mut c, &apart("p")), Ok(2));
    assert_eq!(pad(&c).compact(), r#"(pad "1" smd custom (at 1 2 90) (size 1 0.5) (layers "F.Cu" "F.Mask") (options (clearance outline) (anchor rect)) (primitives (gr_line (start 0 0) (end 0 2) (width 0.2)) (gr_line (start 0 2) (end -3 2) (width 0.2))) (uuid "p"))"#);
    let left: Vec<String> = c.all("fp_line").map(|l| l.get("uuid").unwrap().arg(0)).collect();
    assert_eq!(left, ["far", "mask"]);
    assert_eq!(c.at(&["group", "members"]).unwrap().compact(), r#"(members "z")"#);
    // And back: the drawings lie where they were, the pad is what it was.
    let at = c.items().iter().position(|n| n.key() == "pad").unwrap();
    let parts = take_apart(&mut c, at).unwrap();
    assert_eq!((parts.pad.as_str(), parts.own.len()), ("p", 2));
    assert_eq!(pad(&c).compact(), r#"(pad "1" smd rect (at 1 2 90) (size 1 0.5) (layers "F.Cu" "F.Mask") (uuid "p"))"#);
    let back: Vec<[XY; 2]> = c.all("fp_line").filter(|l| l.get("layer").unwrap().arg(0) == "F.Cu").map(|l| [l.xy("start").unwrap(), l.xy("end").unwrap()]).collect();
    assert_eq!(back, [[[9., 9.], [8., 9.]], [[1., 2.], [3., 2.]], [[3., 2.], [3., 5.]]]);
}
#[test]
fn a_touching_edge_is_not_enough() {
    let mut c = cell(r#"(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (uuid "p"))"#, r#"(fp_rect (start 0.5 -0.5) (end 2 0.5) (stroke (width 0) (type solid)) (fill yes) (layer "F.Cu"))"#);
    assert_eq!(put_together(&mut c, &apart("p")), Ok(0));
    assert_eq!(pad(&c).arg(2), "rect");
    // For one that was part of the pad it is.
    let id = c.items().iter().position(|n| n.key() == "fp_rect").unwrap();
    c.items_mut()[id].set(list("uuid", [quote("own")]));
    assert_eq!(put_together(&mut c, &Apart { pad: "p".into(), own: vec!["own".into()] }), Ok(1));
}
#[test]
fn a_rounded_pad_becomes_a_round_anchor_and_a_polygon() {
    for (shape, area) in [("oval", 1. + std::f64::consts::PI / 4.), ("roundrect (roundrect_rratio 0.25)", 2. - (4. - std::f64::consts::PI) / 16.), ("roundrect (roundrect_rratio 0) (chamfer_ratio 0.2) (chamfer top_left bottom_right)", 2. - 0.04)] {
        let (word, rest) = shape.split_once(' ').unwrap_or((shape, ""));
        let mut c = cell(&format!(r#"(pad "1" thru_hole {word} (at 0 0) (size 2 1) (drill 0.4 (offset 0.5 0)) (layers "*.Cu") {rest} (uuid "p"))"#), &line([0., 0.], [0., 3.], "F.Cu", "a"));
        assert_eq!(put_together(&mut c, &apart("p")), Ok(1));
        let p = pad(&c);
        assert!(p.get("roundrect_rratio").is_none() && p.get("chamfer").is_none());
        assert_eq!((p.arg(2).as_str(), p.xy("size")), ("custom", Some([1., 1.])), "{shape}");
        assert_eq!(p.at(&["options", "anchor"]).unwrap().arg(0), "circle");
        let own = p.at(&["primitives", "gr_poly"]).unwrap();
        let v: Vec<XY> = own.get("pts").unwrap().all("xy").map(|p| [p.num(0).unwrap(), p.num(1).unwrap()]).collect();
        let found = (0..v.len()).map(|i| (v[i], v[(i + 1) % v.len()])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>().abs() / 2.;
        assert!((found - area).abs() < 0.02, "{shape}: {found} {area}");
        // About the middle of the shape, which is beside the hole.
        assert_eq!(p.at(&["primitives", "gr_line"]).unwrap().xy("start"), Some([-0.5, 0.]));
    }
}
#[test]
fn shapes_of_a_turned_pad_come_out_where_they_are_drawn() {
    let mut c = cell(r#"(pad "7" smd custom (at 4 3 30) (size 0.5 0.5) (layers "B.Cu" "B.Mask") (options (clearance outline) (anchor circle)) (primitives (gr_rect (start 0 0) (end 2 1) (width 0) (fill yes)) (gr_circle (center 1 0) (end 1.5 0) (width 0.1) (fill no)) (gr_bbox (start 0 0) (end 1 1))))"#, "");
    let before = pad_copper(pad(&c));
    let at = c.items().iter().position(|n| n.key() == "pad").unwrap();
    let name = take_apart(&mut c, at).unwrap();
    // The box of its number stays, and the pad has got an identity.
    assert_eq!(pad(&c).get("primitives").unwrap().compact(), "(primitives (gr_bbox (start 0 0) (end 1 1)))");
    assert_eq!(identity(pad(&c)), Some(name.pad.clone()));
    let (poly, circle) = (c.get("fp_poly").unwrap(), c.get("fp_circle").unwrap());
    assert!([poly, circle].iter().all(|n| n.get("layer").unwrap().arg(0) == "B.Cu"));
    let [x, y] = circle.xy("center").unwrap();
    assert!((x - 4.866025).abs() < 1e-5 && (y - 2.5).abs() < 1e-5, "{x} {y}");
    assert!(!is_filled(circle) && is_filled(poly));
    assert_eq!(put_together(&mut c, &name), Ok(2));
    assert_eq!(pad(&c).get("primitives").unwrap().items().len(), 4);
    let after = pad_copper(pad(&c));
    assert_eq!(before.len(), after.len());
    assert!(overlap(&before, &after, 0.));
}
#[test]
fn an_ellipse_becomes_a_polygon_and_a_text_stays() {
    let draw = r#"(fp_ellipse (center 0 0) (major_radius 2) (minor_radius 1) (rotation_angle 0) (stroke (width 0) (type solid)) (fill yes) (layer "F.Cu") (uuid "a")) (fp_text user "x" (at 0 0 0) (layer "F.Cu"))"#;
    let mut c = cell(r#"(pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu") (tstamp "p"))"#, draw);
    assert_eq!(put_together(&mut c, &apart("p")), Ok(1));
    assert!(c.get("fp_text").is_some() && pad(&c).at(&["primitives", "gr_poly"]).is_some_and(is_filled));
    assert!(take_apart(&mut c, 1).is_err() && put_together(&mut c, &apart("q")).is_err());
}
/// KICAD_FOOTPRINTS is a folder of `.pretty` libraries, KICAD_TEST_OUT an empty one. Writes every
/// footprint with custom pads as it was and taken apart and put together again, for KiCad to draw both.
#[test]
#[ignore = "requires KICAD_FOOTPRINTS and KICAD_TEST_OUT"]
fn real_custom_pads_come_back() {
    let [from, out] = ["KICAD_FOOTPRINTS", "KICAD_TEST_OUT"].map(|k| std::path::PathBuf::from(std::env::var_os(k).unwrap()));
    let [was, now, apart] = ["was.pretty", "now.pretty", "apart.pretty"].map(|n| out.join(n));
    [&was, &now, &apart].map(|d| std::fs::create_dir_all(d).unwrap());
    let (mut files, mut pads, mut whole) = (0, 0, 0);
    let mut all: Vec<_> = std::fs::read_dir(from).unwrap().flatten().filter_map(|l| std::fs::read_dir(l.path()).ok()).flatten().flatten().map(|f| f.path()).collect();
    all.sort();
    for path in all {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        if !text.contains("(primitives") {
            continue;
        }
        let first = parse(&text).unwrap();
        let (mut c, mut loose) = (first.clone(), first.clone());
        let custom = |c: &Sexpr| (0..c.items().len()).filter(|i| c.items()[*i].key() == "pad" && c.items()[*i].arg(2) == "custom").collect::<Vec<_>>();
        let mut all = true;
        // One by one, or a pad would take what came out of its neighbour.
        for nth in 0..custom(&first).len() {
            let at = custom(&c)[nth];
            let Ok(apart) = take_apart(&mut c, at) else { continue };
            all &= put_together(&mut c, &apart).unwrap() == apart.own.len();
            pads += 1;
        }
        while let Some(i) = custom(&loose).into_iter().find(|i| loose.items()[*i].get("primitives").is_some_and(|p| p.items()[1..].iter().any(|g| !matches!(g.key(), "gr_bbox" | "gr_vector")))) {
            take_apart(&mut loose, i).unwrap();
        }
        whole += usize::from(all);
        files += 1;
        for (dir, c) in [(&was, &first), (&now, &c), (&apart, &loose)] {
            std::fs::write(dir.join(path.file_name().unwrap()), c.compact()).unwrap();
        }
    }
    println!("note: {files} footprints, {pads} pads, all shapes taken back in {whole}");
}
