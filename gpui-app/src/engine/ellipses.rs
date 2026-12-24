//! Ellipses and the parts of them, on boards, in footprints and on sheets. Angles are KiCad's:
//! `turn` is where the long radius points on a page whose y goes down, the others count from there
//! before the ellipse is flattened.
use super::*;
use crate::editors::{
    corners::Oval,
    sexpr::{Sexpr, list, num},
    tools::Mirror,
};

pub(crate) fn is(n: &Sexpr) -> bool {
    matches!(n.key(), "ellipse" | "ellipse_arc" | "gr_ellipse" | "gr_ellipse_arc" | "fp_ellipse" | "fp_ellipse_arc")
}
fn value(n: &Sexpr, key: &str) -> f64 {
    n.get(key).and_then(|v| v.num(0)).unwrap_or(0.)
}
/// As many places as KiCad writes.
fn rounded(v: f64) -> Sexpr {
    num((v * 1e6).round() / 1e6)
}
pub(crate) fn read(n: &Sexpr) -> Option<Oval> {
    let part = n.key().ends_with("_arc").then(|| [value(n, "start_angle"), value(n, "end_angle")]);
    is(n).then_some(())?;
    Some(Oval { center: n.xy("center")?, long: value(n, "major_radius"), short: value(n, "minor_radius"), turn: value(n, "rotation_angle"), part })
}
/// Its own nodes, in KiCad's order.
pub(crate) fn nodes(o: &Oval) -> Vec<Sexpr> {
    let one = |key: &str, v: f64| list(key, [rounded(v)]);
    let mut out = vec![list("center", o.center.map(rounded)), one("major_radius", o.long), one("minor_radius", o.short), one("rotation_angle", o.turn)];
    if let Some([from, to]) = o.part {
        out.extend([one("start_angle", from), one("end_angle", to)]);
    }
    out
}
pub(super) fn write(n: &mut Sexpr, o: &Oval) {
    for node in nodes(o) {
        n.set(node);
    }
}
/// The shape mirrored where it is; its centre has been moved already.
pub(crate) fn mirror(n: &mut Sexpr, how: Mirror) {
    let Some(mut o) = read(n) else { return };
    o.turn = -o.turn;
    let half = if how == Mirror::Horizontal { 180. } else { 0. };
    o.part = o.part.map(|[from, to]| [half - to, half - from]);
    write(n, &o);
}

/// Turned where it is, counter-clockwise on the screen.
pub(crate) fn turn(n: &mut Sexpr, degrees: f64) {
    if let Some(mut o) = read(n) {
        o.turn = (o.turn - degrees).rem_euclid(360.);
        write(n, &o);
    }
}

const SIZES: [&str; 5] = ["Major radius", "Minor radius", "Rotation", "Start angle", "End angle"];
pub(super) fn properties(n: &Sexpr) -> Vec<(String, String)> {
    let Some(o) = read(n) else { return vec![] };
    let all = [Some(o.long), Some(o.short), Some(o.turn), o.part.map(|p| p[0]), o.part.map(|p| p[1])];
    SIZES.iter().zip(all).filter_map(|(k, v)| Some((k.to_string(), num((v? * 1e4).round() / 1e4).text()))).collect()
}
pub(super) fn set(n: &mut Sexpr, key: &str, text: &str) -> R<bool> {
    let (Some(mut o), Some(i)) = (read(n), SIZES.iter().position(|k| *k == key)) else { return Ok(false) };
    if i < 2 {
        let v = board_edits::length(text)?;
        if !(v > 0. && v.is_finite()) {
            return Err(format!("{key} must be more than zero"));
        }
        *(if i == 0 { &mut o.long } else { &mut o.short }) = v;
    } else {
        let v = text.trim().trim_end_matches('°').parse::<f64>().ok().filter(|v| v.is_finite()).ok_or(format!("{text} is not a number"))?;
        match (i, &mut o.part) {
            (2, _) => o.turn = v,
            (_, Some(part)) => part[i - 3] = v,
            _ => return Ok(false),
        }
    }
    write(n, &o);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr::parse;
    use core::prelude::v1::test;

    #[test]
    fn settings_and_mirroring() {
        let mut n = parse("(gr_ellipse_arc (center 1 2) (major_radius 5) (minor_radius 2) (rotation_angle 30) (start_angle 10) (end_angle 80) (stroke (width 0.1) (type solid)))").unwrap();
        let was = n.compact();
        let o = read(&n).unwrap();
        write(&mut n, &o);
        assert_eq!(n.compact(), was);
        mirror(&mut n, Mirror::Horizontal);
        let m = read(&n).unwrap();
        assert_eq!((m.turn, m.part), (-30., Some([100., 170.])));
        // Its ends are each other's images.
        let near = |a: XY, b: XY| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-9;
        let [from, to] = o.ends().unwrap();
        assert!(near(m.ends().unwrap()[0], [2. - to[0], to[1]]) && near(m.ends().unwrap()[1], [2. - from[0], from[1]]));
        mirror(&mut n, Mirror::Vertical);
        assert_eq!(read(&n).unwrap().part, Some([-170., -100.]));
        assert!(set(&mut n, "Minor radius", "3 mm").unwrap() && set(&mut n, "End angle", "-90").unwrap());
        assert_eq!((read(&n).unwrap().short, read(&n).unwrap().part), (3., Some([-170., -90.])));
        assert!(set(&mut n, "Major radius", "0").is_err() && !set(&mut n, "Width", "1").unwrap());
        let mut whole = parse("(ellipse (center 1 2) (major_radius 5) (minor_radius 2) (rotation_angle 0))").unwrap();
        assert!(!set(&mut whole, "End angle", "1").unwrap());
        assert_eq!(properties(&whole).len(), 3);
    }
}
