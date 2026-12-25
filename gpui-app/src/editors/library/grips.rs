//! The points by which a pad or a drawing of a footprint or symbol is taken hold of, in the
//! coordinates of its file. The rules for pads are those of KiCad's `PAD_POINT_EDIT_BEHAVIOR`.
use super::*;
use crate::{
    editors::corners::{Grip, spread},
    engine::figures::{drawing, drawing_with},
};

/// The least that is left of a pad, and of its copper beside the hole: a mil.
const LEAST: f64 = 0.0254;

fn round(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}
/// A pad that can be pulled larger and smaller.
struct Pad {
    at: XY,
    angle: f64,
    /// Where its shape has its middle, and half of its size as it lies.
    middle: XY,
    half: XY,
    /// Half of its hole as it lies.
    hole: Option<XY>,
    round: bool,
    /// The hole, or what the shape is off by, holds its place.
    pinned: bool,
}
impl Pad {
    fn read(n: &Sexpr) -> Option<Self> {
        let round = match n.arg(2).as_str() {
            "circle" => true,
            "oval" | "trapezoid" | "rect" | "roundrect" => false,
            _ => return None,
        };
        let (at, size) = (n.xy("at")?, n.xy("size")?);
        let angle = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
        let quarters = angle / 90.;
        if !round && (quarters - quarters.round()).abs() > 1e-9 {
            return None;
        }
        // A quarter turn changes which way is wide.
        let lying = |[x, y]: XY| if !round && quarters.round() as i64 % 2 != 0 { [y / 2., x / 2.] } else { [x / 2., y / 2.] };
        let drill = n.get("drill");
        let offset = drill.and_then(|d| d.xy("offset")).unwrap_or_default();
        let hole = drill.and_then(|d| {
            let x = d.num(if d.arg(0) == "oval" { 1 } else { 0 })?;
            Some([x, if d.arg(0) == "oval" { d.num(2).unwrap_or(x) } else { x }])
        });
        let hole = hole.filter(|h| h[0] > 0. && h[1] > 0.).map(lying);
        Some(Self {
            at,
            angle,
            middle: spin([at[0] + offset[0], at[1] + offset[1]], at, angle).map(self::round),
            half: if round { [size[0] / 2.; 2] } else { lying(size) },
            hole,
            round,
            pinned: hole.is_some() || offset != [0.; 2],
        })
    }
    /// From the top left with the clock. A round one has a single point at its right.
    fn grips(&self) -> Vec<(Grip, XY)> {
        let ([x, y], [w, h]) = (self.middle, self.half);
        if self.round {
            return vec![(Grip::Point(0), [x + w, y].map(round))];
        }
        let all = [[x - w, y - h], [x + w, y - h], [x + w, y + h], [x - w, y + h]];
        all.into_iter().enumerate().map(|(i, p)| (Grip::Corner(0, i), p.map(round))).collect()
    }
    /// The corner across stays where it is, and so does the hole.
    fn pull(&self, n: &mut Sexpr, grip: Grip, to: XY) {
        let Grip::Corner(_, corner) = grip else {
            // KiCad takes this from the hole. With an offset its handle then jumps away from the pointer.
            let d = round(2. * (to[0] - self.middle[0]).hypot(to[1] - self.middle[1])).max(LEAST);
            n.set(list("size", [num(d), num(d)]));
            return;
        };
        let (mut low, mut high) = ([0.; 2], [0.; 2]);
        for i in 0..2 {
            (low[i], high[i]) = (self.middle[i] - self.half[i], self.middle[i] + self.half[i]);
            let up = if i == 0 { matches!(corner, 1 | 2) } else { corner > 1 };
            // Not past the corner across from it, nor into the hole.
            let hole = self.hole.map(|h| [self.at[i] - h[i], self.at[i] + h[i]]);
            if up {
                high[i] = to[i].max(hole.map_or(low[i], |h| h[1]) + LEAST);
            } else {
                low[i] = to[i].min(hole.map_or(high[i], |h| h[0]) - LEAST);
            }
        }
        let size = [high[0] - low[0], high[1] - low[1]];
        let turned = (self.angle / 90.).round() as i64 % 2 != 0;
        n.set(list("size", if turned { [size[1], size[0]] } else { size }.map(num)));
        let middle = [(low[0] + high[0]) / 2., (low[1] + high[1]) / 2.];
        if !self.pinned {
            let turn = n.get("at").and_then(|a| a.num(2));
            n.set(list("at", middle.into_iter().chain(turn).map(num)));
            return;
        }
        let offset = spin([middle[0] - self.at[0], middle[1] - self.at[1]], [0.; 2], -self.angle).map(round);
        if let Some(d) = n.get_mut("drill") {
            d.items_mut().retain(|c| c.key() != "offset");
            if offset != [0.; 2] {
                d.items_mut().push(list("offset", offset.map(num)));
            }
        }
        n.items_mut().retain(|c| c.key() != "drill" || c.items().len() > 1);
    }
}

