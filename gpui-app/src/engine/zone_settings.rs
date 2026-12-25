//! The settings of a zone beyond its net, its gaps and its pads: how it is filled and shown, the layers it is
//! on, its corners and islands, and what a rule area keeps out or places. Written as KiCad writes them.

use super::board_edits::{is_poured, length, positive, without_net, yes};
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use crate::editors::text_style::put;

/// KiCad does not open an older board that has a word of thieving in it.
const THIEVING_SINCE: i64 = 20260513;
const SOLID: &str = "solid";
const HATCH: &str = "hatch";
const THIEVING: &str = "copper thieving";
/// The words here and in the file.
type Words = &'static [(&'static str, &'static str)];
const MODES: Words = &[(SOLID, "polygon"), (HATCH, "hatch"), (THIEVING, "thieving")];
const DISPLAYS: Words = &[("line", "none"), ("hatched edge", "edge"), ("fully hatched", "full")];
const CORNERS: Words = &[("none", "none"), ("chamfer", "chamfer"), ("fillet", "fillet")];
const ISLANDS: Words = &[("always", "0"), ("never", "1"), ("below area limit", "2")];
const PATTERNS: Words = &[("dots", "dots"), ("squares", "squares"), ("hatch", "hatch")];
const SOURCES: Words = &[("sheet name", "sheetname"), ("component class", "component_class"), ("group", "group")];
const KEEPOUTS: Words = &[("Keep out tracks", "tracks"), ("Keep out vias", "vias"), ("Keep out pads", "pads"), ("Keep out zone fills", "copperpour"), ("Keep out footprints", "footprints")];

const IN_ZONE: [&str; 14] = ["net", "net_name", "locked", "layer", "layers", "uuid", "name", "hatch", "priority", "attr", "connect_pads", "min_thickness", "keepout", "placement"];
const IN_FILL: [&str; 16] = [
    "mode", "thermal_gap", "thermal_bridge_width", "smoothing", "radius", "island_removal_mode", "island_area_min", "hatch_thickness", "hatch_gap",
    "hatch_orientation", "hatch_smoothing_level", "hatch_smoothing_value", "hatch_border_algorithm", "hatch_min_hole_area", "thieving", "",
];
const IN_THIEVING: [&str; 6] = ["type", "size", "gap", "width", "stagger", "orientation"];

pub(super) fn choices(key: &str) -> Vec<String> {
    let of = |all: Words| all.iter().map(|w| w.0.to_owned()).collect();
    match key {
        "Fill mode" => of(MODES),
        "Outline display" => of(DISPLAYS),
        "Corner smoothing" => of(CORNERS),
        "Remove islands" => of(ISLANDS),
        "Thieving pattern" => of(PATTERNS),
        "Placement source" => of(SOURCES),
        "Hatch smoothing effort" => ["0", "1", "2", "3"].map(String::from).to_vec(),
        "Placement" | "Thieving stagger" => ["yes", "no"].map(String::from).to_vec(),
        _ if KEEPOUTS.iter().any(|k| k.0 == key) => ["yes", "no"].map(String::from).to_vec(),
        _ => vec![],
    }
}
fn here(all: Words, word: &str) -> String {
    all.iter().find(|w| w.1 == word).unwrap_or(&all[0]).0.to_owned()
}
fn filed(all: Words, value: &str) -> R<&'static str> {
    let v = value.trim();
    all.iter().find(|w| w.0.eq_ignore_ascii_case(v)).map(|w| w.1)
        .ok_or_else(|| format!("{v} is not one of {}", all.iter().map(|w| w.0).collect::<Vec<_>>().join(", ")))
}
fn mode(n: &Sexpr) -> &'static str {
    match n.at(&["fill", "mode"]).map(|m| m.arg(0)).as_deref() {
        Some("hatch") => HATCH,
        Some("thieving") => THIEVING,
        _ => SOLID,
    }
}
/// Copper that only balances the etching belongs to no net.
pub(super) fn has_net(n: &Sexpr) -> bool {
    is_poured(n) && mode(n) != THIEVING
}
fn layers(n: &Sexpr) -> Vec<String> {
    n.get("layers").or(n.get("layer")).map(|l| l.items()[1..].iter().map(Sexpr::text).collect()).unwrap_or_default()
}
fn said(n: &Sexpr, path: &[&str], usual: &str) -> String {
    n.at(path).map_or(usual.to_owned(), |v| v.arg(0))
}
fn least(n: &Sexpr) -> f64 {
    n.get("min_thickness").and_then(|m| m.num(0)).unwrap_or(0.25)
}

