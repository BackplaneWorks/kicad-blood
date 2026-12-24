//! Find: every part, label, text and sheet of the project, or every part, net and text of the
//! board, in a list that narrows while typing.
use super::*;
use crate::editors::{
    library::natural,
    schematic_hierarchy::{HierarchyTree, SheetNode},
    sexpr::{self, Sexpr},
};

/// Between the name of a thing and the rest of its row.
const GAP: &str = "   ";

#[derive(Clone, Debug, PartialEq)]
enum Place {
    /// UUIDs, and the sheet with the copy of it they are on.
    Items(Option<(PathBuf, String)>, Vec<String>),
    Net(String),
}
#[derive(Clone, Debug, PartialEq)]
struct Hit {
    row: String,
    place: Place,
}

/// What was last looked for, and the row gone to.
#[derive(Default)]
pub(super) struct Found {
    query: String,
    row: String,
}

/// The rows with `query` in them: a thing of just that name first, then those whose name begins
/// with it, then those with it in their name, then the rest.
pub(super) fn ranked<'a>(rows: &'a [String], query: &str) -> Vec<&'a String> {
    let want = query.trim().to_lowercase();
    let rank = |row: &String| {
        let row = row.to_lowercase();
        let at = row.find(&want)?;
        let name = row.split(GAP).next().unwrap_or(&row);
        Some(match () {
            _ if name == want => 0,
            _ if at == 0 => 1,
            _ if at < name.len() => 2,
            _ => 3,
        })
    };
    let mut found: Vec<_> = rows.iter().filter_map(|r| Some((rank(r)?, r))).collect();
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

/// As it reads on the sheet, on one line.
fn plain(text: &str) -> String {
    let text = text.replace("{slash}", "/").replace("\\n", " ");
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > 90 { line.chars().take(90).chain(['…']).collect() } else { line }
}
/// Its reference, value, sheet, and what else it says that a person would look for.
fn part(reference: &str, on: &str, fields: impl IntoIterator<Item = (String, String)>) -> String {
    let mut words = vec![plain(reference)];
    for (key, value) in fields {
        let value = if key == "Footprint" { value.rsplit(':').next().unwrap_or_default().to_owned() } else { plain(&value) };
        let looked_for = !["Reference", "Description"].contains(&key.as_str()) && !key.starts_with("Sim.") && !key.starts_with("ki_");
        if looked_for && !value.is_empty() && value != "~" && !value.contains("://") && !words.contains(&value) {
            words.push(value);
        }
    }
    if !on.is_empty() {
        words.insert(words.len().min(2), on.to_owned());
    }
    words.join(GAP)
}

/// The rows of things on one copy of a sheet.
fn on_sheet(tree: &HierarchyTree, node: &SheetNode, sheet: &Sexpr, out: &mut Vec<Hit>) {
    let copy = tree.kicad_instance_path(node);
    let mut names: Vec<&str> = tree.breadcrumbs(&node.instance_path).iter().map(|n| n.name.as_str()).collect();
    if names.len() > 1 {
        names.remove(0);
    }
    let on = names.join(" / ");
    // One row for all of the same name on a sheet: units of a part, labels of a net.
    let mut rows: HashMap<String, usize> = HashMap::new();
    let mut add = |name: String, what: &str, uuid: String| {
        let row = if what.is_empty() { name } else { [name.as_str(), what, &on].join(GAP) };
        let at = *rows.entry(row.clone()).or_insert_with(|| {
            out.push(Hit { row, place: Place::Items(Some((node.file.clone(), node.instance_path.clone())), vec![]) });
            out.len() - 1
        });
        if let Place::Items(_, uuids) = &mut out[at].place {
            uuids.push(uuid);
        }
    };
    for item in sheet.items() {
        let Some(uuid) = item.get("uuid").map(|u| u.arg(0)) else { continue };
        let field = |key: &str| item.all("property").find(|p| p.arg(0) == key).map(|p| p.arg(1)).unwrap_or_default();
        match item.key() {
            "symbol" => {
                let paths = item.get("instances").into_iter().flat_map(|i| i.all("project")).flat_map(|p| p.all("path"));
                let own = paths.into_iter().find(|p| p.arg(0) == copy).and_then(|p| p.get("reference")).map(|r| r.arg(0));
                let reference = own.unwrap_or_else(|| field("Reference"));
                if reference.starts_with('#') {
                    add(plain(&field("Value")), "power", uuid);
                } else {
                    add(part(&reference, &on, item.all("property").map(|p| (p.arg(0), p.arg(1)))), "", uuid);
                }
            }
            "label" => add(plain(&item.arg(0)), "label", uuid),
            "global_label" => add(plain(&item.arg(0)), "global label", uuid),
            "hierarchical_label" => add(plain(&item.arg(0)), "hierarchical label", uuid),
            "text" | "text_box" => add(plain(&item.arg(0)), "text", uuid),
            "sheet" => add(plain(&field("Sheetname")), "sheet", uuid),
            _ => {}
        }
    }
}

