//! The point that items turn about and mirror at, by KiCad's rules: one item with a place of its
//! own stays there, others go about the middle of what is selected, on the grid of that editor.
use super::*;
use crate::editors::sexpr::Sexpr;

#[derive(Clone, Debug, PartialEq)]
pub enum Pivot {
    At(XY),
    /// This point on half the grid.
    Near(XY),
    /// The middle of what these cover, on this part of the grid. 0 is off the grid.
    Middle(Vec<u64>, f64),
}

fn round_middle(n: &Sexpr) -> Option<XY> {
    n.xy("center").or_else(|| corner_cuts::center([n.xy("start")?, n.xy("mid")?, n.xy("end")?]))
}
fn points(n: &Sexpr) -> Vec<XY> {
    n.get("pts").or_else(|| n.at(&["polyline", "pts"])).into_iter().flat_map(|p| p.all("xy")).filter_map(|p| Some([p.num(0)?, p.num(1)?])).collect()
}
fn on_board(n: &Sexpr, id: u64, at: XY, turn: bool) -> Pivot {
    let middle = || Pivot::Middle(vec![id], 0.);
    match n.key() {
        "gr_rect" | "gr_text_box" | "table" | "group" => middle(),
        "gr_poly" if turn => middle(),
        "gr_poly" | "gr_curve" | "dimension" => Pivot::At(points(n).first().copied().unwrap_or(at)),
        "zone" => Pivot::At(n.at(&["polygon", "pts", "xy"]).and_then(|p| p.num(0).zip(p.num(1))).map_or(at, |(x, y)| [x, y])),
        _ => Pivot::At(round_middle(n).or_else(|| n.xy("start")).unwrap_or(at)),
    }
}
fn on_sheet(n: &Sexpr, id: u64, at: XY, turn: bool) -> Pivot {
    let middle = || Pivot::Middle(vec![id], 0.5);
    let points = points(n);
    match n.key() {
        "sheet" if turn => match n.xy("at").zip(n.xy("size")) {
            Some((a, z)) => Pivot::Near([a[0] + z[0] / 2., a[1] + z[1] / 2.]),
            None => middle(),
        },
        "sheet" => middle(),
        // A line turns about its end, and two points are a line to KiCad.
        "wire" | "bus" | "polyline" if turn && points.len() == 2 => Pivot::At(points[1]),
        "polyline" | "rule_area" | "bezier" | "rectangle" | "circle" | "arc" | "ellipse" | "ellipse_arc" | "text_box" | "table" | "image" if turn => middle(),
        _ => Pivot::At(round_middle(n).or_else(|| points.first().copied()).or_else(|| n.xy("start")).unwrap_or(at)),
    }
}

impl Doc {
    pub(super) fn pivot(&self, ids: &[u64], turn: bool) -> R<Pivot> {
        let board = self.kind == KB_DOC_BOARD;
        if let [id] = ids {
            let t = self.get(*id)?;
            let at = [mm(t.at_x) as f64, mm(t.at_y) as f64];
            if (t.uuid_hi, t.uuid_lo) == (0, 0) {
                return Ok(Pivot::At(at));
            }
            let n = self.expression(t)?;
            return Ok(if board { on_board(&n, *id, at, turn) } else { on_sheet(&n, *id, at, turn) });
        }
        if board {
            return Ok(Pivot::Middle(ids.to_vec(), 1.));
        }
        // Texts do not count beside others. Alone, the middle is that of their places.
        let (mut rest, mut sum) = (vec![], [0.; 2]);
        for id in ids {
            let t = self.get(*id)?;
            if t.kind == KB_ITEM_LABEL || t.kind == KB_ITEM_TEXT && self.expression(t)?.key() == "text" {
                sum = [sum[0] + mm(t.at_x) as f64, sum[1] + mm(t.at_y) as f64];
            } else {
                rest.push(*id);
            }
        }
        Ok(if rest.is_empty() { Pivot::Near(sum.map(|v| v / ids.len().max(1) as f64)) } else { Pivot::Middle(rest, 0.5) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    #[test]
    fn one_item_keeps_the_place_that_kicad_gives_it() {
        let of = |s: &str| crate::editors::sexpr::parse(s).unwrap();
        let line = of("(wire (pts (xy 1 2) (xy 5 2)))");
        assert_eq!((on_sheet(&line, 7, [1., 2.], true), on_sheet(&line, 7, [1., 2.], false)), (Pivot::At([5., 2.]), Pivot::At([1., 2.])));
        let symbol = of(r#"(symbol (lib_id "D:R") (at 10 20 0))"#);
        assert_eq!(on_sheet(&symbol, 7, [10., 20.], true), Pivot::At([10., 20.]));
        let sheet = of("(sheet (at 10 20) (size 30 10))");
        assert_eq!(on_sheet(&sheet, 7, [10., 20.], true), Pivot::Near([25., 25.]));
        let oval = of("(ellipse (center 4 5) (major_radius 3) (minor_radius 1))");
        assert_eq!((on_sheet(&oval, 7, [0.; 2], true), on_sheet(&oval, 7, [0.; 2], false)), (Pivot::Middle(vec![7], 0.5), Pivot::At([4., 5.])));
        let arc = of("(gr_arc (start 0 1) (mid 1 0) (end 0 -1))");
        assert_eq!(on_board(&arc, 7, [9., 9.], true), Pivot::At([0., 0.]));
        let poly = of("(gr_poly (pts (xy 1 1) (xy 5 1) (xy 5 9)))");
        assert_eq!((on_board(&poly, 7, [0.; 2], true), on_board(&poly, 7, [0.; 2], false)), (Pivot::Middle(vec![7], 0.), Pivot::At([1., 1.])));
        let rect = of("(gr_rect (start 0 0) (end 4 4))");
        assert_eq!(on_board(&rect, 7, [0.; 2], false), Pivot::Middle(vec![7], 0.));
    }
}
