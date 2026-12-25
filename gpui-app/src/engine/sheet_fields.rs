//! The fields of a symbol, a sheet or a label on a schematic, each by itself: moved, turned, mirrored, hidden and
//! set, by KiCad's rules. In a file they have no id, only a name, which no two of an item share.
use super::autoplace::labels::{ACROSS, align, aligned};
use super::sheet_settings::put;
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num};
use crate::editors::tools::{Edit, Mirror};

const DOWN: [&str; 2] = ["top", "bottom"];
const SIDES: &[&str] = &["left", "center", "right"];
const HEIGHTS: &[&str] = &["top", "center", "bottom"];
const YES: &[&str] = &["yes", "no"];
const OWN: &str = "This works on a whole symbol, sheet or label, not on one of its fields";

/// Stands for a UUID among the names of pieces.
pub(super) fn key_of(name: &str) -> (u64, u64) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    name.hash(&mut h);
    (h.finish(), 0)
}
/// Where the field is in the node of what it belongs to.
fn place(owner: &Sexpr, name: &str) -> R<usize> {
    let mut all = owner.items().iter().enumerate().filter(|(_, n)| n.key() == "property" && n.arg(0) == name).map(|(i, _)| i);
    match (all.next(), all.next()) {
        (Some(i), None) => Ok(i),
        (None, _) => Err(format!("There is no field {name} here")),
        _ => Err(format!("Two fields here are named {name}")),
    }
}
fn at(n: &Sexpr) -> R<XY> {
    n.xy("at").ok_or_else(|| "The field has no place".into())
}
fn set_at(n: &mut Sexpr, p: XY) -> R<()> {
    let items = n.get_mut("at").ok_or("The field has no place")?.items_mut();
    items[1..3].clone_from_slice(&p.map(num));
    Ok(())
}
pub(super) fn upright(n: &Sexpr) -> bool {
    n.get("at").and_then(|a| a.num(2)).unwrap_or(0.).rem_euclid(180.) == 90.
}
fn set_upright(n: &mut Sexpr, up: bool) -> R<()> {
    let p = at(n)?;
    n.set(list("at", [num(p[0]), num(p[1]), num(if up { 90. } else { 0. })]));
    Ok(())
}
fn other(n: &mut Sexpr, pair: [&str; 2]) {
    let to = aligned(n, pair).map(|i| 1 - i);
    align(n, pair, to);
}
/// A quarter about `center`, against the clock or `back`. Its text goes on reading to the right or upwards.
fn quarter(n: &mut Sexpr, center: XY, back: bool) -> R<()> {
    let up = upright(n);
    if up != back {
        other(n, ACROSS);
    }
    set_upright(n, !up)?;
    let [x, y] = at(n)?;
    let (dx, dy) = (x - center[0], y - center[1]);
    set_at(n, if back { [center[0] - dy, center[1] + dx] } else { [center[0] + dy, center[1] - dx] })
}
fn hidden(n: &Sexpr) -> bool {
    n.flag("hide") || n.get("effects").is_some_and(|e| e.flag("hide"))
}
/// `inside`: files of KiCad 9 and before say it among the effects.
fn set_hidden(n: &mut Sexpr, hide: bool, inside: bool) {
    let drop = |n: &mut Sexpr| n.items_mut().retain(|c| c.key() != "hide" && c.text() != "hide");
    if let Some(e) = n.get_mut("effects") {
        drop(e);
    }
    // The name and the text of a field are strings and stay, whatever they say.
    n.items_mut().retain(|c| c.key() != "hide" && !matches!(c, Sexpr::Atom(a) if a == "hide"));
    if !hide {
        return;
    }
    let new = list("hide", [atom("yes")]);
    match n.get_mut("effects").filter(|_| inside) {
        Some(e) => e.items_mut().push(new),
        None => put(n, new, &["show_name", "do_not_autoplace", "effects"]),
    }
}

