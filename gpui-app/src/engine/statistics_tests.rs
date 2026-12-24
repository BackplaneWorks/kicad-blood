use super::*;
use crate::engine::Document;
use core::prelude::v1::test;

const BOARD: &str = r#"(kicad_pcb (version 20250101) (general (thickness 1.6))
    (layers (0 "F.Cu" signal "Top") (2 "B.Cu" signal))
    (footprint "A" (layer "F.Cu") (at 10 10 90) (attr smd)
        (fp_rect (start -2 -1) (end 2 1) (stroke (width 0.05) (type solid)) (layer "F.CrtYd"))
        (pad "1" smd rect (at -1 0 90) (size 1 0.5) (layers "F.Cu"))
        (pad "2" thru_hole oval (at 1 0 90) (size 2 1) (drill oval 1.2 0.6) (layers "*.Cu") (property pad_prop_castellated)))
    (footprint "B" (layer "B.Cu") (at 30 10) (attr through_hole)
        (pad "" np_thru_hole circle (at 0 0) (size 3 3) (drill 3) (layers "*.Mask")))
    (footprint "C" (layer "F.Cu") (at 5 5))
    (segment (start 1 1) (end 5 1) (width 0.25) (layer "F.Cu") (net 1))
    (via blind (at 1 1) (size 0.6) (drill 0.3) (layers "B.Cu" "F.Cu") (net 1))
    (gr_line (start 0 0) (end 40 0) (layer "Edge.Cuts")) (gr_line (start 40 0) (end 40 20) (layer "Edge.Cuts"))
    (gr_line (start 40.005 20) (end 0 20) (layer "Edge.Cuts")) (gr_line (start 0 20) (end 0 0) (layer "Edge.Cuts"))
    (gr_rect (start 20 5) (end 22 7) (layer "Edge.Cuts")))"#;

fn counting(text: &str) -> Counting {
    let track = |a: XY, b: XY, net| Piece { shape: Shape::Line(a, b, 0.25), layer: 0, net, kind: KB_ITEM_TRACK, owner: net as u32, cut: false, bare: None };
    let copper = vec![track([1., 1.], [5., 1.], 1), track([1., 1.5], [5., 1.5], 2), track([5., 1.], [5., 0.9], 1)];
    Counting { text: text.as_bytes().to_vec(), copper, texts: HashMap::new(), pads: HashMap::new(), close: HashMap::new(), usual: 0.2 }
}

#[test]
fn a_board_is_counted() {
    let n = counting(BOARD).count(Options::default()).unwrap();
    assert_eq!(n.parts, [[0, 1], [1, 0], [1, 0]]);
    assert_eq!((n.pads, n.special, n.vias), ([1, 1, 0, 1, 0], [1, 0], [0, 1, 0, 0]));
    // The hole in the board counts only when holes are asked for.
    let [w, h, area] = n.outline.unwrap();
    assert!((w - 40.).abs() < 0.01 && h == 20. && (area - 800.).abs() < 0.2, "{w} {h} {area}");
    assert!((n.gap.unwrap() - 0.25).abs() < 1e-6);
    assert_eq!((n.track, n.drill, n.thickness), (Some(0.25), Some(0.3), 1.6));
    let cells: Vec<String> = n.drills.iter().map(|d| d.cells(Unit::Mm).join(" ")).collect();
    assert_eq!(cells, [
        "1 Slot 1.2000 mm 0.6000 mm PTH Pad Top B.Cu",
        "1 Round 3.0000 mm 3.0000 mm NPTH Pad N/A N/A",
        "1 Round 0.3000 mm 0.3000 mm PTH Via Top B.Cu",
    ]);
    let less = counting(BOARD).count(Options { padless: true, board_holes: true, copper_holes: true }).unwrap();
    assert_eq!(less.parts, [[0, 1], [1, 0], [0, 0]]);
    let gone = area - less.outline.unwrap()[2];
    let holes = 4. + 0.6 * 0.6 + PI * 0.09 + PI * 2.25 + PI * 0.0225;
    assert!((gone - holes).abs() < 1e-3, "{gone} {holes}");
    assert!(less.copper[0] < n.copper[0]);
}
/// Beside a via without copper of its own the hole is what counts.
#[test]
fn a_via_without_copper_is_as_wide_as_its_hole() {
    let mut c = counting(BOARD);
    c.copper.truncate(1);
    let via = Piece { shape: Shape::Circle([3., 1.5], 0.3, 0.), layer: 0, net: 2, kind: KB_ITEM_VIA, owner: 9, cut: false, bare: Some(0.15) };
    c.copper.push(via);
    assert!((narrowest(&c.copper).unwrap() - 0.225).abs() < 1e-6);
    c.copper.push(Piece { shape: Shape::Line([3., 1.5], [3., 4.], 0.2), layer: 0, net: 2, kind: KB_ITEM_TRACK, owner: 10, cut: false, bare: None });
    assert!((narrowest(&c.copper).unwrap() - 0.075).abs() < 1e-6);
}
#[test]
fn an_open_outline_has_no_size() {
    let n = counting(&BOARD.replace("40.005 20", "40.02 20")).count(Options::default()).unwrap();
    assert_eq!((n.outline, n.density()), (None, None));
    assert!(n.report(Unit::Mm, "p", "b").contains("- Dimensions: unknown\n- Area: unknown\n"));
}
#[test]
fn an_old_part_without_a_kind_is_through_hole() {
    let n = counting(&BOARD.replace("20250101", "20171130")).count(Options::default()).unwrap();
    assert_eq!(n.parts, [[1, 1], [1, 0], [0, 0]]);
}
#[test]
fn numbers_read_as_in_kicad() {
    assert_eq!(Unit::Mm.area(0.), "0.00 mm²");
    assert_eq!(Unit::Inch.length(1.6), "0.0630 in");
    assert_eq!(Unit::Inch.area(645.16), "1.000 in²");
    assert_eq!(Unit::Inch.area(0.), "0.000 in²");
    assert_eq!(Unit::Mm.area(7855.4), "7855.40 mm²");
    assert_eq!(Unit::Mm.area(4979.258), "4979.258 mm²");
    assert_eq!(Unit::Mm.length(1.6), "1.6000 mm");
    assert_eq!(Unit::Mm.length(0.00001), "1.000e-05 mm");
    assert_eq!(Unit::Mils.length(2.54), "100.00 mils");
    let rows = [["", "Front"], ["SMD:", "3"]].map(|r| r.map(String::from).to_vec());
    assert_eq!(table(&rows, true), "|      | Front |\n|------|-------|\n|SMD:  |     3 |\n");
}

