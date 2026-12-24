//! What stands on a board as a whole made of text: text boxes, tables, barcodes and targets. Their
//! properties, and how they are seen from the other side.

use super::board_edits::{flip_text, length, positive, yes};
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};

const SORTS: [(&str, &str); 5] = [("qr", "QR code"), ("microqr", "Micro QR code"), ("datamatrix", "Data Matrix"), ("code39", "Code 39"), ("code128", "Code 128")];
const LEVELS: [(&str, &str); 4] = [("L", "L (low)"), ("M", "M (medium)"), ("Q", "Q (quartile)"), ("H", "H (high)")];
const MARGINS: [&str; 4] = ["Margin left", "Margin top", "Margin right", "Margin bottom"];

/// What a property of these can be, where that is a list.
pub(crate) fn choices(key: &str) -> Vec<String> {
    let of = |all: &[(&str, &str)]| all.iter().map(|c| c.1.to_owned()).collect();
    match key {
        "Barcode type" => of(&SORTS),
        "Error correction" => of(&LEVELS),
        "Show text" | "Knockout" | "Border" | "Outer border" | "Header line" | "Row lines" | "Column lines" => vec!["yes".into(), "no".into()],
        "Target shape" => vec!["plus".into(), "x".into()],
        _ => vec![],
    }
}
/// What to call such an item. The engine only says text or graphic.
pub(super) fn name(n: &Sexpr) -> Option<&'static str> {
    Some(match n.key() {
        "gr_text_box" => "text box",
        "table" => "table",
        "barcode" => "barcode",
        "target" => "target",
        _ => return None,
    })
}
fn square(sort: &str) -> bool {
    matches!(sort, "qr" | "microqr" | "datamatrix")
}
/// `A1`, by column and row, as KiCad calls a table's cells.
fn address(i: usize, across: usize) -> String {
    let (mut col, row) = (i % across, i / across);
    let mut letters = String::new();
    loop {
        letters.insert(0, char::from(b'A' + (col % 26) as u8));
        if col < 26 {
            return format!("{letters}{}", row + 1);
        }
        col = col / 26 - 1;
    }
}
fn across(table: &Sexpr) -> usize {
    table.get("column_count").and_then(|c| c.num(0)).map_or(1, |c| (c as usize).max(1))
}
fn cells(table: &Sexpr) -> Vec<&Sexpr> {
    table.get("cells").map(|c| c.all("table_cell").collect()).unwrap_or_default()
}
fn cells_mut(table: &mut Sexpr) -> Vec<&mut Sexpr> {
    table.get_mut("cells").map(|c| c.items_mut().iter_mut().filter(|c| c.key() == "table_cell").collect()).unwrap_or_default()
}
/// A cell that another one covers.
fn covered(cell: &Sexpr) -> bool {
    cell.get("span").is_some_and(|s| s.num(0) == Some(0.) || s.num(1) == Some(0.))
}

