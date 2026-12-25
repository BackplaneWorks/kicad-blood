//! Pins of a symbol in each other's place, and the labels on pins or units exchanged, by KiCad's rules.
use super::back_annotate::{Sheets, exchange_pins};
use super::back_nets::{Pin, library, pins};
use super::on_pins::{self, PinSpot};
use super::update_pcb::word;
use super::*;
use crate::editors::sexpr::{Sexpr, quote};
use std::collections::BTreeMap;

/// A pin of a symbol on the sheet, for a person to choose.
#[derive(Clone, Debug, PartialEq)]
pub struct Swappable {
    pub symbol: u64,
    /// Its own number, by which it is selected.
    pub id: Option<u64>,
    /// What a Pin Helper puts on it.
    pub spot: PinSpot,
    pub reference: String,
    pub number: String,
    /// By the function chosen for it.
    pub name: String,
    pub kind: String,
    pub at: XY,
    /// The one label on its wire, if no other pin is on that.
    pub label: Option<(u64, String)>,
}

pub(super) type At = (i64, i64);

pub(super) fn nm([x, y]: XY) -> At {
    ((x * 1e6).round() as i64, (y * 1e6).round() as i64)
}
fn on(p: At, [a, b]: [At; 2]) -> bool {
    let [d, e] = [(b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1)].map(|v| (v.0 as i128, v.1 as i128));
    d.0 * e.1 == d.1 * e.0 && (0..=d.0 * d.0 + d.1 * d.1).contains(&(d.0 * e.0 + d.1 * e.1))
}

/// What is joined to what on one sheet, by the wires alone and not by name.
#[derive(Default)]
struct Joined {
    of: Vec<usize>,
    points: HashMap<At, usize>,
    lines: Vec<([At; 2], usize)>,
}
impl Joined {
    fn point(&mut self, p: At) -> usize {
        let next = self.of.len();
        let i = *self.points.entry(p).or_insert(next);
        if i == next {
            self.of.push(i);
        }
        i
    }
    fn root(&self, mut i: usize) -> usize {
        while self.of[i] != i {
            i = self.of[i];
        }
        i
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.of[a.max(b)] = a.min(b);
    }
    /// A label, a junction and a bus entry hold on to the middle of a wire too.
    fn hold(&mut self, p: At) -> usize {
        let i = self.point(p);
        for k in 0..self.lines.len() {
            if on(p, self.lines[k].0) {
                self.join(i, self.lines[k].1);
            }
        }
        i
    }
    fn read(sheet: &Sexpr) -> Self {
        let mut out = Self::default();
        for w in sheet.all("wire") {
            let ends: Vec<At> = w.get("pts").into_iter().flat_map(|p| p.all("xy")).filter_map(|p| Some(nm([p.num(0)?, p.num(1)?]))).collect();
            for pair in ends.windows(2) {
                let [a, b] = [pair[0], pair[1]].map(|p| out.point(p));
                out.join(a, b);
                out.lines.push(([pair[0], pair[1]], a));
            }
        }
        for at in sheet.all("junction").filter_map(|j| j.xy("at")) {
            out.hold(nm(at));
        }
        out
    }
}

/// The one label that each of these pins has to itself, by its place in the sheet.
fn labels(sheet: &Sexpr, all: &[(usize, Pin)]) -> Vec<Option<usize>> {
    let mut joined = Joined::read(sheet);
    let names: Vec<(usize, usize)> = sheet.items().iter().enumerate()
        .filter(|(_, n)| matches!(n.key(), "label" | "global_label" | "hierarchical_label"))
        .filter_map(|(i, n)| Some((i, joined.hold(nm(n.xy("at")?))))).collect();
    let ends: Vec<usize> = all.iter().map(|(_, p)| joined.point(nm(p.at))).collect();
    let mut found: HashMap<usize, (usize, Vec<usize>)> = HashMap::new();
    ends.iter().for_each(|&e| found.entry(joined.root(e)).or_default().0 += 1);
    for (i, at) in names {
        if let Some(f) = found.get_mut(&joined.root(at)) {
            f.1.push(i);
        }
    }
    ends.iter().map(|&e| match &found[&joined.root(e)] {
        (1, one) if one.len() == 1 => Some(one[0]),
        _ => None,
    }).collect()
}

