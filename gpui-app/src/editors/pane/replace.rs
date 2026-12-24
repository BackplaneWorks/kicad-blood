//! Replace text on every sheet of the schematic: labels, sheet pins, text and the fields of parts.
//! References are left to Annotate, power symbols and the names of sheets to their own dialogs.
use super::{find::{GAP, plain}, *};
use crate::editors::sexpr::{self, Sexpr};

/// One piece of text there is, or would be, something to replace in.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub text: String,
    /// What it is and where.
    pub rest: String,
    /// It names a net or a bus.
    pub net: bool,
    /// Alias definitions belong to the sheet that contains the bus label.
    members: Vec<String>,
}
impl Line {
    fn new(text: String, rest: String, net: bool, aliases: &HashMap<String, Vec<String>>) -> Self {
        let members = if net { crate::engine::members(&text, aliases) } else { Vec::new() };
        Self { text, rest, net, members }
    }
    fn row(&self) -> String {
        [plain(&self.text), self.rest.clone()].join(GAP)
    }
    pub fn changed(&self, old: &str, new: &str) -> String {
        let new = plain(&self.text.replace(old, new));
        [plain(&self.text), "→".into(), new, self.rest.clone()].join(GAP)
    }
}

/// Every text of `item` that Replace may change, and whether it names a net.
fn texts(item: &mut Sexpr, each: &mut dyn FnMut(&str, bool, &mut Sexpr)) {
    let kind = match item.key() {
        "label" => ("label", true),
        "global_label" => ("global label", true),
        "hierarchical_label" => ("hierarchical label", true),
        "text" | "text_box" => ("text", false),
        "sheet" => {
            for pin in item.items_mut().iter_mut().filter(|n| n.key() == "pin") {
                if let Some(name) = pin.items_mut().get_mut(1) {
                    each("sheet pin", true, name);
                }
            }
            return;
        }
        "symbol" => {
            let fields = || item.all("property").map(|p| (p.arg(0), p.arg(1)));
            let reference = fields().find(|f| f.0 == "Reference").map(|f| f.1).unwrap_or_default();
            if reference.starts_with('#') {
                return;
            }
            for field in item.items_mut().iter_mut().filter(|n| n.key() == "property") {
                let key = field.arg(0);
                if key != "Reference" && !key.starts_with("ki_") && let Some(value) = field.items_mut().get_mut(2) {
                    each(&format!("{key} of {reference}"), false, value);
                }
            }
            return;
        }
        _ => return,
    };
    if let Some(text) = item.items_mut().get_mut(1) {
        each(kind.0, kind.1, text);
    }
}

/// A bus that has a net with `old` in its name, but not `old` in its own: the net would leave it.
fn left_behind<'a>(lines: &'a [Line], old: &str) -> Option<(String, &'a str)> {
    let changed: HashSet<&str> = lines.iter().filter(|l| l.net && l.text.contains(old)).map(|l| l.text.as_str()).collect();
    let buses = lines.iter().filter(|l| l.net && !l.text.contains(old));
    buses.into_iter().find_map(|bus| {
        let net = bus.members.iter().find(|n| changed.contains(n.as_str()))?;
        Some((net.clone(), bus.text.as_str()))
    })
}

fn bus_aliases(sheet: &Sexpr) -> HashMap<String, Vec<String>> {
    sheet.all("bus_alias").filter_map(|alias| {
        let members = alias.get("members")?.items().iter().skip(1)
            .map(|member| shown(&member.text(), true)).collect();
        Some((alias.arg(0), members))
    }).collect()
}

/// A net's name as it is read. In the file a slash in it is `{slash}`.
fn shown(raw: &str, net: bool) -> String {
    if net { raw.replace("{slash}", "/") } else { raw.to_owned() }
}
fn filed(text: &str, net: bool) -> String {
    if net { text.replace('/', "{slash}") } else { text.to_owned() }
}

/// The items of a sheet with `new` for `old`, each once, and how many texts that changes.
fn replaced(sheet: &Sexpr, old: &str, new: &str) -> Result<(Vec<Sexpr>, usize), String> {
    let (mut out, mut count, mut blank) = (vec![], 0, None);
    for item in sheet.items() {
        let mut now = item.clone();
        let before = count;
        texts(&mut now, &mut |what, net, atom| {
            let text = shown(&atom.text(), net);
            if text.contains(old) {
                let to = text.replace(old, new);
                if net && to.trim().is_empty() {
                    blank = Some(format!("The {what} {text} would have no name left"));
                }
                *atom = sexpr::quote(&filed(&to, net));
                count += 1;
            }
        });
        if count > before {
            out.push(now);
        }
    }
    blank.map_or(Ok((out, count)), Err)
}

