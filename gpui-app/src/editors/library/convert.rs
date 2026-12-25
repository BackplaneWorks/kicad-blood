//! Create from Selection in the footprint editor, by the rules of a board (`engine/convert.rs`).
use super::cleanup::{renamed, take_out};
use super::outset::Asked;
use super::*;
use crate::{
    canvas::Shape,
    editors::{sexpr::{atom, list}, tools::{Form, Keepout, ZoneSpec}},
    engine::tidy_drawings::{covered_by, filled, lines},
};

const FORMS: [&str; 3] = ["polygon", "rule area", "lines"];
const SHAPES: [&str; 3] = ["filled", "line as the first", "bounding hull"];
const INTO: usize = 0;
const HOW: usize = 1;
const GAP: usize = 2;
const WIDTH: usize = 3;
const DELETE: usize = 4;
/// These cannot go, so that they are hidden.
const FIXED: [&str; 4] = ["Reference", "Value", "Datasheet", "Description"];

pub(super) fn rows() -> Vec<Field> {
    let row = |label: &str, kind, value: &str| Field { label: label.into(), path: vec![], index: 0, kind, value: value.into() };
    vec![
        row("Create", FieldKind::Choice(&FORMS), FORMS[0]),
        row("Shape", FieldKind::Choice(&SHAPES), SHAPES[0]),
        row("Gap of the hull", FieldKind::Number, "0"),
        row("Its line width", FieldKind::Number, "0.1"),
        row("Delete the originals", FieldKind::Flag, "yes"),
    ]
}

/// What these rows make of `picked`, each with what is drawn of it, and which of them are in it.
fn made(rows: &[Field], picked: &[(&Sexpr, Vec<Shape>)], layer: &str) -> Result<(Vec<Sexpr>, Vec<usize>), String> {
    let at = |i: usize, all: &[&str]| all.iter().position(|a| *a == rows[i].value).unwrap_or(0);
    let size = |i: usize| rows[i].value.trim().parse::<f64>().map_err(|_| format!("{} must be a number", rows[i].label));
    let (into, how) = (at(INTO, &FORMS), at(HOW, &SHAPES));
    let nodes: Vec<Sexpr> = picked.iter().map(|p| renamed(p.0, "fp_", "gr_")).collect();
    if into == 2 {
        let (mut out, mut used) = (vec![], vec![]);
        for (i, n) in nodes.iter().enumerate() {
            if let Some(new) = lines(n, layer)? {
                out.extend(new.iter().map(|n| renamed(n, "gr_", "fp_")));
                used.push(i);
            }
        }
        return if out.is_empty() { Err("Select outlines, rectangles, circles, ellipses or zones first".into()) } else { Ok((out, used)) };
    }
    let (mut around, mut width) = (None, None);
    if how == 2 {
        let (gap, wide) = (size(GAP)?, size(WIDTH)?);
        if wide < 0. {
            return Err("The line width cannot be less than zero".into());
        }
        // The line lies outside of the gap, as in KiCad.
        around = Some(if into == 0 && gap > 0. { gap + wide / 2. } else { gap });
        width = Some(wide);
    }
    let to = if into == 0 { Form::Polygon { line: how > 0, width } } else { Form::Zone { spec: ZoneSpec { keepout: Some(Keepout::default()), ..Default::default() } } };
    let solid = |i: usize| Ok(covered_by(picked[i].1.iter().map(|s| (s, false))));
    let (new, used) = filled(&nodes.iter().collect::<Vec<_>>(), &to, layer, around, &solid)?;
    Ok((new.iter().map(|n| renamed(n, "gr_", "fp_")).collect(), used))
}
/// Older files have the reference and the value as texts.
fn fixed(n: &Sexpr) -> bool {
    match n.key() {
        "property" => FIXED.contains(&n.arg(0).as_str()),
        "fp_text" => matches!(n.arg(0).as_str(), "reference" | "value"),
        _ => false,
    }
}
/// The originals go, but for the fields that every footprint has.
fn remove(cell: &mut Sexpr, used: &[usize]) {
    let (stay, go): (Vec<usize>, Vec<usize>) = used.iter().partition(|i| cell.items().get(**i).is_some_and(fixed));
    for i in stay {
        if let Some(n) = cell.items_mut().get_mut(i) {
            // After its kind, its name and its words, which may read the same.
            let mut place = 0;
            n.items_mut().retain(|c| {
                place += 1;
                place <= 3 || c.key() != "hide" && !matches!(c, Sexpr::Atom(a) if a == "hide")
            });
            let at = n.items().iter().position(|c| matches!(c.key(), "uuid" | "tstamp" | "effects")).unwrap_or(n.items().len());
            n.items_mut().insert(at, list("hide", [atom("yes")]));
        }
    }
    take_out(cell, &go);
}