/// Every pin that is drawn, with the place of its symbol in the sheet.
pub(super) fn drawn(sheet: &Sexpr, unit: impl Fn(&Sexpr) -> u32) -> Vec<(usize, Pin)> {
    let own: BTreeMap<String, &Sexpr> = library(sheet);
    let of = |n: &Sexpr| Some(word(n, "lib_name")).filter(|w| !w.is_empty()).unwrap_or_else(|| word(n, "lib_id"));
    sheet.items().iter().enumerate().filter(|(_, n)| n.key() == "symbol")
        .flat_map(|(i, n)| own.get(&of(n)).map(|def| pins(def, n, unit(n))).unwrap_or_default().into_iter().map(move |p| (i, p))).collect()
}

/// The labels on the pins of each unit, those of the same place in one row.
fn rows(sheet: &Sexpr, all: &[(usize, Pin)], units: &[usize]) -> R<Vec<Vec<usize>>> {
    let labels = labels(sheet, all);
    let mut columns: Vec<Vec<usize>> = vec![];
    for u in units {
        let mut own: Vec<(At, usize)> = vec![];
        for ((_, pin), label) in all.iter().zip(&labels).filter(|((i, _), _)| i == u) {
            own.push((nm(pin.at), label.ok_or("Each pin of the units needs one label on its wire, and no other pin")?));
        }
        own.sort_unstable();
        columns.push(own.into_iter().map(|o| o.1).collect());
    }
    if columns.len() < 2 || columns[0].is_empty() || columns.iter().any(|c| c.len() != columns[0].len()) {
        return Err("Select two or more units of one part that have as many pins".into());
    }
    Ok((0..columns[0].len()).map(|k| columns.iter().map(|c| c[k]).collect()).collect())
}

