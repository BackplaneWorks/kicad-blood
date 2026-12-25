//! Where the pattern of a hatched fill starts on each copper layer: `(property (layer …) (hatch_position (xy …)))`,
//! in a zone, or in `zone_defaults` for all that say nothing.
use crate::editors::sexpr::{Sexpr, list, num, quote};

/// The first version of a board's file that has them. KiCad does not open an older one with them in it.
pub(crate) const SINCE: i64 = 20250302;
pub(crate) const OLDER: &str = "This board's file is from before pattern offsets. Save it in a newer KiCad first";

pub(crate) fn is_one(n: &Sexpr) -> bool {
    n.key() == "property" && n.get("hatch_position").is_some()
}
fn is_on(n: &Sexpr, layer: &str) -> bool {
    n.get("layer").is_some_and(|l| l.arg(0) == layer)
}
/// `(xy 0.5 0)`
pub(crate) fn of<'a>(n: &'a Sexpr, layer: &str) -> Option<&'a Sexpr> {
    n.items().iter().find(|c| is_one(c) && is_on(c, layer))?.at(&["hatch_position", "xy"])
}
/// In KiCad's order: the front, the back, the inner ones.
fn rank(n: &Sexpr) -> u32 {
    let layer = n.get("layer").map(|l| l.arg(0)).unwrap_or_default();
    match &*layer {
        "F.Cu" => 0,
        "B.Cu" => 1,
        _ => layer.strip_prefix("In").and_then(|l| l.strip_suffix(".Cu")?.parse::<u32>().ok()).map_or(u32::MAX, |i| i.saturating_add(1)),
    }
}
/// Sets or takes away that of one layer. They go in at `place`, all together.
pub(crate) fn set(n: &mut Sexpr, layer: &str, by: Option<[f64; 2]>, place: impl Fn(&[Sexpr]) -> usize) {
    let new = by.map(|p| list("property", [list("layer", [quote(layer)]), list("hatch_position", [list("xy", p.map(num))])]));
    let mut all: Vec<Sexpr> = n.items().iter().filter(|c| is_one(c) && !is_on(c, layer)).cloned().chain(new).collect();
    all.sort_by_key(rank);
    n.items_mut().retain(|c| !is_one(c));
    let at = place(n.items());
    n.items_mut().splice(at..at, all);
}