/// The row for the layers of a zone, which only for thieving is a single one to choose.
pub(super) fn where_it_is(n: &Sexpr) -> (&'static str, String) {
    (if mode(n) == THIEVING { "Layer" } else { "Layers" }, layers(n).join(", "))
}
pub(super) fn properties(n: &Sexpr) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let mut add = |k: &str, v: String| out.push((k.into(), v));
    let flag = |on: bool| if on { "yes" } else { "no" }.to_owned();
    let mode = mode(n);
    add("Outline display", here(DISPLAYS, &said(n, &["hatch"], "edge")));
    add("Outline hatch pitch", n.get("hatch").map_or("0.5".into(), |h| h.arg(1)));
    if let Some(no) = n.get("keepout") {
        for (key, word) in KEEPOUTS {
            add(key, flag(no.get(word).is_some_and(|k| k.arg(0) == "not_allowed")));
        }
        let place = n.get("placement");
        let on = place.is_some_and(|p| p.flag("enabled"));
        add("Placement", flag(on));
        if let Some(place) = place.filter(|_| on) {
            let source = SOURCES.iter().find_map(|s| Some((s.0, place.get(s.1)?.arg(0)))).unwrap_or((SOURCES[0].0, String::new()));
            add("Placement source", source.0.into());
            add("Placement source name", source.1);
        }
        return out;
    }
    add("Corner smoothing", here(CORNERS, &said(n, &["fill", "smoothing"], "none")));
    if n.at(&["fill", "smoothing"]).is_some_and(|s| s.arg(0) != "none") {
        add("Corner radius", said(n, &["fill", "radius"], "0"));
    }
    if is_poured(n) && mode != THIEVING {
        let islands = said(n, &["fill", "island_removal_mode"], "0");
        add("Remove islands", here(ISLANDS, &islands));
        if islands == "2" {
            add("Minimum island area", said(n, &["fill", "island_area_min"], "10"));
        }
    }
    add("Fill mode", mode.into());
    match mode {
        HATCH => {
            for (key, word, usual) in HATCHES {
                add(key, said(n, &["fill", word], usual));
            }
            for layer in layers(n).iter().filter(|l| l.ends_with(".Cu")) {
                let by = offset(n, layer).and_then(|p| p.at(&["hatch_position", "xy"]));
                add(&format!("{OFFSET}{layer}"), by.map_or(String::new(), |xy| format!("{}, {}", xy.arg(0), xy.arg(1))));
            }
        }
        THIEVING => {
            let t = |word, usual| said(n, &["fill", "thieving", word], usual);
            let pattern = t("type", "dots");
            add("Thieving pattern", here(PATTERNS, &pattern));
            if pattern == "hatch" { add("Thieving line width", t("width", "0.3")) } else { add("Thieving size", t("size", "0.5")) }
            add("Thieving gap", t("gap", "1"));
            add("Thieving stagger", flag(t("stagger", "no") == "yes"));
            add("Thieving orientation", t("orientation", "0"));
        }
        _ => {}
    }
    out
}
const HATCHES: [(&str, &str, &str); 6] = [
    ("Hatch width", "hatch_thickness", "1"),
    ("Hatch gap", "hatch_gap", "1.5"),
    ("Hatch orientation", "hatch_orientation", "0"),
    ("Hatch smoothing effort", "hatch_smoothing_level", "0"),
    ("Hatch smoothing amount", "hatch_smoothing_value", "0.1"),
    ("Hatch minimum hole ratio", "hatch_min_hole_area", "0.15"),
];

