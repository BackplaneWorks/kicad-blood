//! The page number of a sheet, and the sheet tree kept in step with what is not saved yet.
use super::schematic_hierarchy::{HierarchyTree, SheetNode, with_page};
use super::*;
use crate::editors::sexpr::{self, Sexpr};
use crate::engine::Place;

/// The sheet block with this id.
fn block(root: &Sexpr, uuid: &str) -> Option<Sexpr> {
    root.all("sheet").find(|s| s.get("uuid").is_some_and(|u| u.arg(0) == uuid)).cloned()
}

/// The page list of the top sheet with this page for itself. Others that old files have there stay.
fn top_page(root: &Sexpr, page: &str) -> Sexpr {
    let own = sexpr::list("path", [sexpr::quote("/"), sexpr::list("page", [sexpr::quote(page)])]);
    let mut all = root.get("sheet_instances").cloned().unwrap_or_else(|| sexpr::list("sheet_instances", []));
    match all.items_mut().iter_mut().find(|n| n.key() == "path" && n.arg(0) == "/") {
        Some(old) => *old = own,
        None => all.items_mut().push(own),
    }
    all
}

/// What a page can be called: anything in one line that no other sheet has.
fn allowed(tree: &HierarchyTree, instance: &str, page: &str) -> Result<(), String> {
    if page.is_empty() || page.chars().any(char::is_control) {
        return Err("A page needs a number or a short name".into());
    }
    match tree.nodes.iter().find(|n| n.instance_path != instance && !n.looped && n.page == page) {
        Some(n) => Err(format!("Page {page} is {} already", n.name)),
        None => Ok(()),
    }
}

/// What the texts of a copy of a sheet can say about where it is.
pub(super) fn place(tree: &HierarchyTree, instance: &str) -> Option<Place> {
    let node = tree.find_by_path(instance)?;
    let page = |n: &SheetNode| n.printed_page().to_owned();
    Some(Place {
        page: page(node),
        count: tree.count().to_string(),
        name: node.variable_name.clone(),
        file: node.variable_file.clone(),
        projectless: tree.projectless,
        project_file: Some(tree.root_file.with_extension("kicad_pro")),
        path: tree.name_path(instance),
        inner: tree.children_of(instance).into_iter().map(|n| (n.sheet_uuid.clone(), page(n), n.variable_name.clone(), n.variable_file.clone())).collect(),
    })
}

