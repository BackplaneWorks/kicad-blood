use super::*;
use crate::editors::sexpr::parse;

const LIB: &str = r#"(symbol "A:R" (in_bom no) (on_board yes) (property "Reference" "RX" (at 2 1 90)) (property "Value" "R" (at 0 -1 0))
    (property "Footprint" "S:0603" (at 0 0 0) (hide yes) (effects (font (size 1 1)))) (property "Datasheet" "" (at 0 0 0))
    (property "Maker" "M" (at 3 1 0)) (property "ki_keywords" "k" (at 0 0 0))
    (symbol "R_1_1" (circle (center 0 0)) (pin a b (name "P") (number "1") (alternate "ALT" a b)) (pin a b (name "N") (number "2"))))"#;

fn placed(uuid: &str, reference: &str, extra: &str) -> String {
    format!(r#"(symbol {extra} (lib_id "A:R") (at 10 20 90) (unit 1) (body_style 1) (in_bom yes) (on_board yes) (pin_map_override (mode a)) (fields_autoplaced yes) (uuid "{uuid}")
        (property "Reference" "{reference}" (at 11 20 0)) (property "Value" "10k" (at 10 21 0)) (property "Footprint" "" (at 10 20 0) (effects (font (size 1.27 1.27))))
        (property "Datasheet" "mine.pdf" (at 10 20 0)) (property "Note" "n" (at 10 20 0))
        (pin "1" (uuid "p1") (alternate "ALT")) (pin "2" (uuid "p2") (alternate "GONE"))
        (instances (project "p" (path "/a" (reference "{reference}") (unit 1)) (path "/b" (reference "R9") (unit 1)))))"#)
}
fn sheet(def: &str, parts: &[String]) -> Sexpr {
    parse(&format!("(kicad_sch (lib_symbols {def}) {})", parts.join(" "))).unwrap()
}
fn library() -> BTreeMap<String, R<Sexpr>> {
    [("A:R".to_owned(), Ok(parse(LIB).unwrap()))].into()
}
fn all_fields() -> BTreeSet<String> {
    ["Footprint", "Datasheet", "Description", "Maker", "Note"].map(String::from).into()
}
fn run(tree: &Sexpr, how: &Renewal, meant: &dyn Fn(&Sexpr) -> bool) -> Renewed {
    let mut numbers = Numbers { taken: ["R1", "R9", "RX1"].map(String::from).into(), ..Default::default() };
    renew(tree, meant, None, &library(), how, &mut numbers, "p")
}
fn fields(n: &Sexpr) -> Vec<String> {
    n.all("property").map(|p| format!("{}={}", name_of(p), text_of(p))).collect()
}

/// KiCad's own start for an update: an empty text here is filled, an empty one there changes nothing.
#[test]
fn texts_come_where_the_library_has_some() {
    // Its fields were placed by hand.
    let mut tree = sheet(LIB, &[placed("u", "R1", "")]);
    tree.items_mut().last_mut().unwrap().items_mut().retain(|n| n.key() != "fields_autoplaced");
    let how = Renewal { fields: all_fields(), text: true, ..Default::default() };
    let done = run(&tree, &how, &|_| true);
    let [new] = &done.items[..] else { panic!("{:?}", done.items) };
    assert_eq!(fields(new), ["Reference=R1", "Value=10k", "Footprint=S:0603", "Datasheet=mine.pdf", "Note=n", "Maker=M"]);
    // The new field lies where the library has it, turned with the symbol.
    assert_eq!(new.all("property").last().unwrap().xy("at"), Some([9., 17.]));
    // A pin's other function goes when the library has none like it, the maps stay.
    let pins: Vec<_> = new.all("pin").map(|p| p.get("alternate").is_some()).collect();
    assert_eq!((pins, new.get("pin_map_override").is_some(), new.flag("in_bom")), (vec![true, false], true, true));
    assert_eq!(done.parts, [("R1, R9".to_owned(), ["fields", "pin functions"].into())]);
    // Once more there is nothing to do.
    let tree = sheet(LIB, &[new.compact()]);
    assert_eq!(run(&tree, &how, &|_| true), Renewed::default());
    // Fields that are not ticked stay.
    let none = run(&sheet(LIB, &[placed("u", "R1", "")]), &Renewal { text: true, ..Default::default() }, &|_| true);
    assert_eq!(fields(&none.items[0])[2], "Footprint=");
}

