//! The points of what is drawn on a sheet: shapes, rule areas, text boxes and sheet symbols, read
//! from the item and put back into it. The pins of a sheet symbol keep to its edges, and the wires
//! on them come along.
use super::board_edits::Batch;
use super::figures::{Drawn, pts};
use super::*;
use crate::editors::{
    corners::Figure,
    sexpr::{Sexpr, list, num},
};

/// The least a sheet symbol is wide and high, and the room beside a pin.
const LEAST: XY = [12.7, 3.81];
const BESIDE: f64 = 1.27;

fn same(a: XY, b: XY) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-5
}
fn corners(n: &Sexpr) -> Option<Vec<XY>> {
    n.get("pts")?.all("xy").map(|p| p.num(0).zip(p.num(1)).map(|(x, y)| [x, y])).collect()
}
fn boxed(n: &Sexpr) -> Option<(XY, XY)> {
    let (a, z) = (n.xy("at")?, n.xy("size")?);
    Some((a, [a[0] + z[0], a[1] + z[1]]))
}
pub(super) fn figure(n: &Sexpr) -> Option<Figure> {
    Some(match n.key() {
        "polyline" => {
            let mut v = corners(n)?;
            match v[..] {
                [] | [_] => return None,
                [a, b] => Figure::Line(a, b),
                _ if v.len() > 3 && same(v[0], v[v.len() - 1]) => {
                    v.pop();
                    Figure::Poly(vec![v])
                }
                _ => Figure::Path(v),
            }
        }
        "rule_area" => {
            let mut v = corners(n.get("polyline")?)?;
            if v.len() > 3 && same(v[0], v[v.len() - 1]) {
                v.pop();
            }
            if v.len() < 3 {
                return None;
            }
            Figure::Poly(vec![v])
        }
        "rectangle" => Figure::RoundedRect(
            n.xy("start")?,
            n.xy("end")?,
            n.get("radius").and_then(|r| r.num(0)).unwrap_or(0.),
        ),
        "image" => Figure::Picture(Box::new(pictures::box_of(n)?)),
        "table" => Figure::Table(Box::new(plates::table_box(n)?)),
        "circle" => {
            let (c, r) = (n.xy("center")?, n.get("radius")?.num(0)?);
            Figure::Circle(c, [c[0] + r, c[1]])
        }
        "arc" => Figure::Arc(n.xy("start")?, n.xy("mid")?, n.xy("end")?),
        "bezier" => Figure::Curve(corners(n)?.try_into().ok()?),
        "ellipse" | "ellipse_arc" => Figure::Oval(ellipses::read(n)?),
        "text_box" | "sheet" => {
            let (a, b) = boxed(n)?;
            Figure::Rect(a, b)
        }
        _ => return None,
    })
}
/// To the tenth of a micrometre that sheets keep.
fn exact(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}
pub(super) fn put(n: &mut Sexpr, figure: &Figure) -> R<()> {
    let pts = |v: &[XY]| pts(&v.iter().map(|p| p.map(exact)).collect::<Vec<_>>());
    // One that was closed by naming its first point again still is.
    let ring = |old: &Sexpr, v: &[XY]| {
        let had = corners(old).unwrap_or_default();
        let closed = had.len() > 1 && same(had[0], had[had.len() - 1]);
        pts(&v.iter().chain(v.first().filter(|_| closed)).copied().collect::<Vec<_>>())
    };
    let placed = matches!(n.key(), "text_box" | "sheet");
    let mut set = |key: &str, p: &XY| n.set(list(key, p.map(|v| num(exact(v)))));
    match figure {
        Figure::Rect(a, b) if placed => {
            let turn = n.get("at").and_then(|a| a.num(2));
            n.set(list("at", a.map(exact).into_iter().chain(turn).map(num)));
            n.set(list("size", [num(exact(b[0] - a[0])), num(exact(b[1] - a[1]))]));
        }
        Figure::Rect(a, b) => {
            set("start", a);
            set("end", b);
        }
        Figure::RoundedRect(a, b, r) => {
            set("start", a);
            set("end", b);
            if *r > 1e-6 {
                n.set(list("radius", [num(exact(*r))]));
            } else {
                n.items_mut().retain(|c| c.key() != "radius");
            }
        }
        Figure::Picture(p) => {
            let mut p = **p;
            p.center = p.center.map(exact);
            pictures::write_box(n, &p);
        }
        Figure::Table(t) => {
            let mut t = (**t).clone();
            t.widths.iter_mut().for_each(|v| *v = exact(*v));
            t.heights.iter_mut().for_each(|v| *v = exact(*v));
            plates::write_table_box(n, &t)?;
        }
        Figure::Circle(c, e) => {
            set("center", c);
            n.set(list("radius", [num(exact((c[0] - e[0]).hypot(c[1] - e[1])))]));
        }
        Figure::Arc(a, m, b) => {
            set("start", a);
            set("mid", m);
            set("end", b);
        }
        Figure::Curve(v) => n.set(pts(v)),
        Figure::Oval(o) => ellipses::write(n, o),
        Figure::Line(a, b) => n.set(pts(&[*a, *b])),
        Figure::Path(v) => n.set(pts(v)),
        Figure::Poly(all) if all.len() == 1 => {
            let own = if n.key() == "rule_area" { n.get_mut("polyline").ok_or("The rule area has no outline")? } else { n };
            let new = ring(own, &all[0]);
            own.set(new);
        }
        _ => return Err("That is not a shape for this item".into()),
    }
    Ok(())
}

