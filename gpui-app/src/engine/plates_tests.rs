use super::*;
use crate::editors::sexpr;

fn of(n: &Sexpr, key: &str) -> String {
    properties(n).into_iter().find(|p| p.0 == key).map(|p| p.1).unwrap_or_default()
}

#[test]
fn a_barcode_keeps_to_its_sort() {
    let mut n = sexpr::parse(r#"(barcode (at 1 2 90) (layer "F.Cu") (size 10 12) (text "a") (text_height 1) (type qr) (ecc_level H) (hide no) (knockout no) (uuid "u"))"#).unwrap();
    assert_eq!((of(&n, "Barcode type"), of(&n, "Error correction"), of(&n, "Margin X")), ("QR code".into(), "H (high)".into(), String::new()));
    assert!(set(&mut n, "Barcode type", "Micro QR code").unwrap());
    assert_eq!(of(&n, "Error correction"), "Q (quartile)");
    assert!(set(&mut n, "Error correction", "H (high)").is_err());
    set(&mut n, "Width", "8 mm").unwrap();
    assert_eq!((of(&n, "Width"), of(&n, "Height")), ("8".into(), "8".into()));
    set(&mut n, "Barcode type", "code128").unwrap();
    assert!(n.get("ecc_level").is_none() && set(&mut n, "Error correction", "L").is_err());
    set(&mut n, "Height", "3").unwrap();
    assert_eq!((of(&n, "Width"), of(&n, "Height")), ("8".into(), "3".into()));
    set(&mut n, "Show text", "no").unwrap();
    set(&mut n, "Knockout", "yes").unwrap();
    set(&mut n, "Margin Y", "0.2").unwrap();
    assert_eq!((of(&n, "Margin X"), of(&n, "Margin Y")), ("0".into(), "1".into()));
    set(&mut n, "Barcode type", "QR code").unwrap();
    let order: Vec<_> = n.items()[1..].iter().map(|c| c.key().to_owned()).collect();
    assert_eq!(order, ["at", "layer", "size", "text", "text_height", "type", "ecc_level", "hide", "knockout", "margins", "uuid"]);
    assert!(set(&mut n, "Text", "").is_err() && set(&mut n, "Barcode type", "EAN").is_err() && !set(&mut n, "X", "3").unwrap());
}

#[test]
fn the_cells_of_a_table_go_by_column_and_row() {
    assert_eq!([(0, 3), (5, 3), (27, 30), (702, 703)].map(|(i, n)| address(i, n)), ["A1", "C2", "AB1", "AAA1"]);
    let cell = |s: &str, x: i32, span: &str| format!(r#"(table_cell "{s}" (start {x} 0) (end {} 4) (span {span}) (layer "F.Cu") (effects (font (size 1 1))))"#, x + 10);
    let mut n = sexpr::parse(&format!(
        r#"(table (layer "F.Cu") (column_count 3) (border (external yes) (header no) (stroke (width 0.2))) (separators (rows yes) (cols no) (stroke (width 0.1))) (column_widths 10 10 12) (row_heights 4) (cells {} {} {}))"#,
        cell("one", 0, "2 1"), cell("", 10, "0 0"), cell("two", 20, "1 1"))).unwrap();
    assert_eq!((of(&n, "A1"), of(&n, "B1"), of(&n, "C1"), of(&n, "Outer border"), of(&n, "Row lines")), ("one".into(), String::new(), "two".into(), "yes".into(), "yes".into()));
    assert!(properties(&n).iter().all(|p| p.0 != "B1"), "a covered cell has nothing to say");
    assert!(set(&mut n, "C1", "2 \"x\"").unwrap() && set(&mut n, "Header line", "yes").unwrap() && !set(&mut n, "D1", "x").unwrap());
    assert_eq!((of(&n, "C1"), of(&n, "Header line")), ("2 \"x\"".into(), "yes".into()));
    flip(&mut n);
    let all: Vec<_> = cells(&n).iter().map(|c| c.arg(0)).collect();
    assert_eq!(all, ["2 \"x\"", "one", ""], "the last column first, and a wide cell before what it covers");
    assert_eq!(n.get("column_widths").unwrap().num(0), Some(12.));
    assert!(cells(&n)[0].compact().contains("(justify mirror)"));
}

/// What KiCad 10.99 wrote for the same clicks, without the ids.
#[test]
fn new_ones_are_as_kicad_makes_them() {
    let made = |what, ends, text: &str, cells| {
        let n = make("F.Cu", what, ends, text, 1.5, 0.3, 0.2, cells).unwrap().compact();
        let mut parts = n.split("(uuid \"");
        let first = parts.next().unwrap().to_owned();
        parts.fold(first, |all, p| all + p.split_once(") ").map_or(p.trim_start_matches(|c| c != ')').trim_start_matches(')'), |p| p.1))
    };
    let flat = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(
        flat(&made(Plate::TextBox, [[118.52, 71.78], [49.52, 37.28]], "words", [1, 1])),
        r#"(gr_text_box "words" (start 49.52 37.28) (end 118.52 71.78) (margins 1.0025 1.0025 1.0025 1.0025) (layer "F.Cu") (effects (font (size 1.5 1.5) (thickness 0.3)) (justify left top)) (border yes) (stroke (width 0.2) (type solid)) (knockout no))"#
    );
    assert_eq!(
        flat(&made(Plate::Barcode, [[98.52, 138.28], [138.52, 178.28]], "hello", [1, 1])).trim_end_matches([' ', ')']),
        r#"(barcode (at 118.52 158.28 0) (layer "F.Cu") (size 40 40) (text "hello") (text_height 1.5) (type qr) (ecc_level L) (hide no) (knockout no"#
    );
    let table = make("B.Cu", Plate::Table, [[49.52, 37.28], [157.52, 100.28]], "", 1.5, 0.3, 0.2, [4, 14]).unwrap();
    assert_eq!((cells(&table).len(), of(&table, "Header line").as_str()), (56, "yes"));
    let second = cells(&table)[1];
    assert_eq!((second.xy("start"), second.xy("end")), (Some([76.52, 37.28]), Some([103.52, 41.78])));
    assert!(second.compact().contains("(justify left mirror)"));
    assert!(make("F.Cu", Plate::Barcode, [[0., 0.], [40., 40.]], "", 1., 0.1, 0.1, [1, 1]).is_err());
}

#[test]
fn table_sizes_respect_spans_and_each_editors_anchor() {
    let ends = [[10., 20.], [40., 30.]];
    let mut t = sheet_plate(Plate::Table, ends, "", 1.27, 0., [3, 2]).unwrap();
    let mut cells_here = cells_mut(&mut t);
    cells_here[0].set(list("span", [atom("2"), atom("1")]));
    cells_here[1].set(list("span", [atom("0"), atom("0")]));
    assert!(set(&mut t, "Width B", "500 mil").unwrap());
    assert!(set(&mut t, "Height 1", "8").unwrap());
    assert_eq!(of(&t, "Width B"), "12.7");
    assert_eq!(cells(&t)[0].xy("size"), Some([22.7, 8.]));
    assert_eq!(cells(&t)[5].xy("at"), Some([32.7, 28.]));
    let saved = t.clone();
    assert!(set(&mut t, "Height 1", "-1").is_err());
    assert_eq!(saved, t);

    let mut b = make("F.Cu", Plate::Table, ends, "", 1.27, 0.2, 0.1, [3, 2]).unwrap();
    for cell in cells_mut(&mut b) {
        cell.set(list("angle", [num(90.)]));
    }
    assert!(set(&mut b, "Width A", "14").unwrap());
    assert_eq!(cells(&b)[0].xy("start"), Some([8., 20.]));
    assert_eq!(cells(&b)[0].xy("end"), Some([22., 25.]));
    assert_eq!(cells(&b)[1].xy("start"), Some([10., 8.]));
    assert_eq!(cells(&b)[3].xy("start"), Some([13., 20.]));
}

#[test]
#[ignore = "KICAD_TEST_BOARD and KICAD_TEST_SHEET, real Blood library"]
fn table_sizes_undo() {
    for key in ["KICAD_TEST_BOARD", "KICAD_TEST_SHEET"] {
        let path = PathBuf::from(std::env::var_os(key).unwrap());
        let mut doc = Document::open(&path).unwrap();
        let before = doc.text().unwrap();
        let id = doc
            .apply(&Edit::Plate {
                layer: "F.SilkS".into(),
                what: Plate::Table,
                ends: [[10., 20.], [50., 32.]],
                text: String::new(),
                height: 1.27,
                pen: 0.15,
                width: 0.15,
                cells: [2, 3],
            })
            .unwrap()[0];
        for (k, v) in [("Width B", "32"), ("Height 2", "6")] {
            doc.apply(&Edit::SetProperty { id, key: k.into(), value: v.into() }).unwrap();
            assert!(doc.properties(id).unwrap().iter().any(|(name, value, _)| name == k && value == v));
        }
        for (action, value) in [("Merge range", "A1:B2"), ("Split cell", "A1")] {
            doc.apply(&Edit::SetProperty { id, key: action.into(), value: value.into() }).unwrap();
            let props = doc.properties(id).unwrap();
            assert_eq!(props.iter().any(|(name, _, _)| name == "B2"), action == "Split cell");
        }
        for _ in 0..5 {
            doc.undo().unwrap();
        }
        assert!(doc.text().unwrap() == before);
    }
}

#[test]
fn merge_and_split_keep_cell_ids_and_all_words_in_reading_order() {
    let ends = [[10., 20.], [40., 32.]];
    for mut table in [
        sheet_plate(Plate::Table, ends, "", 1.27, 0., [3, 3]).unwrap(),
        make("F.Cu", Plate::Table, ends, "", 1.27, 0.2, 0.1, [3, 3]).unwrap(),
    ] {
        let ids = |t: &Sexpr| cells(t).iter().map(|cell| cell.get("uuid").unwrap().arg(0)).collect::<Vec<_>>();
        let original = ids(&table);
        for (name, value) in [("A1", "±5 V"), ("B1", "Ω"), ("B2", "gain")] {
            assert!(set(&mut table, name, value).unwrap());
        }
        assert!(set(&mut table, "Merge range", "b2 : A1").unwrap());
        assert_eq!(of(&table, "A1"), "±5 V\nΩ\ngain");
        assert_eq!(cells(&table)[0].xy("span"), Some([2., 2.]));
        assert_eq!(cells(&table)[4].xy("span"), Some([0., 0.]));
        let merged = table.clone();
        assert!(set(&mut table, "B2", "hidden").is_err());
        assert!(set(&mut table, "Merge range", "B2:C2").is_err());
        assert!(set(&mut table, "Split cell", "B2").is_err());
        assert_eq!(table, merged);
        assert!(set(&mut table, "Split cell", "A1").unwrap());
        assert_eq!(of(&table, "A1"), "±5 V\nΩ\ngain");
        assert!(cells(&table).iter().all(|cell| cell.xy("span") == Some([1., 1.])));
        assert_eq!(ids(&table), original);
    }
}