/// What a library leaves out of KiCad's own fields is empty, hidden and at the origin; a private field is not brought.
#[test]
fn fields_that_the_library_leaves_out() {
    let mut library = library();
    library.insert("A:R".into(), Ok(parse(&LIB.replace("(property \"Maker\" ", "(property private \"Maker\" ")).unwrap()));
    let part = placed("u", "R1", "").replace("(property \"Note\"", r#"(property "Description" "d" (at 9 9 0) (effects (font (size 1 1)) (justify left))) (property "Note""#);
    let how = Renewal { fields: all_fields(), text: true, empty: true, shown: true, looks: true, places: true, ..Default::default() };
    let done = renew(&sheet(LIB, &[part]), &|_| true, None, &library, &how, &mut Numbers::default(), "p");
    let field = field(&done.items[0], "Description").unwrap();
    assert_eq!((text_of(field).as_str(), field.xy("at"), hidden(field), field.at(&["effects", "justify"]).is_none()), ("", Some([10., 20.]), true, true));
    assert!(!fields(&done.items[0]).iter().any(|f| f.starts_with("Maker")));
}

/// Fields that KiCad placed are placed again, unless their places are taken from the library. A place counts
/// as taken where it is the same already, a field that is new does not.
#[test]
fn fields_are_placed_again() {
    let lib = LIB.replace("(circle (center 0 0))", "(rectangle (start -2 5) (end 2 -5) (stroke (width 0.2)) (fill (type none)))")
        .replace("(pin a b (name \"P\")", "(pin a b (at 0 6 270) (length 1) (name \"P\")").replace("(pin a b (name \"N\")", "(pin a b (at 0 -6 90) (length 1) (name \"N\")");
    let library: BTreeMap<_, _> = [("A:R".to_owned(), Ok(parse(&lib).unwrap()))].into();
    let look = |from: &Sexpr, how: &Renewal| {
        let done = renew(from, &|_| true, None, &library, how, &mut Numbers::default(), "p");
        done.items.first().map(|n| (n.clone(), done.parts[0].1.clone()))
    };
    let tree = sheet(&lib, &[placed("u", "R1", "")]);
    let at = |n: &Sexpr, name: &str| field(n, name).unwrap().get("at").unwrap().compact();
    let text = Renewal { fields: all_fields(), text: true, ..Default::default() };
    let (new, what) = look(&tree, &text).unwrap();
    assert!(what.contains("places") && new.flag("fields_autoplaced"));
    assert!(at(&new, "Reference") != "(at 11 20 0)" && at(&new, "Maker") != "(at 9 17 0)", "{}", new.compact());
    assert!(look(&sheet(&lib, &[new.compact()]), &text).is_none(), "once is enough");
    let mut own = tree.clone();
    own.items_mut().last_mut().unwrap().items_mut().retain(|n| n.key() != "fields_autoplaced");
    let (new, what) = look(&own, &text).unwrap();
    assert!(!what.contains("places") && at(&new, "Reference") == "(at 11 20 0)", "placed by hand");
    // The datasheet lies where the library has it. Taking its place changes who places it from now on.
    let one = |name: &str| Renewal { fields: [name.to_owned()].into(), places: true, ..Default::default() };
    let (new, what) = look(&tree, &one("Datasheet")).unwrap();
    assert_eq!((at(&new, "Datasheet").as_str(), at(&new, "Reference").as_str(), what.contains("places")), ("(at 10 20 0)", "(at 11 20 0)", true));
    assert!(new.get("fields_autoplaced").is_none());
    let (new, _) = look(&tree, &one("Maker")).unwrap();
    assert!(new.flag("fields_autoplaced") && at(&new, "Reference") != "(at 11 20 0)");
}

#[test]
fn everything_can_be_as_in_the_library() {
    let tree = sheet(LIB, &[placed("u", "R1", ""), placed("v", "R1", "")]);
    let mut names = all_fields();
    names.extend(["Reference".into(), "Value".into()]);
    let how = Renewal { fields: names, extra: true, text: true, empty: true, shown: true, looks: true, places: true, attributes: true, alternates: true, maps: true, power: false };
    let done = run(&tree, &how, &|_| true);
    let new = &done.items[0];
    // RX1 is taken, both copies of the sheet have their own number, and two units stay one part.
    assert_eq!(numbers_of(new, "p"), ["RX2", "RX9"]);
    assert_eq!(numbers_of(&done.items[1], "p"), ["RX2", "RX9"]);
    assert_eq!(fields(new), ["Reference=RX2", "Value=R", "Footprint=S:0603", "Datasheet=", "Maker=M"]);
    let footprint = new.all("property").nth(2).unwrap();
    assert!(hidden(footprint) && footprint.compact().contains("(size 1 1)"), "{}", footprint.compact());
    assert_eq!(new.all("property").next().unwrap().get("at").unwrap().compact(), "(at 9 18 90)");
    assert!(!new.flag("in_bom") && new.get("pin_map_override").is_none() && new.get("fields_autoplaced").is_none());
    assert!(new.all("pin").all(|p| p.get("alternate").is_none()));
}

#[test]
fn others_keep_the_drawing_they_have() {
    let old = LIB.replace("(circle (center 0 0))", "(circle (center 5 5))");
    let two = [placed("u", "R1", ""), placed("v", "R2", "")];
    let tree = sheet(&old, &two);
    let how = Renewal { fields: all_fields(), text: true, ..Default::default() };
    let one = run(&tree, &how, &|s| word(s, "uuid") == "u");
    let [new, def] = &one.items[..] else { panic!("{:?}", one.items) };
    assert_eq!((word(new, "lib_name").as_str(), def.arg(0).as_str(), def.get("symbol").unwrap().arg(0).as_str()), ("R_1", "R_1", "R_1_1_1"));
    assert!(one.parts[0].1.contains("drawing"));
    // All of them at once take the name itself, also one that had a drawing of its own.
    let both = run(&sheet(&old, &[two[0].clone(), placed("v", "R2", r#"(lib_name "R_7")"#)]), &how, &|_| true);
    assert_eq!(both.items.iter().map(|n| (n.arg(0), n.get("lib_name").is_some())).filter(|n| n.0 == "A:R" || n.1).collect::<Vec<_>>(), [("A:R".to_owned(), false)]);
    assert_eq!(both.items.len(), 3);
}

#[test]
fn what_cannot_be_renewed_says_why() {
    let tree = sheet(LIB, &[placed("u", "R1", "").replace("(unit 1) (body", "(unit 2) (body"), placed("v", "R2", "").replace("A:R", "A:X")]);
    let done = run(&tree, &Renewal::default(), &|_| true);
    assert_eq!(done.left.keys().collect::<Vec<_>>(), ["A:R has too few units", "A:X is in no library"]);
    assert!(done.items.is_empty());
}

/// KiCad has no rule against changing a part to a power symbol, or a mark numbered `#SYM` to another.
#[test]
fn any_symbol_can_take_the_place_of_another() {
    let made = |lib: &str, def: &str, reference: &str| {
        let library = [(lib.to_owned(), Ok(parse(def).unwrap()))].into();
        renew(&sheet(LIB, &[placed("u", reference, "")]), &|_| true, Some(lib), &library, &Renewal::default(), &mut Numbers::default(), "p")
    };
    for (lib, def, reference) in [("P:G", r#"(symbol "P:G" (power) (symbol "G_1_1"))"#, "R1"), ("G:L", r##"(symbol "G:L" (property "Reference" "#SYM" (at 0 0 0)) (symbol "L_0_1"))"##, "#SYM1")] {
        let done = made(lib, def, reference);
        assert!(done.left.is_empty() && word(&done.items[0], "lib_id") == lib, "{done:?}");
        assert_eq!(numbers_of(&done.items[0], "p")[0], reference);
    }
}

/// A definition goes with its last user, but not one that another derives from or that a variant names.
#[test]
fn definitions_without_a_use_go() {
    let defs = r#"(symbol "A:R") (symbol "A:Old") (symbol "Base") (symbol "A:Kid" (extends "Base")) (symbol "A:Alt") (symbol "R_1")"#;
    let part = |uuid: &str, more: &str| format!(r#"(symbol {more} (uuid "{uuid}"))"#);
    let tree = sheet(defs, &[part("1", r#"(lib_id "A:Old")"#), part("2", r#"(lib_id "A:Kid")"#), part("3", r#"(lib_name "R_1") (lib_id "A:R") (instances (variant (symbol "A:Alt")))"#)]);
    assert!(spare(&tree, &[]).is_empty());
    let new = |t: &str| parse(t).unwrap();
    assert_eq!(spare(&tree, &[new(&part("1", r#"(lib_id "A:R")"#))]), ["A:Old"]);
    assert_eq!(spare(&tree, &[new(&part("2", r#"(lib_id "A:Old")"#))]), ["Base", "A:Kid"]);
    assert_eq!(spare(&tree, &[new(&part("3", r#"(lib_id "A:R")"#))]), ["A:Alt", "R_1"]);
    // What derives from it may be written in the same step.
    assert_eq!(spare(&tree, &[new(&part("2", r#"(lib_id "A:R")"#)), new(r#"(symbol "A:R" (extends "Base"))"#)]), ["A:Kid"]);
}

/// The sheets in KICAD_TEST_SHEETS (with commas), as an update starts and with everything ticked. The results
/// are saved beside each sheet, as `NAME.start` and `NAME.all`, for KiCad to read. With KICAD_TEST_CHANGE, as
/// `A:R>B:R`, or for numbers that begin so `R>B:R`, those symbols are changed instead, as Change Symbols starts, and saved as `NAME.change`.
#[test]
#[ignore = "requires KICAD_TEST_SHEETS, KiCad's libraries and the real Blood library"]
fn real_sheets_are_renewed_and_put_back() {
    let change = std::env::var("KICAD_TEST_CHANGE").ok();
    let change = change.as_deref().and_then(|c| c.split_once('>'));
    for file in std::env::var("KICAD_TEST_SHEETS").unwrap().split(',') {
        let path = Path::new(file);
        let mut doc = crate::engine::Document::open(path).unwrap();
        let was = doc.text().unwrap();
        let tree = parse(&was).unwrap();
        // The project may lie in a folder above.
        let own = |dir: &Path| dir.read_dir().ok()?.find_map(|f| f.ok()?.path().file_name()?.to_str()?.strip_suffix(".kicad_pro").map(str::to_owned));
        let project = path.ancestors().skip(1).take(2).find_map(own).unwrap_or_default();
        let ids: BTreeSet<String> = tree.all("symbol").map(|s| word(s, "lib_id")).chain(change.map(|c| c.1.to_owned())).collect();
        let library = placement::library_symbols(path.parent().unwrap(), ids.iter().map(String::as_str));
        let all: BTreeSet<String> = tree.all("symbol").flat_map(|s| s.all("property")).chain(library.values().flatten().flat_map(given)).map(name_of).collect();
        let usual: BTreeSet<String> = all.iter().filter(|n| !matches!(n.as_str(), "Reference" | "Value")).cloned().collect();
        let start = Renewal { fields: usual, text: true, ..Default::default() };
        let most = Renewal { fields: all, extra: true, text: true, empty: true, shown: true, looks: true, places: true, attributes: true, alternates: true, maps: true, power: true };
        let new = Renewal { shown: true, looks: true, places: true, attributes: true, alternates: true, maps: true, ..start.clone() };
        let meant = |s: &Sexpr| change.is_none_or(|c| if c.0.contains(':') { word(s, "lib_id") == c.0 } else { numbers_of(s, &project).iter().any(|r| r.starts_with(c.0)) });
        let to = change.map(|c| c.1);
        for (name, how) in if to.is_some() { vec![("change", new)] } else { vec![("start", start), ("all", most)] } {
            let taken = tree.all("symbol").flat_map(|s| numbers_of(s, &project)).collect::<BTreeSet<_>>();
            let done = renew(&tree, &meant, to, &library, &how, &mut Numbers { taken, ..Default::default() }, &project);
            println!("{name} {}: {} items, {:?}, left {:?}", path.display(), done.items.len(), done.parts.iter().flat_map(|p| &p.1).fold(BTreeMap::new(), |mut n, w| { *n.entry(w).or_insert(0) += 1; n }), done.left);
            if done.items.is_empty() {
                continue;
            }
            doc.rewrite_without("Update symbols", &done.items, &done.spare).unwrap();
            let now = doc.text().unwrap();
            fs::write(path.with_extension(name), &now).unwrap();
            // Nothing is left to do.
            let tree = parse(&now).unwrap();
            let again = renew(&tree, &meant, to, &library, &how, &mut Numbers::default(), &project);
            assert!(again.items.is_empty(), "{:?}", again.parts);
            doc.undo().unwrap();
            assert!(doc.text().unwrap() == was);
            doc.redo().unwrap();
            assert!(doc.text().unwrap() == now);
            // It opens again, and holds no definition that nothing uses.
            let copy = path.with_extension("copy.kicad_sch");
            fs::write(&copy, &now).unwrap();
            let same = crate::engine::Document::open(&copy).and_then(|mut d| d.text()).map(|t| t == now);
            fs::remove_file(&copy).unwrap();
            assert_eq!(same, Ok(true));
            assert!(spare(&tree, &[]).is_empty());
            doc.undo().unwrap();
        }
    }
}