impl LibraryEditor {
    pub(super) fn open_convert(&mut self, cx: &mut Context<Self>) {
        if self.picked().is_empty() {
            self.message = Some("Select drawings, texts or pads first".into());
        } else if self.pad.is_some() {
            self.message = Some("Finish the pad first".into());
        } else {
            self.ask_rows(Asked::Create);
        }
        cx.notify();
    }
    pub(super) fn make_convert(&mut self, cx: &mut Context<Self>) {
        let (Some(rows), Some(cell)) = (&self.outset, self.cell()) else { return };
        let picked: Vec<(usize, &Sexpr)> = self.selected.iter().filter_map(|&i| Some((i as u32 as usize, node(cell, i)?))).collect();
        let things: Vec<(&Sexpr, Vec<Shape>)> = picked.iter().map(|&(i, n)| {
            // The number on a pad is no part of it.
            let shapes = if n.key() == "pad" { footprint_editor::pad_copper(n) } else { self.scene.items().iter().filter(|s| s.id == i as u64).map(|s| s.shape.clone()).collect() };
            (n, shapes)
        }).collect();
        let (new, used) = match made(rows, &things, &self.layer) {
            Ok(made) => made,
            Err(e) => {
                self.message = Some(e);
                return cx.notify();
            }
        };
        let gone: Vec<usize> = if rows[DELETE].value == "yes" { used.iter().map(|i| picked[*i].0).collect() } else { vec![] };
        let (rows, count, layer) = (rows.clone(), new.len(), self.layer);
        let what = rows[INTO].value.trim_end_matches('s').to_owned();
        let placed = self.edit(cx, |cell| {
            remove(cell, &gone);
            Ok(footprint_editor::insert(cell, new))
        });
        if let Some(ids) = placed {
            self.keep_rows(rows);
            self.selected = ids.into_iter().collect();
            self.message = Some(format!("{count} {what}{} on {layer}", if count == 1 { "" } else { "s" }));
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
    fn pads_and_drawings_become_polygons_areas_and_lines() {
        let pad = parse("(pad \"1\" smd roundrect (at 1 1 30) (size 2 1) (layers \"F.Cu\") (roundrect_rratio 0.25))").unwrap();
        let rect = parse("(fp_rect (start 0 0) (end 2 1) (stroke (width 0.2) (type solid)) (fill no) (layer \"F.SilkS\"))").unwrap();
        let things = [(&pad, footprint_editor::pad_copper(&pad)), (&rect, vec![Shape::Polygon([[0., 0.], [2., 0.], [2., 1.], [0., 1.]].into(), 0.2)])];
        let set = |to: &[(usize, &str)]| {
            let mut r = rows();
            to.iter().for_each(|(i, v)| r[*i].value = (*v).into());
            r
        };
        let (new, used) = made(&rows(), &things, "F.CrtYd").unwrap();
        assert_eq!((new.len(), used), (2, vec![0, 1]));
        assert!(new.iter().all(|n| n.key() == "fp_poly" && n.get("layer").unwrap().arg(0) == "F.CrtYd" && n.get("fill").unwrap().arg(0) == "yes"));
        // Everything together, 0.5 mm and half the line beyond the rectangle's own line.
        let (new, _) = made(&set(&[(HOW, SHAPES[2]), (GAP, "0.5"), (WIDTH, "0.2")]), &things, "F.CrtYd").unwrap();
        let top = new[0].get("pts").unwrap().all("xy").map(|p| p.num(1).unwrap()).fold(f64::MAX, f64::min);
        assert!(new.len() == 1 && (top + 0.7).abs() < 0.006, "{top}");
        assert_eq!(new[0].at(&["stroke", "width"]).unwrap().num(0), Some(0.2));
        let (new, _) = made(&set(&[(INTO, FORMS[1])]), &things, "F.Cu").unwrap();
        assert!(new.iter().all(|n| n.key() == "zone" && n.get("keepout").is_some()));
        let (new, used) = made(&set(&[(INTO, FORMS[2])]), &things, "F.Fab").unwrap();
        assert!(new.len() == 4 && new.iter().all(|n| n.key() == "fp_line") && used == [1]);
        assert!(made(&set(&[(INTO, FORMS[2])]), &things[..1], "F.Fab").is_err());
    }
    #[test]
    fn the_fields_of_every_footprint_are_only_hidden() {
        let mut cell = parse("(footprint \"x\" (property \"Reference\" \"R\" (at 0 0) (layer \"F.SilkS\") (uuid \"a\") (effects (font (size 1 1)))) (property \"My\" \"1\" (at 0 0)) (fp_text user \"t\" (at 0 0)) (fp_line (start 0 0) (end 1 1)))").unwrap();
        remove(&mut cell, &[2, 3, 4]);
        let mut old = parse("(module x (fp_text reference R (at 0 0) (layer F.SilkS) (effects (font (size 1 1)))) (fp_text value V (at 0 0) (layer F.Fab) hide (effects (font (size 1 1)))) (fp_text user U (at 0 0) (layer F.Fab)))").unwrap();
        remove(&mut old, &[2, 3, 4]);
        let kept: Vec<_> = old.all("fp_text").map(|t| (t.arg(0), t.flag("hide"))).collect();
        assert_eq!(kept, [("reference".into(), true), ("value".into(), true)]);
        for text in ["(fp_text value \"hide\" (at 0 0) hide (effects))", "(property \"Value\" \"hide\" (at 0 0) (effects))"] {
            let mut one = parse(&format!("(footprint \"x\" {text})")).unwrap();
            remove(&mut one, &[2]);
            let n = &one.items()[2];
            assert_eq!((n.arg(1).as_str(), n.flag("hide"), n.items().len()), ("hide", true, 6));
        }
        assert_eq!(cell.items().len(), 4);
        assert_eq!(cell.get("property").unwrap().get("hide").unwrap().arg(0), "yes");
        assert_eq!(cell.items()[3].key(), "fp_line");
    }
}
