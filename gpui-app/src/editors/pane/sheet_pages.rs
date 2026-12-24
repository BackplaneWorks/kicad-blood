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
        name: node.name.clone(),
        path: tree.name_path(instance),
        inner: tree.children_of(instance).into_iter().map(|n| (n.sheet_uuid.clone(), page(n), n.name.clone())).collect(),
    })
}

impl KicadBloodPane {
    /// Asks for the page of a sheet: this one, the one selected, or the one on screen.
    pub(super) fn ask_page(&mut self, instance: Option<String>) -> Result<(), String> {
        let mut selected = || -> Option<String> {
            let sheet = self.sheets.get_mut(&EditorMode::Schematic)?;
            let id = Some(*sheet.tools.selection.first()?).filter(|_| sheet.tools.selection.len() == 1)?;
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
        if instance == "/" {
            self.on_sheets(&[tree.root_file.clone()], |_, doc| {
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
                None => std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?,
            };
            sexpr::parse(&text).map_err(|e| format!("{}: {e}", file.display()))
        })?;
        self.hierarchy.tree = Some(tree);
        if let Some(file) = self.sheets.get(&EditorMode::Schematic).map(|s| s.doc.path().to_owned()) {
            self.hierarchy.sync_open_file(&file);
        }
        Ok(())
    }
    /// Reads the tree again when a sheet in the open file came, went or changed.
    pub(super) fn follow_sheets(&mut self) {
        let Some(sheet) = self.sheets.get(&EditorMode::Schematic) else { return };
        let now = Some((sheet.doc.path().to_owned(), sheet.doc.sheets_mark()));
        if self.seen_sheets == now {
            return;
        }
        let edited = self.seen_sheets.as_ref().map(|s| &s.0) == now.as_ref().map(|s| &s.0);
        self.seen_sheets = now;
        if edited {
            let read = self.reread_tree();
            self.say(read);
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
        assert_eq!(place(&tree, "/").unwrap().inner.len(), 2);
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
