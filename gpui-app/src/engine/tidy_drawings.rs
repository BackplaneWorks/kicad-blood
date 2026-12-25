//! Cleanup Graphics: drawings that are nothing, drawings that are there twice, four lines that are a
//! rectangle, and gaps in the board's outline, by KiCad's `GRAPHICS_CLEANER`. Unlike in KiCad locked
//! drawings stay as they are, and a filled shape is not the double of an open one.
use super::board_edits::Batch;
use super::convert::width;
use super::corner_cuts::{mm_of, nm};
use super::mend::brought_together;
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num};
// The footprint editor converts with the same rules.
pub(crate) use super::convert::{filled, lines, solid::covered_by};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

/// Points nearer than this are the same, in nm: KiCad's DRC epsilon.
const SAME: f64 = 500.;
/// How straight a curve is that KiCad takes for a line.
const BENT: f64 = 5000.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tidying {
    /// Those that are nothing or there twice.
    pub redundant: bool,
    pub rectangles: bool,
    /// Gaps in the outline of the board up to this wide, in mm, are closed.
    pub outline: Option<f64>,
}

/// The drawings of a board that may be changed, in the order of the file.
pub struct Drawings(Vec<(u64, Sexpr)>);

#[derive(Debug, Default, PartialEq)]
pub struct Tidied {
    pub nothing: Vec<u64>,
    pub twice: Vec<u64>,
    pub moved: Vec<(u64, Sexpr)>,
    /// The four lines, and the rectangle they are.
    pub rectangles: Vec<([u64; 4], Sexpr)>,
}
impl Tidied {
    pub fn gone(&self) -> impl Iterator<Item = u64> + '_ {
        self.nothing.iter().chain(&self.twice).copied().chain(self.rectangles.iter().flat_map(|r| r.0))
    }
    pub fn touched(&self) -> Vec<u64> {
        self.gone().chain(self.moved.iter().map(|m| m.0)).collect::<BTreeSet<_>>().into_iter().collect()
    }
}

/// The points that say where a drawing is. None for an outline, of which KiCad compares none.
fn points(n: &Sexpr) -> Option<Vec<XY>> {
    let of = |keys: &[&str]| keys.iter().map(|k| n.xy(k).map(nm)).collect::<Option<Vec<_>>>();
    match n.key() {
        "gr_line" | "gr_rect" => of(&["start", "end"]),
        "gr_circle" => of(&["center", "end"]),
        "gr_arc" => of(&["start", "end", "mid"]),
        "gr_curve" => {
            let v: Vec<XY> = n.get("pts")?.all("xy").filter_map(|p| Some(nm([p.num(0)?, p.num(1)?]))).collect();
            (v.len() == 4).then_some(v)
        }
        _ => None,
    }
}
fn near(a: XY, b: XY, by: f64) -> bool {
    (a[0] - b[0]).abs() < by && (a[1] - b[1]).abs() < by
}
fn nothing(n: &Sexpr, p: &[XY]) -> bool {
    match n.key() {
        "gr_circle" => p[0] == p[1],
        "gr_curve" => near(p[0], p[3], SAME) && near(p[0], p[1], BENT) && near(p[0], p[2], BENT),
        _ => near(p[0], p[1], SAME),
    }
}
/// Everything but the place that makes two drawings alike.
fn look(n: &Sexpr) -> String {
    let part = |k: &str| n.get(k).map(Sexpr::compact).unwrap_or_default();
    format!("{} {} {:?} {}", n.key(), part("layer"), width(n).map(|w| (w * 1e6).round()), part("fill"))
}

impl Drawings {
    /// These, each by a number of its own, in the order of the file.
    pub fn of(all: Vec<(u64, Sexpr)>) -> Self {
        Self(all)
    }
    pub fn clean(&self, how: Tidying) -> Tidied {
        let mut out = Tidied::default();
        let at: Vec<Option<Vec<XY>>> = self.0.iter().map(|(_, n)| points(n)).collect();
        let empty: Vec<bool> = self.0.iter().zip(&at).map(|((_, n), p)| p.as_ref().is_some_and(|p| nothing(n, p))).collect();
        let mut gone = HashSet::new();
        if how.redundant {
            self.twice(&at, &empty, &mut out, &mut gone);
        }
        // Later steps see what the earlier ones made of it.
        let mut now: Vec<Sexpr> = self.0.iter().map(|d| d.1.clone()).collect();
        if let Some(most) = how.outline {
            let edge: Vec<usize> = (0..now.len())
                .filter(|i| !empty[*i] && !gone.contains(i) && now[*i].get("layer").is_some_and(|l| l.arg(0) == "Edge.Cuts"))
                .collect();
            for (k, n) in brought_together(edge.iter().map(|i| now[*i].clone()).collect(), most * 1e6) {
                now[edge[k]] = n.clone();
                out.moved.push((self.0[edge[k]].0, n));
            }
        }
        if how.rectangles {
            self.rectangles(&now, &empty, &mut out, &gone);
            let used: HashSet<u64> = out.rectangles.iter().flat_map(|r| r.0).collect();
            out.moved.retain(|m| !used.contains(&m.0));
        }
        out
    }

