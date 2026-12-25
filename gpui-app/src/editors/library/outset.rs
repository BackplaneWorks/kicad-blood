//! Outset Items in the footprint editor, mostly for a courtyard around drawings and pads.
use super::*;
use crate::engine::{outset::{How, Source, outset}, pads::copper_in_library};

const ORIGINAL: &str = "as the original";
const LAYERS: [&str; 1 + footprint_editor::LAYERS.len()] = {
    let mut all = [ORIGINAL; 1 + footprint_editor::LAYERS.len()];
    let mut i = 0;
    while i < footprint_editor::LAYERS.len() {
        all[i + 1] = footprint_editor::LAYERS[i];
        i += 1;
    }
    all
};
const BY: usize = 0;
const ROUND: usize = 1;
const LAYER: usize = 2;
const OWN: usize = 3;
const WIDTH: usize = 4;
const GRID: usize = 5;
const DELETE: usize = 6;

/// As `KiCad`'s footprint editor has it at first.
pub(super) fn rows() -> Vec<Field> {
    let row = |label: &str, kind, value: &str| Field { label: label.into(), path: vec![], index: 0, kind, value: value.into() };
    vec![
        row("Distance, mm", FieldKind::Number, "0.25"),
        row("Round corners", FieldKind::Flag, "no"),
        row("Layer", FieldKind::Choice(&LAYERS), "F.CrtYd"),
        row("Keep line widths", FieldKind::Flag, "yes"),
        row("Else line width", FieldKind::Number, "0.05"),
        row("Out to a grid of", FieldKind::Optional, "0.01"),
        row("Delete drawings", FieldKind::Flag, "no"),
    ]
}

/// What these rows draw around `nodes`, and which of them are done.
fn drawn(rows: &[Field], nodes: &[&Sexpr]) -> Result<(Vec<Sexpr>, Vec<bool>), String> {
    let yes = |i: usize| rows[i].value == "yes";
    let size = |i: usize| rows[i].value.trim().parse::<f64>().map_err(|_| format!("{} must be a number", rows[i].label));
    let wide = size(WIDTH)?;
    let how = How {
        by: size(BY)?,
        round: yes(ROUND),
        layer: Some(&*rows[LAYER].value).filter(|l| *l != ORIGINAL),
        width: (!yes(OWN)).then_some(wide),
        grid: if rows[GRID].value.trim().is_empty() { None } else { Some(size(GRID)?).filter(|g| *g != 0.) },
        usual: &|_| wide,
    };
    how.check()?;
    if wide <= 0. {
        return Err("Type a line width above zero".into());
    }
    let mut made = vec![];
    let done = nodes.iter().map(|n| {
        let source = if n.key() == "pad" { Source::Pad(copper_in_library(n)) } else { Source::Drawing((*n).clone()) };
        let new = outset(&source, &how, "fp_");
        let some = !new.is_empty();
        made.extend(new);
        some
    }).collect();
    if made.is_empty() {
        return Err(if how.by <= 0. { "Nothing would be left inside" } else { "Select lines, arcs, rectangles, circles or pads first" }.into());
    }
    Ok((made, done))
}

