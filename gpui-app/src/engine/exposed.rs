//! Tracks and copper shapes that the solder mask leaves open. They name two layers, their copper and
//! the mask over it, and may have a margin of their own.
use crate::editors::sexpr::{Sexpr, list, num, quote};
use crate::engine::XY;

use super::drag_shapes::off_run;

const MARGIN: &str = "solder_mask_margin";

fn of_finish(n: &Sexpr) -> bool {
    matches!(n.key(), "layer" | "layers" | MARGIN)
}
/// The copper layer of a track, exposed or not.
pub(super) fn copper(n: &Sexpr) -> Option<String> {
    let layers = n.get("layer").or(n.get("layers"))?;
    (0..layers.items().len() - 1).map(|i| layers.arg(i)).find(|l| l.ends_with(".Cu"))
}
pub(super) fn mask_over(copper: &str) -> Option<&'static str> {
    match copper {
        "F.Cu" => Some("F.Mask"),
        "B.Cu" => Some("B.Mask"),
        _ => None,
    }
}
/// Whether the solder mask is open over it.
pub(super) fn is_open(n: &Sexpr) -> bool {
    n.get("layers").is_some_and(|l| (0..l.items().len() - 1).any(|i| l.arg(i).ends_with(".Mask")))
}
pub(super) fn margin(n: &Sexpr) -> Option<f64> {
    n.get(MARGIN)?.num(0)
}
fn put(n: &mut Sexpr, finish: Vec<Sexpr>) {
    let at = n.items().iter().position(of_finish).unwrap_or(n.items().len());
    n.items_mut().retain(|c| !of_finish(c));
    n.items_mut().splice(at..at, finish);
}
/// On this copper layer, with the mask open over it or not. There is none over an inner layer.
pub(super) fn lay(n: &mut Sexpr, copper: &str, open: bool, margin: Option<f64>) {
    put(n, match mask_over(copper).filter(|_| open) {
        Some(mask) => [list("layers", [quote(copper), quote(mask)])].into_iter().chain(margin.map(|m| list(MARGIN, [num(m)]))).collect(),
        None => vec![list("layer", [quote(copper)])],
    });
}
/// Layer, opening and margin of another.
pub(super) fn wear(n: &mut Sexpr, like: &Sexpr) {
    put(n, like.items().iter().filter(|c| of_finish(c)).cloned().collect());
}
/// Which of the old tracks runs nearest to a new one, and so says what it is like.
pub(super) fn nearest<'a>([a, b]: [XY; 2], old: impl IntoIterator<Item = &'a Sexpr>) -> Option<&'a Sexpr> {
    let mid = |a: XY, b: XY| [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
    let off = |n: &Sexpr| {
        let Some((p, q)) = n.xy("start").zip(n.xy("end")) else { return [f64::MAX; 2] };
        let (m, o) = (mid(a, b), mid(p, q));
        [(off_run(m, [p, q]) * 1e5).round(), (m[0] - o[0]).hypot(m[1] - o[1])]
    };
    old.into_iter().map(|n| (off(n), n)).min_by(|a, b| a.0[0].total_cmp(&b.0[0]).then(a.0[1].total_cmp(&b.0[1]))).map(|n| n.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr::parse;

    #[test]
    fn a_track_keeps_its_opening_only_on_an_outer_layer() {
        let was = parse(r#"(segment (start 0 0) (end 5 0) (width 0.2) (layers "F.Cu" "F.Mask") (solder_mask_margin -0.05) (net "A"))"#).unwrap();
        assert_eq!((copper(&was).as_deref(), is_open(&was), margin(&was)), (Some("F.Cu"), true, Some(-0.05)));
        let mut n = was.clone();
        lay(&mut n, "B.Cu", true, margin(&was));
        assert_eq!(n.compact(), r#"(segment (start 0 0) (end 5 0) (width 0.2) (layers "B.Cu" "B.Mask") (solder_mask_margin -0.05) (net "A"))"#);
        lay(&mut n, "In1.Cu", true, margin(&was));
        assert_eq!(n.compact(), r#"(segment (start 0 0) (end 5 0) (width 0.2) (layer "In1.Cu") (net "A"))"#);
        wear(&mut n, &was);
        assert_eq!(n, was);
        let far = parse(r#"(segment (start 0 3) (end 5 3) (width 0.2) (layer "F.Cu"))"#).unwrap();
        assert_eq!(nearest([[1., 2.], [4., 2.]], [&was, &far]), Some(&far));
        assert_eq!(nearest([[1., 1.], [4., 1.]], [&was, &far]), Some(&was));
    }
}
