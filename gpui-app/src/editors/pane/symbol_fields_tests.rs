use super::{BOM, DNP, HashSet, Path, PathBuf, REFERENCE, Sexpr, Table, TextBox, Typing, collect, schematic_hierarchy, sexpr};

fn sheet(text: &str) -> Sexpr {
    sexpr::parse(text).unwrap()
}
fn part(uuid: &str, reference: &str, more: &str) -> String {
    format!(r#"(symbol (at 1 2 90) (unit 1) (in_bom yes) (uuid "{uuid}") (property "Reference" "{reference}" (at 0 0 0)) {more})"#)
}
fn field(name: &str, text: &str) -> String {
    format!(r#"(property "{name}" "{text}" (at 5 5 90) (effects (font (size 1 1)) (hide yes)))"#)
}
fn table() -> (Table, Vec<(PathBuf, Sexpr)>) {
    let copies = r#"(instances (project "p" (path "/r/a" (reference "R10") (unit 1)) (path "/r/b" (reference "R20") (unit 1))))"#;
    let top = [
        part("u1", "R2", &field("Value", "10k")),
        part("u2", "R1", &(field("Value", "10k") + &field("MPN", "X"))),
        part("u3", "C1", &field("Value", "1u")),
        part("u4", "#PWR1", &field("Value", "GND")),
    ];
    let sheets = vec![
        (PathBuf::from("top"), sheet(&format!("(kicad_sch {})", top.join(" ")))),
        (PathBuf::from("in"), sheet(&format!("(kicad_sch {})", part("u5", "R10", &(field("Value", "10k") + copies))))),
    ];
    let of = |file: &Path| if file == Path::new("in") { vec!["/r/a".to_owned(), "/r/b".into()] } else { vec!["/r".into()] };
    let (symbols, parts) = collect(&sheets, of, "p");
    (Table::new(PathBuf::from("top"), symbols, parts, &serde_json::Value::Null), sheets)
}
fn column(t: &Table, name: &str) -> usize {
    t.columns.iter().position(|c| c.name == name).unwrap()
}
fn references(t: &Table) -> Vec<String> {
    (0..t.rows.len()).map(|r| t.cell(r, column(t, REFERENCE)).0).collect()
}

#[test]
fn alike_parts_are_one_row_and_each_copy_of_a_sheet_counts() {
    let (mut t, _) = table();
    assert_eq!(references(&t), ["C1", "R1, R2, R10, R20"]);
    assert_eq!(t.cell(1, column(&t, "MPN")), ("X".into(), true));
    t.open.insert("R1".into());
    t.arrange();
    assert_eq!(references(&t), ["C1", "R1, R2, R10, R20", "R1", "R2", "R10", "R20"]);
    t.filter = "1U".into();
    t.arrange();
    assert_eq!(references(&t), ["C1"]);
}

#[test]
fn a_change_reaches_every_part_of_the_row_and_nothing_else() {
    let (mut t, sheets) = table();
    let (value, mpn) = (column(&t, "Value"), column(&t, "MPN"));
    t.at = (1, mpn);
    t.write(Some("Y\"1"));
    t.finish().unwrap();
    assert_eq!(t.pending(), 3);
    let out = t.written(&sheets).unwrap();
    assert_eq!((out[Path::new("top")].len(), out[Path::new("in")].len()), (2, 1));
    // A new field looks like the hidden ones of its symbol and lies on it.
    let new = out[Path::new("in")][0].all("property").find(|p| p.arg(0) == "MPN").unwrap().compact();
    assert_eq!(new, r#"(property "MPN" "Y\"1" (at 1 2 0) (effects (font (size 1 1)) (hide yes)))"#);
    // Back to what it was is no change.
    t.step(|t| t.put(1, mpn, ""));
    assert_eq!(t.pending(), 1);
    t.changed = t.past.pop().unwrap();
    assert_eq!(t.pending(), 3);
    t.step(|t| t.put(1, value, "10k"));
    assert_eq!(t.pending(), 3);
}

#[test]
fn marks_are_spelled_as_the_sheet_has_them() {
    let (mut t, sheets) = table();
    t.at = (0, column(&t, DNP));
    t.toggle();
    t.at.1 = column(&t, BOM);
    t.toggle();
    let now = t.written(&sheets).unwrap()[Path::new("top")][0].compact();
    assert!(now.contains("(in_bom no) (dnp yes) (uuid"), "{now}");
    assert!(!t.csv().contains("C1"));
    t.toggle();
    t.at.1 = column(&t, DNP);
    t.toggle();
    assert_eq!(t.pending(), 0);
}

#[test]
fn a_field_can_be_added_renamed_and_not_twice() {
    let (mut t, sheets) = table();
    let mpn = column(&t, "MPN");
    t.typing = Some((Typing::NewField, TextBox::line("value".into())));
    assert!(t.finish().is_err());
    t.typing = Some((Typing::Rename(mpn), TextBox::line("Part".into())));
    t.finish().unwrap();
    assert_eq!((t.pending(), t.cell(1, mpn).0.as_str()), (1, "X"));
    t.step(|t| t.put(1, mpn, "Z"));
    let out = t.written(&sheets).unwrap();
    let names = |s: &Sexpr| s.all("property").map(|p| (p.arg(0), p.arg(1))).collect::<Vec<_>>();
    assert!(out.values().flatten().all(|s| names(s).contains(&("Part".into(), "Z".into())) && !names(s).iter().any(|n| n.0 == "MPN")));
}

#[test]
fn a_sheet_that_changed_is_not_written_over() {
    let (mut t, mut sheets) = table();
    t.step(|t| t.put(0, column(t, "Value"), "2u"));
    sheets[0].1 = sheet(&format!("(kicad_sch {})", part("u3", "C1", &field("Value", "3u"))));
    assert!(t.written(&sheets).unwrap_err().contains("changed meanwhile"));
}

#[test]
fn lines_from_a_spreadsheet_fill_the_cells_below() {
    let (mut t, _) = table();
    (t.grouped, t.at) = (false, (0, column(&t, "Value")));
    t.arrange();
    t.paste("a\tF1\nb\tF2\r\n");
    let of = |name| (0..3).map(|r| t.cell(r, column(&t, name)).0).collect::<Vec<_>>();
    assert_eq!((of("Value"), of("Footprint")), (vec!["a".into(), "b".into(), "10k".into()], vec!["F1".into(), "F2".into(), String::new()]));
}

/// The part list beside KiCad's own: KICAD_TEST_SHEET is the root, KICAD_TEST_BOM its list with the
/// same columns, KICAD_TEST_GROUP the ones to group by.
#[test]
#[ignore = "requires KICAD_TEST_SHEET, KICAD_TEST_BOM and KICAD_TEST_GROUP"]
fn the_part_list_is_kicads() {
    let env = |name: &str| std::env::var(name).unwrap();
    let root = PathBuf::from(env("KICAD_TEST_SHEET"));
    let tree = schematic_hierarchy::HierarchyTree::from_root(&root).unwrap();
    let sheets: Vec<_> = tree.unique_files().into_iter().map(|f| (f.clone(), sheet(&std::fs::read_to_string(&f).unwrap()))).collect();
    let copies = |file: &Path| tree.find_by_file(file).into_iter().map(|n| tree.kicad_instance_path(n)).collect();
    let (symbols, parts) = collect(&sheets, copies, &root.file_stem().unwrap().to_string_lossy());
    let theirs = std::fs::read_to_string(env("KICAD_TEST_BOM")).unwrap();
    let group = env("KICAD_TEST_GROUP");
    let head = theirs.lines().next().unwrap().trim_matches('"').split("\",\"");
    let fields: Vec<_> = head.map(|n| serde_json::json!({"name": n, "label": n, "show": true, "group_by": group.split(',').any(|g| g == n)})).collect();
    let t = Table::new(root, symbols, parts, &serde_json::json!({"fields_ordered": fields, "group_symbols": !group.is_empty()}));
    let ours = t.csv();
    let lines = |s: &str| s.lines().map(str::to_owned).collect::<HashSet<_>>();
    let (a, b) = (lines(&ours), lines(&theirs));
    println!("note: {} lines, {} of KiCad's, same order {}", a.len(), b.len(), ours.lines().eq(theirs.lines()));
    if let Some((a, b)) = ours.lines().zip(theirs.lines()).find(|(a, b)| a != b) {
        println!("note: first at another place\n  {a}\n  {b}");
    }
    for (who, l) in a.difference(&b).map(|l| ("ours", l)).chain(b.difference(&a).map(|l| ("KiCad", l))).take(12) {
        println!("{who}: {l}");
    }
    assert_eq!(a, b);
}
