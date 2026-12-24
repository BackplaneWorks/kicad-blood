//! Net classes for the nets selected, by a pattern in the project file as KiCad writes it.
use super::*;
use crate::editors::{board_setup, library::natural};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// `*` by itself as an expression has it.
fn expression(pattern: &str) -> String {
    let mut out = String::new();
    for c in pattern.chars() {
        if c == '*' && !out.ends_with('.') {
            out.push('.');
        }
        out.push(c);
    }
    out
}
/// One pattern for all of these nets: what they begin with, and the rest of each.
fn pattern_for(nets: &BTreeSet<String>) -> String {
    if nets.len() < 2 {
        return nets.first().cloned().unwrap_or_default();
    }
    let mut all: Vec<String> = nets.iter().map(|n| expression(n)).collect();
    all.sort_by_key(|n| natural(n));
    let first = &all[0];
    let mut same = first.len();
    for net in &all {
        same = first.char_indices().map(|c| c.0).chain([first.len()]).take_while(|&i| i <= same && net.starts_with(&first[..i])).last().unwrap_or(0);
    }
    // A star keeps the dot that belongs to it.
    if first[..same].ends_with('.') && all.iter().any(|n| n[same..].starts_with('*')) {
        same -= 1;
    }
    let start = first[..same].to_owned();
    if matches!(start.as_str(), "" | "/") {
        return all.join("|");
    }
    format!("{start}({})", all.iter().map(|n| &n[same..]).collect::<Vec<_>>().join("|"))
}
/// The project file with the class for the pattern. A bus stands for each of its nets.
fn assigned(project: &[u8], pattern: &str, class: &str) -> Result<Vec<u8>, String> {
    let mut root: Value = serde_json::from_slice(project).map_err(|e| format!("The project file cannot be read: {e}"))?;
    let settings = root.as_object_mut().ok_or("The project file is not a project")?.entry("net_settings").or_insert_with(|| json!({}));
    let list = settings.as_object_mut().ok_or("The project's net settings cannot be read")?.entry("netclass_patterns").or_insert_with(|| json!([]));
    if list.is_null() {
        *list = json!([]);
    }
    let list = list.as_array_mut().ok_or("The project's net class patterns cannot be read")?;
    let mut nets = crate::engine::bus_members(pattern);
    if nets.is_empty() {
        nets.push(pattern.to_owned());
    }
    for net in nets {
        let new = json!({ "netclass": class, "pattern": net });
        if !list.contains(&new) {
            list.push(new);
        }
    }
    board_setup::project_text(&root).map(String::into_bytes)
}

impl KicadBloodPane {
    fn project_file(&mut self) -> Result<PathBuf, String> {
        let root = self.hierarchy.tree.as_ref().filter(|_| self.mode() == EditorMode::Schematic).map(|t| t.root_file.clone());
        let file = match root {
            Some(root) => root,
            None => self.sheet()?.doc.path().to_owned(),
        };
        Ok(file.with_extension("kicad_pro"))
    }
    /// Asks for the nets that get a class, beginning with those selected.
    pub(super) fn ask_class(&mut self) -> Result<(), String> {
        let (sheet, filter) = self.picked()?;
        let (tools, mut pick) = sheet.picking(filter);
        let ids = tools.chosen(&mut pick);
        let sheet = self.sheet()?;
        let mut names = BTreeSet::new();
        for id in ids {
            names.extend(sheet.doc.class_net(id)?);
        }
        if names.iter().any(|n| n.starts_with("Net-(") || n.starts_with("unconnected-(")) && self.mode() == EditorMode::Schematic {
            return Err("Label all of the nets selected first. A net without a label has no lasting name".into());
        }
        if names.is_empty() {
            return Err("Select wires, labels or tracks of the nets that get a class".into());
        }
        let file = self.project_file()?;
        if !file.is_file() {
            return Err(format!("There is no project file {} to keep net classes in", file.display()));
        }
        let nets = self.sheet()?.doc.all_nets()?;
        let mut prompt = Prompt { ask: Ask::ClassNets { nets }, value: pattern_for(&names), choices: vec![], typed: false, at: None };
        prompt.preview();
        self.prompt = Some(prompt);
        Ok(())
    }
    pub(super) fn ask_class_name(&mut self, pattern: String) {
        let first = self.class_names().into_iter().next().unwrap_or("Default".into());
        self.ask(Ask::ClassName { pattern }, first);
    }
    pub(super) fn assign_class(&mut self, pattern: &str, class: &str) -> Result<(), String> {
        if class != "Default" && !self.class_names().iter().any(|c| c == class) {
            return Err(format!("The project has no net class {class}. Add it in Board Setup"));
        }
        let file = self.project_file()?;
        let was = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let next = assigned(&was, pattern, class)?;
        crate::engine::replace_unchanged(&file, &was, &next).map_err(|e| e.to_string())?;
        self.reread_project()?;
        self.message = Some(format!("{pattern} is in net class {class}"));
        Ok(())
    }
}
/// The nets that a pattern stands for.
pub(super) fn matching(nets: &[String], pattern: &str) -> Vec<String> {
    let of = crate::engine::bus_members(pattern);
    let all = if of.is_empty() { vec![pattern.to_owned()] } else { of };
    let all: Vec<_> = all.iter().filter(|p| !p.is_empty()).filter_map(|p| crate::engine::net_pattern(p)).collect();
    nets.iter().filter(|n| all.iter().any(|p| p.is_match(n))).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn of(nets: &[&str]) -> String {
        pattern_for(&nets.iter().map(|n| n.to_string()).collect())
    }
    #[test]
    fn nets_have_one_pattern() {
        assert_eq!(of(&["/SDA"]), "/SDA");
        assert_eq!(of(&["/D10", "/D2", "/D1"]), "/D(1|2|10)");
        assert_eq!(of(&["/SDA", "VCC"]), "/SDA|VCC");
        assert_eq!(of(&["/A", "/B"]), "/A|/B");
        assert_eq!(of(&["/D*", "/D.CK"]), "/D(.*|.CK)");
        assert_eq!(of(&["µA", "µB"]), "µ(A|B)");
        let nets: Vec<String> = ["/D1", "/D2", "/D10", "/D3"].map(String::from).to_vec();
        assert_eq!(matching(&nets, "/D(1|2|10)"), ["/D1", "/D2", "/D10"]);
        assert_eq!(matching(&nets, "/D[1..2]"), ["/D1", "/D2"]);
        assert_eq!(matching(&nets, "/D?"), ["/D1", "/D2", "/D3"]);
        assert!(matching(&nets, "").is_empty());
    }
    #[test]
    fn a_pattern_goes_into_the_project_once() {
        let was = br#"{"board": {"a": 1.5}, "net_settings": {"classes": [], "netclass_patterns": [{"netclass": "P", "pattern": "V*"}]}}"#;
        let next = assigned(was, "/D[0..1]", "Fast").unwrap();
        let v: Value = serde_json::from_slice(&next).unwrap();
        let want = json!([{"netclass": "P", "pattern": "V*"}, {"netclass": "Fast", "pattern": "/D0"}, {"netclass": "Fast", "pattern": "/D1"}]);
        assert_eq!(v["net_settings"]["netclass_patterns"], want);
        assert_eq!(v["board"]["a"], 1.5);
        assert_eq!(assigned(&next, "/D1", "Fast").unwrap(), next);
        assert_eq!(assigned(b"{}", "A", "B").unwrap().len(), assigned(br#"{"net_settings": {"netclass_patterns": null}}"#, "A", "B").unwrap().len());
        assert!(assigned(b"[]", "A", "B").is_err());
    }
}
