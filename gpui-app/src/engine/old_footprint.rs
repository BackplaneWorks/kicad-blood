//! Footprints as KiCad 5 and importers such as easyeda2kicad write them, `(module …)`, in today's words.
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};

/// Texts that newer files put in quotes.
fn quoted(n: &mut Sexpr) {
    let from = match n.key() {
        "layer" | "layers" | "descr" | "tags" | "model" | "net" | "fp_text" | "property" => 1,
        _ => usize::MAX,
    };
    for (i, c) in n.items_mut().iter_mut().enumerate() {
        match c {
            Sexpr::Atom(a) if i > 0 && a == "hide" => *c = list("hide", [atom("yes")]),
            Sexpr::Atom(_) if i >= from => *c = quote(&c.text()),
            Sexpr::List(_) => quoted(c),
            _ => {}
        }
    }
}

/// Importers repeat corners.
fn lean(n: &mut Sexpr) {
    if n.key() == "pts" {
        n.items_mut().dedup_by(|a, b| a.key() == "xy" && (a.num(0), a.num(1)) == (b.num(0), b.num(1)));
    } else {
        n.items_mut().iter_mut().filter(|c| matches!(c, Sexpr::List(_))).for_each(lean);
    }
}

fn corners(polygon: &Sexpr) -> usize {
    let mut at: Vec<_> = polygon.get("pts").into_iter().flat_map(|p| p.all("xy")).map(Sexpr::compact).collect();
    at.sort();
    at.dedup();
    at.len()
}

/// A bare width with its line style.
fn stroke(n: &mut Sexpr) {
    if let Some(w) = n.items_mut().iter_mut().find(|c| c.key() == "width") {
        *w = list("stroke", [list("width", [num(w.num(0).unwrap_or(0.))]), list("type", [atom("solid")])]);
    }
}

/// An arc was its centre, its first end and an angle.
fn arc(n: &mut Sexpr) {
    let (Some(center), Some(from), Some(angle)) = (n.xy("start"), n.xy("end"), n.get("angle").and_then(|a| a.num(0))) else { return };
    let turned = |degrees: f64| {
        let (s, c) = degrees.to_radians().sin_cos();
        let [x, y] = [from[0] - center[0], from[1] - center[1]];
        [center[0] + x * c - y * s, center[1] + x * s + y * c].map(num)
    };
    let (mid, end) = (list("mid", turned(angle / 2.)), list("end", turned(angle)));
    n.items_mut().retain(|c| !matches!(c.key(), "angle" | "end"));
    n.set(list("start", from.map(num)));
    n.items_mut().splice(2..2, [mid, end]);
}

pub(super) fn modern(old: &Sexpr) -> Sexpr {
    let mut out = vec![atom("footprint"), quote(&old.arg(0))];
    for c in old.items().iter().skip(2) {
        let mut c = c.clone();
        let kind = c.key().to_owned();
        lean(&mut c);
        match kind.as_str() {
            "tedit" | "tstamp" => continue,
            // A bare word, as `locked`.
            "" => continue,
            "attr" if c.items().iter().any(|w| w.text() == "virtual") => {
                c = list("attr", [atom("exclude_from_pos_files"), atom("exclude_from_bom")]);
            }
            "fp_text" => {
                let what = c.arg(0);
                quoted(&mut c);
                match what.as_str() {
                    "reference" | "value" => {
                        let name = if what == "value" { "Value" } else { "Reference" };
                        c.items_mut().splice(0..2, [atom("property"), quote(name)]);
                    }
                    _ => {
                        c.items_mut()[1] = atom("user");
                        let says = c.arg(1).replace("%R", "${REFERENCE}").replace("%V", "${VALUE}");
                        c.items_mut()[2] = quote(&says);
                    }
                }
                out.push(c);
                continue;
            }
            "pad" => {
                quoted(&mut c);
                c.items_mut()[1] = quote(&c.arg(0));
                for p in c.items_mut().iter_mut().find(|c| c.key() == "primitives").into_iter().flat_map(|p| p.items_mut()) {
                    if p.key() == "gr_poly" && p.get("fill").is_none() {
                        p.items_mut().push(list("fill", [atom("yes")]));
                    }
                }
                if c.get("primitives").is_some() && c.get("options").is_none() {
                    c.items_mut().push(list("options", [list("clearance", [atom("outline")]), list("anchor", [atom("circle")])]));
                }
                out.push(c);
                continue;
            }
            // Fewer than three corners draw nothing.
            "fp_poly" if corners(&c) < 3 => continue,
            "model" => {
                // Once in inches.
                if let Some(at) = c.get_mut("at") {
                    let inch = |i: usize| at.get("xyz").and_then(|p| p.num(i)).unwrap_or(0.) * 25.4;
                    *at = list("offset", [list("xyz", [num(inch(0)), num(inch(1)), num(inch(2))])]);
                }
            }
            "fp_arc" => arc(&mut c),
            _ => {}
        }
        quoted(&mut c);
        if kind.starts_with("fp_") {
            stroke(&mut c);
            if c.get("fill").is_none() && matches!(kind.as_str(), "fp_poly" | "fp_circle" | "fp_rect") {
                c.items_mut().push(list("fill", [atom(if kind == "fp_poly" { "yes" } else { "no" })]));
            }
        }
        out.push(c);
    }
    // Plain fields had no place of their own.
    for p in out.iter_mut().filter(|c| c.key() == "property" && c.get("at").is_none()) {
        p.items_mut().extend([list("at", [num(0.), num(0.), num(0.)]), list("layer", [quote("F.Fab")]), list("hide", [atom("yes")])]);
        let font = list("font", [list("size", [num(1.27), num(1.27)]), list("thickness", [num(0.15)])]);
        p.items_mut().push(list("effects", [font]));
    }
    let mut out = Sexpr::List(out);
    if old.get("attr").is_none() {
        out.set(list("attr", [atom("through_hole")]));
    }
    out
}

#[cfg(test)]
#[path = "old_footprint_tests.rs"]
mod tests;
