use super::*;
use crate::editors::library::LibDoc;
use std::path::Path;

fn text(size: f64) -> String {
    format!("(effects (font (size {size} {size})))")
}
fn pin(number: &str, name: &str, y: f64) -> String {
    format!("(pin input line (at -7.62 {y} 0) (length 2.54) (name \"{name}\" {}) (number \"{number}\" {}))", text(1.27), text(1.27))
}
/// Two units: A has 10, 2 and VCC 1; B has VCC 3, and VCC 4 is in both.
fn doc() -> LibDoc {
    let lib = format!(
        "(kicad_symbol_lib (version 20251024) (generator \"t\") (symbol \"A\" (symbol \"A_0_1\" {}) (symbol \"A_1_1\" (rectangle (start -5 5) (end 5 -5)) {} {} {}) (symbol \"A_2_1\" {})))",
        pin("4", "VCC", 0.), pin("10", "IN", 2.54), pin("2", "OUT", 0.), pin("1", "VCC", -2.54), pin("3", "VCC", 0.),
    );
    LibDoc::from_text(Path::new("t.kicad_sym"), &lib).unwrap()
}
fn cell(d: &LibDoc) -> &Sexpr {
    d.cell(d.parts()[0].0).unwrap()
}
fn shown(c: &Sexpr, look: Look) -> Vec<String> {
    rows(&SymbolKind, c, &look, &Picked::default()).iter().map(|r| numbers(c, r)).collect()
}
fn change<T>(d: &mut LibDoc, f: impl FnOnce(&mut Sexpr) -> Result<T, String>) -> Result<T, String> {
    let at = d.parts()[0].0;
    d.edit(&SymbolKind, at, f)
}

#[test]
fn numbers_sort_by_size() {
    let mut all = ["A10", "a2", "A2", "10", "9", "-1.5", "B1", "A02x"];
    all.sort_by(|a, b| order(a, b));
    assert_eq!(all, ["-1.5", "9", "10", "A2", "a2", "A02x", "A10", "B1"]);
}

#[test]
fn rows_sort_group_and_filter() {
    let d = doc();
    let c = cell(&d);
    let look = Look::default();
    assert_eq!(shown(c, look), ["1", "2", "3", "4", "10"]);
    assert_eq!(shown(c, Look { by: "Name", down: true, ..look }), ["1", "3", "4", "2", "10"]);
    assert_eq!(shown(c, Look { by: "Unit", ..look }), ["4", "1", "2", "10", "3"]);
    assert_eq!(shown(c, Look { grouped: true, ..look }), ["1, 3, 4", "2", "10"]);
    // What all units share shows with each.
    assert_eq!(shown(c, Look { unit: Some(2), ..look }), ["3", "4"]);
    assert_eq!(summary(&SymbolKind, c), ("1-4, 10".into(), vec![]));
}

#[test]
fn picked_pins_show_alone_or_as_one_row() {
    let mut d = doc();
    let c = cell(&d);
    let pin = |c: &Sexpr, n: &str| rows(&SymbolKind, c, &Look::default(), &Picked::default()).into_iter().flatten().find(|p| numbers(c, &[*p]) == n).unwrap();
    let some = |all: &[&str]| Some(all.iter().map(|n| pin(c, n)).collect::<BTreeSet<_>>());
    let shown = |c: &Sexpr, p: &Picked| rows(&SymbolKind, c, &Look::default(), p).iter().map(|r| numbers(c, r)).collect::<Vec<_>>();
    let mut picked = Picked::default();
    picked.check(&SymbolKind, c);
    picked.together = some(&["10", "2"]);
    assert_eq!(shown(c, &picked), ["2, 10", "1", "3", "4"]);
    picked.only = some(&["3", "10"]);
    assert_eq!(shown(c, &picked), ["10", "3"]);
    // The same pins keep it, one more ends it.
    let kept = picked.clone();
    picked.check(&SymbolKind, c);
    assert_eq!(picked, kept);
    change(&mut d, |c| append(c, Unit { number: 1, style: 1 })).unwrap();
    picked.check(&SymbolKind, cell(&d));
    assert_eq!((&picked.only, &picked.together), (&None, &None));
}

