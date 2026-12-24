//! Reference numbers for the parts of a sheet file that a new sheet symbol shows once more.
use super::clipboard::{reference_of, split};
use super::*;
use crate::editors::sexpr::{Sexpr, list, num, quote};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Numbers in use, by prefix.
pub(crate) type Used = HashSet<(String, u64)>;

fn at_path<'a>(symbol: &'a Sexpr, project: &str, path: &str) -> Option<&'a Sexpr> {
    let own = symbol.get("instances")?.all("project").find(|p| p.arg(0) == project)?;
    own.all("path").find(|p| p.arg(0).trim_end_matches('/') == path)
}
/// Adds what the parts of this copy of the sheet are called.
pub(crate) fn note(sheet: &Sexpr, project: &str, path: &str, used: &mut Used) {
    for symbol in sheet.all("symbol") {
        let name = at_path(symbol, project, path).and_then(|p| p.get("reference")).map(|r| r.arg(0)).or_else(|| reference_of(symbol));
        if let Some((prefix, Some(n))) = name.as_deref().map(split) {
            used.insert((prefix.to_owned(), n));
        }
    }
}

/// How the parts of a new copy get their numbers.
pub(crate) struct Counting<'a> {
    pub project: &'a str,
    /// Of the new copy, from the root's UUID on.
    pub path: &'a str,
    /// New numbers come after this one where they go by the page.
    pub after: Option<u64>,
    /// The copy to take the numbers of, where copies are told apart by a suffix.
    pub like: Option<&'a str>,
}
/// Give every part on `sheet` a number in the new copy. A part that has one there keeps it where
/// it is free, as when a sheet was cut and pasted; the others count on from their own. Answers the
/// places of the symbols it changed.
pub(crate) fn number_copy(sheet: &mut Sexpr, how: &Counting, used: &mut Used) -> Vec<usize> {
    let mut order: BTreeMap<(String, u64, usize), (usize, String)> = BTreeMap::new();
    for (i, n) in sheet.items().iter().enumerate().filter(|(_, n)| n.key() == "symbol") {
        let Some(name) = reference_of(n).filter(|r| !r.is_empty()) else { continue };
        let (prefix, own) = split(&name);
        order.insert((prefix.to_owned(), own.unwrap_or(u64::MAX), i), (i, name.clone()));
    }
    // The units of a part stay together.
    let mut parts: HashMap<String, String> = HashMap::new();
    let mut changed = vec![];
    for (i, name) in order.into_values() {
        let symbol = &mut sheet.items_mut()[i];
        let there = at_path(symbol, how.project, how.path).and_then(|p| p.get("reference")).map(|r| r.arg(0));
        let (prefix, own) = split(&name);
        let power = name.starts_with('#');
        let copied = how.like.filter(|_| !power).and_then(|p| at_path(symbol, how.project, p)?.get("reference").map(|r| r.arg(0)));
        let free = |n: &str| split(n).1.is_some_and(|k| !used.contains(&(split(n).0.to_owned(), k)));
        let new = if let Some(new) = parts.get(&name).filter(|_| own.is_some()) {
            new.clone()
        } else if let Some(kept) = there.clone().filter(|n| free(n)) {
            kept
        } else if let Some(copied) = copied {
            copied
        } else {
            let from = how.after.map(|a| a + 1).or(own.filter(|n| *n > 0)).unwrap_or(1);
            let n = (from..).find(|n| !used.contains(&(prefix.to_owned(), *n))).expect("endless numbers");
            format!("{prefix}{}{n}", if power { "0" } else { "" })
        };
        if let (prefix, Some(n)) = split(&new) {
            used.insert((prefix.to_owned(), n));
        }
        parts.insert(name, new.clone());
        if there.as_ref() == Some(&new) {
            continue;
        }
        let unit = symbol.get("unit").and_then(|u| u.num(0)).unwrap_or(1.);
        let entry = list("path", [quote(how.path), list("reference", [quote(&new)]), list("unit", [num(unit)])]);
        if symbol.get("instances").is_none() {
            symbol.items_mut().push(list("instances", []));
        }
        let all = symbol.get_mut("instances").expect("just put there");
        if !all.all("project").any(|p| p.arg(0) == how.project) {
            all.items_mut().push(list("project", [quote(how.project)]));
        }
        let own = all.items_mut().iter_mut().find(|p| p.key() == "project" && p.arg(0) == how.project).expect("just put there");
        match own.items_mut().iter_mut().find(|p| p.key() == "path" && p.arg(0).trim_end_matches('/') == how.path) {
            Some(old) => *old = entry,
            None => own.items_mut().push(entry),
        }
        changed.push(i);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr::parse;
    use core::prelude::v1::test;

    fn sheet() -> Sexpr {
        let part = |name: &str, unit: u32, more: &str| {
            format!(r#"(symbol (unit {unit}) (uuid "{name}{unit}") (property "Reference" "{name}") (instances (project "p" (path "/r/a" (reference "{name}") (unit {unit})) {more})))"#)
        };
        let all = [part("U1", 1, ""), part("U1", 2, ""), part("R7", 1, ""), part("#PWR03", 1, ""), part("R2", 1, r#"(path "/r/b" (reference "R40") (unit 1))"#)];
        parse(&format!("(kicad_sch {})", all.concat())).unwrap()
    }
    fn names(sheet: &Sexpr, path: &str) -> Vec<String> {
        sheet.all("symbol").map(|s| at_path(s, "p", path).unwrap().get("reference").unwrap().arg(0)).collect()
    }

    #[test]
    fn a_second_copy_gets_numbers_of_its_own() {
        let mut used = Used::new();
        let mut s = sheet();
        note(&s, "p", "/r/a", &mut used);
        assert_eq!(used.len(), 4);
        let how = Counting { project: "p", path: "/r/b", after: None, like: None };
        assert_eq!(number_copy(&mut s, &how, &mut used).len(), 4);
        // The units are one part, and the one that had a free number keeps it.
        assert_eq!(names(&s, "/r/b"), ["U2", "U2", "R8", "#PWR04", "R40"]);
        assert_eq!(names(&s, "/r/a"), ["U1", "U1", "R7", "#PWR03", "R2"]);
        assert!(s.items()[2].compact().contains(r#"(path "/r/b" (reference "U2") (unit 2))"#));
        // Nothing is left to do for a copy that has its numbers.
        let mut used = Used::new();
        note(&s, "p", "/r/a", &mut used);
        assert!(number_copy(&mut s, &how, &mut used).is_empty());
        let paged = Counting { project: "p", path: "/r/c", after: Some(300), like: None };
        number_copy(&mut s, &paged, &mut used);
        assert_eq!(names(&s, "/r/c"), ["U301", "U301", "R302", "#PWR0301", "R301"]);
        let alike = Counting { project: "p", path: "/r/d", after: None, like: Some("/r/a") };
        number_copy(&mut s, &alike, &mut used);
        assert_eq!(names(&s, "/r/d"), ["U1", "U1", "R7", "#PWR05", "R2"]);
    }
    #[test]
    fn a_number_that_is_taken_by_now_is_not_kept() {
        let mut s = sheet();
        let mut used = Used::from([("R".to_owned(), 40), ("R".to_owned(), 2)]);
        number_copy(&mut s, &Counting { project: "p", path: "/r/b", after: None, like: None }, &mut used);
        assert_eq!(names(&s, "/r/b")[4], "R3");
    }
}