/// The box from `was` to `asked`, so that a sheet symbol is not smaller than it may be and no pin
/// falls off its side. An edge that was not moved stays.
fn fitting(n: &Sexpr, was: (XY, XY), asked: (XY, XY)) -> (XY, XY) {
    let (mut a, mut b) = asked;
    for i in 0..2 {
        // Pins on the upright edges have their place in y, those on the level ones in x.
        let along = n.all("pin").filter_map(|p| p.get("at")).filter(|a| (a.num(2).unwrap_or(0.) as i64 % 180 == 0) == (i == 1)).filter_map(|a| a.num(i));
        let (low, high) = along.fold((f64::INFINITY, f64::NEG_INFINITY), |r, v| (r.0.min(v), r.1.max(v)));
        // An edge pulled past the one across from it stops there.
        if b[i] <= was.0[i] + 1e-9 {
            (a[i], b[i]) = (was.0[i], was.0[i]);
        } else if a[i] >= was.1[i] - 1e-9 {
            (a[i], b[i]) = (was.1[i], was.1[i]);
        }
        if (a[i] - was.0[i]).abs() > 1e-9 {
            a[i] = exact(a[i].min((b[i] - LEAST[i]).min(low - BESIDE).max(was.0[i])));
        }
        if (b[i] - was.1[i]).abs() > 1e-9 {
            b[i] = exact(b[i].max((a[i] + LEAST[i]).max(high + BESIDE).min(was.1[i])));
        }
    }
    (a, b)
}
/// Puts the pins back on the edges of the sheet symbol. Answers from where to where they went.
fn hold_pins(n: &mut Sexpr) -> Vec<(XY, XY)> {
    let Some((a, b)) = boxed(n) else { return vec![] };
    let mut out = vec![];
    for pin in n.items_mut().iter_mut().filter(|c| c.key() == "pin") {
        let Some(at) = pin.get_mut("at") else { continue };
        let (Some(x), Some(y)) = (at.num(0), at.num(1)) else { continue };
        let to = match at.num(2).unwrap_or(0.) as i64 {
            0 => [b[0], y],
            180 => [a[0], y],
            90 => [x, a[1]],
            _ => [x, b[1]],
        };
        if !same([x, y], to) {
            at.items_mut()[1] = num(to[0]);
            at.items_mut()[2] = num(to[1]);
            out.push(([x, y], to));
        }
    }
    out
}
/// Wires, buses and no-connects of `tree` with an end where a pin was, now where it is.
fn follow(tree: &Sexpr, moved: &[(XY, XY)]) -> Vec<Sexpr> {
    let to = |p: XY| moved.iter().find(|m| same(m.0, p)).map(|m| m.1);
    let mut out = vec![];
    for n in tree.items() {
        let mut new = n.clone();
        match n.key() {
            "wire" | "bus" => {
                let Some(mut v) = corners(n) else { continue };
                let mut any = false;
                for p in &mut v {
                    if let Some(q) = to(*p) {
                        (*p, any) = (q, true);
                    }
                }
                // One that the edge has run over is gone; that is left to the person.
                if !any || v.windows(2).all(|w| same(w[0], w[1])) {
                    continue;
                }
                new.set(pts(&v));
            }
            "no_connect" => {
                let Some(q) = n.xy("at").and_then(to) else { continue };
                new.set(list("at", q.map(num)));
            }
            _ => continue,
        }
        out.push(new);
    }
    out
}