/// The properties of such an item, but for those that every item has.
pub(super) fn properties(n: &Sexpr) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let mut add = |k: &str, v: String| out.push((k.into(), v));
    let of = |n: &Sexpr, k: &str| n.get(k).map(|c| c.arg(0)).unwrap_or_default();
    let flag = |b: bool| if b { "yes" } else { "no" }.to_owned();
    match n.key() {
        "gr_text_box" => {
            add("Text", n.arg(0));
            add("Text height", n.at(&["effects", "font", "size"]).map(|h| h.arg(0)).unwrap_or_default());
            add("Angle", num(n.get("angle").and_then(|a| a.num(0)).unwrap_or(0.)).text());
            add("Border", flag(n.get("border").is_none() || n.flag("border")));
            add("Width", n.at(&["stroke", "width"]).map(|w| w.arg(0)).unwrap_or_default());
            if let Some(m) = n.get("margins") {
                MARGINS.iter().enumerate().for_each(|(i, k)| add(k, m.arg(i)));
            }
            add("Knockout", flag(n.flag("knockout")));
        }
        "table" => {
            for (key, group, part) in LINES {
                add(key, flag(n.get(group).is_some_and(|g| g.flag(part))));
            }
            for (key, group) in WIDTHS {
                add(key, n.at(&[group, "stroke", "width"]).map(|w| w.arg(0)).unwrap_or_default());
            }
            let across = across(n);
            for (i, cell) in cells(n).into_iter().enumerate().filter(|c| !covered(c.1)) {
                add(&address(i, across), cell.arg(0));
            }
        }
        "barcode" => {
            let sort = of(n, "type");
            add("Angle", num(n.get("at").and_then(|a| a.num(2)).unwrap_or(0.)).text());
            add("Text", of(n, "text"));
            add("Show text", flag(!n.flag("hide")));
            add("Text height", of(n, "text_height"));
            add("Width", n.get("size").map(|s| s.arg(0)).unwrap_or_default());
            add("Height", n.get("size").map(|s| s.arg(1)).unwrap_or_default());
            add("Barcode type", SORTS.iter().find(|s| s.0 == sort).map_or(sort.clone(), |s| s.1.into()));
            if matches!(&*sort, "qr" | "microqr") {
                let level = of(n, "ecc_level");
                add("Error correction", LEVELS.iter().find(|l| l.0 == level).map_or(level.clone(), |l| l.1.into()));
            }
            add("Knockout", flag(n.flag("knockout")));
            if n.flag("knockout") {
                add("Margin X", n.get("margins").map_or("0".into(), |m| m.arg(0)));
                add("Margin Y", n.get("margins").map_or("0".into(), |m| m.arg(1)));
            }
        }
        "target" => {
            add("Target shape", if n.arg(0) == "x" { "x" } else { "plus" }.into());
            add("Size", of(n, "size"));
            add("Width", of(n, "width"));
        }
        _ => {}
    }
    out
}
const LINES: [(&str, &str, &str); 4] =
    [("Outer border", "border", "external"), ("Header line", "border", "header"), ("Row lines", "separators", "rows"), ("Column lines", "separators", "cols")];
const WIDTHS: [(&str, &str); 2] = [("Border width", "border"), ("Separator width", "separators")];

/// Puts a setting where KiCad writes it: after the last of `after` that is there.
fn put(n: &mut Sexpr, new: Sexpr, after: &[&str]) {
    if let Some(old) = n.get_mut(&new.key().to_owned()) {
        *old = new;
        return;
    }
    let at = n.items().iter().rposition(|c| after.contains(&c.key())).map_or(n.items().len(), |i| i + 1);
    n.items_mut().insert(at, new);
}
fn pick<'a>(all: &'a [(&str, &str)], value: &str) -> R<&'a str> {
    let v = value.trim();
    let same = |s: &str| s.eq_ignore_ascii_case(v);
    all.iter().find(|c| same(c.0) || same(c.1)).map(|c| c.0)
        .ok_or_else(|| format!("{v} is not one of {}", all.iter().map(|c| c.1).collect::<Vec<_>>().join(", ")))
}
fn degrees(value: &str) -> R<f64> {
    let v: f64 = value.trim().trim_end_matches('°').parse().map_err(|_| format!("{value} is not an angle"))?;
    units(v)?;
    Ok(v.rem_euclid(360.))
}

