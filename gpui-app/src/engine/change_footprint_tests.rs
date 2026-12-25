//! Parts brought up to their libraries. KiCad's own library check judges the real boards.
use super::*;
use crate::editors::sexpr::parse;

const LIB: &str = r#"(footprint "R:R_0402" (layer "F.Cu") (descr "new") (attr smd) (property "Reference" "R**") (property "Value" "R_0402") (property "Height" "1")
    (fp_line (start 1 0) (end 0 0) (stroke (width 0.12) (type default)) (layer "F.SilkS") (uuid "n1"))
    (fp_rect (start -1 -1) (end 1 1) (width 0.05) (fill none) (layer "F.CrtYd") (uuid "n2"))
    (pad "1" smd rect (at -0.5 0 90) (size 0.6 0.5) (layers "F.Mask" "F.Cu" "F.Paste") (uuid "n3"))
    (pad "2" smd rect (at 0.5 0 90) (size 0.5 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (uuid "n4")) (model "a.step"))"#;

fn part(pads: &str, more: &str) -> Sexpr {
    parse(&format!(
        r#"(footprint "R:R_0402" (layer "F.Cu") (uuid "p") (transform (translate 10 20) (rotate 90) (scale 1 1)) (descr "old") (attr smd dnp)
    (property "Reference" "R7" (at 0 1 90)) (property "Value" "10k" (at 0 -1 90)) (path "/s/u") {more} {pads})"#
    ))
    .unwrap()
}
/// Pads and drawing alone.
const GENTLE: Taking = Taking {
    in_place: true, extra: false, layers: false, looks: false, places: false, words: false,
    attributes: false, clearances: false, models: false, scale: false,
};
const MODELS: Taking = Taking { models: true, ..GENTLE };
const SAME: &str = r#"(fp_line (start 0 0) (end 1 0) (stroke (width 0.12) (type solid)) (layer "F.SilkS") (uuid "o1"))"#;

fn planned(doc: &mut Document, ids: &[u64]) -> FootprintPlan {
    doc.footprint_shelf(ids, None).unwrap().plan(&|_| true, &Taking::usual(false))
}

#[test]
fn an_update_keeps_what_the_board_says() {
    let old = part(
        r#"(pad "1" smd rect (at -0.5 0 270) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (net "A") (uuid "o3"))
           (pad "2" smd rect (at 0.5 0 90) (size 0.4 0.4) (layers "F.Cu" "F.Mask" "F.Paste") (net "B") (pintype "passive") (clearance 0.3) (uuid "o4"))"#,
        SAME,
    );
    let Updated { part: Some(new), pads, .. } = updated(&old, &parse(LIB).unwrap(), &GENTLE).unwrap() else { panic!() };
    assert_eq!(pads, PadChanges::default());
    assert_eq!((said(&new, "Reference"), said(&new, "Value")), ("R7".into(), "10k".into()));
    assert_eq!(said(&new, "Height"), "1", "a field that only the library has");
    assert_eq!((word(&new, "descr"), word(&new, "path")), ("new".into(), "/s/u".into()));
    assert!(super::update_pcb::has(&new, "dnp"));
    // The line runs the other way round but is the same one. The outline is new.
    assert_eq!(new.all("fp_line").map(|l| word(l, "uuid")).collect::<Vec<_>>(), ["o1"]);
    assert_eq!(new.all("fp_rect").count(), 1);
    // Half a turn does not change a rectangle, so pad 1 stays as it was. Pad 2 grows on its net.
    let pads: Vec<_> = new.all("pad").collect();
    assert_eq!(pads.iter().map(|p| (word(p, "uuid"), word(p, "net"))).collect::<Vec<_>>(), [("o3".into(), "A".into()), ("o4".into(), "B".into())]);
    assert_eq!((pads[1].xy("size"), word(pads[1], "clearance"), word(pads[1], "pintype")), (Some([0.5, 0.5]), "0.3".into(), "passive".into()));
    assert!(updated(&new, &parse(LIB).unwrap(), &GENTLE).unwrap().part.is_none(), "a second update finds nothing");
}