impl LibraryEditor {
    pub(super) fn open_outset(&mut self, cx: &mut Context<Self>) {
        if self.picked().is_empty() {
            self.message = Some("Select drawings or pads first".into());
        } else {
            self.cancel();
            self.outset = Some(self.outset_kept.clone());
        }
        cx.notify();
    }
    pub(super) fn set_outset(&mut self, row: usize, value: &str) {
        let Some(f) = self.outset.as_mut().and_then(|r| r.get_mut(row)) else { return };
        let blank = f.kind == FieldKind::Optional && value.trim().is_empty();
        if blank || value.trim().parse::<f64>().is_ok_and(|v| v.is_finite() && v.abs() <= 1000.) {
            f.value = value.trim().into();
        } else {
            self.message = Some(format!("{} must be a number up to 1000", f.label));
        }
    }
    /// Ticks change at once and choices open a menu. False for what is typed.
    pub(super) fn pick_outset(&mut self, row: usize, f: &Field, at: Point<Pixels>) -> bool {
        let put = move |this: &mut Self, value: &str| if let Some(f) = this.outset.as_mut().and_then(|r| r.get_mut(row)) { f.value = value.into() };
        match f.kind {
            FieldKind::Flag => put(self, if f.value == "yes" { "no" } else { "yes" }),
            FieldKind::Choice(options) => {
                self.menu = Some(Menu {
                    at,
                    current: options.iter().position(|o| *o == f.value),
                    options: options.iter().map(|o| ((*o).into(), (*o != ORIGINAL).then(|| layer_color(o)))).collect(),
                    pick: Rc::new(move |this, i, _| put(this, options[i])),
                });
            }
            _ => return false,
        }
        true
    }
    pub(super) fn make_outset(&mut self, cx: &mut Context<Self>) {
        self.commit_field(cx);
        let (Some(rows), Some(cell)) = (&self.outset, self.cell()) else { return };
        let picked: Vec<(u64, &Sexpr)> = self.selected.iter().filter_map(|&i| Some((i, node(cell, i)?))).filter(|n| n.1.key() != "property").collect();
        let nodes: Vec<&Sexpr> = picked.iter().map(|p| p.1).collect();
        let (made, done) = match drawn(rows, &nodes) {
            Ok(made) => made,
            Err(e) => {
                self.message = Some(e);
                return cx.notify();
            }
        };
        let left = done.iter().filter(|d| !**d).count();
        let gone: Vec<usize> = if rows[DELETE].value == "yes" {
            picked.iter().zip(&done).filter(|(p, done)| **done && p.1.key() != "pad").map(|(p, _)| p.0 as u32 as usize).collect()
        } else {
            vec![]
        };
        let count = made.len();
        let rows = rows.clone();
        let placed = self.edit(cx, |cell| {
            let mut at = 0;
            cell.items_mut().retain(|_| {
                at += 1;
                !gone.contains(&(at - 1))
            });
            Ok(footprint_editor::insert(cell, made))
        });
        if let Some(ids) = placed {
            self.outset_kept = rows;
            self.outset = None;
            self.selected = ids.into_iter().collect();
            let left = if left > 0 { format!(". {left} cannot have one") } else { String::new() };
            self.message = Some(format!("{count} new drawing{} around the selection{left}", if count == 1 { "" } else { "s" }));
            self.sync(cx);
        }
    }
    pub(super) fn render_outset(&self, rows: &[Field], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let fields = rows.iter().enumerate().map(|(i, f)| self.render_field(1100 + i, Target::Outset(i), f.clone(), cx)).collect();
        self.render_ask("Outset: draw around the selection", "Draw", fields, Self::make_outset, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{BY, DELETE, GRID, LAYER, LAYERS, ORIGINAL, OWN, drawn, rows};
    use crate::editors::sexpr::parse;

    #[test]
    fn a_courtyard_goes_around_pads_and_drawings() {
        let pad = parse("(pad \"1\" smd roundrect (at 1 0 90) (size 1 0.6) (layers \"F.Cu\") (roundrect_rratio 0.25))").unwrap();
        let body = parse("(fp_rect (start -1.603 -0.8) (end 1.603 0.8) (stroke (width 0.1) (type solid)) (fill no) (layer \"F.Fab\"))").unwrap();
        let text = parse("(fp_text user \"a\" (at 0 0) (layer \"F.Fab\"))").unwrap();
        let mut r = rows();
        let (made, done) = drawn(&r, &[&pad, &body, &text]).unwrap();
        assert_eq!(done, [true, true, false]);
        let said = |i: usize| (made[i].key().to_owned(), made[i].get("layer").unwrap().arg(0), made[i].at(&["stroke", "width"]).unwrap().num(0).unwrap());
        assert_eq!((said(0), said(1)), (("fp_poly".into(), "F.CrtYd".into(), 0.05), ("fp_rect".into(), "F.CrtYd".into(), 0.1)));
        assert_eq!(made[1].xy("start"), Some([-1.86, -1.05]));
        r[GRID].value.clear();
        r[LAYER].value = ORIGINAL.into();
        r[OWN].value = "no".into();
        let (made, _) = drawn(&r, &[&body]).unwrap();
        assert_eq!((made[0].xy("start"), made[0].get("layer").unwrap().arg(0), made[0].at(&["stroke", "width"]).unwrap().num(0)), (Some([-1.853, -1.05]), "F.Fab".into(), Some(0.05)));
        r[BY].value = "-1".into();
        assert!(drawn(&r, &[&body]).unwrap_err().contains("inside"));
        assert!(drawn(&rows(), &[&text]).is_err());
        assert_eq!((LAYERS[0], LAYERS[3], rows().len()), (ORIGINAL, "F.CrtYd", DELETE + 1));
    }
}
