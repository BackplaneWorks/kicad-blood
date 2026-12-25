//! The reference a schematic symbol has in one copy of its sheet.
//!
//! KiCad keeps it in `(instances (project "name" (path "/root/sheet" (reference "R1") (unit 1))))`;
//! the `Reference` property only repeats that of the copy seen last.
use crate::editors::sexpr::{Sexpr, list, quote};

fn trimmed(path: &str) -> &str {
    path.trim_end_matches('/')
}

/// Where in `symbol` the `reference` of this copy is: the child numbers down to its value.
///
/// `here` is the full path of the copy, from the root's UUID on. Without one, a symbol with a
/// single copy is not in doubt; `Err` says that it is.
fn place(symbol: &Sexpr, project: &str, here: Option<&str>) -> Result<Option<[usize; 5]>, String> {
    let mut all = vec![];
    for (i, instances) in symbol.items().iter().enumerate().filter(|(_, n)| n.key() == "instances") {
        for (j, owner) in instances.items().iter().enumerate().filter(|(_, n)| n.key() == "project") {
            for (k, path) in owner.items().iter().enumerate().filter(|(_, n)| n.key() == "path") {
                let Some(l) = path.items().iter().position(|n| n.key() == "reference") else { continue };
                if path.items()[l].items().len() > 1 {
                    all.push((owner.arg(0), path.arg(0), [i, j, k, l, 1]));
                }
            }
        }
    }
    if let Some(here) = here {
        // A project saved under another name leaves the same path under both.
        all.retain(|a| trimmed(&a.1) == trimmed(here));
        return Ok(all.iter().find(|a| a.0 == project).or(all.first()).map(|a| a.2));
    }
    // A sheet shared between projects has the copies of each; only ours count when it is named.
    if all.iter().any(|a| a.0 == project) {
        all.retain(|a| a.0 == project);
    }
    match all.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one.2)),
        many => Err(format!("This symbol is on {} copies of its sheet; open the sheet from the hierarchy first", many.len())),
    }
}

/// The reference in this copy, or `None` when the file has none for it.
pub(crate) fn reference(symbol: &Sexpr, project: &str, here: Option<&str>) -> Option<String> {
    reference_unit(symbol, project, here).map(|pair| pair.0)
}

/// The unit belongs to the same instance as the reference, including on reused sheets.
pub(crate) fn reference_unit(symbol: &Sexpr, project: &str, here: Option<&str>) -> Option<(String, Option<u32>)> {
    let at = place(symbol, project, here).ok()??;
    let path = at[..3].iter().try_fold(symbol, |n, &i| n.items().get(i))?;
    let unit = path.get("unit").and_then(|u| u.arg(0).parse().ok());
    Some((path.items().get(at[3])?.arg(0), unit))
}

/// Show another unit in this copy, where `reference_unit` reads it.
pub(super) fn set_unit(symbol: &mut Sexpr, project: &str, here: Option<&str>, unit: &Sexpr) -> Result<(), String> {
    let Some(at) = place(symbol, project, here)? else { return Ok(()) };
    let path = at[..3].iter().try_fold(symbol, |n, &i| n.items_mut().get_mut(i)).ok_or("The symbol's instances changed")?;
    path.set(unit.clone());
    Ok(())
}