#[test]
fn a_rows_numbers_add_and_remove_pins() {
    let mut d = doc();
    let before = d.text();
    let group = rows(&SymbolKind, cell(&d), &Look { grouped: true, ..Look::default() }, &Picked::default()).remove(0);
    let made = change(&mut d, |c| renumber(c, &group, "1, 3,7 , 8, [11,12]")).unwrap();
    assert_eq!(made.len(), 5);
    let c = cell(&d);
    let named: Vec<u64> = made.into_iter().collect();
    let mut have = split_numbers(&numbers(c, &named));
    have.sort();
    assert_eq!(have, ["1", "3", "7", "8", "[11,12]"]);
    // New pins are like the last one, one step below each other.
    let at = |n: &str| named.iter().map(|p| node(c, *p).unwrap()).find(|p| number(p).unwrap() == n).unwrap().xy("at").unwrap();
    assert_eq!((at("7"), at("8"), at("[11,12]")), ([-7.62, 0.], [-7.62, -2.54], [-7.62, -5.08]));
    let group = rows(&SymbolKind, c, &Look { grouped: true, ..Look::default() }, &Picked::default()).remove(0);
    let kept = change(&mut d, |c| renumber(c, &group, "21")).unwrap();
    let kept: Vec<u64> = kept.into_iter().collect();
    assert_eq!(numbers(cell(&d), &kept), "21");
    assert_eq!(shown(cell(&d), Look::default()), ["2", "10", "21"]);
    assert!(change(&mut d, |c| renumber(c, &kept, " , ")).is_err());
    while d.undo() {}
    assert_eq!(d.text(), before);
}

#[test]
fn pins_change_unit_and_body() {
    let mut d = doc();
    let all = |c: &Sexpr, look| rows(&SymbolKind, c, &look, &Picked::default()).into_iter().flatten().collect::<Vec<_>>();
    let pins = all(cell(&d), Look { unit: Some(1), ..Look::default() });
    // 1, 2, 4 and 10 go to unit C, which is new.
    let made: Vec<u64> = change(&mut d, |c| change_unit(c, &pins, Some(3), None)).unwrap().into_iter().collect();
    let c = cell(&d);
    assert!(made.iter().all(|p| place(c, *p) == Unit { number: 3, style: 1 }) && made.len() == 4);
    assert_eq!(shown(c, Look { unit: Some(1), ..Look::default() }), Vec::<String>::new());
    assert_eq!(shown(c, Look::default()), ["1", "2", "3", "4", "10"]);
    assert_eq!((unit_label(c, 3), letter(27), unit_label(c, 0)), ("Unit C".into(), "AA".into(), "ALL".into()));
}

#[test]
fn a_new_pin_follows_the_last() {
    let mut d = doc();
    let at = change(&mut d, |c| append(c, Unit { number: 1, style: 1 })).unwrap();
    let n = node(cell(&d), at).unwrap();
    assert_eq!((number(n).unwrap(), n.xy("at").unwrap(), place(cell(&d), at).number), ("11".into(), [-7.62, -2.54], 2));
}

#[test]
fn text_sizes_stay_square() {
    let mut d = doc();
    let at = rows(&SymbolKind, cell(&d), &Look::default(), &Picked::default())[0][0];
    let f = pin_fields(node(cell(&d), at).unwrap()).into_iter().find(|f| f.label == "Name size").unwrap();
    change(&mut d, |c| set_field(library::node_mut(c, at).unwrap(), &f, "0.8")).unwrap();
    let n = node(cell(&d), at).unwrap().compact();
    assert!(n.contains("(name \"VCC\" (effects (font (size 0.8 0.8))))") && n.contains("(number \"1\" (effects (font (size 1.27 1.27))))"), "{n}");
}