impl Sheet {
    fn on_board(&mut self) -> Result<Vec<Hit>, String> {
        let mut ids: Vec<u64> = self.scene.items().iter().map(|i| i.id).collect();
        ids.sort_unstable();
        ids.dedup();
        let mut out = vec![];
        for id in ids {
            let kind = self.doc.kind(id)?.0;
            if kind != "footprint" && kind != "text" {
                continue;
            }
            let Ok(uuid) = self.doc.uuid(id) else { continue };
            let fields = self.doc.properties(id)?;
            let of = |key: &str| fields.iter().find(|f| f.0 == key).map(|f| f.1.clone()).unwrap_or_default();
            let row = if kind == "text" {
                let text = [of("Text"), of("Name")].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
                format!("{}{GAP}text", plain(&text))
            } else {
                let place = ["Kind", "X", "Y", "Angle", "Net", "Name", "Layer", "Locked"];
                part(&of("Reference"), "", fields.iter().filter(|f| !place.contains(&f.0.as_str())).map(|f| (f.0.clone(), f.1.clone())))
            };
            out.push(Hit { row, place: Place::Items(None, vec![uuid]) });
        }
        let nets = self.doc.nets()?.into_iter().filter(|n| !n.0.is_empty());
        out.extend(nets.map(|(net, _)| Hit { row: format!("{}{GAP}net", plain(&net)), place: Place::Net(net) }));
        Ok(out)
    }
}

impl KicadBloodPane {
    /// Everything there is to find in the document on screen, in the order of its names.
    fn findable(&mut self) -> Result<Vec<Hit>, String> {
        let mut out = vec![];
        if self.mode() == EditorMode::Pcb {
            out = self.sheet()?.on_board()?;
        } else {
            let tree = self.hierarchy.tree.as_ref().ok_or("Open a schematic first")?;
            for file in tree.unique_files() {
                // An open sheet as it is now, with what is not saved yet.
                let open = self.sheets.get_mut(&EditorMode::Schematic).into_iter().chain(self.parked_schematics.values_mut());
                let text = match open.into_iter().find(|s| is_file(&file, s.doc.path())) {
                    Some(sheet) => sheet.doc.text()?,
                    None => std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?,
                };
                let sheet = sexpr::parse(&text).map_err(|e| format!("{}: {e:?}", file.display()))?;
                for node in tree.find_by_file(&file) {
                    on_sheet(tree, node, &sheet, &mut out);
                }
            }
        }
        out.sort_by_cached_key(|h| (natural(h.row.split(GAP).next().unwrap_or_default()), h.row.clone()));
        Ok(out)
    }
    pub(super) fn open_find(&mut self) -> Result<(), String> {
        let choices = self.findable()?.into_iter().map(|h| h.row).collect();
        self.prompt = Some(Prompt { ask: Ask::Find, value: String::new(), choices, typed: false, at: None });
        Ok(())
    }
    /// Go to `row`, one of those that `query` found.
    pub(super) fn find(&mut self, query: String, row: String, cx: &mut Context<Self>) -> Result<(), String> {
        let hit = self.findable()?.into_iter().find(|h| h.row == row);
        let hit = hit.ok_or_else(|| format!("Not found: {query}"))?;
        self.found = Found { query, row };
        self.go_to_place(hit.place, cx)
    }
    /// The one after the last, and after them all the first again.
    pub(super) fn find_next(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.found.query.is_empty() {
            return self.open_find();
        }
        let hits = self.findable()?;
        let rows: Vec<String> = hits.iter().map(|h| h.row.clone()).collect();
        let found = ranked(&rows, &self.found.query);
        if found.is_empty() {
            return Err(format!("Not found: {}", self.found.query));
        }
        let at = found.iter().position(|r| **r == self.found.row).map_or(0, |i| (i + 1) % found.len());
        let (row, note) = (found[at].clone(), format!("{} of {}: {}", at + 1, found.len(), found[at]));
        let hit = hits.into_iter().find(|h| h.row == row).ok_or("Not found")?;
        self.found.row = row;
        self.go_to_place(hit.place, cx)?;
        self.message = Some(note);
        Ok(())
    }
    fn go_to_place(&mut self, place: Place, cx: &mut Context<Self>) -> Result<(), String> {
        let mode = self.mode();
        match place {
            Place::Net(net) => {
                let sheet = self.sheet()?;
                sheet.tools.selection.clear();
                sheet.scene.selected.clear();
                sheet.go_to_net(&net)?;
                self.ui.layers.highlighted_net = Some(net);
            }
            Place::Items(on, uuids) => {
                if let Some((file, copy)) = on {
                    self.activate_schematic_sync(&file, Some(&copy))?;
                    self.show_active_copy()?;
                }
                self.sheet()?.go_to(uuids.into_iter().map(Address::Name).collect())?;
                if mode == EditorMode::Schematic {
                    self.enter(mode, cx);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "find_tests.rs"]
mod tests;