/// Before the name of the layer. An empty one leaves it to the board.
const OFFSET: &str = "Hatch offset ";
fn is_offset(n: &Sexpr) -> bool {
    n.key() == "property" && n.get("hatch_position").is_some()
}
fn offset<'a>(n: &'a Sexpr, layer: &str) -> Option<&'a Sexpr> {
    n.items().iter().find(|c| is_offset(c) && c.get("layer").is_some_and(|l| l.arg(0) == layer))
}
fn set_offset(n: &mut Sexpr, layer: &str, value: &str, all: &[String]) -> R<()> {
    if !layer.ends_with(".Cu") || !layers(n).iter().any(|l| l == layer) {
        return Err(format!("The zone is not on the copper layer {layer}"));
    }
    let new = if value.trim().is_empty() { None } else {
        let parts: Vec<&str> = if value.contains([',', ';']) { value.split([',', ';']).collect() } else { value.split_whitespace().collect() };
        let [x, y] = parts[..] else { return Err("Expected two lengths, as in 0.5, 0.25".into()) };
        Some(list("property", [list("layer", [quote(layer)]), list("hatch_position", [list("xy", [num(length(x)?), num(length(y)?)])])]))
    };
    let mut kept: Vec<Sexpr> = n.items().iter().filter(|c| is_offset(c) && c.get("layer").is_none_or(|l| l.arg(0) != layer)).cloned().chain(new).collect();
    kept.sort_by_key(|c| c.get("layer").and_then(|l| all.iter().position(|a| *a == l.arg(0))));
    n.items_mut().retain(|c| !is_offset(c));
    let items = n.items_mut();
    let at = items.iter().position(|c| c.key() == "fill").map(|i| i + 1).or_else(|| items.iter().position(|c| c.key() == "polygon")).unwrap_or(items.len());
    items.splice(at..at, kept);
    Ok(())
}

fn angle(value: &str) -> R<f64> {
    let v: f64 = value.trim().trim_end_matches('°').parse().map_err(|_| format!("{value} is not an angle"))?;
    units(v)?;
    let v = v.rem_euclid(360.);
    Ok(if v > 180. { v - 360. } else { v })
}
fn share(value: &str) -> R<f64> {
    let v: f64 = value.trim().parse().map_err(|_| format!("{value} is not a number"))?;
    if (0. ..=1.).contains(&v) { Ok(v) } else { Err("It must be from 0 to 1".into()) }
}
fn fill(n: &mut Sexpr) -> &mut Sexpr {
    if n.get("fill").is_none() {
        put(n, list("fill", []), &IN_ZONE);
    }
    n.get_mut("fill").expect("it was just put there")
}
fn fill_with(n: &mut Sexpr, key: &str, value: Sexpr) {
    put(fill(n), list(key, [value]), &IN_FILL);
}
fn thieve(n: &mut Sexpr, key: &str, value: Sexpr) -> R<()> {
    let t = fill(n).get_mut("thieving").ok_or("The zone is not one of copper thieving")?;
    put(t, list(key, [value]), &IN_THIEVING);
    Ok(())
}

/// Refuses what KiCad could not open in a board of this version.
pub(super) fn fits(n: &Sexpr, version: i64) -> R<()> {
    let thieving = n.key() == "zone" && (mode(n) == THIEVING || n.at(&["fill", "thieving"]).is_some());
    if thieving && version < THIEVING_SINCE { Err(OLDER.into()) } else { Ok(()) }
}
const OLDER: &str = "This board's file is from before copper thieving. Save it in the newest KiCad first";