    fn twice(&self, at: &[Option<Vec<XY>>], empty: &[bool], out: &mut Tidied, gone: &mut HashSet<usize>) {
        let cell = |p: XY| p.map(|v| (v / SAME).floor() as i64);
        // Alike and near where the other begins; those before it in the file only.
        let mut seen: HashMap<(String, [i64; 2]), Vec<usize>> = HashMap::new();
        for (i, (id, n)) in self.0.iter().enumerate() {
            let Some(p) = &at[i] else { continue };
            if empty[i] {
                out.nothing.push(*id);
                gone.insert(i);
                continue;
            }
            let (look, c) = (look(n), cell(p[0]));
            let around = (-1..=1).flat_map(|x| (-1..=1).map(move |y| [c[0] + x, c[1] + y]));
            let same = |k: &usize| {
                let q = at[*k].as_ref().expect("it was put there with its points");
                // The centre says how an arc bends; its middle is as good.
                p.iter().zip(q).all(|(a, b)| near(*a, *b, SAME))
            };
            if around.into_iter().any(|c| seen.get(&(look.clone(), c)).is_some_and(|v| v.iter().any(same))) {
                out.twice.push(*id);
                gone.insert(i);
            } else {
                seen.entry((look, c)).or_default().push(i);
            }
        }
    }

    fn rectangles(&self, now: &[Sexpr], empty: &[bool], out: &mut Tidied, gone: &HashSet<usize>) {
        struct Side {
            i: usize,
            from: XY,
            to: XY,
            look: String,
        }
        let key = |p: XY| p.map(|v| v as i64);
        let mut sides = vec![];
        for (i, n) in now.iter().enumerate() {
            if n.key() != "gr_line" || empty[i] || gone.contains(&i) {
                continue;
            }
            let Some([a, b]) = points(n).and_then(|p| <[XY; 2]>::try_from(p).ok()) else { continue };
            if a[0] == b[0] || a[1] == b[1] {
                let (from, to) = if a[0] > b[0] || a[1] > b[1] { (b, a) } else { (a, b) };
                // Lines of two nets are not one shape.
                let net = n.get("net").map(Sexpr::compact).unwrap_or_default();
                sides.push(Side { i, from, to, look: format!("{} {net}", look(n)) });
            }
        }
        let mut begins: HashMap<[i64; 2], Vec<usize>> = HashMap::new();
        sides.iter().enumerate().for_each(|(k, s)| begins.entry(key(s.from)).or_default().push(k));
        let mut used = vec![false; sides.len()];
        for k in 0..sides.len() {
            if used[k] {
                continue;
            }
            let from = |p: XY, not: &[usize]| {
                let all = begins.get(&key(p)).into_iter().flatten().copied();
                all.into_iter().find(|j| !not.contains(j) && !used[*j] && sides[*j].look == sides[k].look)
            };
            let Some(other) = from(sides[k].from, &[k]) else { continue };
            let (left, top) = if sides[k].from[0] == sides[k].to[0] { (k, other) } else { (other, k) };
            let (Some(right), Some(bottom)) = (from(sides[top].to, &[top, left]), from(sides[left].to, &[top, left])) else { continue };
            if sides[right].to != sides[bottom].to {
                continue;
            }
            let four = [left, top, right, bottom];
            four.iter().for_each(|j| used[*j] = true);
            let line = &now[sides[top].i];
            let at = |k: &str, p: XY| list(k, mm_of(p).map(num));
            let mut n = list("gr_rect", [at("start", sides[top].from), at("end", sides[bottom].to)]);
            for part in line.items()[1..].iter().filter(|c| !matches!(c.key(), "start" | "end" | "uuid" | "tstamp" | "fill")) {
                n.items_mut().push(part.clone());
                if part.key() == "stroke" {
                    n.items_mut().push(list("fill", [atom("no")]));
                }
            }
            n.items_mut().push(placement::fresh());
            out.rectangles.push((four.map(|j| self.0[sides[j].i].0), n));
        }
    }
}

impl Doc {
    pub(super) fn drawings(&mut self) -> R<Drawings> {
        if self.kind != KB_DOC_BOARD {
            return Err("This works on a board".into());
        }
        let mut all = vec![];
        for i in 0..self.items.len() {
            let (t, id) = (self.items[i], self.ids[i]);
            let other = matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_PAD | KB_ITEM_ZONE | KB_ITEM_FOOTPRINT | KB_ITEM_GROUP | KB_ITEM_FIELD);
            if other || t.parent != KB_NONE || (t.uuid_hi, t.uuid_lo) == (0, 0) {
                continue;
            }
            let n = self.expression(t)?;
            if matches!(n.key(), "gr_line" | "gr_rect" | "gr_circle" | "gr_arc" | "gr_curve") && !self.kind(id)?.1 {
                all.push((id, n));
            }
        }
        Ok(Drawings(all))
    }
    pub(super) fn tidy_drawings(&mut self, how: Tidying) -> R<Batch> {
        if how.outline.is_some_and(|m| !(m > 0. && m < 1e3)) {
            return Err("Type a length above zero".into());
        }
        let found = self.drawings()?.clean(how);
        let mut batch = Batch::default();
        let gone: Vec<u64> = found.gone().collect();
        for id in self.groups.deletion(&gone) {
            batch.gone.push(self.get(id)?);
        }
        batch.put = found.moved.into_iter().map(|m| m.1).chain(found.rectangles.into_iter().map(|r| r.1)).collect();
        if batch.gone.is_empty() && batch.put.is_empty() {
            return Err("There is nothing to clean up".into());
        }
        Ok(batch)
    }
}

#[cfg(test)]
#[path = "tidy_drawings_tests.rs"]
mod tests;
