//! Vias that do not go all the way through: which layers they join, whether they fit, and how they
//! are written.

use super::*;
use super::routing::{at_nm, place};
use crate::editors::sexpr::{self, Sexpr, atom, num, quote};
use crate::editors::tools::Span;
use serde_json::json;

/// KiCad tells buried from blind in files since this version.
pub(super) const BURIED_SINCE: i64 = 20250926;

impl crate::engine::Document {
    /// Ask the retained router about the stackup at the actual via centre.
    pub(crate) fn check_layer_change(&mut self, from: &str, next: &str, pair: Option<&[String; 2]>, span: Option<&Span>, at: XY, anchor: Option<RouteTarget>) -> R<String> {
        let revision = self.revision();
        let _turn = self.turn()?;
        let anchor = anchor.filter(|_| revision == self.revision());
        self.engine.check_layer_change(from, next, pair, span, at, anchor)
    }
}

impl Doc {
    pub(super) fn check_layer_change(&mut self, from: &str, next: &str, pair: Option<&[String; 2]>, span: Option<&Span>, at: XY, anchor: Option<RouteTarget>) -> R<String> {
        let id = |name: &str| self.layers.iter()
            .find(|l| l.copper && l.name == name && (0..64).contains(&l.id))
            .map(|l| l.id).ok_or_else(|| format!("{name} is not a copper layer here"));
        let target = id(next)?;
        let kind = match span {
            Some(span) => self.sort(span)?.unwrap_or("through"),
            None => "through",
        };
        let mut input = json!({"from": id(from)?, "at": at_nm(at)?, "via_kind": kind});
        if let Some([top, bottom]) = pair {
            input["toggle"] = json!({"top": id(top)?, "bottom": id(bottom)?});
            // Engines predating toggle step through visible layers. Limit those
            // engines to the intended destination even when hidden on screen.
            input["visible"] = json!(1u64 << target);
        } else {
            // For microvias onward() has already selected the adjacent layer.
            input["to"] = json!(target);
        }
        let anchor = anchor.filter(|a| pair.is_some() && span.is_none() && a.layers != 0);
        if let Some(a) = anchor {
            input["anchor"] = json!({"layers": a.layers, "hole_layers": a.hole_layers});
        }
        let op = "route.layer_change";
        let bytes = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
        let mut unknown = false;
        let reply = read(512, |p, n, r| {
            let code = unsafe { api().kb_doc_engine_dispatch(self.h, op.as_ptr(), op.len(), bytes.as_ptr(), bytes.len(), p, n, r) };
            unknown = code == KB_E_NOT_FOUND;
            code
        });
        // Libraries without this operation use the editor's original layer pair.
        if unknown {
            return Ok(next.into());
        }
        let result: Value = serde_json::from_slice(&reply?).map_err(|e| e.to_string())?;
        if result["ok"] == true {
            if result["layer"] == target {
                return Ok(next.into());
            }
            if let Some(a) = anchor {
                for (layer, name) in self.stack() {
                    if result["layer"] == layer && name != from && a.layers & (1u64 << layer) != 0 {
                        return Ok(name.into());
                    }
                }
            }
        }
        Err(result["message"].as_str().filter(|s| !s.is_empty())
            .unwrap_or("Cannot switch routing layers here").into())
    }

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
    /// What KiCad and its rules call such a via; nothing for one that goes through.
    pub(super) fn sort(&self, span: &Span) -> R<Option<&'static str>> {
        let layers = self.spanned(span)?;
        let outer = layers.iter().any(|l| matches!(l.1, "F.Cu" | "B.Cu"));
        Ok(match (span.micro, layers.len() == self.stack().len(), outer) {
            (true, ..) => Some("micro"),
            (_, true, _) => None,
            (_, _, true) => Some("blind"),
            _ => Some("buried"),
        })
    }
    pub(super) fn via_on(&self, at: XY, span: &Span) -> R<Value> {
        let layers: u64 = self.spanned(span)?.iter().map(|l| 1u64 << l.0).sum();
        Ok(json!({ "a": at_nm(at)?, "b": at_nm(at)?, "trace": { "net": 1, "width": units(span.size)?, "layers": layers } }))
    }
    /// Whether this via fits here, by its own size, hole and layers.
    pub(super) fn span_fits(&mut self, net: &str, at: XY, span: &Span) -> R<bool> {
        let via = self.via_on(at, span)?;
        self.rules.via = self.sort(span)?;
        let fits = self.clear(net, &[via], span.drill);
        self.rules.via = None;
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
        let sort = self.sort(span)?;
        let sort = if sort == Some("buried") && self.file_version()? < BURIED_SINCE { Some("blind") } else { sort };
        let [first, last] = [layers.first(), layers.last()].map(|l| l.expect("two layers or more").clone());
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
    pub(super) fn file_version(&self) -> R<i64> {
        if self.h == 0 {
            return Err("There is no board".into());
        }
        let mut info = kicad_ffi_Info::default();
        status("board version", unsafe { api().kb_doc_info(self.h, &mut info) })?;
        Ok(info.file_version)
    }
}

#[cfg(test)]
#[path = "via_spans_tests.rs"]
mod tests;