impl KicadBloodPane {
    /// Asks for the page of a sheet: this one, the one selected, or the one on screen.
    pub(super) fn ask_page(&mut self, instance: Option<String>) -> Result<(), String> {
        let mut selected = || -> Option<String> {
            let sheet = self.sheets.get_mut(&EditorMode::Schematic)?;
            let &[id] = &sheet.whole_selection()[..] else { return None };
            (sheet.doc.kind(id).ok()?.0 == "sheet").then(|| sheet.doc.uuid(id).ok())?
        };
        let instance = match (instance, selected()) {
            (Some(path), _) => path,
            (None, Some(uuid)) => format!("{}/{uuid}", self.hierarchy.active_path.trim_end_matches('/')),
            _ => self.hierarchy.active_path.clone(),
        };
        let tree = self.hierarchy.tree.as_ref().ok_or("Open a schematic first")?;
        let node = tree.find_by_path(&instance).ok_or("That sheet is not in the schematic")?;
        let (name, page) = (node.name.clone(), node.page.clone());
        self.ask(Ask::SheetPage { instance, name }, page);
        Ok(())
    }
    pub(super) fn set_page(&mut self, instance: &str, page: &str) -> Result<(), String> {
        let page = page.trim();
        let tree = self.hierarchy.tree.as_ref().ok_or("Open a schematic first")?;
        let node = tree.find_by_path(instance).ok_or("That sheet is not in the schematic")?;
        allowed(tree, instance, page)?;
        if node.page == page {
            return Ok(());
        }
        let (uuid, name) = (node.sheet_uuid.clone(), node.name.clone());
        if node.depth == 0 {
            self.on_sheets(&[node.file.clone()], |_, doc| {
                let root = sexpr::parse(&doc.text()?).map_err(|e| e.to_string())?;
                doc.put_sections("Sheet page number", &[top_page(&root, page)])
            })?;
            return self.show_page(&name, page);
        }
        let parent = tree.parent_of(instance).ok_or("The top sheet is in no other")?;
        let (file, path) = (parent.file.clone(), tree.kicad_instance_path(parent));
        let project = tree.root_file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        self.on_sheets(std::slice::from_ref(&file), |_, doc| {
            let root = sexpr::parse(&doc.text()?).map_err(|e| e.to_string())?;
            let sheet = block(&root, &uuid).ok_or("The sheet is gone")?;
            doc.rewrite("Sheet page number", &[with_page(&sheet, &project, &path, page)])
        })?;
        self.show_page(&name, page)
    }
    fn show_page(&mut self, name: &str, page: &str) -> Result<(), String> {
        self.reread_tree()?;
        self.message = Some(format!("{name} is page {page}"));
        self.sync();
        Ok(())
    }
    /// The tree of the sheets as they are now, saved or not.
    pub(super) fn reread_tree(&mut self) -> Result<(), String> {
        let Some(root) = self.hierarchy.tree.as_ref().map(|t| t.root_file.clone()) else { return Ok(()) };
        let mut open = vec![];
        for sheet in self.open_schematics() {
            open.push((sheet.doc.path().to_owned(), sheet.doc.text()?));
        }
        let tree = HierarchyTree::read(&root, &mut |file| {
            let text = match open.iter().find(|(path, _)| is_file(file, path)) {
                Some((_, text)) => text.clone(),
                None => crate::engine::text_of(file)?,
            };
            sexpr::parse(&text).map_err(|e| format!("{}: {e}", file.display()))
        })?;
        self.hierarchy.tree = Some(tree);
        if let Some(file) = self.sheets.get(&EditorMode::Schematic).map(|s| s.doc.path().to_owned()) {
            self.hierarchy.sync_open_file(&file);
        }
        Ok(())
    }
    /// Reads the tree again when a sheet in the open file came, went or changed, and keeps
    /// in-memory symbol/wire counts current for all open schematics before save.
    pub(super) fn follow_sheets(&mut self) {
        let Some(sheet) = self.sheets.get(&EditorMode::Schematic) else { return };
        let now = Some((sheet.doc.path().to_owned(), sheet.doc.sheets_mark()));
        if self.seen_sheets != now {
            let edited = self.seen_sheets.as_ref().map(|s| &s.0) == now.as_ref().map(|s| &s.0);
            self.seen_sheets = now;
            if edited {
                let read = self.reread_tree();
                self.say(read);
                // The trees of the other panes follow.
                self.group.sheets.set(self.group.sheets.get() + 1);
                self.seen_tree = self.group.sheets.get();
            }
        }
        let counts: Vec<(PathBuf, usize, usize)> = self
            .open_schematics()
            .into_iter()
            .map(|s| {
                let (symbols, wires) = s.doc.symbol_and_wire_counts();
                (s.doc.path().to_owned(), symbols, wires)
            })
            .collect();
        if let Some(tree) = self.hierarchy.tree.as_mut() {
            for (path, symbols, wires) in counts {
                tree.update_counts(&path, symbols, wires);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HierarchyTree, allowed, place};
    use crate::editors::sexpr::parse;
    use std::path::Path;

    #[test]
    fn a_page_belongs_to_one_sheet() {
        let sheet = |id: &str, page: &str| format!(r#"(sheet (uuid "{id}") (property "Sheetname" "N{id}") (instances (project "t" (path "/r" (page "{page}")))))"#);
        let text = format!(r#"(kicad_sch (uuid "r") {} {})"#, sheet("a", "2"), sheet("b", "A3"));
        let tree = HierarchyTree::read(Path::new("/none/t.kicad_sch"), &mut |_| Ok(parse(&text).unwrap())).unwrap();
        assert!(allowed(&tree, "/a", "2").is_ok() && allowed(&tree, "/a", "B").is_ok());
        assert_eq!(allowed(&tree, "/a", "A3").unwrap_err(), "Page A3 is Nb already");
        assert!(allowed(&tree, "/a", "").is_err() && allowed(&tree, "/a", "1").is_err());
        let there = place(&tree, "/b").unwrap();
        assert_eq!([there.page, there.count, there.name, there.path], ["A3", "3", "Nb", "/Nb/"]);
        let root = place(&tree, "/").unwrap();
        assert!(root.projectless);
        assert_eq!(root.name, "Root");
        assert!(root.file.ends_with("t.kicad_sch"));
        assert_eq!(root.inner.len(), 2);
    }

    #[test]
    fn the_top_page_leaves_the_others() {
        let says = |text: &str| super::top_page(&parse(text).unwrap(), "C").compact();
        let old = says(r#"(kicad_sch (sheet_instances (path "/" (page "1")) (path "/a/" (page "2"))))"#);
        assert_eq!(old, r#"(sheet_instances (path "/" (page "C")) (path "/a/" (page "2")))"#);
        assert_eq!(says("(kicad_sch)"), r#"(sheet_instances (path "/" (page "C")))"#);
    }

    /// Prints the texts of every sheet of KICAD_TEST_FILE that say where they are.
    #[test]
    #[ignore = "KICAD_TEST_FILE"]
    fn places_as_shown() {
        use crate::{canvas::Shape, engine::Document};
        let tree = HierarchyTree::from_root(std::env::var_os("KICAD_TEST_FILE").unwrap().as_ref()).unwrap();
        for n in &tree.nodes {
            let mut doc = Document::open(&n.file).unwrap();
            doc.show_copy("P", &tree.kicad_instance_path(n)).unwrap();
            doc.show_place(place(&tree, &n.instance_path).unwrap()).unwrap();
            for item in doc.scene().unwrap().items() {
                if let Shape::Strokes(_, _, _, t) | Shape::Text(_, t, ..) = &item.shape {
                    println!("SAYS {}|{t}", tree.name_path(&n.instance_path));
                }
            }
        }
    }
}

/// A sheet can refer to parts in other copies of itself, or in files never opened.
/// Reparse only when the requested names, instances, or sources have changed.
#[derive(PartialEq)]
pub(super) struct FieldSources {
    keys: std::collections::BTreeSet<String>,
    files: Vec<(PathBuf, Vec<String>, Option<u64>, Option<crate::engine::Stamp>)>,
}

fn collect_fields(
    root: &Sexpr, project: &str, copies: &[String], keys: &std::collections::BTreeSet<String>,
    values: &mut HashMap<String, String>,
) {
    for symbol in root.all("symbol") {
        let Some(id) = symbol.get("uuid").map(|n| n.arg(0)) else { continue };
        for path in copies {
            let reference = match symbol.get("instances") {
                Some(_) => crate::engine::reference_unit(symbol, project, Some(path)).map(|r| r.0),
                None => crate::engine::part_field(symbol, None, "REFERENCE"),
            };
            let Some(reference) = reference else { continue };
            let full = format!("{path}/{id}");
            for key in keys {
                let Some((address, field)) = key.split_once(':') else { continue };
                if address.eq_ignore_ascii_case(&reference)
                    || address.trim_start_matches('/').eq_ignore_ascii_case(full.trim_start_matches('/'))
                {
                    values.entry(key.clone()).or_insert_with(|| {
                        crate::engine::part_field(symbol, Some(reference.clone()), field)
                            .unwrap_or_else(|| format!("<Unresolved: {reference}:{field}>"))
                    });
                }
            }
        }
    }
}

pub(super) fn follow_fields(
    tree: &HierarchyTree, project: &str, sheet: &mut Sheet, parked: &mut HashMap<PathBuf, Sheet>,
) -> Result<(), String> {
    let keys = sheet.doc.remote_keys();
    if keys.is_empty() {
        sheet.field_sources = None;
        return Ok(());
    }
    let mut sources = FieldSources { keys, files: Vec::new() };
    for file in tree.unique_files() {
        let copies = tree.find_by_file(&file).into_iter().filter(|n| !n.looped)
            .map(|n| tree.kicad_instance_path(n)).collect();
        let live = std::iter::once(&mut *sheet).chain(parked.values_mut())
            .find(|s| is_file(&file, s.doc.path()));
        let revision = live.map(|s| s.doc.field_revision()).transpose()?;
        let stamp = crate::engine::Stamp::of(&file);
        sources.files.push((file, copies, revision, stamp));
    }
    if sheet.field_sources.as_ref() == Some(&sources) {
        return Ok(());
    }
    let mut values = HashMap::new();
    for (file, copies, _, _) in &sources.files {
        let text = match std::iter::once(&mut *sheet).chain(parked.values_mut()).find(|s| is_file(file, s.doc.path())) {
            Some(s) => s.doc.text()?,
            None => match std::fs::read_to_string(file) {
                Ok(t) => t,
                Err(_) => continue,
            },
        };
        if let Ok(root) = sexpr::parse(&text) {
            collect_fields(&root, project, copies, &sources.keys, &mut values);
        }
    }
    if sheet.doc.show_remote(values)? {
        sheet.refresh()?;
    }
    sheet.field_sources = Some(sources);
    Ok(())
}

#[core::prelude::v1::test]
fn cross_sheet_fields_follow_instances_and_unsaved_values() {
    let copies = ["/root/a".into(), "/root/b".into()];
    let keys = ["R22:VALUE", "/root/b/id:REFERENCE", "root/a/id:REFERENCE", "R1:VALUE", "R21:Missing"]
        .map(String::from).into_iter().collect();
    for value in ["10k", "47k"] {
        let root = sexpr::parse(&format!(r#"(kicad_sch (symbol (uuid "id")
            (property "Reference" "R1") (property "Value" "{value}")
            (instances (project "demo"
                (path "/root/a" (reference "R21"))
                (path "/root/b" (reference "R22"))))))"#)).unwrap();
        let mut values = HashMap::new();
        collect_fields(&root, "demo", &copies, &keys, &mut values);
        assert_eq!(values["R22:VALUE"], value);
        assert_eq!(values["/root/b/id:REFERENCE"], "R22");
        assert_eq!(values["root/a/id:REFERENCE"], "R21");
        assert_eq!(values["R21:Missing"], "<Unresolved: R21:Missing>");
        assert!(!values.contains_key("R1:VALUE"));
    }
}

#[core::prelude::v1::test]
#[ignore = "KICAD_TEST_FILE=issue24044.kicad_sch, Blood engine"]
fn cross_sheet_live_fields() {
    use crate::canvas::Shape;
    let tree = HierarchyTree::from_root(std::env::var_os("KICAD_TEST_FILE").unwrap().as_ref()).unwrap();
    let open = |file: &Path| {
        let mut doc = Document::open(file).unwrap();
        let scene = doc.scene().unwrap();
        Sheet::new((doc, scene, vec![], vec![], None))
    };
    let mut root = open(&tree.root_file);
    let mut parked = HashMap::new();
    let text = "Other=${R4:VALUE}";
    root.doc.apply(&Edit::Text { layer: String::new(), at: [55., 55.], text: text.into(), height: 1., pen: None }).unwrap();
    root.refresh().unwrap();
    let check = |root: &mut Sheet, parked: &mut HashMap<PathBuf, Sheet>, expected: &str| {
        follow_fields(&tree, "issue24044", root, parked).unwrap();
        assert!(root.doc.scene().unwrap().items().iter().any(|item| match &item.shape {
            Shape::Strokes(_, _, _, t) | Shape::Text(_, t, ..) => t == expected,
            _ => false,
        }), "missing {expected}");
        assert!(root.doc.text().unwrap().contains(text));
    };
    check(&mut root, &mut parked, "Other=R");
    let path = tree.root_file.with_file_name("channels.kicad_sch");
    let mut child = open(&path);
    let id = child.doc.find("97ecaf85-c6c2-4f60-8f56-32ec0e6c2cc9").unwrap();
    child.doc.apply(&Edit::SetProperty { id, key: "Value".into(), value: "47k".into() }).unwrap();
    parked.insert(path.clone(), child);
    check(&mut root, &mut parked, "Other=47k");
    parked.get_mut(&path).unwrap().doc.undo().unwrap();
    check(&mut root, &mut parked, "Other=R");
}

#[core::prelude::v1::test]
#[ignore = "KICAD_TEST_FILE pointing to KiCad issue23403.kicad_sch"]
fn separate_project_roots_resolve_cross_sheet_fields() {
    let file = std::env::var_os("KICAD_TEST_FILE").unwrap();
    let tree = HierarchyTree::from_root(Path::new(&file)).unwrap();
    let key = "/ccc7e5dc-77b6-4792-b9b6-8eaa039374d5/721e2e69-2870-4f3f-9d5a-3b28fa2c5f6b/6dcb05a7-9e4a-4970-ba31-6b35737319d7:REFERENCE";
    let keys = [key.to_owned(), "C1:VALUE".to_owned()].into_iter().collect();
    let mut values = HashMap::new();
    for file in tree.unique_files() {
        let copies: Vec<_> = tree.find_by_file(&file).into_iter().map(|n| tree.kicad_instance_path(n)).collect();
        let root = sexpr::parse(&std::fs::read_to_string(file).unwrap()).unwrap();
        collect_fields(&root, "issue23403", &copies, &keys, &mut values);
    }
    assert_eq!(values[key], "C1");
    assert_eq!(values["C1:VALUE"], "C_Small_US");
}

#[core::prelude::v1::test]
fn place_carries_root_project_file_for_subfolder_child() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let root = dir.path().join("demo.kicad_sch");
    let child = sub.join("demo.kicad_sch");
    std::fs::write(
        dir.path().join("demo.kicad_pro"),
        r#"{"meta":{"filename":"demo.kicad_pro","version":3}}"#,
    )
    .unwrap();
    std::fs::write(
        &root,
        r#"(kicad_sch (version 20260306) (uuid "00000000-0000-4000-8000-000000000001")
            (sheet (at 20 20) (size 10 10) (uuid "00000000-0000-4000-8000-000000000002")
                (property "Sheetname" "Sub" (at 20 19 0))
                (property "Sheetfile" "sub/demo.kicad_sch" (at 20 31 0))))"#,
    )
    .unwrap();
    std::fs::write(
        &child,
        r#"(kicad_sch (version 20260306) (uuid "00000000-0000-4000-8000-000000000003"))"#,
    )
    .unwrap();

    let tree = HierarchyTree::from_root(&root).unwrap();
    let child_place = place(&tree, "/00000000-0000-4000-8000-000000000002").unwrap();
    assert_eq!(child_place.project_file, Some(dir.path().join("demo.kicad_pro")));
}
