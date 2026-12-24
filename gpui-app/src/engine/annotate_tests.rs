//! Numbering real projects.
use super::*;

#[test]
fn files_are_named_as_the_engine_names_them() {
    assert_eq!(plain(Path::new("/a/b/../c/./d.kicad_sch")), Path::new("/a/c/d.kicad_sch"));
    assert_eq!(plain(Path::new("../x")), Path::new("../x"));
}

#[test]
fn only_symbols_may_be_rewritten() {
    let sheet = |r: &str, more: &str| format!(r#"(kicad_sch (uuid "s") (symbol (uuid "a") (property "Reference" "{r}")) (wire (uuid "w")){more})"#);
    let out = rewritten(&sheet("R?", ""), &sheet("R1", "")).unwrap();
    assert_eq!(out.len(), 1);
    assert!(rewritten(&sheet("R?", ""), &sheet("R1", "(wire)")).is_err());
    assert!(rewritten(&sheet("R1", ""), &sheet("R1", "").replace("\"w\"", "\"v\"")).is_err());
}

/// KICAD_TEST_ROOT is a root sheet in a copy that may be written, KICAD_TEST_OPEN the sheet to have open.
#[test]
#[ignore = "requires KICAD_TEST_ROOT, KICAD_TEST_OPEN and the real Blood library"]
fn a_real_project_is_numbered() {
    let root = PathBuf::from(std::env::var_os("KICAD_TEST_ROOT").unwrap());
    let open = PathBuf::from(std::env::var_os("KICAD_TEST_OPEN").unwrap());
    let mut doc = Document::open(&open).unwrap();
    let before = doc.text().unwrap();
    let names = [open.clone()];
    let how = Numbering { reset: true, by_page: true, start: 0, ..Default::default() };
    let began = std::time::Instant::now();
    let seen = doc.plan_annotation(&root, &names, &how).unwrap();
    println!("note: {} of {} symbols, {} files, {:?}", seen.changes.len(), seen.checked, seen.files.len(), began.elapsed());
    assert!(!seen.changes.is_empty());
    let kept: Vec<_> = seen.files.iter().map(|f| fs::read(&f.0).unwrap()).collect();

    // A list made for other choices is refused, and touches nothing.
    assert!(doc.annotate(&root, &names, &Numbering { by_y: true, ..how.clone() }, &seen).is_err());
    assert_eq!(doc.text().unwrap(), before);

    // A sheet that cannot be written leaves every sheet as it was.
    let others: Vec<PathBuf> = seen.elsewhere(&open).iter().map(|p| p.to_path_buf()).collect();
    if let Some(last) = others.last() {
        let free = fs::metadata(last).unwrap().permissions();
        let mut shut = free.clone();
        shut.set_readonly(true);
        fs::set_permissions(last, shut).unwrap();
        let refused = doc.annotate(&root, &names, &how, &seen);
        fs::set_permissions(last, free).unwrap();
        assert!(refused.is_err());
        assert_eq!(doc.text().unwrap(), before);
        for (f, old) in seen.files.iter().zip(&kept) {
            assert_eq!(&fs::read(&f.0).unwrap(), old, "{}", f.0.display());
        }
    }

    assert_eq!(doc.annotate(&root, &names, &how, &seen).unwrap(), others.len());
    for (path, text) in &seen.files {
        let now = if same_file(path, &open) { doc.text().unwrap() } else { fs::read_to_string(path).unwrap() };
        assert!(sexpr::parse(&now).unwrap() == sexpr::parse(text).unwrap(), "{}", path.display());
    }
    // The open sheet's numbering is one step.
    if seen.files.iter().any(|f| same_file(&f.0, &open)) {
        doc.undo().unwrap();
        assert_eq!(doc.text().unwrap(), before);
        doc.redo().unwrap();
    }
    doc.save().unwrap();
    // Numbered already: the same choices leave nothing to do.
    assert!(doc.plan_annotation(&root, &names, &how).unwrap().changes.is_empty());
    println!("edits: {} other sheets written", others.len());
}
