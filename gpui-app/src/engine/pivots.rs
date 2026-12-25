//! The point that items turn about and mirror at, by KiCad's rules: one item with a place of its
//! own stays there, others go about the middle of what is selected, on the grid of that editor.
use super::*;
use crate::editors::{rotation::direction, sexpr::Sexpr};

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

/// Which way a board item points, as KiCad 17.4 reads it. None for vias and what else has no direction.
fn points_to(n: &Sexpr) -> Option<f64> {
    let along = |a: &str, b: &str| Some(direction(n.xy(a)?, n.xy(b)?));
    let own = |n: &Sexpr| n.get("at").map(|a| a.num(2).unwrap_or(0.));
    // The first two corners. An arc of an outline counts by its ends.
    let first_two = |n: &Sexpr| {
        let ends: Vec<XY> = n.get("pts")?.items()[1..].iter().take(2).flat_map(|p| if p.key() == "arc" { vec![p.xy("start"), p.xy("end")] } else { vec![p.num(0).zip(p.num(1)).map(|(x, y)| [x, y])] }).flatten().collect();
        Some(direction(*ends.first()?, *ends.get(1)?))
    };
    let angle = |n: &Sexpr, key: &str| n.get(key).and_then(|a| a.num(0)).unwrap_or(0.);
    match n.key() {
        "gr_text" | "barcode" => own(n),
        "gr_text_box" => Some(angle(n, "angle")),
        "dimension" => Some(n.get("gr_text").and_then(own).unwrap_or(0.)),
        "table" | "drill_chart" | "stackup_table" => n.at(&["cells", "table_cell"]).map(|c| angle(c, "angle")),
        "image" => Some(angle(n, "rotate")),
        "segment" | "arc" => along("start", "end").filter(|_| n.xy("start") != n.xy("end")),
        "gr_rect" => Some(0.),
        "gr_poly" => first_two(n),
        "gr_ellipse" | "gr_ellipse_arc" => Some(-angle(n, "rotation_angle")),
        "gr_circle" => along("center", "end"),
        "gr_curve" => {
            let all = points(n);
            Some(direction(*all.first()?, *all.last()?))
        }
        "gr_line" | "gr_arc" => along("start", "end"),
        "zone" => first_two(n.get("polygon")?),
        _ => None,
    }
}

/// The one angle of what is on the clipboard for a board, as `Doc::orientation` has it for items.
pub(crate) fn clip_angle(text: &str) -> Option<f64> {
    let clip = crate::editors::sexpr::parse(text).ok()?;
    let own = |n: &Sexpr| n.at(&["transform", "rotate"]).and_then(|r| r.num(0)).or_else(|| n.get("at")?.num(2)).unwrap_or(0.);
    let one = |n: &Sexpr| if n.key() == "footprint" { Some(own(n)) } else { points_to(n) };
    let all = || std::iter::once(&clip).chain(clip.items());
    let between = || {
        let mut places = all().filter(|n| n.key() == "via").filter_map(|n| n.xy("at"));
        let first = places.next()?;
        places.find(|p| *p != first).map(|p| direction(first, p))
    };
    all().find(|n| n.key() == "footprint").and_then(one).or_else(|| all().find_map(one)).or_else(between)
}