impl KicadBloodPane {
    /// The sheets of the schematic as they are now, with what is not saved yet.
    pub(super) fn sheets_now(&mut self) -> Result<Vec<(PathBuf, Sexpr)>, String> {
        let files = self.hierarchy.tree.as_ref().ok_or("Open a schematic first")?.unique_files();
        let mut out = vec![];
        for file in files {
            let text = match self.open_schematics().find(|s| is_file(&file, s.doc.path())) {
                Some(sheet) => sheet.doc.text()?,
                None => std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?,
            };
            let sheet = sexpr::parse(&text).map_err(|e| format!("{}: {e:?}", file.display()))?;
            out.push((file, sheet));
        }
        Ok(out)
    }
    /// Change these sheets, open or not: all of them or none, in one undo step.
    pub(super) fn on_sheets(&mut self, files: &[PathBuf], mut change: impl FnMut(&PathBuf, &mut Document) -> Result<(), String>) -> Result<(), String> {
        for file in files {
            if !self.open_schematics().any(|s| is_file(file, s.doc.path())) {
                let sheet = Sheet::new(Sheet::load(file, self.canvas_frame.get())?);
                self.parked_schematics.insert(file.clone(), sheet);
            }
        }
        crate::engine::steps::together(|| {
            let mut done: Vec<&PathBuf> = vec![];
            for file in files {
                let sheet = self.open_schematics().find(|s| is_file(file, s.doc.path())).ok_or("A sheet was closed meanwhile")?;
                let before = sheet.doc.history().last();
                let changed = change(file, &mut sheet.doc);
                // One that already is as asked has no step to take back.
                if sheet.doc.history().last() != before {
                    done.push(file);
                }
                if let Err(e) = changed {
                    let mut why = format!("{}: {e}. Nothing was changed", file.display());
                    for file in done {
                        let undone = self.open_schematics().find(|s| is_file(file, s.doc.path())).map(|s| s.doc.take_back().and_then(|_| s.refresh()));
                        if let Some(Err(e)) = undone {
                            why = format!("{why}, but {} could not be put back: {e}", file.display());
                        }
                    }
                    return Err(why);
                }
                sheet.refresh()?;
            }
            Ok(())
        })?;
        self.refresh(EditorMode::Schematic)
    }
    fn lines(&mut self) -> Result<Vec<Line>, String> {
        let mut out = vec![];
        for (file, mut sheet) in self.sheets_now()? {
            let nodes = self.hierarchy.tree.as_ref().map(|t| t.find_by_file(&file)).unwrap_or_default();
            let names: Vec<_> = nodes.iter().map(|n| n.name.as_str()).collect();
            let on = names.join(", ");
            let aliases = bus_aliases(&sheet);
            for item in sheet.items_mut() {
                texts(item, &mut |what, net, atom| {
                    let text = shown(&atom.text(), net);
                    if !text.trim().is_empty() && text != "~" {
                        out.push(Line::new(text, format!("{what}{GAP}{on}"), net, &aliases));
                    }
                });
            }
        }
        out.sort_by_cached_key(|l| (crate::editors::library::natural(&l.text), l.rest.clone()));
        Ok(out)
    }
    pub(super) fn open_replace(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Schematic {
            return Err("Replace works on schematics. The board gets its names from there".into());
        }
        let lines = self.lines()?;
        let choices = lines.iter().map(Line::row).collect();
        self.prompt = Some(Prompt { ask: Ask::Replace(lines), value: String::new(), choices, typed: false, at: None });
        Ok(())
    }
    /// What to put for `old`, with every place it is in shown.
    pub(super) fn ask_with(&mut self, old: String, mut lines: Vec<Line>) -> Result<(), String> {
        let warning = left_behind(&lines, &old)
            .map(|(net, bus)| format!("{net} is part of the bus {bus}, which keeps its name. Under another name {net} is no longer connected to it"));
        lines.retain(|l| l.text.contains(&old));
        if lines.is_empty() {
            return Err(format!("Not found: {old} (capitals count)"));
        }
        let choices = lines.iter().map(Line::row).collect();
        self.prompt = Some(Prompt { ask: Ask::With { old, lines }, value: String::new(), choices, typed: false, at: None });
        self.message = warning;
        Ok(())
    }
    /// On all sheets or none. One undo step, and Save writes them all.
    pub(super) fn replace(&mut self, old: &str, new: &str) -> Result<(), String> {
        if new.is_empty() {
            return Err(format!("Nothing was replaced. Type what to put for {old}"));
        }
        let (mut plan, mut count) = (vec![], 0);
        for (file, sheet) in self.sheets_now()? {
            let (items, n) = replaced(&sheet, old, new)?;
            if n > 0 {
                plan.push((file, items));
                count += n;
            }
        }
        let edits: HashMap<PathBuf, Vec<Sexpr>> = plan.into_iter().collect();
        let files: Vec<PathBuf> = edits.keys().cloned().collect();
        self.on_sheets(&files, |file, doc| doc.rewrite("Replace text", &edits[file]))?;
        let s = |n: usize| if n == 1 { "" } else { "s" };
        self.message = Some(format!(
            "Replaced {old} with {new} in {count} place{} on {} sheet{}",
            s(count), files.len(), s(files.len()),
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{HashMap, Line, bus_aliases, left_behind, replaced, sexpr};

    #[test]
    fn labels_pins_and_fields_change_and_references_do_not() {
        let sheet = sexpr::parse(
            r##"(kicad_sch (label "CK" (at 1 2 0)) (hierarchical_label "CK{slash}2") (label "ck")
                (sheet (property "Sheetname" "CK") (pin "CK{slash}2" input) (pin "D" input))
                (symbol (property "Reference" "CK1") (property "Value" "CK CK"))
                (symbol (property "Reference" "#PWR1") (property "Value" "CK")))"##,
        )
        .unwrap();
        let (items, n) = replaced(&sheet, "CK", "A/B").unwrap();
        let now: Vec<_> = items.iter().map(|i| i.compact()).collect();
        assert_eq!(n, 4);
        assert_eq!(now, [
            r#"(label "A{slash}B" (at 1 2 0))"#,
            r#"(hierarchical_label "A{slash}B{slash}2")"#,
            r#"(sheet (property "Sheetname" "CK") (pin "A{slash}B{slash}2" input) (pin "D" input))"#,
            r#"(symbol (property "Reference" "CK1") (property "Value" "A/B A/B"))"#,
        ]);
        assert_eq!(replaced(&sheet, "K/2", "Z").unwrap().1, 2);
        assert!(replaced(&sheet, "D", " ").unwrap_err().contains("no name left"));
    }
    #[test]
    fn a_net_that_would_leave_its_bus_is_told() {
        let lines = ["VTH2", "VTH[1..4]", "CK", "{CK D}"].map(|t| Line::new(t.into(), String::new(), true, &HashMap::new()));
        assert_eq!(left_behind(&lines, "VTH2"), Some(("VTH2".into(), "VTH[1..4]")));
        assert_eq!(left_behind(&lines, "VTH"), None);
        assert_eq!(left_behind(&lines, "CK"), None);
    }
    #[test]
    fn alias_warning_uses_the_definition_on_the_bus_sheet() {
        let sheet = sexpr::parse(r#"(kicad_sch
            (bus_alias "IO" (members "D[0..3]" "A{slash}B"))
            (bus_alias "PORT" (members "{IO}" "CK")))"#).unwrap();
        let aliases = bus_aliases(&sheet);
        let check = |map| {
            let lines = ["{PORT}", "D2", "A/B"].map(|name| Line::new(name.into(), String::new(), true, map));
            assert_eq!(left_behind(&lines, "D2").is_some(), !map.is_empty());
            assert_eq!(left_behind(&lines, "A/B").is_some(), !map.is_empty());
        };
        check(&aliases);
        check(&HashMap::new());
    }

    #[test]
    fn the_change_is_shown_before_it_is_made() {
        let line = Line::new("VTH2".into(), "label   MCU".into(), true, &HashMap::new());
        assert_eq!(line.changed("VTH", "LVL"), "VTH2   →   LVL2   label   MCU");
    }
}
