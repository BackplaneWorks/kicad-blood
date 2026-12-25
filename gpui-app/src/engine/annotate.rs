//! Giving symbols their reference numbers. The engine numbers the whole project as KiCad does and
//! answers with the new text of every sheet it touched. The open sheet takes its part as one
//! undoable step; the others are files on disk, and are written.
use super::*;
use crate::editors::sexpr::{self, Sexpr};
use std::path::Component;
#[path = "text_cache.rs"]
mod text_cache;

/// What the person chose.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Numbering {
    /// The path of uuids of the only sheet to number, from the root's own; all sheets when `None`.
    pub sheet: Option<String>,
    pub by_y: bool,
    pub reset: bool,
    /// Numbers begin at a hundred times the page.
    pub by_page: bool,
    pub start: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Renumbered {
    pub old: String,
    pub new: String,
    pub value: String,
    pub sheet: String,
    pub unit: i64,
}

/// A numbering that has not been carried out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Annotation {
    pub changes: Vec<Renumbered>,
    pub warnings: Vec<String>,
    /// How many symbols were looked at.
    pub checked: u64,
    files: Vec<(PathBuf, String)>,
}

/// `a/x/../b` is `a/b`: the engine names files this way.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

impl Annotation {
    /// The files this writes that are not `open`.
    pub fn elsewhere(&self, open: &Path) -> Vec<&Path> {
        self.files.iter().map(|f| f.0.as_path()).filter(|p| !same_file(p, open)).collect()
    }
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

fn plan(root: &Path, texts: &serde_json::Map<String, Value>, how: &Numbering) -> Result<Annotation, String> {
    let reply = blood::dispatch(
        "AnnotateSchematic",
        &serde_json::json!({
            "path": plain(root), "texts": texts,
            "scope": if how.sheet.is_some() { "sheet" } else { "all" },
            "sheet": how.sheet.as_deref().unwrap_or_default(),
            "order": if how.by_y { "y" } else { "x" },
            "algo": if how.by_page { "sheet_x100" } else { "incremental" },
            "reset_existing": how.reset, "start_number": how.start,
        }),
    )
    .map_err(|e| match e.contains("not found") {
        true => "This version of the engine cannot annotate yet".into(),
        false => format!("Cannot annotate: {e}"),
    })?;
    if let Some(why) = reply["error"].as_str().filter(|e| !e.is_empty()) {
        return Err(format!("Cannot annotate: {why}"));
    }
    let list = |key: &str| reply[key].as_array().cloned().unwrap_or_default();
    Ok(Annotation {
        changes: list("changes")
            .iter()
            .map(|c| Renumbered {
                old: text(c, "old_reference"),
                new: text(c, "new_reference"),
                value: text(c, "value"),
                sheet: text(c, "sheet_path"),
                unit: c["unit"].as_i64().unwrap_or(1),
            })
            .collect(),
        warnings: list("warnings").iter().filter_map(|w| Some(w.as_str()?.to_owned())).collect(),
        checked: reply["total_symbols_checked"].as_u64().unwrap_or_default(),
        files: list("files").iter().map(|f| (text(f, "path").into(), text(f, "text"))).collect(),
    })
}

/// The top-level items of `new` that are not as they are in `old`. The two hold the same items.
fn rewritten(old: &str, new: &str) -> Result<Vec<Sexpr>, String> {
    let read = |t: &str| sexpr::parse(t).map_err(|e| e.to_string());
    let (old, new) = (read(old)?, read(new)?);
    if old.items().len() != new.items().len() {
        return Err("The numbered sheet does not hold the same items".into());
    }
    let mut out = vec![];
    for (a, b) in old.items().iter().zip(new.items()) {
        if a == b {
            continue;
        }
        let id = |n: &Sexpr| n.get("uuid").map(|u| u.arg(0));
        if a.key() != "symbol" || b.key() != "symbol" || id(a).is_none() || id(a) != id(b) {
            return Err("The numbering changed more than symbols".into());
        }
        out.push(b.clone());
    }
    Ok(out)
}

impl Document {
    /// Write these items over the ones with the same UUIDs, as one step of the person's.
    pub fn rewrite(&mut self, label: &str, items: &[Sexpr]) -> Result<(), String> {
        self.rewrite_without(label, items, &[])
    }
    /// The same, and the symbol definitions called `spare` go.
    pub fn rewrite_without(&mut self, label: &str, items: &[Sexpr], spare: &[String]) -> Result<(), String> {
        self.mutate(Actor::Person, Step::Edit, |engine, id| {
            let mut items = items.to_vec();
            text_cache::prepare(&mut items, engine)?;
            engine.put_items(id, label, items, spare)
        })?;
        Ok(())
    }
    /// What numbering the project of `root` would do, with this sheet as it is now, saved or not.
    /// `names` are the ways the project spells this sheet's file.
    pub fn plan_annotation(&mut self, root: &Path, names: &[PathBuf], how: &Numbering) -> Result<Annotation, String> {
        let now = self.text()?;
        let own = self.path().to_owned();
        let texts = names
            .iter()
            .chain([&own])
            .map(|p| (plain(p).to_string_lossy().into_owned(), Value::String(now.clone())))
            .collect();
        plan(root, &texts, how)
    }

    /// Carry out `seen`, which the person has looked at. Refuses when the project would be numbered
    /// otherwise by now. Answers how many other sheets were written.
    pub fn annotate(&mut self, root: &Path, names: &[PathBuf], how: &Numbering, seen: &Annotation) -> Result<usize, String> {
        let now = self.plan_annotation(root, names, how)?;
        if now != *seen {
            return Err("The schematic changed since this list was made. Look at the new one".into());
        }
        let own = self.path().to_owned();
        let (here, others): (Vec<_>, Vec<_>) = now.files.iter().partition(|f| same_file(&f.0, &own));
        let before = self.text()?;
        let mut stepped = false;
        if let Some((_, new)) = here.first() {
            let items = rewritten(&before, new)?;
            self.mutate(Actor::Person, Step::Edit, |engine, id| engine.put_items(id, "Annotate schematic", items.clone(), &[]))?;
            stepped = true;
        }
        let mut done: Vec<(&Path, Vec<u8>)> = vec![];
        for (path, new) in &others {
            let wrote = fs::read(path).and_then(|old| write(path, new.as_bytes()).map(|_| old));
            match wrote {
                Ok(old) => done.push((path, old)),
                Err(e) => {
                    // All sheets or none.
                    let mut why = format!("Saving {}: {e}. Nothing was annotated", path.display());
                    for (path, old) in &done {
                        if let Err(e) = write(path, old) {
                            why = format!("{why}, but {} could not be put back: {e}", path.display());
                        }
                    }
                    if stepped {
                        self.undo()?;
                    }
                    return Err(why);
                }
            }
        }
        Ok(others.len())
    }
}

#[cfg(test)]
#[path = "annotate_tests.rs"]
mod tests;
