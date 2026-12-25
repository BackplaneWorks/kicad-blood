//! Cleanup Graphics in the footprint editor: that of a board, and drawings taken into the pads they lie on.
use super::*;
use super::outset::Asked;
use crate::engine::tidy_drawings::{Drawings, Tidying};

const REDUNDANT: usize = 0;
const RECTANGLES: usize = 1;
const PADS: usize = 2;

pub(super) fn rows() -> Vec<Field> {
    let row = |label: &str, value: &str| Field { label: label.into(), path: vec![], index: 0, kind: FieldKind::Flag, value: value.into() };
    vec![row("Empty and double ones", "yes"), row("Four lines to a rectangle", "yes"), row("Merge into pads", "no")]
}

/// A drawing of a footprint as one of a board, or the other way round.
pub(super) fn renamed(n: &Sexpr, from: &str, to: &str) -> Sexpr {
    let mut n = n.clone();
    if let Some(rest) = n.key().strip_prefix(from) {
        let key = format!("{to}{rest}");
        n.items_mut()[0] = crate::editors::sexpr::atom(&key);
    }
    n
}
/// The members of groups that are gone.
pub(super) fn leave_groups(cell: &mut Sexpr, went: &[String]) {
    for group in cell.items_mut().iter_mut().filter(|n| n.key() == "group") {
        if let Some(m) = group.get_mut("members") {
            m.items_mut().retain(|m| !went.contains(&m.text()));
        }
    }
}
/// Takes these out by their places, and out of their groups.
pub(super) fn take_out(cell: &mut Sexpr, gone: &[usize]) {
    let went: Vec<String> = gone.iter().filter_map(|i| pad_shapes::identity(cell.items().get(*i)?)).collect();
    let mut at = 0;
    cell.items_mut().retain(|_| {
        at += 1;
        !gone.contains(&(at - 1))
    });
    leave_groups(cell, &went);
}

/// Does what is ticked, and says what it did.
fn clean(cell: &mut Sexpr, how: Tidying, pads: bool) -> Result<String, String> {
    let mut said = vec![];
    let many = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    if how != Tidying::default() {
        let all = cell.items().iter().enumerate().filter(|(_, n)| {
            matches!(n.key(), "fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_curve") && !n.flag("locked")
        }).map(|(i, n)| (i as u64, renamed(n, "fp_", "gr_"))).collect();
        let found = Drawings::of(all).clean(how);
        let gone: Vec<usize> = found.gone().map(|i| i as usize).collect();
        for (n, what) in [(found.nothing.len(), "empty drawing"), (found.twice.len(), "double drawing")] {
            said.extend((n > 0).then(|| format!("{} deleted", many(n, what))));
        }
        let made: Vec<Sexpr> = found.rectangles.iter().map(|r| renamed(&r.1, "gr_", "fp_")).collect();
        said.extend((!made.is_empty()).then(|| format!("{} turned into {}", many(4 * made.len(), "line"), many(made.len(), "rectangle"))));
        take_out(cell, &gone);
        footprint_editor::insert(cell, made);
    }
    if pads {
        let [drawings, into] = pad_shapes::merge_all(cell)?;
        said.extend((drawings > 0).then(|| format!("{} merged into {}", many(drawings, "drawing"), many(into, "pad"))));
    }
    if said.is_empty() { Err("Nothing to clean up".into()) } else { Ok(said.join(", ")) }
}

impl LibraryEditor {
    pub(super) fn open_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.pad.is_some() {
            self.message = Some("Finish the pad first".into());
        } else {
            self.ask_rows(Asked::Cleanup);
        }
        cx.notify();
    }
    pub(super) fn make_cleanup(&mut self, cx: &mut Context<Self>) {
        let Some(rows) = self.outset.clone() else { return };
        let yes = |i: usize| rows[i].value == "yes";
        let how = Tidying { redundant: yes(REDUNDANT), rectangles: yes(RECTANGLES), outline: None };
        let pads = yes(PADS);
        if let Some(said) = self.edit(cx, |cell| clean(cell, how, pads)) {
            self.keep_rows(rows);
            self.selected.clear();
            self.message = Some(said);
            self.sync(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr::parse;
    use core::prelude::v1::test;

    #[test]
    fn drawings_are_cleaned_and_go_into_pads_but_not_into_net_ties() {
        let line = |a: &str, b: &str, id: &str, layer: &str| format!("(fp_line (start {a}) (end {b}) (stroke (width 0.2) (type solid)) (layer \"{layer}\") (uuid \"{id}\"))");
        let pad = |n: &str, x: f64| format!("(pad \"{n}\" smd rect (at {x} 0) (size 1 1) (layers \"F.Cu\") (uuid \"p{x}\"))");
        let parts = [
            line("0 5", "4 5", "a", "F.SilkS"), line("4 5", "4 8", "b", "F.SilkS"), line("0 8", "4 8", "c", "F.SilkS"), line("0 5", "0 8", "d", "F.SilkS"),
            line("0 5", "4 5", "e", "F.SilkS"), line("9 9", "9 9", "f", "F.SilkS"),
            // From pad 1 to pad 2, from a tied one to nowhere, and beside pad 1 without touching it.
            line("0 0", "3 0", "g", "F.Cu"), line("10 0", "12 0", "h", "F.Cu"), line("-2 1", "2 1", "i", "F.Cu"),
            pad("1", 0.), pad("2", 3.), pad("A,B", 10.), pad("A", 20.),
        ];
        let cell = parse(&format!("(footprint \"x\" (net_tie_pad_groups \"A\\\\,B, 9\") {} (group \"\" (uuid \"z\") (members \"a\" \"e\" \"g\" \"i\")))", parts.join(" "))).unwrap();
        let all = Tidying { redundant: true, rectangles: true, outline: None };
        let mut c = cell.clone();
        assert_eq!(clean(&mut c, all, true).unwrap(), "1 empty drawing deleted, 1 double drawing deleted, 4 lines turned into 1 rectangle, 1 drawing merged into 1 pad");
        let keys = |k: &str| c.items().iter().filter(|n| n.key() == k).count();
        assert_eq!((keys("fp_rect"), keys("fp_line"), keys("pad")), (1, 2, 4));
        let shapes: Vec<bool> = c.all("pad").map(|p| p.get("primitives").is_some()).collect();
        assert_eq!(shapes, [true, false, false, false]);
        assert_eq!(c.at(&["group", "members"]).unwrap().compact(), "(members \"i\")");
        // Nothing more to do, and nothing asked for.
        assert!(clean(&mut c, all, true).is_err() && clean(&mut cell.clone(), Tidying::default(), false).is_err());
    }
}