/// Give the symbol another reference in this copy only, and in the property that repeats it.
pub(super) fn rename(symbol: &mut Sexpr, project: &str, here: Option<&str>, value: &str) -> Result<(), String> {
    let at = place(symbol, project, here)?;
    let has_instances = symbol.get("instances").is_some();
    if at.is_none() && has_instances && here.is_some() {
        return Err("The symbol has no entry for this copy of the sheet".into());
    }
    let property = symbol
        .items_mut()
        .iter_mut()
        .find(|n| n.key() == "property" && n.arg(0) == "Reference")
        .and_then(|n| n.items_mut().get_mut(2))
        .ok_or("The symbol has no Reference")?;
    *property = quote(value);
    if let Some(at) = at {
        let mut node = symbol;
        for i in at {
            node = node.items_mut().get_mut(i).ok_or("The symbol's instances changed")?;
        }
        *node = quote(value);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr::parse;

    fn symbol(projects: &[(&str, &[(&str, &str)])]) -> Sexpr {
        let projects = projects.iter().map(|(name, paths)| {
            let paths = paths.iter().map(|(p, r)| {
                list("path", [quote(p), list("reference", [quote(r)]), parse("(unit 1)").unwrap()])
            });
            list("project", std::iter::once(quote(name)).chain(paths))
        });
        let mut node = parse(r#"(symbol (lib_id "D") (property "Reference" "D214" (at 0 0 0)))"#).unwrap();
        node.items_mut().push(list("instances", projects));
        node
    }
    fn four() -> Sexpr {
        symbol(&[("qpp", &[("/r/c1", "D214"), ("/r/c4", "D514")]), ("other", &[("/x/c4", "D9")])])
    }

    #[test]
    fn each_copy_has_its_own() {
        let s = four();
        assert_eq!(reference(&s, "qpp", Some("/r/c4")).as_deref(), Some("D514"));
        assert_eq!(reference(&s, "qpp", Some("/r/c1/")).as_deref(), Some("D214"));
        assert_eq!(reference(&s, "other", None).as_deref(), Some("D9"));
        // Opened by itself, a sheet's file name can be that of another project in it.
        assert_eq!(reference(&s, "other", Some("/r/c4")).as_deref(), Some("D514"));
        assert_eq!(reference(&s, "qpp", Some("/r/c9")), None);
    }
    #[test]
    fn our_project_wins_where_two_share_a_path() {
        let s = symbol(&[("old", &[("/r", "R1")]), ("new", &[("/r", "R2")])]);
        assert_eq!(reference(&s, "new", Some("/r")).as_deref(), Some("R2"));
        assert_eq!(reference(&s, "third", Some("/r")).as_deref(), Some("R1"));
    }
    #[test]
    fn a_rename_leaves_the_other_copies() {
        let mut s = four();
        rename(&mut s, "qpp", Some("/r/c4"), "D777").unwrap();
        let wanted = four().compact().replace("D514", "D777").replace("\"Reference\" \"D214\"", "\"Reference\" \"D777\"");
        assert_eq!(s.compact(), wanted);
    }
    #[test]
    fn a_doubtful_rename_changes_nothing() {
        let mut s = four();
        assert!(rename(&mut s, "qpp", None, "D1").unwrap_err().contains("2 copies"));
        assert!(rename(&mut s, "qpp", Some("/r/c9"), "D1").is_err());
        assert_eq!(s.compact(), four().compact());
    }
    #[test]
    fn a_single_copy_needs_no_path() {
        // The project was renamed: its one entry still counts.
        let mut s = symbol(&[("old", &[("/r", "R1")])]);
        rename(&mut s, "new", None, "R?").unwrap();
        assert_eq!(reference(&s, "new", Some("/r")).as_deref(), Some("R?"));
        // Not annotated yet, no instances at all.
        let mut bare = parse(r#"(symbol (property "Reference" "R?"))"#).unwrap();
        rename(&mut bare, "new", Some("/r"), "R2").unwrap();
        assert_eq!(bare.compact(), r#"(symbol (property "Reference" "R2"))"#);
    }

    #[test]
    fn the_unit_is_set_where_it_is_read() {
        let mut n = symbol(&[("other", &[("/r/a", "U1")])]);
        set_unit(&mut n, "mine", None, &parse("(unit 3)").unwrap()).unwrap();
        assert_eq!(reference_unit(&n, "mine", None), Some(("U1".into(), Some(3))));
        assert_eq!(n.compact().matches("(unit 3)").count(), 1);
    }
}
