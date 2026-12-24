//! Vias that do not go all the way through: which layers they join, whether they fit, and how they
//! are written.

use super::*;
use super::routing::{at_nm, place};
use crate::editors::sexpr::{self, Sexpr, atom, num, quote};
use crate::editors::tools::Span;
use serde_json::json;

/// KiCad tells buried from blind in files since this version.
const BURIED_SINCE: f64 = 20250926.;

/// The project with the smallest micro vias in the place of the smallest vias, since the engine takes
/// every via that it is asked about for one that goes through.
fn for_micro(project: &str) -> Option<String> {
    let mut all: Value = serde_json::from_str(project).ok()?;
    let rules = all.pointer_mut("/board/design_settings/rules")?.as_object_mut()?;
    for (own, via) in [("min_microvia_diameter", "min_via_diameter"), ("min_microvia_drill", "min_through_hole_diameter")] {
        // KiCad's own, when the project does not say.
        let least = rules.get(own).and_then(Value::as_f64).unwrap_or(if own.ends_with("drill") { 0.1 } else { 0.2 });
        rules.insert(via.into(), json!(least));
    }
    Some(all.to_string())
}

impl Doc {
    /// All copper from the front to the back.
    fn stack(&self) -> Vec<(i32, &str)> {
        let mut all: Vec<_> = self.layers.iter().filter(|l| l.copper && (0..64).contains(&l.id)).map(|l| (l.id, l.name.as_str())).collect();
        all.sort_by_key(|l| (l.1 == "B.Cu", l.1 != "F.Cu", l.0));
        all
    }
    /// The layers from one end to the other, front first.
    pub(super) fn spanned(&self, span: &Span) -> R<Vec<(i32, &str)>> {
        let all = self.stack();
        let place = |name: &str| all.iter().position(|l| l.1 == name).ok_or(format!("{name} is not a copper layer here"));
        let (a, b) = (place(&span.ends[0])?, place(&span.ends[1])?);
        if a == b {
            return Err("A via needs two different layers".into());
        }
        Ok(all[a.min(b)..=a.max(b)].to_vec())
    }
    /// Whether this via fits here, by its own size, hole and layers.
    pub(super) fn span_fits(&mut self, net: &str, at: XY, span: &Span) -> R<bool> {
        let layers: u64 = self.spanned(span)?.iter().map(|l| 1u64 << l.0).sum();
        let via = json!({ "a": at_nm(at)?, "b": at_nm(at)?, "trace": { "net": 1, "width": units(span.size)?, "layers": layers } });
        let kept = self.rules.clone();
        if let Some(project) = for_micro(&kept.project).filter(|_| span.micro) {
            self.rules.project = project;
        }
        let fits = self.clear(net, &[via], span.drill);
        self.rules = kept;
        self.allowed(fits, span.size, span.drill)
    }
    /// The engine refuses a via that breaks a rule wherever it is, without a word on why.
    pub(super) fn allowed(&self, fits: R<bool>, size: f64, drill: f64) -> R<bool> {
        fits.map_err(|e| if self.rules.proven { format!("The board's rules do not allow a {size} mm via with a {drill} mm hole here") } else { e })
    }
    /// Its copper as a track of no length to speak of, for what is pushed aside to stay clear of.
    pub(super) fn span_copper(&self, at: XY, span: &Span) -> R<Value> {
        let layers: u64 = self.spanned(span)?.iter().map(|l| 1u64 << l.0).sum();
        let (x, y) = (units(at[0])?, units(at[1])?);
        Ok(json!({ "a": { "x": x, "y": y }, "b": { "x": x + 1, "y": y }, "trace": { "net": 1, "width": units(span.size)?, "layers": layers } }))
    }
    pub(super) fn span_node(&mut self, net: &str, at: XY, span: &Span) -> R<Sexpr> {
        if !(span.drill > 0. && span.drill < span.size) {
            return Err("The hole of a via is smaller than the via".into());
        }
        let layers: Vec<String> = self.spanned(span)?.iter().map(|l| l.1.to_owned()).collect();
        let whole = self.stack().len();
        let [first, last] = [layers.first(), layers.last()].map(|l| l.expect("two layers or more").clone());
        let sort = if span.micro {
            Some("micro")
        } else if layers.len() == whole {
            None
        } else if first == "F.Cu" || last == "B.Cu" || self.file_version()? < BURIED_SINCE {
            Some("blind")
        } else {
            Some("buried")
        };
        let mut n: Vec<Sexpr> = sort.map(atom).into_iter().collect();
        n.extend([
            place("at", at),
            sexpr::list("size", [num(span.size)]),
            sexpr::list("drill", [num(span.drill)]),
            sexpr::list("layers", [quote(&first), quote(&last)]),
            sexpr::list("net", [quote(net)]),
            super::placement::fresh(),
        ]);
        Ok(sexpr::list("via", n))
    }
    fn file_version(&mut self) -> R<f64> {
        let text = decode_snapshot(self.render()?)?;
        let from = text.find("(version").ok_or("The board has no version")? + 8;
        let version: String = text[from..].trim_start().chars().take_while(char::is_ascii_digit).collect();
        version.parse().map_err(|_| "The board has no version".to_string())
    }
}

#[cfg(test)]
#[path = "via_spans_tests.rs"]
mod tests;