/// Those of an item that can be told from it, where the pointer reaches as far as `reach`.
pub(super) fn grips(n: &Sexpr, reach: f64) -> Vec<(Grip, XY)> {
    if n.flag("locked") {
        return vec![];
    }
    if n.key() == "pad" {
        let large = |p: &Pad| p.half[0].max(p.half[1]) * 2. >= 6. * reach;
        return Pad::read(n).filter(large).map_or(vec![], |p| p.grips());
    }
    drawing(n).map_or(vec![], |f| spread(f.grips(), reach))
}
/// What a dimension measures from and to: the middles of pads, and the points of drawings.
pub(super) fn marks(cell: &Sexpr) -> Vec<XY> {
    let of = |n: &Sexpr| match n.key() {
        "pad" => n.xy("at").into_iter().collect(),
        "dimension" | "zone" => vec![],
        _ => drawing(n).map_or(vec![], |f| f.grips().into_iter().filter(|g| !matches!(g.0, Grip::Side(..))).map(|g| g.1).collect::<Vec<_>>()),
    };
    cell.items().iter().filter(|n| !n.items().is_empty()).flat_map(of).collect()
}
/// The item with that point at `to`.
pub(super) fn pulled(n: &Sexpr, grip: Grip, to: XY) -> Result<Sexpr, String> {
    if n.key() == "pad" {
        let mut out = n.clone();
        Pad::read(n).ok_or("This pad has no points to pull")?.pull(&mut out, grip, to);
        return Ok(out);
    }
    let figure = drawing(n).ok_or("This has no points to pull")?;
    drawing_with(n, &figure.moved(grip, to))
}
/// Its edge in thin lines, which show above what it was.
pub(super) fn edge(n: &Sexpr) -> Vec<Vec<XY>> {
    if n.key() != "pad" {
        return drawing(n).map_or(vec![], |f| f.lines());
    }
    let Some(p) = Pad::read(n) else { return vec![] };
    let mut v: Vec<XY> = if p.round {
        (0..48).map(|i| (i as f64 * std::f64::consts::TAU / 48.).sin_cos()).map(|(s, c)| [p.middle[0] + p.half[0] * c, p.middle[1] + p.half[0] * s]).collect()
    } else {
        p.grips().into_iter().map(|g| g.1).collect()
    };
    v.push(v[0]);
    vec![v]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(shape: &str, rest: &str) -> Sexpr {
        sexpr::parse(&format!("(pad \"1\" thru_hole {shape} {rest} (layers \"*.Cu\"))")).unwrap()
    }
    fn at(n: &Sexpr, grip: Grip) -> XY {
        grips(n, 0.01).into_iter().find(|g| g.0 == grip).unwrap().1
    }
    const LOWER_RIGHT: Grip = Grip::Corner(0, 2);

    #[test]
    fn a_pad_without_a_hole_moves_its_middle() {
        for shape in ["rect", "roundrect", "oval", "trapezoid"] {
            let n = pad(shape, "(at 10 10 90) (size 2 4)");
            assert_eq!(at(&n, LOWER_RIGHT), [12., 11.]);
            let new = pulled(&n, LOWER_RIGHT, [13., 12.]).unwrap();
            assert_eq!(new.compact(), pad(shape, "(at 10.5 10.5 90) (size 3 5)").compact());
            // The corner across has not moved.
            assert_eq!(at(&new, Grip::Corner(0, 0)), [8., 9.]);
        }
        // Not past the corner across from it.
        let new = pulled(&pad("rect", "(at 0 0) (size 2 2)"), LOWER_RIGHT, [-9., 3.]).unwrap();
        assert_eq!((new.xy("size"), new.xy("at")), (Some([0.0254, 4.]), Some([-0.9873, 1.])));
    }

    #[test]
    fn a_hole_or_an_offset_holds_its_place() {
        // Turned by 90 degrees, a millimetre to the right is one of its own height.
        let new = pulled(&pad("rect", "(at 10 10 90) (size 2 4) (drill 1)"), LOWER_RIGHT, [13., 11.]).unwrap();
        assert_eq!(new.compact(), pad("rect", "(at 10 10 90) (size 2 5) (drill 1 (offset 0 0.5))").compact());
        for angle in [0, 90, 180, 270] {
            for drill in ["(drill oval 1 0.6 (offset 0.25 0.5))", "(drill (offset 0.25 0.5))"] {
                let n = pad("rect", &format!("(at 10 10 {angle}) (size 3 4) {drill}"));
                for (grip, was) in grips(&n, 0.01) {
                    let Grip::Corner(_, i) = grip else { panic!() };
                    let out = |c: usize, by: f64| [if matches!(c, 1 | 2) { by } else { -by }, if c > 1 { by } else { -by }];
                    let d = out(i, 0.5);
                    let to = [was[0] + d[0], was[1] + d[1]];
                    let new = pulled(&n, grip, to).unwrap();
                    assert_eq!((new.xy("at"), at(&new, grip)), (n.xy("at"), to));
                    let across = Grip::Corner(0, (i + 2) % 4);
                    assert_eq!(at(&new, across), at(&n, across));
                    // And back to the same text.
                    assert_eq!(pulled(&new, grip, was).unwrap().compact(), n.compact());
                }
            }
        }
        // Copper is left beside the hole.
        let new = pulled(&pad("oval", "(at 0 0) (size 2 2) (drill 1)"), LOWER_RIGHT, [0., 0.]).unwrap();
        assert_eq!(at(&new, LOWER_RIGHT), [0.5254, 0.5254]);
        // One that lies about its position again says nothing of an offset.
        let new = pulled(&pad("rect", "(at 0 0) (size 3 2) (drill (offset 0.5 0))"), LOWER_RIGHT, [1., 1.]).unwrap();
        assert!(new.get("drill").is_none() && new.xy("size") == Some([2., 2.]));
    }

    #[test]
    fn a_round_pad_has_one_point_and_some_have_none() {
        let n = pad("circle", "(at 10 10 45) (size 4 4) (drill 1)");
        assert_eq!(grips(&n, 0.01), [(Grip::Point(0), [12., 10.])]);
        assert_eq!(pulled(&n, Grip::Point(0), [10., 13.]).unwrap().xy("size"), Some([6., 6.]));
        // The handle is under the pointer with an offset too.
        let n = pad("circle", "(at 10 10) (size 4 4) (drill 1 (offset 0.5 0))");
        assert_eq!(at(&n, Grip::Point(0)), [12.5, 10.]);
        assert_eq!(at(&pulled(&n, Grip::Point(0), [13., 10.]).unwrap(), Grip::Point(0)), [13., 10.]);
        for n in [pad("rect", "(at 0 0 45) (size 2 2)"), pad("custom", "(at 0 0) (size 2 2)"), pad("rect", "(locked yes) (at 0 0) (size 2 2)")] {
            assert_eq!(grips(&n, 0.01), []);
        }
        // Too small on the screen to tell the points apart.
        assert_eq!(grips(&pad("rect", "(at 0 0) (size 2 2)"), 1.), []);
    }

    #[test]
    fn a_dimension_can_begin_at_pads_and_corners() {
        let cell = sexpr::parse(r#"(footprint "T" (layer "F.Cu") (fp_line (start -2 -2) (end 2 -2)) (pad "1" smd rect (at -1 0.33) (size 1 2) (drill (offset 1 1))) (fp_rect (start 5 5) (end 9 8)))"#).unwrap();
        let all = marks(&cell);
        for p in [[-2., -2.], [2., -2.], [-1., 0.33], [5., 5.], [9., 8.], [7., 6.5]] {
            assert!(all.contains(&p), "{p:?} in {all:?}");
        }
        assert!(!all.contains(&[7., 5.]));
    }

    #[test]
    fn drawings_of_footprints_and_symbols_have_theirs() {
        let rest = "(stroke (width 0.1) (type solid)) (layer \"F.Fab\")";
        for (text, points) in [
            (format!("(fp_line (start 0 0) (end 5 0) {rest})"), 2),
            (format!("(fp_rect (start 0 0) (end 5 4) {rest})"), 10),
            (format!("(fp_circle (center 0 0) (end 3 0) {rest})"), 2),
            (format!("(fp_arc (start 0 0) (mid 2 2) (end 4 0) {rest})"), 3),
            (format!("(fp_curve (pts (xy 0 0) (xy 2 2) (xy 4 2) (xy 6 0)) {rest})"), 4),
            (format!("(fp_poly (pts (xy 0 0) (xy 5 0) (xy 5 5)) {rest})"), 6),
            (format!("(fp_text_box \"a\" (start 0 0) (end 8 4) {rest})"), 8),
            ("(polyline (pts (xy 0 0) (xy 5 0) (xy 5 5)))".into(), 5),
            ("(rectangle (start -5 5) (end 5 -5))".into(), 10),
            ("(circle (center 0 0) (radius 5))".into(), 2),
            ("(arc (start 0 0) (mid 2 2) (end 4 0))".into(), 3),
            ("(text_box \"a\" (at -5 5 0) (size 10 -10))".into(), 8),
        ] {
            let n = sexpr::parse(&text).unwrap();
            let all = grips(&n, 0.01);
            assert_eq!(all.len(), points, "{text}");
            let (grip, was) = all[1];
            let new = pulled(&n, grip, [was[0] + 1., was[1]]).unwrap();
            assert_eq!(new.key(), n.key());
            assert_ne!(new.compact(), n.compact(), "{text}");
            assert!(!edge(&new).is_empty());
        }
        // Symbols are drawn with Y up, where a box goes down from its first corner.
        let n = sexpr::parse("(text_box \"a\" (at -5 5 0) (size 10 -10))").unwrap();
        let (grip, _) = grips(&n, 0.01).into_iter().find(|g| g.1 == [5., 5.]).unwrap();
        assert_eq!(pulled(&n, grip, [6., 7.]).unwrap().compact(), "(text_box \"a\" (at -5 7 0) (size 11 -12))");
        let n = sexpr::parse(&format!("(fp_line (start 0 0) (end 5 0) {rest})")).unwrap();
        assert!(pulled(&n, Grip::Point(1), [0., 0.]).is_err());
        let n = sexpr::parse("(fp_text user \"a\" (at 0 0))").unwrap();
        assert_eq!(grips(&n, 0.01), []);
    }
}