/// Sets a property of one of these. False when it is one that every item has.
pub(super) fn set(n: &mut Sexpr, key: &str, value: &str) -> R<bool> {
    let bit = |b: bool| atom(if b { "yes" } else { "no" });
    let kind = n.key().to_owned();
    match (&*kind, key) {
        ("gr_text_box", "Angle") => {
            put(n, list("angle", [num(degrees(value)?)]), &["start", "end", "pts", "margins"]);
            n.items_mut().retain(|c| c.key() != "render_cache");
        }
        ("gr_text_box", "Border") => put(n, list("border", [bit(yes(value)?)]), &["uuid", "tstamp", "effects"]),
        ("gr_text_box", "Knockout") => put(n, list("knockout", [bit(yes(value)?)]), &["effects", "border", "stroke"]),
        ("gr_text_box", _) if MARGINS.contains(&key) => {
            let at = MARGINS.iter().position(|m| *m == key).expect("one of them");
            let m = n.get_mut("margins").filter(|m| m.items().len() == 5).ok_or("This text box has no margins of its own")?;
            m.items_mut()[at + 1] = num(length(value)?.max(0.));
            n.items_mut().retain(|c| c.key() != "render_cache");
        }
        ("table", "Layer") => {
            // The board knows the layer: it is checked before.
            for cell in cells_mut(n) {
                cell.set(list("layer", [quote(value)]));
            }
            return Ok(false);
        }
        ("table", _) if LINES.iter().any(|l| l.0 == key) => {
            let (_, group, part) = LINES.iter().find(|l| l.0 == key).expect("one of them");
            let on = yes(value)?;
            n.get_mut(group).ok_or("This table has no such lines")?.set(list(part, [bit(on)]));
        }
        ("table", _) if WIDTHS.iter().any(|l| l.0 == key) => {
            let (_, group) = WIDTHS.iter().find(|l| l.0 == key).expect("one of them");
            let v = positive(value)?;
            n.get_mut(group).and_then(|g| g.get_mut("stroke")).ok_or("This table has no such lines")?.set(list("width", [num(v)]));
        }
        ("table", _) => {
            let across = across(n);
            let Some(cell) = cells_mut(n).into_iter().enumerate().find(|(i, _)| address(*i, across) == key) else { return Ok(false) };
            cell.1.items_mut()[1] = quote(value);
            cell.1.items_mut().retain(|c| c.key() != "render_cache");
        }
        ("barcode", "Angle") => {
            let at = n.get_mut("at").filter(|a| a.items().len() > 2).ok_or("This barcode has no place")?;
            at.items_mut().truncate(3);
            at.items_mut().push(num(degrees(value)?));
        }
        ("barcode", "Text") if value.is_empty() => return Err("A barcode needs a text".into()),
        ("barcode", "Text") => n.set(list("text", [quote(value)])),
        ("barcode", "Text height") => n.set(list("text_height", [num(positive(value)?)])),
        ("barcode", "Show text") => put(n, list("hide", [bit(!yes(value)?)]), &["type", "ecc_level", "locked"]),
        ("barcode", "Knockout") => put(n, list("knockout", [bit(yes(value)?)]), &["type", "ecc_level", "locked", "hide"]),
        ("barcode", "Width" | "Height") => {
            let v = positive(value)?;
            let sort = n.get("type").map(|t| t.arg(0)).unwrap_or_default();
            let size = n.get_mut("size").filter(|s| s.items().len() == 3).ok_or("This barcode has no size")?;
            // Both stay the same for those that are square.
            for i in 1..3 {
                if square(&sort) || (i == 1) == (key == "Width") {
                    size.items_mut()[i] = num(v);
                }
            }
        }
        ("barcode", "Barcode type") => {
            let sort = pick(&SORTS, value)?;
            n.set(list("type", [atom(sort)]));
            match sort {
                "qr" | "microqr" => {
                    let level = n.get("ecc_level").map_or("L".into(), |l| l.arg(0));
                    // Micro QR codes know no highest level.
                    let level = if sort == "microqr" && level == "H" { "Q".into() } else { level };
                    put(n, list("ecc_level", [atom(&level)]), &["type"]);
                }
                _ => n.items_mut().retain(|c| c.key() != "ecc_level"),
            }
        }
        ("barcode", "Error correction") => {
            let level = pick(&LEVELS, value)?;
            match (n.get("type").map(|t| t.arg(0)).unwrap_or_default().as_str(), level) {
                ("microqr", "H") => return Err("A Micro QR code goes up to Q (quartile)".into()),
                ("qr" | "microqr", _) => put(n, list("ecc_level", [atom(level)]), &["type"]),
                _ => return Err("Only QR codes have a level of error correction".into()),
            }
        }
        ("barcode", "Margin X" | "Margin Y") => {
            let v = length(value)?.max(1.);
            let was = n.get("margins").and_then(|m| Some([m.num(0)?, m.num(1)?])).unwrap_or_default();
            let new = if key == "Margin X" { [v, was[1]] } else { [was[0], v] };
            put(n, list("margins", new.map(num)), &["knockout", "hide", "type"]);
        }
        ("target", "Target shape") => {
            let shape = pick(&[("plus", "plus"), ("x", "x")], value)?.to_owned();
            *n.items_mut().get_mut(1).filter(|c| c.items().is_empty()).ok_or("This target has no shape")? = atom(&shape);
        }
        ("target", "Size") => n.set(list("size", [num(positive(value)?)])),
        ("target", "Width") => n.set(list("width", [num(positive(value)?)])),
        _ => return Ok(false),
    }
    Ok(true)
}