/// All there is to set on a field beside what every text has, and its value.
fn settings(n: &Sexpr) -> Vec<(&'static str, String)> {
    let word = |b: bool| if b { "yes" } else { "no" }.to_owned();
    let side = |pair, all: &[&str]| match aligned(n, pair) {
        Some(0) => all[0],
        Some(_) => all[2],
        None => all[1],
    }.to_owned();
    let [x, y] = n.xy("at").unwrap_or_default();
    vec![
        ("X", num(x).text()),
        ("Y", num(y).text()),
        ("Angle", if upright(n) { "90" } else { "0" }.into()),
        ("Horizontal alignment", side(ACROSS, SIDES)),
        ("Vertical alignment", side(DOWN, HEIGHTS)),
        ("Visible", word(!hidden(n))),
        ("Show name", word(n.flag("show_name"))),
        ("Place automatically", word(!n.flag("do_not_autoplace"))),
    ]
}
pub(super) fn choices(key: &str) -> &'static [&'static str] {
    match key {
        "Angle" => &["0", "90"],
        "Horizontal alignment" => SIDES,
        "Vertical alignment" => HEIGHTS,
        "Visible" | "Show name" | "Place automatically" | "Bold" | "Italic" => YES,
        _ => &[],
    }
}
/// `Ok(false)` when it is not one of `settings`.
fn change(n: &mut Sexpr, key: &str, value: &str, inside: bool) -> R<bool> {
    let all = choices(key);
    let value = value.trim();
    let bare = if key == "Angle" { value.trim_end_matches('°') } else { value };
    let which = all.iter().position(|c| c.eq_ignore_ascii_case(bare));
    if which.is_none() && !all.is_empty() {
        return Err(format!("{key} is one of: {}", all.join(", ")));
    }
    let which = which.unwrap_or(0);
    let flag = |n: &mut Sexpr, word: &str, on: bool, after: &[&str]| {
        n.items_mut().retain(|c| c.key() != word);
        put(n, list(word, [atom(if on { "yes" } else { "no" })]), after);
    };
    match key {
        "X" | "Y" => {
            let mut p = at(n)?;
            p[(key == "Y") as usize] = length(value)?;
            set_at(n, p)?;
        }
        "Angle" => set_upright(n, which == 1)?,
        "Horizontal alignment" => align(n, ACROSS, [Some(0), None, Some(1)][which]),
        "Vertical alignment" => align(n, DOWN, [Some(0), None, Some(1)][which]),
        "Visible" => set_hidden(n, which == 1, inside),
        "Show name" => flag(n, "show_name", which == 0, &["do_not_autoplace", "effects"]),
        "Place automatically" => flag(n, "do_not_autoplace", which == 1, &["effects"]),
        _ => return Ok(false),
    }
    Ok(true)
}

/// Whether what is hidden in this item is so by a word among its effects.
fn old_way(owner: &Sexpr) -> bool {
    owner.all("property").any(|p| p.get("effects").is_some_and(|e| e.flag("hide")))
}
/// Whether this field says which file a sheet shows. Files of KiCad 6 write it as two words.
fn links(owner: &Sexpr, name: &str) -> bool {
    owner.key() == "sheet" && matches!(name, "Sheetfile" | "Sheet file")
}
/// Once a person has put a field somewhere, KiCad arranges none of that item by itself.
fn by_hand(owner: &mut Sexpr) {
    owner.items_mut().retain(|c| c.key() != "fields_autoplaced");
}