#[test]
fn json_statistics_preserve_types_units_and_unknowns() {
    let report = |n: Statistics, unit| serde_json::from_str::<serde_json::Value>(&n.json_report(unit, "Ω", "b")).unwrap();
    let n = report(counting(BOARD).count(Options::default()).unwrap(), Unit::Inch);
    assert_eq!(n["metadata"]["project"], "Ω");
    assert_eq!(n["metadata"]["date"].as_str().unwrap().len(), 19);
    assert_eq!(n["components"]["total"], serde_json::json!({"front":2,"back":1,"total":3}));
    assert_eq!(n["board"]["height"], "0.7874 in");
    assert_eq!(n["board"]["front_footprint_density"], n["board"]["front_component_density"]);
    assert_eq!(n["drill_holes"][0]["plated"], true);
    assert_eq!(n["drill_holes"][1]["start_layer"], "N/A");
    assert_eq!(n["vias"]["blind"], 1);
    let empty = report(Statistics::default(), Unit::Mm);
    assert_eq!(empty["board"]["has_outline"], false);
    for field in ["width", "area", "min_track_width", "back_component_density", "front_footprint_density"] {
        assert_eq!(empty["board"].get(field), Some(&serde_json::Value::Null));
    }
}

/// Writes our report of every board, for a comparison with `kicad-cli pcb export stats`.
#[test]
#[ignore = "KICAD_TEST_BOARDS separated by colons, KICAD_TEST_OUT for the reports"]
fn reports_of_boards() {
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    for (i, path) in std::env::var("KICAD_TEST_BOARDS").unwrap().split(':').enumerate() {
        let path = Path::new(path);
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let mut doc = Document::open(path).unwrap();
        let counting = doc.counting().unwrap();
        for (k, on) in [("a", false), ("b", true)] {
            let start = std::time::Instant::now();
            let found = counting.count(Options { padless: on, board_holes: on, copper_holes: on }).unwrap();
            eprintln!("{i} {k} {name} {:.2?}", start.elapsed());
            for (u, unit) in [("mm", Unit::Mm), ("in", Unit::Inch)] {
                std::fs::write(out.join(format!("{i}{k}-{u}.json")), found.json_report(unit, &name, &name)).unwrap();
            }
            std::fs::write(out.join(format!("{i}{k}-in.txt")), found.report(Unit::Inch, &name, &name)).unwrap();
            std::fs::write(out.join(format!("{i}{k}.txt")), found.report(Unit::Mm, &name, &name)).unwrap();
        }
    }
}