/// FOOTPRINT::Flip reflects local Y before turning the parent. PCB_TABLE::Flip
/// reverses every row in this frame, including cells covered by a span.
pub(super) fn flip_footprint_table(table: &mut Sexpr) {
    let columns = across(table);
    if let Some(widths) = table.get_mut("column_widths") {
        widths.items_mut()[1..].reverse();
    }
    for cell in cells_mut(table) {
        let angle = cell.get("angle").and_then(|a| a.num(0)).unwrap_or(0.);
        let reflected = (180. - angle).rem_euclid(360.);
        cell.items_mut().retain(|n| !matches!(n.key(), "render_cache" | "angle"));
        if reflected != 0. {
            let pos = cell.items().iter().position(|n| n.key() == "layer").unwrap_or(cell.items().len());
            cell.items_mut().insert(pos, list("angle", [num(reflected)]));
        }
        flip_text(cell);
    }
    if let Some(cells) = table.get_mut("cells") {
        for row in cells.items_mut()[1..].chunks_exact_mut(columns) {
            row.reverse();
        }
    }
}

/// The rest of a flip from left to right, after the points and the layers.
pub(super) fn flip(n: &mut Sexpr) {
    let mirrored = |a: f64| num((-a).rem_euclid(360.));
    let boxed = |n: &mut Sexpr| {
        // Only the middle of a box is mirrored, so its corners change places.
        if let (Some(a), Some(b)) = (n.xy("start"), n.xy("end")) {
            n.set(list("start", [a[0].min(b[0]), a[1].min(b[1])].map(num)));
            n.set(list("end", [a[0].max(b[0]), a[1].max(b[1])].map(num)));
        }
        if let Some(a) = n.get_mut("angle") {
            a.items_mut()[1] = mirrored(a.num(0).unwrap_or(0.));
        }
        flip_text(n);
        n.items_mut().retain(|c| c.key() != "render_cache");
    };
    match n.key() {
        "gr_text_box" => boxed(n),
        "barcode" => {
            if let Some(a) = n.get_mut("at").filter(|a| a.items().len() > 3) {
                a.items_mut()[3] = mirrored(a.num(2).unwrap_or(0.));
            }
        }
        "table" => {
            let across = across(n);
            if let Some(w) = n.get_mut("column_widths") {
                w.items_mut()[1..].reverse();
            }
            let Some(all) = n.get_mut("cells") else { return };
            all.items_mut().iter_mut().filter(|c| c.key() == "table_cell").for_each(boxed);
            // The first column stays the one that is read first. A cell keeps those it covers behind it.
            for row in all.items_mut()[1..].chunks_mut(across) {
                let mut parts: Vec<Vec<Sexpr>> = vec![];
                let mut rest = row.iter().cloned();
                while let Some(cell) = rest.next() {
                    let reach = cell.get("span").and_then(|s| s.num(0)).map_or(1, |s| (s as usize).max(1));
                    let mut part = vec![cell];
                    part.extend(rest.by_ref().take(reach - 1));
                    parts.push(part);
                }
                for (to, cell) in row.iter_mut().zip(parts.into_iter().rev().flatten()) {
                    *to = cell;
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "plates_tests.rs"]
mod tests;