impl Doc {
    pub(super) fn field_name(&self, id: u64) -> R<String> {
        let t = self.raw(id)?;
        Ok(self.text_at(t.name_off, t.name_len)?.to_owned())
    }
    /// The field as its file has it, and what it belongs to.
    fn field_of(&self, id: u64) -> R<(Sexpr, Sexpr)> {
        let owner = self.expression(self.get(self.owner(id)?)?)?;
        let n = owner.items()[place(&owner, &self.field_name(id)?)?].clone();
        Ok((n, owner))
    }
    pub(super) fn field_node(&self, id: u64) -> R<Sexpr> {
        Ok(self.field_of(id)?.0)
    }
    pub(super) fn field_properties(&self, id: u64) -> R<Properties> {
        let (n, owner) = self.field_of(id)?;
        let name = n.arg(0);
        // Parts of a sheet that is there more than once have a number for each.
        let text = Some(&owner).filter(|o| o.key() == "symbol" && name == "Reference").and_then(|o| self.reference(o)).unwrap_or(n.arg(1));
        let said = |k: &str, v: String, free: bool| (k.to_owned(), v, free);
        let mut out = vec![said("Kind", "field".into(), false), said("Name", name.clone(), false), said("Text", text, !links(&owner, &name))];
        out.extend(sheet_settings::letters(&n).into_iter().chain(settings(&n)).map(|(k, v)| said(k, v, true)));
        Ok(out)
    }
    /// Sets one of its properties in the node of what it belongs to.
    pub(super) fn set_field(&self, owner: &mut Sexpr, id: u64, key: &str, value: &str) -> R<()> {
        let name = self.field_name(id)?;
        if key == "Text" {
            if links(owner, &name) {
                return Err("The file of a sheet is changed on the sheet, not on this text".into());
            }
            return self.set_one(owner, &name, value);
        }
        let (i, inside) = (place(owner, &name)?, old_way(owner));
        let n = &mut owner.items_mut()[i];
        if change(n, key, value, inside)? {
            if !matches!(key, "Visible" | "Show name" | "Place automatically") {
                by_hand(owner);
            }
            return Ok(());
        }
        if !sheet_settings::set_letters(n, key, value)? {
            return Err(format!("A field has no {key} to set"));
        }
        Ok(())
    }
    /// What moving, turning, mirroring or hiding these makes of what they belong to.
    pub(super) fn staged_fields(&self, ids: &[u64], edit: &Edit) -> R<Vec<Sexpr>> {
        let alone = crate::editors::shared::touches(edit).0.len() == 1;
        self.each_owner(ids, &mut |owner, ids| {
            for id in ids {
                let (i, inside) = (place(owner, &self.field_name(*id)?)?, old_way(owner));
                let n = &mut owner.items_mut()[i];
                match edit {
                    Edit::Move { delta, .. } | Edit::Drag { delta, .. } => {
                        let p = at(n)?;
                        set_at(n, [p[0] + delta[0], p[1] + delta[1]])?;
                    }
                    Edit::Rotate { center, degrees, .. } => {
                        let turns = (degrees / 90.).round();
                        if (degrees / 90. - turns).abs() > 1e-6 {
                            return Err("Fields turn by quarters".into());
                        }
                        let turns = turns.rem_euclid(4.) as usize;
                        if alone {
                            // It stays where it is and lies down or stands up.
                            let up = upright(n) != (turns % 2 == 1);
                            set_upright(n, up)?;
                        } else {
                            for _ in 0..if turns == 3 { 1 } else { turns } {
                                quarter(n, *center, turns == 3)?;
                            }
                        }
                    }
                    // Mirrored it stays too, and goes to the other side of its point.
                    Edit::Flip { mirror, .. } => other(n, if *mirror == Mirror::Horizontal { ACROSS } else { DOWN }),
                    Edit::Delete { .. } => {
                        set_hidden(n, true, inside);
                        continue;
                    }
                    _ => return Err(OWN.into()),
                }
                by_hand(owner);
            }
            Ok(())
        })
    }
    /// Those of `ids` that are fields go by `delta` in a drag that has moved `pulled` with its wires. One whose
    /// owner went goes with it, and one whose owner is written for another reason is written there.
    pub(super) fn drag_fields(&self, ids: &[u64], pulled: &[u64], delta: XY, batch: &mut board_edits::Batch) -> R<()> {
        for &id in ids.iter().filter(|id| pieces::is_sheet_field(**id)) {
            let owner = self.owner(id)?;
            if pulled.contains(&owner) {
                continue;
            }
            let (was, whole) = self.field_of(id)?;
            let to = at(&was)?;
            let to = [to[0] + delta[0], to[1] + delta[1]];
            let uuid = board_edits::identity(&whole).map(|u| u.arg(0));
            let k = batch.put.iter().position(|n| uuid.is_some() && board_edits::identity(n).map(|u| u.arg(0)) == uuid);
            let k = k.unwrap_or_else(|| {
                batch.put.push(whole);
                batch.put.len() - 1
            });
            let n = &mut batch.put[k];
            let i = place(n, &was.arg(0))?;
            set_at(&mut n.items_mut()[i], to)?;
            by_hand(n);
        }
        Ok(())
    }
    pub(super) const fn not_a_field() -> &'static str {
        OWN
    }
}

#[cfg(test)]
#[path = "sheet_fields_tests.rs"]
mod tests;