impl Doc {
    pub(super) fn whole_sheet(&mut self) -> R<Sexpr> {
        if self.kind != KB_DOC_SCHEMATIC {
            return Err("Open a schematic first".into());
        }
        sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())
    }
    pub(super) fn unit_here(&self, n: &Sexpr) -> (Option<String>, u32) {
        let (project, here) = self.copy();
        let own = instances::reference_unit(n, project, here);
        let unit = own.as_ref().and_then(|o| o.1).or_else(|| word(n, "unit").parse().ok()).unwrap_or(1);
        (own.map(|o| o.0), unit)
    }
    fn places(&self, sheet: &Sexpr) -> HashMap<(u64, u64), usize> {
        sheet.items().iter().enumerate().filter_map(|(i, n)| Some((uuid_words(&n.get("uuid")?.arg(0))?, i))).collect()
    }
    pub(super) fn swappable(&mut self) -> R<Vec<Swappable>> {
        let sheet = self.whole_sheet()?;
        let all = drawn(&sheet, |n| self.unit_here(n).1);
        let ids: HashMap<(u64, u64), u64> = self.items.iter().zip(&self.ids).filter(|(t, _)| t.parent == KB_NONE).map(|(t, id)| ((t.uuid_hi, t.uuid_lo), *id)).collect();
        let id = |i: usize| ids.get(&uuid_words(&word(&sheet.items()[i], "uuid"))?).copied();
        let labels = labels(&sheet, &all);
        let mut own: HashMap<(u64, String, At), u64> = HashMap::new();
        for (i, t) in self.items.iter().enumerate().filter(|(_, t)| t.kind == KB_ITEM_PIN) {
            if let Some(&piece) = self.pieces.of.get(i).filter(|p| **p != 0) {
                own.entry((self.ids[i], self.text_at(t.name_off, t.name_len)?.to_owned(), (t.at_x, t.at_y))).or_insert(piece);
            }
        }
        Ok(all.iter().zip(labels).filter_map(|((i, pin), label)| {
            let n = &sheet.items()[*i];
            let (symbol, reference) = (id(*i)?, self.unit_here(n).0.unwrap_or_else(|| update_pcb::said(n, "Reference")));
            Some(Swappable {
                symbol,
                id: own.get(&(symbol, pin.number.clone(), nm(pin.at))).copied(),
                spot: on_pins::of_symbol(pin, &reference),
                reference,
                number: pin.number.clone(),
                name: if pin.shown.is_empty() { pin.name.clone() } else { pin.shown.clone() },
                kind: pin.kind.clone(),
                at: pin.at,
                label: label.and_then(|l| Some((id(l)?, sheet.items()[l].arg(0)))),
            })
        }).collect())
    }
    /// The pins of the sheets on this one, each by its own number.
    pub(super) fn sheet_pin_spots(&mut self) -> R<Vec<(u64, PinSpot)>> {
        let sheet = self.whole_sheet()?;
        let vars = std::cell::OnceCell::new();
        let ids: HashMap<(u64, u64), u64> = self.items.iter().zip(&self.pieces.of).filter(|(t, p)| t.kind == KB_ITEM_SHEET_PIN && **p != 0).map(|(t, p)| ((t.uuid_hi, t.uuid_lo), *p)).collect();
        Ok(sheet.all("sheet").flat_map(|s| s.all("pin").map(move |p| (s, p))).filter_map(|(s, p)| Some((*ids.get(&uuid_words(&word(p, "uuid"))?)?, on_pins::of_sheet(p, self.spelled(&p.arg(0), "", Some(&word(s, "uuid")), &vars))?))).collect())
    }
    /// The rows of labels that change places when these units exchange theirs.
    pub(super) fn unit_labels(&mut self, ids: &[u64]) -> R<Vec<Vec<u64>>> {
        let sheet = self.whole_sheet()?;
        let places = self.places(&sheet);
        let mut units = vec![];
        for &id in ids {
            let t = self.get(id)?;
            // Wires and labels chosen along with the units are no matter.
            units.extend(places.get(&(t.uuid_hi, t.uuid_lo)).copied().filter(|&i| sheet.items()[i].key() == "symbol"));
        }
        let part = |i: usize| (self.unit_here(&sheet.items()[i]).0, word(&sheet.items()[i], "lib_id"));
        if units.iter().any(|&u| part(u) != part(units[0])) {
            return Err("Select only units of one part".into());
        }
        let all = drawn(&sheet, |n| self.unit_here(n).1);
        let mut out = vec![];
        for row in rows(&sheet, &all, &units)? {
            out.push(row.into_iter().map(|l| Session::find(self, &word(&sheet.items()[l], "uuid"))).collect::<R<Vec<_>>>()?);
        }
        Ok(out)
    }
    /// Each label gets the words of the one before it in its row, and the first those of the last.
    pub(super) fn swap_labels(&mut self, rows: &[Vec<u64>]) -> R<Vec<Sexpr>> {
        let (mut out, mut symbols) = (vec![], None);
        for row in rows {
            let mut nodes = row.iter().map(|id| self.expression(self.get(*id)?)).collect::<R<Vec<_>>>()?;
            if nodes.len() < 2 || nodes.iter().any(|n| !matches!(n.key(), "label" | "global_label" | "hierarchical_label")) {
                return Err("Only labels exchange their names".into());
            }
            let mut words: Vec<String> = nodes.iter().map(|n| n.arg(0)).collect();
            words.rotate_right(1);
            for (n, w) in nodes.iter_mut().zip(words) {
                *n.items_mut().get_mut(1).ok_or("A label without a name")? = quote(&w);
                self.resettle(n, &mut symbols)?;
            }
            out.extend(nodes);
        }
        Ok(out)
    }
    /// The symbol with each of these pins, by number, in the place of the next and the last in that of the first,
    /// and its new drawing when the sheet has none like it.
    pub(super) fn swap_two_pins<S: AsRef<str>>(&mut self, id: u64, row: impl AsRef<[S]>) -> R<Vec<Sexpr>> {
        let sheet = self.whole_sheet()?;
        let t = self.get(id)?;
        let at = *self.places(&sheet).get(&(t.uuid_hi, t.uuid_lo)).ok_or("The symbol is not on the sheet")?;
        let n = &sheet.items()[at];
        if n.get("instances").is_some_and(|i| i.all("project").flat_map(|p| p.all("path")).count() > 1) {
            return Err("The sheet is used more than once, so its pins stay".into());
        }
        let unit = self.unit_here(n).1;
        let mut sheets = Sheets::one(sheet);
        let pairs: Vec<[&str; 2]> = row.as_ref().windows(2).map(|w| [w[0].as_ref(), w[1].as_ref()]).collect();
        if pairs.is_empty() || pairs.iter().any(|p| p[0] == p[1]) {
            return Err("Select two or more pins of one symbol".into());
        }
        exchange_pins(&mut sheets, (0, at), unit, &pairs).ok_or("The symbol has no such two pins")?;
        Ok(sheets.changed())
    }
}

#[cfg(test)]
#[path = "pin_swaps_tests.rs"]
pub(super) mod tests;