impl Doc {
    pub(super) fn sheet_figure(&self, id: u64) -> R<Option<Drawn>> {
        let n = self.expression(self.get(id)?)?;
        let width = n.get("stroke").and_then(|s| s.get("width")).and_then(|w| w.num(0)).unwrap_or(0.);
        let layer = if n.key() == "sheet" { "Sheets" } else { "Text" }.to_owned();
        Ok(figure(&n).map(|figure| Drawn { figure, layer, width }))
    }
    pub(super) fn redraw_on_sheet(&mut self, id: u64, figure: &Figure, also: Option<&Figure>) -> R<Batch> {
        for p in [Some(figure), also].into_iter().flatten().flat_map(|f| f.grips()) {
            units(p.1[0])?;
            units(p.1[1])?;
        }
        if figure.flat() || also.is_some_and(Figure::flat) {
            return Err("Nothing would be left of it".into());
        }
        let was = self.expression(self.get(id)?)?;
        let mut n = was.clone();
        let mut batch = Batch::default();
        if n.key() == "sheet" {
            let (Figure::Rect(a, b), Some(old)) = (figure, boxed(&n)) else { return Err("A sheet is a rectangle".into()) };
            let (a, b) = fitting(&n, old, (*a, *b));
            if same(a, old.0) && same(b, old.1) {
                return Err("The sheet cannot be smaller than its pins".into());
            }
            put(&mut n, &Figure::Rect(a, b))?;
            let moved = hold_pins(&mut n);
            if n.flag("fields_autoplaced") {
                autoplace::labels::arrange(&mut n, &self.ratios());
            }
            batch.put.push(n);
            if !moved.is_empty() {
                batch.put.extend(follow(&self.sheet_tree()?, &moved));
            }
            batch.join = true;
            return Ok(batch);
        }
        put(&mut n, figure)?;
        batch.put.push(n);
        if let Some(also) = also {
            let mut second = was.clone();
            put(&mut second, also)?;
            placement::renew(&mut second);
            batch.put.push(second);
        } else if let (Some(Figure::Line(a, b)), Figure::Line(p, q)) = (self::figure(&was), figure) {
            // Lines that meet it there stay with it, as in KiCad.
            let own = was.get("uuid").map(|u| u.arg(0));
            for other in self.sheet_tree()?.all("polyline").filter(|o| o.get("uuid").map(|u| u.arg(0)) != own) {
                let Some(Figure::Line(c, d)) = self::figure(other) else { continue };
                let to = |x: XY| if same(x, a) { *p } else if same(x, b) { *q } else { x };
                if (same(to(c), c) && same(to(d), d)) || same(to(c), to(d)) {
                    continue;
                }
                let mut new = other.clone();
                put(&mut new, &Figure::Line(to(c), to(d)))?;
                batch.put.push(new);
            }
        }
        Ok(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::{corners::Grip, sexpr::parse};
    use core::prelude::v1::test;

    #[test]
    fn shapes_go_in_and_out() {
        for text in [
            "(polyline (pts (xy 0 0) (xy 5 0)))",
            "(polyline (pts (xy 0 0) (xy 5 0) (xy 5 5)))",
            "(polyline (pts (xy 0 0) (xy 5 0) (xy 5 5) (xy 0 0)))",
            "(rule_area (polyline (pts (xy 0 0) (xy 5 0) (xy 5 5)) (uuid \"u\")))",
            "(rectangle (start 0 0) (end 5 4))",
            "(circle (center 1 1) (radius 2.5))",
            "(arc (start 0 0) (mid 1 1) (end 2 0))",
            "(bezier (pts (xy 0 0) (xy 1 1) (xy 2 1) (xy 3 0)))",
            "(ellipse_arc (center 1 1) (major_radius 5) (minor_radius 2) (rotation_angle 30) (start_angle 0) (end_angle 90))",
            "(text_box \"a\" (at 1 2 90) (size 5 4))",
        ] {
            let was = parse(text).unwrap();
            let mut now = was.clone();
            let f = figure(&was).unwrap();
            put(&mut now, &f).unwrap();
            assert_eq!(now.compact(), was.compact());
            let grip = f.grips()[0];
            put(&mut now, &f.moved(grip.0, [grip.1[0] - 1., grip.1[1] - 2.])).unwrap();
            assert_ne!(now.compact(), was.compact());
        }
        assert!(figure(&parse("(wire (pts (xy 0 0) (xy 5 0)))").unwrap()).is_none());
    }
    #[test]
    fn a_sheet_keeps_its_pins() {
        let mut n = parse(r#"(sheet (at 10 10) (size 30 20) (pin "A" input (at 10 15 180)) (pin "B" output (at 40 25 0)) (pin "C" input (at 20 10 90)))"#).unwrap();
        let was = boxed(&n).unwrap();
        let pull = |grip: Grip, to: XY| {
            let Figure::Rect(a, b) = figure(&n).unwrap().moved(grip, to) else { panic!() };
            fitting(&n, was, (a, b))
        };
        // The right edge out, the lower one no further than the lowest pin.
        assert_eq!(pull(Grip::Side(0, 1), [50., 0.]), ([10., 10.], [50., 30.]));
        assert_eq!(pull(Grip::Side(0, 2), [0., 12.]), ([10., 10.], [40., 26.27]));
        assert_eq!(pull(Grip::Side(0, 1), [-5., 0.]).1, [22.7, 30.]);
        assert_eq!(pull(Grip::Corner(0, 0), [30., 28.]), ([18.73, 13.73], [40., 30.]));
        let wires = parse("(kicad_sch (wire (pts (xy 40 25) (xy 60 25))) (bus (pts (xy 0 15) (xy 10 15))) (no_connect (at 40 25)) (wire (pts (xy 1 1) (xy 2 2))))").unwrap();
        put(&mut n, &Figure::Rect([10., 10.], [50., 30.])).unwrap();
        let moved = hold_pins(&mut n);
        assert_eq!(moved, [([40., 25.], [50., 25.])]);
        let went: Vec<String> = follow(&wires, &moved).iter().map(Sexpr::compact).collect();
        assert_eq!(went, ["(wire (pts (xy 50 25) (xy 60 25)))", "(no_connect (at 50 25))"]);
    }

    /// On KICAD_TEST_SHEET: every shape and sheet symbol is changed by one of its points, then all
    /// is undone and the same bytes again. KiCad reads the sheet in KICAD_TEST_OUT.
    #[test]
    #[ignore = "requires KICAD_TEST_SHEET, KICAD_TEST_OUT and the real Blood library"]
    fn points_on_a_real_sheet() {
        let env = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
        let mut doc = Document::open(&env("KICAD_TEST_SHEET")).unwrap();
        let before = doc.text().unwrap();
        let mut ids: Vec<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).filter(|i| *i != 0).collect();
        ids.sort();
        ids.dedup();
        let (mut done, mut refused, mut k) = (std::collections::BTreeMap::<String, usize>::new(), vec![], 0);
        for id in ids {
            let Ok(Some(drawn)) = doc.figure(id) else { continue };
            let kind = doc.kind(id).unwrap().0;
            k += 1;
            let grips = drawn.figure.grips();
            let (grip, at) = grips[k % grips.len()];
            // A sheet grows here, to keep clear of what is beside it for the netlist.
            let to = if kind == "sheet" { [at[0] + 2.54, at[1] + 2.54] } else { [at[0] + 1.27, at[1] - 2.54] };
            let figure = drawn.figure.moved(grip, to);
            match doc.apply(&Edit::Redraw { id, figure: figure.clone(), also: None }) {
                Ok(_) => {
                    *done.entry(kind.to_string()).or_default() += 1;
                    if kind != "sheet" && !matches!(figure, Figure::Circle(..)) {
                        let now = doc.figure(id).unwrap().unwrap().figure;
                        let off = |(a, b): (&(_, XY), &(_, XY))| (a.1[0] - b.1[0]).hypot(a.1[1] - b.1[1]) > 2e-4;
                        assert!(!now.grips().iter().zip(&figure.grips()).any(off), "{now:?} for {figure:?}");
                    }
                }
                Err(e) => refused.push(format!("{kind}: {e}")),
            }
        }
        doc.check().unwrap();
        eprintln!("result: {done:?}, refused {refused:?}");
        std::fs::write(env("KICAD_TEST_OUT"), doc.text().unwrap()).unwrap();
        while doc.history().last().is_some() {
            doc.undo().unwrap();
        }
        assert!(doc.text().unwrap() == before);
    }
}