#[test]
fn copper_stays_when_the_library_moves_its_origin() {
    let old = part(
        r#"(pad "1" smd rect (at 0 0 90) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (net "A") (uuid "o3"))
           (pad "2" smd rect (at 1 0 90) (size 0.5 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (net "B") (uuid "o4"))"#,
        "",
    );
    let Updated { part: Some(new), pads, .. } = updated(&old, &parse(LIB).unwrap(), &GENTLE).unwrap() else { panic!() };
    // Along the part's own x, which at 90 degrees points up on the board.
    let at = new.at(&["transform", "translate"]).unwrap();
    assert!((at.num(0).unwrap() - 10.).abs() < 1e-9 && (at.num(1).unwrap() - 19.5).abs() < 1e-9, "{}", at.compact());
    assert_eq!(property(&new, "Reference").unwrap().xy("at"), Some([-0.5, 1.]));
    assert_eq!(new.all("pad").map(|p| word(p, "net")).collect::<Vec<_>>(), ["A", "B"]);
    assert_eq!(pads, PadChanges::default());
}

/// The library's part now lies a quarter further round, and elsewhere. The part turns instead of its copper.
#[test]
fn copper_stays_when_the_library_turns() {
    let lib = LIB.replace("(at -0.5 0 90)", "(at 3 1.5 180)").replace("(at 0.5 0 90)", "(at 3 0.5 180)");
    let mut lib = parse(&lib).unwrap();
    lib.items_mut().insert(2, parse("(transform (translate 0 0) (rotate 90) (scale 1 1))").unwrap());
    let old = part(
        r#"(pad "1" smd rect (at -0.5 0 90) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (net "A") (uuid "o3"))
           (pad "2" smd rect (at 0.5 0 90) (size 0.5 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (net "B") (uuid "o4"))"#,
        "",
    );
    let board = |fp: &Sexpr| {
        let at = fp.at(&["transform", "translate"]).unwrap();
        let spot = |p: XY| turned_back(p, turn(fp));
        let mut out: Vec<_> = fp.all("pad").chain(fp.all("property")).filter_map(|p| Some((p.arg(0), spot(p.xy("at")?)))).collect();
        out.iter_mut().for_each(|p| p.1 = [0, 1].map(|i| ((p.1[i] + at.num(i).unwrap()) * 1e4).round() / 1e4));
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    let Updated { part: Some(new), pads, what } = updated(&old, &lib, &GENTLE).unwrap() else { panic!() };
    assert!(what.contains(&"place"));
    assert_eq!(pads, PadChanges::default());
    assert_eq!(turn(&new), 0., "{}", new.compact());
    assert_eq!(board(&new), board(&old));
    assert_eq!(new.all("pad").map(|p| word(p, "net")).collect::<Vec<_>>(), ["A", "B"]);
    // Otherwise the origin stays and the copper moves.
    let Updated { part: Some(new), pads, .. } = updated(&old, &lib, &Taking { in_place: false, ..GENTLE }).unwrap() else { panic!() };
    assert_eq!((turn(&new), pads.moved), (90., 2));
}

#[test]
fn each_choice_takes_its_own() {
    let text = |t: &str, at: &str, layer: &str, more: &str| parse(&format!(r#"(fp_text user "{t}" (at {at}) (layer {layer}) {more})"#)).unwrap();
    let old = text("mine", "1 2 0", r#""F.SilkS""#, "(hide yes) (effects (font (size 1 1) (thickness 0.1)))");
    let lib = text("yours", "3 4 180", r#""F.Fab" knockout"#, "(effects (font (size 2 2) (thickness 0.2)) (justify left))");
    let take = |how: Taking| {
        let mut what = BTreeSet::new();
        let new = retold(&old, &lib, &how, how.words, &mut what);
        (new.compact(), what.into_iter().collect::<Vec<_>>())
    };
    assert_eq!(take(GENTLE), (old.compact(), vec![]));
    assert_eq!(take(Taking { words: true, ..GENTLE }), (old.compact().replace("mine", "yours"), vec!["words of texts"]));
    let (new, what) = take(Taking { layers: true, ..GENTLE });
    assert!(new.contains(r#"(layer "F.Fab")"#) && !new.contains("hide") && what == ["layers of texts"], "{new}");
    // Texts that stand on their head are turned, and aligned the other way when their looks come too.
    let (new, what) = take(Taking { looks: true, ..GENTLE });
    assert!(new.contains(r#"(at 1 2 0) (layer "F.SilkS" knockout) (hide yes)"#) && new.contains("(size 2 2)") && new.contains("(justify right)") && what == ["looks of texts"], "{new}");
    let (new, what) = take(Taking { places: true, ..GENTLE });
    assert!(new.contains("(at 3 4 0)") && new.contains("(size 1 1)") && what == ["places of texts"], "{new}");
}

#[test]
fn clearances_attributes_and_spare_texts() {
    let pad = |more: &str| format!(r#"(pad "1" smd rect (at -0.5 0 90) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste") {more})"#);
    let old = part(&pad(r#"(net "A") (clearance 0.3) (thermal_bridge_angle 90) (uuid "o3")"#), r#"(property "MPN" "X" (at 0 0 0)) (fp_text user "note" (at 0 0 0) (layer "F.Fab"))"#);
    let lib = parse(&format!(r#"(footprint "R:R_0402" (layer "F.Cu") (descr "old") (attr smd) {})"#, pad(r#"(uuid "n3")"#))).unwrap();
    let take = |how: Taking| updated(&old, &lib, &how).unwrap();
    assert!(take(GENTLE).part.is_none());
    let new = take(Taking { clearances: true, ..GENTLE });
    assert_eq!(new.what, ["clearances"]);
    let new = new.part.unwrap();
    assert!(new.get("pad").unwrap().get("clearance").is_none() && word(new.get("pad").unwrap(), "net") == "A");
    let new = take(Taking { attributes: true, ..GENTLE });
    assert!(new.what == ["attributes"] && !super::update_pcb::has(&new.part.unwrap(), "dnp"));
    let new = take(Taking { extra: true, ..GENTLE });
    assert_eq!(new.what, ["texts that go away"]);
    let new = new.part.unwrap();
    assert_eq!((new.all("property").count(), new.all("fp_text").count()), (2, 0));
}

/// The bottom of a pad has a gap and a zone connection of its own, and the library makes that side larger.
#[test]
fn clearances_of_a_pads_layers() {
    let pad = |size: &str, own: &str| format!(
        r#"(pad "1" thru_hole circle (at 0 0 90) (size 1 1) (drill 0.5) (layers "*.Cu" "*.Mask") (padstack (mode front_inner_back) (layer "Inner" (shape circle) (size 1 1)) (layer "B.Cu" (shape circle) (size {size} {size}) {own})) (uuid "o3"))"#);
    let of = |fp: &Sexpr| {
        let l = fp.at(&["pad", "padstack"]).unwrap().all("layer").nth(1).unwrap().clone();
        (l.xy("size").unwrap()[0], word(&l, "thermal_gap"), word(&l, "zone_connect"), fp.at(&["pad", "padstack"]).unwrap().all("layer").next().unwrap().get("thermal_gap").is_some())
    };
    let old = part(&pad("1", "(thermal_gap 0.42) (zone_connect 1)"), "");
    let lib = |size: &str, own: &str| parse(&format!(r#"(footprint "R:R_0402" (layer "F.Cu") (descr "old") (attr smd) {})"#, pad(size, own))).unwrap();
    let on = Taking { clearances: true, ..GENTLE };
    let take = |lib: &Sexpr, how: Taking| updated(&old, lib, &how).unwrap();
    let bigger = lib("1.5", "(thermal_gap 0.2)");
    assert_eq!(of(&take(&bigger, GENTLE).part.unwrap()), (1.5, "0.42".into(), "1".into(), false));
    assert_eq!(of(&take(&bigger, on).part.unwrap()), (1.5, "0.2".into(), String::new(), false));
    // A layer's distance to other copper is not among what KiCad keeps.
    let far = |fp: &Sexpr| word(fp.at(&["pad", "padstack"]).unwrap().all("layer").nth(1).unwrap(), "clearance");
    let wide = lib("1.5", "(clearance 0.7)");
    assert_eq!([GENTLE, on].map(|how| far(&take(&wide, how).part.unwrap())), ["0.7", "0.7"]);
    // Nothing but the gap differs.
    let gap = lib("1", "(thermal_gap 0.2)");
    assert!(take(&gap, GENTLE).part.is_none());
    let new = take(&gap, on);
    assert_eq!(new.what, ["clearances"]);
    let new = new.part.unwrap();
    assert_eq!(of(&new), (1., "0.2".into(), String::new(), false));
    assert!(updated(&new, &gap, &on).unwrap().part.is_none());
    // A pad that was one shape on all layers hands its own to each of them.
    let mut plain = old.clone();
    let p = plain.get_mut("pad").unwrap().items_mut();
    p.retain(|c| c.key() != "padstack");
    p.push(parse("(thermal_gap 0.3)").unwrap());
    assert_eq!(of(&updated(&plain, &bigger, &GENTLE).unwrap().part.unwrap()), (1.5, "0.3".into(), String::new(), true));
}

/// They are in board coordinates in both files, and the library's origin is 0, 0.
#[test]
fn dimensions_and_barcodes_are_compared_where_the_part_is() {
    let barcode = |at: &str, id: &str| format!(r#"(barcode (at {at}) (layer "F.SilkS") (size 3 3) (text "A") (uuid "{id}"))"#);
    let measure = |pts: &str, id: &str| format!(r#"(dimension (type center) (layer "F.Fab") (uuid "{id}") (pts {pts}) (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (extension_offset 0)))"#);
    let old = part("", &(barcode("11 18 90", "b1") + &measure("(xy 10 20) (xy 11 19)", "d1")));
    let library = |x: f64| {
        let mut new = parse(&format!(r#"(footprint "R:R_0402" (layer "F.Cu") (descr "old") (attr smd) {} {})"#, barcode(&format!("{x} 1 0"), "b2"), measure("(xy 0 0) (xy 1 1)", "d2"))).unwrap();
        board_edits::carry(&mut new, [0.; 2], 90., [0.; 2]).unwrap();
        new
    };
    assert!(updated(&old, &library(2.), &GENTLE).unwrap().part.is_none());
    let new = updated(&old, &library(3.), &GENTLE).unwrap().part.unwrap();
    assert_eq!((new.get("barcode").unwrap().xy("at"), word(new.get("dimension").unwrap(), "uuid")), (Some([11., 17.]), "d1".into()));
}

#[test]
fn pads_come_and_go() {
    let old = part(
        r#"(pad "1" smd rect (at -0.5 0 90) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (net "A") (uuid "o3"))
           (pad "3" smd rect (at 0.5 0 90) (size 0.5 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (net "B") (uuid "o4"))"#,
        SAME,
    );
    let Updated { part: Some(new), pads, .. } = updated(&old, &parse(LIB).unwrap(), &GENTLE).unwrap() else { panic!() };
    assert_eq!(pads, PadChanges { moved: 0, added: 1, removed: 1 });
    assert_eq!(new.all("pad").map(|p| (p.arg(0), word(p, "net"))).collect::<Vec<_>>(), [("1".into(), "A".into()), ("2".into(), String::new())]);
}

#[test]
fn a_turned_rectangle_is_still_one_and_a_model_is_only_changed_when_asked() {
    let corners = "(xy -1 -1) (xy -1 1) (xy 1 1) (xy 1 -1)";
    let old = part(
        r#"(pad "1" smd rect (at -0.5 0 90) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (uuid "o3"))
           (pad "2" smd rect (at 0.5 0 90) (size 0.5 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (uuid "o4")) (model "red.step")"#,
        &format!(r#"{SAME} (fp_poly (pts {corners}) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd") (uuid "o2"))"#),
    );
    let lib = parse(LIB).unwrap();
    let old = updated(&old, &lib, &GENTLE).unwrap();
    assert_eq!(old.what, ["new texts"]);
    let old = old.part.unwrap();
    assert!(updated(&old, &lib, &GENTLE).unwrap().part.is_none());
    let chosen = updated(&old, &lib, &MODELS).unwrap();
    assert_eq!((chosen.what, word(&chosen.part.unwrap(), "model")), (vec!["3D models"], "a.step".into()));
}

/// The board's things keep their ids, so the library's groups come to name those.
#[test]
fn groups_come_from_the_library() {
    let pads = r#"(pad "1" smd rect (at -0.5 0 90) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (net "A") (uuid "o3"))
        (pad "2" smd rect (at 0.5 0 90) (size 0.4 0.4) (layers "F.Cu" "F.Mask" "F.Paste") (net "B") (uuid "o4"))"#;
    let lib = |groups: &str| parse(&LIB.replace("(model", &format!("{groups} (model"))).unwrap();
    let of = |fp: &Sexpr| fp.all("group").map(|g| (g.arg(0), g.get("members").unwrap().items()[1..].iter().map(Sexpr::text).collect::<Vec<_>>())).collect::<Vec<_>>();
    let new = lib(r#"(group "in" (uuid "g1") (members "n1" "n3")) (group "out" (uuid "g2") (members "g1" "n2" "n4" "nowhere"))"#);
    // A line that stays, a pad that stays, one that grows on its net, and an outline that is new.
    let Updated { part: Some(first), what, .. } = updated(&part(pads, SAME), &new, &GENTLE).unwrap() else { panic!() };
    assert_eq!(of(&first), [("in".into(), vec!["o1".to_owned(), "o3".into()]), ("out".into(), vec!["g1".into(), "n2".into(), "o4".into()])]);
    assert!(what.contains(&"groups"));
    // The same groups under other ids are the same.
    let again = lib(r#"(group "out" (uuid "h2") (members "h1" "n2" "n4")) (group "in" (uuid "h1") (members "n1" "n3"))"#);
    assert!(updated(&first, &again, &GENTLE).unwrap().part.is_none());
    // A member less, then none at all.
    let Updated { part: Some(less), what, .. } = updated(&first, &lib(r#"(group "in" (uuid "k1") (members "n1"))"#), &GENTLE).unwrap() else { panic!() };
    assert_eq!((of(&less), what), (vec![("in".into(), vec!["o1".to_owned()])], vec!["groups"]));
    let Updated { part: Some(none), .. } = updated(&less, &lib(""), &GENTLE).unwrap() else { panic!() };
    assert!(of(&none).is_empty());
}

/// KiCad's own Pico has seven groups. KICAD_TEST_OUT gets the board, for KiCad to read.
#[test]
#[ignore = "requires KiCad's footprint libraries and the real Blood library"]
fn a_part_with_groups_is_placed_and_updated() {
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("pico.kicad_pcb");
    std::fs::write(&out, r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)))"#).unwrap();
    let mut doc = Document::open(&out).unwrap();
    let lib = "Module:RaspberryPi_Pico_SMD_HandSolder";
    let part = |doc: &mut Document| parse(&doc.text().unwrap()).unwrap().get("footprint").unwrap().clone();
    let check = |fp: &Sexpr, most: Option<Vec<usize>>| {
        let there: BTreeSet<String> = fp.items().iter().filter(|c| c.key() != "footprint").map(|c| word(c, "uuid")).collect();
        let mut sizes: Vec<usize> = vec![];
        for g in fp.all("group") {
            let m = g.get("members").unwrap();
            assert!(m.items()[1..].iter().all(|m| there.contains(&m.text())), "{}", g.compact());
            sizes.push(m.items().len() - 1);
        }
        sizes.sort();
        assert_eq!(sizes.len(), 7);
        most.inspect(|w| assert_eq!(*w, sizes));
        sizes
    };
    let ids = doc.apply(&Edit::PlaceFootprint { lib_id: lib.into(), at: [100., 100.], angle: 90. }).unwrap();
    let sizes = check(&part(&mut doc), None);
    println!("note: members {sizes:?}");
    let plan = planned(&mut doc, &ids);
    assert!(plan.lines.is_empty() && plan.skipped.is_empty(), "{:?} {:?}", plan.lines, plan.skipped);
    // To another and back, with its groups.
    doc.apply(&Edit::RenewFootprints { ids: ids.clone(), to: Some("Resistor_SMD:R_0603_1608Metric".into()), how: Taking::usual(true) }).unwrap();
    assert!(part(&mut doc).get("group").is_none());
    doc.apply(&Edit::RenewFootprints { ids: ids.clone(), to: Some(lib.into()), how: Taking::usual(true) }).unwrap();
    check(&part(&mut doc), Some(sizes));
    doc.save().unwrap();
}

/// Four copies, two of them on the back, get an old library's nested groups and a pad that is new.
#[test]
#[ignore = "requires the real Blood library"]
fn copies_share_no_ids() {
    let folder = std::env::temp_dir().join(format!("copies-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("T.pretty")).unwrap();
    std::fs::write(folder.join("fp-lib-table"), r#"(fp_lib_table (version 7) (lib (name "T")(type "KiCad")(uri "${KIPRJMOD}/T.pretty")(options "")(descr "")))"#).unwrap();
    let pad = |n: u32, x: u32| format!(r#"(pad "{n}" smd rect (at {x} 0) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste") (tstamp "0000000{n}-0000-4000-8000-000000000000"))"#);
    let lib = |more: &str| std::fs::write(folder.join("T.pretty/P.kicad_mod"), format!(r#"(footprint "P" (version 20221018) (generator pcbnew) (layer "F.Cu") (attr smd) (fp_text reference "REF**" (at 0 -2) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15)))) {}{more})"#, pad(1, 0))).unwrap();
    lib("");
    let at = folder.join("x.kicad_pcb");
    std::fs::write(&at, r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (13 "F.Paste" user) (15 "B.Paste" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)))"#).unwrap();
    let mut doc = Document::open(&at).unwrap();
    let ids: Vec<u64> = (0..4).flat_map(|i| doc.apply(&Edit::PlaceFootprint { lib_id: "T:P".into(), at: [10. * f64::from(i), 10.], angle: 0. }).unwrap()).collect();
    doc.apply(&Edit::Flip { ids: ids[2..].to_vec(), center: [25., 10.], mirror: crate::editors::tools::Mirror::Horizontal }).unwrap();
    let group = |id: &str, name: &str, members: &str| format!(r#"(group "{name}" (id "{id}") (members {members}))"#);
    let ones = ["10000000-0000-4000-8000-000000000001", "10000000-0000-4000-8000-000000000002"];
    let pads = r#""00000001-0000-4000-8000-000000000000" "00000002-0000-4000-8000-000000000000""#;
    lib(&(pad(2, 2) + &group(ones[0], "in", pads) + &group(ones[1], "out", &format!("\"{}\"", ones[0]))));
    assert_eq!(planned(&mut doc, &[]).lines.len(), 4);
    doc.apply(&Edit::RenewFootprints { ids: vec![], to: None, how: Taking::usual(false) }).unwrap();
    // One more, straight from the library.
    doc.apply(&Edit::PlaceFootprint { lib_id: "T:P".into(), at: [60., 10.], angle: 0. }).unwrap();
    let board = parse(&doc.text().unwrap()).unwrap();
    let mut seen = BTreeSet::new();
    for fp in board.all("footprint") {
        let own: BTreeSet<String> = fp.items()[2..].iter().filter(|c| !matches!(c.key(), "uuid" | "tstamp") && c.get("uuid").is_some()).map(|c| word(c, "uuid")).collect();
        let group = |name: &str| fp.all("group").find(|g| g.arg(0) == name).unwrap();
        let members = |name: &str| group(name).get("members").unwrap().items()[1..].iter().map(Sexpr::text).collect::<BTreeSet<_>>();
        assert_eq!(members("in"), fp.all("pad").map(|p| word(p, "uuid")).collect(), "{}", fp.compact());
        assert_eq!(members("out"), BTreeSet::from([word(group("in"), "uuid")]));
        assert!(own.iter().all(|u| seen.insert(u.clone())), "an id twice");
    }
    assert_eq!(board.all("footprint").count(), 5);
    assert!(planned(&mut doc, &[]).lines.is_empty());
    std::fs::remove_dir_all(&folder).unwrap();
}

/// `edits:` lines for what differs. The updated board is saved, for KiCad to judge. KICAD_TEST_ALL ticks everything.
/// With KICAD_TEST_FROM and KICAD_TEST_TO the parts of one footprint get another.
#[test]
#[ignore = "requires KICAD_TEST_BOARD beside its libraries, and the real Blood library"]
fn a_board_follows_its_libraries() {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let all = std::env::var_os("KICAD_TEST_ALL").is_some();
    let (from, to) = (std::env::var("KICAD_TEST_FROM").ok(), std::env::var("KICAD_TEST_TO").ok());
    let how = Taking { extra: all, ..Taking::usual(all || to.is_some()) };
    let meant = |p: &Placed| from.as_ref().is_none_or(|f| *f == p.footprint());
    let mut doc = Document::open(&board).unwrap();
    let before = doc.text().unwrap();
    let began = std::time::Instant::now();
    let shelf = doc.footprint_shelf(&[], to.as_deref()).unwrap();
    let read = began.elapsed();
    let plan = shelf.plan(&meant, &how);
    println!("note: {} of {} parts, read in {read:?}, compared in {:?}", plan.lines.len(), plan.parts, began.elapsed() - read);
    for l in &plan.lines {
        println!("edits: {} {} {:?} {:?}", l.reference, l.footprint, l.what, l.pads);
    }
    for (why, who) in &plan.skipped {
        println!("note: {why}: {}", who.join(" "));
    }
    if plan.lines.is_empty() {
        return;
    }
    doc.apply(&Edit::RenewFootprints { ids: plan.lines.iter().map(|l| l.id).collect(), to: to.clone(), how }).unwrap();
    let after = doc.text().unwrap();
    let again = doc.footprint_shelf(&[], to.as_deref()).unwrap().plan(&meant, &how).lines;
    assert!(again.is_empty(), "a second update finds nothing, not {again:?}");
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before, "undo gives the board back");
    doc.redo().unwrap();
    assert!(doc.text().unwrap() == after);
    doc.save().unwrap();
}

/// Four chip parts take the next size, one of them on the back. KiCad reads the saved board afterwards.
#[test]
#[ignore = "requires KICAD_TEST_BOARD beside its libraries, and the real Blood library"]
fn parts_take_another_footprint() {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let mut doc = Document::open(&board).unwrap();
    let before = doc.text().unwrap();
    let parts = parse(&before).unwrap();
    let mut ids = vec![];
    for back in [true, false] {
        for fp in parts.all("footprint").filter(|f| f.arg(0).contains("_0402_1005") && on_back(f) == back).take(2 + 2 * usize::from(!back) - ids.len()) {
            ids.push(doc.find(&word(fp, "uuid")).unwrap());
        }
    }
    let lib = "Resistor_SMD:R_0603_1608Metric";
    doc.apply(&Edit::RenewFootprints { ids: ids.clone(), to: Some(lib.into()), how: Taking::usual(true) }).unwrap();
    let after = doc.text().unwrap();
    let now = parse(&after).unwrap();
    let ties = |f: &Sexpr| {
        let mut nets: Vec<_> = f.all("pad").map(|p| (p.arg(0), word(p, "net"), word(p, "uuid"))).collect();
        nets.sort();
        let field = |k: &str| said(f, k);
        (nets, field("Reference"), field("Value"), field("MPN"), word(f, "path"), word(f, "sheetname"), on_back(f), turn(f).to_bits(), f.at(&["transform", "translate"]).map(Sexpr::compact))
    };
    let mut seen = 0;
    for new in now.all("footprint").filter(|f| f.arg(0) == lib) {
        let old = parts.all("footprint").find(|f| word(f, "uuid") == word(new, "uuid")).unwrap();
        if old.arg(0) != lib {
            assert_eq!(ties(old), ties(new));
            println!("edits: {} back={}", said(new, "Reference"), on_back(new));
            seen += 1;
        }
    }
    assert_eq!(seen, ids.len());
    assert!(doc.apply(&Edit::RenewFootprints { ids, to: Some(lib.into()), how: Taking::usual(true) }).unwrap_err().starts_with("Already"));
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
    doc.redo().unwrap();
    assert!(doc.text().unwrap() == after);
    doc.save().unwrap();
}

/// Fields that read like a mark of the file keep their words.
#[test]
fn a_value_that_reads_hide_or_unlocked_stays() {
    for word in ["hide", "unlocked"] {
        let field = |rest: &str, size: &str| parse(&format!(r#"(property "Value" "{word}" (at 1 2 0{rest}) (layer "F.Fab") (effects (font (size {size} 1))))"#)).unwrap();
        let (old, lib) = (field(" unlocked", "1"), field("", "2"));
        let how = Taking { looks: true, layers: true, ..Taking::usual(true) };
        let mut lib = lib;
        lib.set(crate::editors::sexpr::list("layer", [crate::editors::sexpr::quote("F.SilkS")]));
        let new = retold(&old, &lib, &how, false, &mut Default::default());
        assert_eq!((new.arg(1).as_str(), new.get("layer").unwrap().arg(0).as_str(), is_free(&new)), (word, "F.SilkS", false));
        assert_eq!(new.at(&["effects", "font", "size"]).unwrap().num(0), Some(2.));
        // With its place alone it goes on turning on its head, and the other way round.
        let how = Taking { places: true, looks: false, layers: false, ..Taking::usual(true) };
        let mut there = lib.clone();
        there.set(crate::editors::sexpr::list("at", [3., 4., 0.].map(crate::editors::sexpr::num)));
        let new = retold(&old, &there, &how, false, &mut Default::default());
        assert_eq!((new.xy("at"), is_free(&new)), (Some([3., 4.]), true));
        assert!(!is_free(&retold(&there, &old, &how, false, &mut Default::default())));
    }
}