/// Puts the zone on these layers. `all` are those of the board, in the order in which KiCad lists them.
pub(super) fn lay(n: &mut Sexpr, mut on: Vec<String>, all: &[String]) -> R<()> {
    let copper = |l: &String| l.ends_with(".Cu");
    let place = |l: &String| all.iter().position(|a| a == l);
    if let Some(l) = on.iter().find(|l| place(l).is_none()) {
        return Err(format!("The board has no layer {l}"));
    }
    if on.is_empty() {
        return Err("A zone is on one layer at least".into());
    }
    if n.get("keepout").is_none() && on.iter().any(copper) && !on.iter().all(copper) {
        return Err("A zone is on copper layers or on others, not on both".into());
    }
    // The back comes last of the copper.
    on.sort_by_key(|l| (!copper(l), l == "B.Cu", place(l)));
    on.dedup();
    if mode(n) == THIEVING {
        if !copper(&on[0]) {
            return Err("Copper thieving needs a copper layer".into());
        }
        on.truncate(1);
    }
    let new = list(if on.len() > 1 { "layers" } else { "layer" }, on.iter().map(|l| quote(l)));
    n.items_mut().retain(|c| c.key() != if new.key() == "layer" { "layers" } else { "layer" });
    put(n, new, &IN_ZONE);
    // What was filled elsewhere, or set for another layer, is gone.
    n.items_mut().retain(|c| {
        let of_layer = c.key() == "filled_polygon" || is_offset(c);
        !of_layer || c.get("layer").is_none_or(|l| on.contains(&l.arg(0)))
    });
    without_net(n);
    Ok(())
}
/// The layers a person names, or that a file says in short.
fn named(value: &str, all: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let known = |w: &str| all.iter().any(|l| l.eq_ignore_ascii_case(w));
    // An old board may have a layer with a space in its name.
    let words = value.split([',', ';']).map(str::trim).flat_map(|w| if known(w) { vec![w] } else { w.split_whitespace().collect() });
    for word in words {
        match word {
            "*.Cu" => out.extend(all.iter().filter(|l| l.ends_with(".Cu")).cloned()),
            "F&B.Cu" => out.extend(["F.Cu", "B.Cu"].map(String::from)),
            _ => out.push(all.iter().find(|l| l.eq_ignore_ascii_case(word)).cloned().unwrap_or(word.into())),
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|l| seen.insert(l.clone()));
    out
}

/// `false` for a setting that is not one of these.
pub(super) fn set(n: &mut Sexpr, key: &str, value: &str, all: &[String], version: i64) -> R<bool> {
    let rule = n.get("keepout").is_some();
    let only = |is: bool, what: &str| if is { Ok(()) } else { Err(format!("{key} is only for {what}")) };
    let had = mode(n);
    match key {
        "Layer" => lay(n, vec![value.trim().into()], all)?,
        "Layers" => lay(n, named(value, all), all)?,
        "Outline display" | "Outline hatch pitch" => {
            let (word, pitch) = n.get("hatch").map_or(("edge".into(), "0.5".into()), |h| (h.arg(0), h.arg(1)));
            let (word, pitch) = if key == "Outline display" { (filed(DISPLAYS, value)?.to_owned(), atom(&pitch)) } else {
                let v = length(value)?;
                if !(0.1..=2.).contains(&v) {
                    return Err("The lines are from 0.1 to 2 mm apart".into());
                }
                (word, num(v))
            };
            put(n, list("hatch", [atom(&word), pitch]), &IN_ZONE);
        }
        "Placement" | "Placement source" | "Placement source name" => {
            only(rule, "rule areas")?;
            let was = n.get("placement").cloned().unwrap_or_else(|| list("placement", [list("enabled", [atom("no")]), list("sheetname", [quote("")])]));
            let source = SOURCES.iter().find_map(|s| Some((s.1, was.get(s.1)?.arg(0)))).unwrap_or(("sheetname", String::new()));
            let mut new = was.clone();
            if key == "Placement" {
                new.set(list("enabled", [atom(if yes(value)? { "yes" } else { "no" })]));
            } else {
                let source = if key == "Placement source" { (filed(SOURCES, value)?, source.1) } else { (source.0, value.to_owned()) };
                new.items_mut().retain(|c| !SOURCES.iter().any(|s| s.1 == c.key()));
                put(&mut new, list(source.0, [quote(&source.1)]), &["enabled", source.0]);
            }
            put(n, new, &IN_ZONE);
        }
        _ if KEEPOUTS.iter().any(|k| k.0 == key) => {
            let word = KEEPOUTS.iter().find(|k| k.0 == key).map_or("", |k| k.1);
            let no = n.get_mut("keepout").ok_or_else(|| format!("{key} is only for rule areas"))?;
            put(no, list(word, [atom(if yes(value)? { "not_allowed" } else { "allowed" })]), &["tracks", "vias", "pads", "copperpour", "footprints"]);
        }
        "Corner smoothing" => {
            only(!rule, "zones that are filled")?;
            let word = filed(CORNERS, value)?;
            fill(n).items_mut().retain(|c| c.key() != "smoothing" && (word != "none" || c.key() != "radius"));
            if word != "none" {
                fill_with(n, "smoothing", atom(word));
            }
        }
        "Corner radius" => {
            let v = length(value)?;
            if v < 0. {
                return Err("It must not be less than zero".into());
            }
            only(n.at(&["fill", "smoothing"]).is_some(), "zones with smoothed corners")?;
            fill_with(n, "radius", num(v));
        }
        "Remove islands" => {
            only(is_poured(n) && had != THIEVING, "zones of a net")?;
            let word = filed(ISLANDS, value)?;
            fill_with(n, "island_removal_mode", atom(word));
            if word != "2" {
                fill(n).items_mut().retain(|c| c.key() != "island_area_min");
            } else if n.at(&["fill", "island_area_min"]).is_none() {
                fill_with(n, "island_area_min", num(10.));
            }
        }
        "Minimum island area" => {
            let v: f64 = value.trim().trim_end_matches("mm²").trim().parse().map_err(|_| format!("{value} is not an area in mm²"))?;
            units(v)?;
            only(v >= 0. && n.at(&["fill", "island_removal_mode"]).is_some_and(|m| m.arg(0) == "2"), "islands below an area limit")?;
            fill_with(n, "island_area_min", num(v));
        }
        "Fill mode" => {
            only(!rule, "zones that are filled")?;
            let word = filed(MODES, value)?;
            let new = MODES.iter().find(|m| m.1 == word).map_or(SOLID, |m| m.0);
            if new == had {
                return Ok(true);
            }
            if new == THIEVING {
                only(is_poured(n), "copper layers")?;
                if version < THIEVING_SINCE {
                    return Err(OLDER.into());
                }
            }
            let min = least(n);
            fill(n).items_mut().retain(|c| c.key() != "mode" && c.key() != "thieving" && !c.key().starts_with("hatch_"));
            if let Some(pads) = n.get_mut("connect_pads").filter(|_| had == THIEVING) {
                // Pads were left alone only because it had no net.
                pads.items_mut().retain(|c| !matches!(c, Sexpr::Atom(_)));
                pads.items_mut().insert(0, atom("connect_pads"));
            }
            match new {
                HATCH => {
                    fill_with(n, "mode", atom("hatch"));
                    fill_with(n, "hatch_thickness", num((min * 4.).max(1.)));
                    fill_with(n, "hatch_gap", num((min * 6.).max(1.5)));
                    fill_with(n, "hatch_orientation", num(0.));
                    fill_with(n, "hatch_border_algorithm", atom("hatch_thickness"));
                    fill_with(n, "hatch_min_hole_area", num(0.15));
                }
                THIEVING => {
                    fill_with(n, "mode", atom("thieving"));
                    let of = [("type", atom("dots")), ("size", num(0.5)), ("gap", num(1.)), ("width", num(min.max(0.3))), ("stagger", atom("no")), ("orientation", num(0.))];
                    put(fill(n), list("thieving", of.map(|(k, v)| list(k, [v]))), &IN_FILL);
                    n.items_mut().retain(|c| !matches!(c.key(), "net" | "net_name"));
                    if let Some(pads) = n.get_mut("connect_pads") {
                        pads.items_mut().retain(|c| !matches!(c, Sexpr::Atom(_)));
                        pads.items_mut().splice(..0, [atom("connect_pads"), atom("no")]);
                    }
                    lay(n, named(&layers(n).join(","), all), all)?;
                }
                _ => {}
            }
        }
        "Thieving pattern" => thieve(n, "type", atom(filed(PATTERNS, value)?))?,
        "Thieving size" => thieve(n, "size", num(positive(value)?))?,
        "Thieving gap" => thieve(n, "gap", num(positive(value)?))?,
        "Thieving line width" => thieve(n, "width", num(positive(value)?))?,
        "Thieving stagger" => thieve(n, "stagger", atom(if yes(value)? { "yes" } else { "no" }))?,
        "Thieving orientation" => thieve(n, "orientation", num(angle(value)?))?,
        _ if key.starts_with(OFFSET) => {
            only(had == HATCH, "zones with a hatch pattern")?;
            set_offset(n, &key[OFFSET.len()..], value, all)?;
        }
        _ => {
            let Some((_, word, _)) = HATCHES.iter().find(|h| h.0 == key) else { return Ok(false) };
            only(had == HATCH, "zones with a hatch pattern")?;
            let v = match *word {
                "hatch_thickness" | "hatch_gap" => {
                    let v = length(value)?;
                    if v < least(n) {
                        return Err("It must not be less than the zone's minimum width".into());
                    }
                    v
                }
                "hatch_orientation" => angle(value)?,
                "hatch_smoothing_level" => {
                    let v: u8 = value.trim().parse().ok().filter(|v| *v < 4).ok_or("The effort is from 0 to 3")?;
                    if v == 0 {
                        fill(n).items_mut().retain(|c| !c.key().starts_with("hatch_smoothing"));
                        return Ok(true);
                    }
                    if n.at(&["fill", "hatch_smoothing_value"]).is_none() {
                        fill_with(n, "hatch_smoothing_value", num(0.1));
                    }
                    v.into()
                }
                "hatch_smoothing_value" => {
                    only(n.at(&["fill", "hatch_smoothing_level"]).is_some(), "a smoothing effort above 0")?;
                    share(value)?
                }
                _ => share(value)?,
            };
            fill_with(n, word, num(v));
        }
    }
    Ok(true)
}

#[cfg(test)]
#[path = "zone_settings_tests.rs"]
mod tests;