impl Doc {
    /// One angle for all of these: that of the first footprint, else of the first that points somewhere,
    /// else from the first to the next one that is elsewhere.
    pub(super) fn orientation(&self, ids: &[u64]) -> R<f64> {
        if let Some(id) = ids.first().filter(|_| ids.iter().all(|id| pieces::is_piece(*id))) {
            return Ok(points_to(&self.node_of(*id)?).unwrap_or(0.));
        }
        let all = ids.iter().filter(|id| !pieces::is_piece(**id)).map(|id| self.get(*id)).collect::<R<Vec<_>>>()?;
        Ok(self.stance(&all, 0)?.unwrap_or(0.))
    }
    fn stance(&self, all: &[Raw], deep: usize) -> R<Option<f64>> {
        if let Some(part) = all.iter().find(|t| t.kind == KB_ITEM_FOOTPRINT) {
            let n = self.expression(*part)?;
            return Ok(n.at(&["transform", "rotate"]).and_then(|r| r.num(0)).or_else(|| n.get("at")?.num(2)).or(Some(0.)));
        }
        for t in all.iter().filter(|t| (t.uuid_hi, t.uuid_lo) != (0, 0)) {
            let n = self.expression(*t)?;
            if t.kind == KB_ITEM_GROUP && deep < 32 {
                let mut names: Vec<String> = n.get("members").map(|m| m.items()[1..].iter().map(Sexpr::text).collect()).unwrap_or_default();
                names.sort();
                let inside: Vec<Raw> = names.iter().filter_map(|u| self.get(*self.stable.get(&uuid_words(u)?)?).ok()).collect();
                if !inside.is_empty() {
                    return self.stance(&inside, deep + 1).map(|a| a.or(Some(0.)));
                }
            }
            if let Some(angle) = points_to(&n) {
                return Ok(Some(angle));
            }
        }
        let at = |t: &Raw| [mm(t.at_x) as f64, mm(t.at_y) as f64];
        let Some(first) = all.first().map(at) else { return Ok(None) };
        Ok(all.iter().map(at).find(|p| *p != first).map(|p| direction(first, p)))
    }
    pub(super) fn pivot(&self, ids: &[u64], turn: bool) -> R<Pivot> {
        let board = self.kind == KB_DOC_BOARD;
        if self.are_sheet_pins(ids) {
            return Ok(Pivot::At(self.middle_of_sheet(ids[0])?));
        }
        if let [id] = ids {
            if pieces::is_sheet_field(*id) {
                return Ok(Pivot::At(self.field_node(*id)?.xy("at").ok_or("The field has no place")?));
            }
            let t = self.raw(*id)?;
            let at = [mm(t.at_x) as f64, mm(t.at_y) as f64];
            if (t.uuid_hi, t.uuid_lo) == (0, 0) {
                return Ok(Pivot::At(at));
            }
            let n = self.node_of(*id)?;
            let at = if pieces::is_piece(*id) { n.xy("at").unwrap_or(at) } else { at };
            return Ok(if board { on_board(&n, *id, at, turn) } else { on_sheet(&n, *id, at, turn) });
        }
        if board {
            return Ok(Pivot::Middle(ids.to_vec(), 1.));
        }
        // Texts do not count beside others. Alone, the middle is that of their places.
        let (mut rest, mut sum) = (vec![], [0.; 2]);
        for id in ids {
            // The room that a field takes counts, as that of any item.
            if pieces::is_sheet_field(*id) {
                rest.push(*id);
                continue;
            }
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
        for (text, angle) in [
            (r#"(gr_text "a" (at 1 2 45))"#, Some(45.)),
            (r#"(gr_text_box "a" (start 0 0) (end 4 4) (angle 20))"#, Some(20.)),
            ("(segment (start 1 1) (end 5 -3))", Some(45.)),
            ("(via (at 1 1))", None),
            ("(gr_rect (start 0 0) (end 4 4))", Some(0.)),
            ("(gr_poly (pts (xy 1 1) (xy 1 5) (xy 5 9)))", Some(-90.)),
            ("(gr_circle (center 1 1) (end 1 -3))", Some(90.)),
            ("(gr_ellipse (center 0 0) (rotation_angle 30))", Some(-30.)),
            ("(zone (polygon (pts (xy 0 0) (xy -3 0) (xy 3 3))))", Some(180.)),
            (r#"(table (cells (table_cell "A" (start 0 0) (end 1 1) (angle 30))))"#, Some(30.)),
            (r#"(dimension (type aligned) (gr_text "7" (at 1 1 344)))"#, Some(344.)),
        ] {
            assert_eq!(points_to(&of(text)), angle, "{text}");
        }
        for (text, angle) in [
            (r#"(kicad_pcb (version 1) (segment (start 1 1) (end 5 -3)) (footprint "a" (at 1 1 30)))"#, Some(30.)),
            (r#"(footprint "a" (transform (translate 1 1) (rotate 15) (scale 1 1)))"#, Some(15.)),
            ("(kicad_pcb (via (at 1 1)) (segment (start 1 1) (end 5 -3)))", Some(45.)),
            ("(kicad_pcb (via (at 1 1)))", None),
            ("(kicad_pcb (via (at 1 1)) (via (at 1 1)) (via (at 5 -3)))", Some(45.)),
            ("no clip", None),
        ] {
            assert_eq!(clip_angle(text), angle, "{text}");
        }
        let rect = of("(gr_rect (start 0 0) (end 4 4))");
        assert_eq!(on_board(&rect, 7, [0.; 2], false), Pivot::Middle(vec![7], 0.));
    }
}