#[test]
fn a_table_reads_back_to_the_same_symbol() {
    let mut d = doc();
    let before = d.text();
    let pins: Vec<u64> = SymbolKind.rows(cell(&d)).into_iter().map(|r| r.0).collect();
    let csv = to_csv(cell(&d), &pins, 2, 1);
    assert_eq!(csv.lines().nth(2).unwrap(), r#""10","IN","Input","Line","Right","1.27 mm","1.27 mm","2.54 mm","-7.62 mm","-2.54 mm","True","Unit A","ALL""#);
    let (made, _) = change(&mut d, |c| from_csv(c, &csv, true, 1.)).unwrap();
    assert!(!needs_unit(&csv));
    assert_eq!((d.text() == before, made.len()), (true, 5));
}

#[test]
fn tables_from_elsewhere() {
    let read = |csv: &str, replace| {
        let mut d = doc();
        let bare = if needs_unit(csv) { 0.0254 } else { 1. };
        let out = change(&mut d, |c| from_csv(c, csv, replace, bare));
        (d, out)
    };
    // Mils without saying so, a tab between, KiCad's names in any case, a column it does not have.
    let (d, out) = read("number\tname\tElectrical type\tlength\tX position\tY position\tVisible\tNote\n7\tSCL\tTri-State\t100\t-300\t100\t0\thi\n", false);
    let (made, note) = out.unwrap();
    let n = node(cell(&d), *made.first().unwrap()).unwrap();
    assert_eq!(n.arg(0), "tri_state");
    assert_eq!((n.xy("at").unwrap(), n.get("length").unwrap().num(0), n.flag("hide")), ([-7.62, -2.54], Some(2.54), true));
    let note = note.unwrap();
    assert!(note.contains("Note"), "{note}");
    assert_eq!(shown(cell(&d), Look::default()).len(), 6);
    // Only names: the pins that are there keep the rest.
    let (d, out) = read("Number;Name\n1;V+\n77;\"a;b\"\n", true);
    out.unwrap();
    assert_eq!(shown(cell(&d), Look::default()), ["1", "77"]);
    let c = d.text();
    assert!(c.contains("(at -7.62 -2.54 0)") && c.contains("V+") && c.contains("a;b"), "{c}");
    for (csv, why) in [("", "no table"), ("Name\nA\n", "Number"), ("Number\n", "no pins"), ("Number,Length\n1,2 miles\n", "2 miles"), ("Number,Type\n1,maybe\n", "maybe"), ("Number,Unit\n1,Unit 7x\n", "Unit 7x"), ("Number,Name,Notes\n1,A,\"unfinished\n2,B,ok", "line 2")] {
        let (d, out) = read(csv, true);
        assert!(out.unwrap_err().contains(why), "{csv}");
        assert!(!d.dirty());
    }
}

#[test]
fn quotes_keep_what_is_in_them() {
    let read = |t: &str| cells(t).unwrap();
    assert_eq!(read("Number,\"a\tb\"\n1,\" A \"\n 2 , B \n"), [["Number", "a\tb"], ["1", " A "], ["2", "B"]]);
    assert_eq!(read("a;\"b,c\"\n1;\"x\"\"y\nz\"  \n"), [["a", "b,c"], ["1", "x\"y\nz"]]);
    // Only the first cell makes a remark.
    assert_eq!(read("Number,Name\n# comment,\"foo\"\n\"#1\",bar\n"), [["Number", "Name"], ["#1", "bar"]]);
    for (csv, asks) in [("Number,Length\n1,2.54\n", true), ("Number,Length,X\n1,2.54 mm,0\n", false), ("Number,Name\n1,5\n", false)] {
        assert_eq!(needs_unit(csv), asks, "{csv}");
    }
}

#[test]
#[ignore = "KICAD_TEST_LIBRARIES is a folder of symbol libraries"]
fn real_libraries_read_back_the_same() {
    let folder = std::env::var_os("KICAD_TEST_LIBRARIES").unwrap();
    let mut files: Vec<_> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "kicad_sym")).collect();
    files.sort();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (mut symbols, mut pins) = (0, 0);
    let counts: Vec<(usize, usize, Vec<String>)> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..8).map(|_| s.spawn(|| {
            let (mut symbols, mut pins, mut bad) = (0, 0, vec![]);
            while let Some(path) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let d = LibDoc::open(path).unwrap();
                for (at, name) in d.parts() {
                    let c = d.cell(at).unwrap();
                    if c.get("extends").is_some() { continue; }
                    let all: Vec<u64> = SymbolKind.rows(c).into_iter().map(|r| r.0).collect();
                    if all.is_empty() { continue; }
                    let csv = to_csv(c, &all, symbol_editor::unit_count(c), symbol_editor::style_count(c));
                    let mut again = c.clone();
                    match from_csv(&mut again, &csv, true, 1.) {
                        Ok(_) if again == *c => {}
                        Ok(_) => bad.push(format!("{name}: other pins")),
                        Err(e) => bad.push(format!("{name}: {e}")),
                    }
                    symbols += 1;
                    pins += all.len();
                }
            }
            (symbols, pins, bad)
        })).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let mut bad = vec![];
    for (s, p, b) in counts {
        symbols += s;
        pins += p;
        bad.extend(b);
    }
    println!("note: {symbols} symbols, {pins} pins, {} differ", bad.len());
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(30)]);
}
