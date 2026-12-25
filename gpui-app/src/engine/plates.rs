//! What stands on a board as a whole made of text: text boxes, tables, barcodes and targets. Their
//! properties, and how they are seen from the other side.

use super::board_edits::{flip_text, fresh, length, positive, yes};
use super::*;
use crate::editors::tools::Plate;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};

#[path = "board_words.rs"]
pub(super) mod words;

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
        _ => {
            let zone = zone_settings::choices(key);
            if zone.is_empty() { words::choices(key) } else { zone }
        }
    }
}
/// What to call such an item. The engine only says text or graphic.
pub(super) fn name(n: &Sexpr) -> Option<&'static str> {
    Some(match n.key() {
        "gr_text_box" => "text box",
        "table" => "table",
        "barcode" => "barcode",
        "target" => "target",
        "point" => "point",
        "drill_map" => "drill map",
        "drill_chart" => "drill chart",
        "stackup_table" => "stackup table",
        _ => return None,
    })
}
fn square(sort: &str) -> bool {
    matches!(sort, "qr" | "microqr" | "datamatrix")
}
/// `A1`, by column and row, as KiCad calls a table's cells.
fn address(i: usize, across: usize) -> String {
    format!("{}{}", column(i % across), i / across + 1)
}

fn column(mut col: usize) -> String {
    let mut letters = String::new();
    loop {
        letters.insert(0, char::from(b'A' + (col % 26) as u8));
        if col < 26 {
            return letters;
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
            add("Angle", num(n.get("angle").and_then(|a| a.num(0)).unwrap_or(0.)).text());
            add("Border", flag(n.get("border").is_none() || n.flag("border")));
            add("Width", n.at(&["stroke", "width"]).map(|w| w.arg(0)).unwrap_or_default());
            if let Some(m) = n.get("margins") {
                MARGINS.iter().enumerate().for_each(|(i, k)| add(k, m.arg(i)));
            }
            add("Knockout", flag(n.flag("knockout")));
        }
        "table" => {
            add("Merge range", String::new());
            if cells(n).into_iter().any(covered) {
                add("Split cell", String::new());
            }
            for (key, group, part) in LINES {
                add(key, flag(n.get(group).is_some_and(|g| g.flag(part))));
            }
            for (key, group) in WIDTHS {
                add(key, n.at(&[group, "stroke", "width"]).map(|w| w.arg(0)).unwrap_or_default());
            }
            for (axis, field) in SIZES.iter().enumerate() {
                if let Some(values) = n.get(field) {
                    for i in 0..values.items().len() - 1 {
                        add(&size_label(axis, i), values.arg(i));
                    }
                }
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
        "point" => add("Size", of(n, "size")),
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

const SIZES: [&str; 2] = ["column_widths", "row_heights"];

fn size_label(axis: usize, i: usize) -> String {
    if axis == 0 { format!("Width {}", column(i)) } else { format!("Height {}", i + 1) }
}

/// KiCad anchors a board table at the first cell's centre and a sheet table
/// at the first corner. A span changes the cell size, not the next grid line.
fn resize(table: &mut Sexpr, axis: usize, key: &str, value: &str) -> R<bool> {
    let sizes = table.get(SIZES[axis]).ok_or("Missing table sizes")?;
    let Some(index) = (0..sizes.items().len() - 1).find(|&i| size_label(axis, i) == key) else {
        return Ok(false);
    };
    let length = units(positive(value)?)?;
    if length == 0 {
        return Err("Table size rounds to zero".into());
    }
    layout_table(table, Some((axis, index, length)))?;
    Ok(true)
}

/// Place the cells of a board table by its sizes, from its first corner on.
pub(super) fn layout(table: &mut Sexpr) -> R<()> {
    layout_table(table, None)
}

fn first_cell_span(cell: &Sexpr, widths: &[f64], heights: &[f64]) -> Option<[f64; 2]> {
    let sc = cell.get("span").and_then(|s| s.num(0)).unwrap_or(1.).max(1.) as usize;
    let sr = cell.get("span").and_then(|s| s.num(1)).unwrap_or(1.).max(1.) as usize;
    if sc > widths.len() || sr > heights.len() {
        return None;
    }
    Some([widths[..sc].iter().sum(), heights[..sr].iter().sum()])
}

pub(super) fn table_box(table: &Sexpr) -> Option<crate::editors::corners::TableBox> {
    if table.key() != "table" {
        return None;
    }
    let read_sizes = |key: &str| -> Option<Vec<f64>> {
        let s = table.get(key)?;
        let vals: Option<Vec<f64>> = (0..s.items().len().saturating_sub(1)).map(|i| s.num(i)).collect();
        vals.filter(|v| !v.is_empty() && v.iter().all(|&x| x > 0.))
    };
    let widths = read_sizes("column_widths")?;
    let heights = read_sizes("row_heights")?;
    let all = cells(table);
    if all.is_empty() || widths.len().checked_mul(heights.len()) != Some(all.len()) {
        return None;
    }
    let (origin, angle) = if let Some(at) = all[0].xy("at") {
        (at, all[0].get("at").and_then(|a| a.num(2)).unwrap_or(0.))
    } else {
        let a = all[0].xy("start")?;
        let b = all[0].xy("end")?;
        let angle = all[0].get("angle").and_then(|v| v.num(0)).unwrap_or(0.);
        let (sin, cos) = angle.to_radians().sin_cos();
        let center = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
        let [w0, h0] = first_cell_span(all[0], &widths, &heights)?;
        let (hw, hh) = (w0 / 2., h0 / 2.);
        ([center[0] - cos * hw - sin * hh, center[1] - cos * hh + sin * hw], angle)
    };
    Some(crate::editors::corners::TableBox { origin, angle, widths, heights })
}

pub(super) fn write_table_box(table: &mut Sexpr, box_: &crate::editors::corners::TableBox) -> R<()> {
    table.set(list("column_widths", box_.widths.iter().map(|&v| num(v))));
    table.set(list("row_heights", box_.heights.iter().map(|&v| num(v))));
    // Pin visual top-left `box_.origin` for rotated and/or spanned board tables before layout.
    if let Some(first) = cells_mut(table).into_iter().next()
        && first.get("at").is_none()
        && let Some([w0, h0]) = first_cell_span(first, &box_.widths, &box_.heights)
    {
        let (sin, cos) = box_.angle.to_radians().sin_cos();
        let (hw, hh) = (w0 / 2., h0 / 2.);
        let center = [
            box_.origin[0] + cos * hw + sin * hh,
            box_.origin[1] + cos * hh - sin * hw,
        ];
        first.set(list("start", [num(center[0] - hw), num(center[1] - hh)]));
        first.set(list("end", [num(center[0] + hw), num(center[1] + hh)]));
    }
    layout_table(table, None)
}
fn layout_table(table: &mut Sexpr, resize: Option<(usize, usize, i64)>) -> R<()> {
    let mut grid = [vec![0.], vec![0.]];
    for (dim, line) in grid.iter_mut().enumerate() {
        let values = table.get(SIZES[dim]).ok_or("Missing table sizes")?;
        for i in 0..values.items().len() - 1 {
            let v = if let Some((_, _, length)) = resize.filter(|&(d, j, _)| (dim, i) == (d, j)) {
                mm(length)
            } else {
                values.num(i).ok_or("Invalid table size")?
            };
            if v <= 0. {
                return Err("Invalid table size".into());
            }
            line.push(line[i] + v);
        }
    }
    let cols = across(table);
    let all = cells(table);
    if all.is_empty() || grid[0].len() - 1 != cols || all.len() != cols.saturating_mul(grid[1].len() - 1) {
        return Err("Table dimensions do not match its cells".into());
    }
    let sheet = all[0].get("at").is_some();
    let (mut anchor, angle) = if sheet {
        (all[0].xy("at").ok_or("Missing cell position")?, all[0].get("at").and_then(|a| a.num(2)).unwrap_or(0.))
    } else {
        let a = all[0].xy("start").ok_or("Expected rectangular table cells")?;
        let b = all[0].xy("end").ok_or("Missing cell corner")?;
        ([(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.], all[0].get("angle").and_then(|a| a.num(0)).unwrap_or(0.))
    };
    let mut offset = [0.; 2];
    let mut layout = Vec::with_capacity(all.len());
    for (i, cell) in all.into_iter().enumerate() {
        let mut pos = [0.; 2];
        let mut size = [0.; 2];
        for (d, j) in [i % cols, i / cols].into_iter().enumerate() {
            let span = cell.get("span").and_then(|s| s.num(d)).unwrap_or(1.).max(1.) as usize;
            let far = grid[d].get(j.saturating_add(span)).ok_or("Cell extends beyond the table")?;
            size[d] = far - grid[d][j];
            if i == 0 && !sheet {
                offset[d] = size[d] / 2.;
            }
            pos[d] = grid[d][j] - offset[d] + if sheet { 0. } else { size[d] / 2. };
        }
        if !sheet && i == 0 && resize.is_none() {
            let start = cell.xy("start").ok_or("Missing corner")?;
            anchor = [start[0] + offset[0], start[1] + offset[1]];
        }
        let cell_angle = cell.get("at").and_then(|a| a.num(2)).unwrap_or(angle);
        let (sin, cos) = cell_angle.to_radians().sin_cos();
        let [x, y] = pos;
        let center = [anchor[0] + cos * x + sin * y, anchor[1] + cos * y - sin * x];
        let pair = if sheet {
            let at = cell.get("at").ok_or("Missing cell position")?;
            let rotated = [size[0] * cos + size[1] * sin, size[1] * cos - size[0] * sin];
            [list("at", [num(center[0]), num(center[1]), num(at.num(2).unwrap_or(0.))]), list("size", rotated.map(num))]
        } else {
            if cell.get("start").is_none() || cell.get("end").is_none() {
                return Err("Expected rectangular table cells".into());
            }
            let corner = |k, sign: f64| list(k, [0, 1].map(|d| num(center[d] + sign * size[d] / 2.)));
            [corner("start", -1.), corner("end", 1.)]
        };
        for item in &pair {
            for i in 0..2 {
                units(item.num(i).ok_or("Invalid cell coordinate")?)?;
            }
        }
        layout.push(pair);
    }
    if let Some((axis, index, length)) = resize {
        table.get_mut(SIZES[axis]).unwrap().items_mut()[index + 1] = num(mm(length));
    }
    for (cell, pair) in cells_mut(table).into_iter().zip(layout) {
        if pair.iter().all(|part| cell.get(part.key()) == Some(part)) {
            continue;
        }
        for part in pair {
            cell.set(part);
        }
        cell.items_mut().retain(|n| n.key() != "render_cache");
    }
    Ok(())
}

/// Preserve the cells (and their UUIDs) under the span. Like KiCad, collect
/// the nonempty texts in reading order and leave them in the first cell on split.
fn merge_range(table: &mut Sexpr, input: &str, split: bool) -> R<()> {
    let cols = across(table);
    let all = cells(table);
    if all.is_empty() || all.len() % cols != 0 {
        return Err("The table has incomplete rows".into());
    }
    let locate = |s: &str| {
        (0..all.len())
            .find(|&i| address(i, cols).eq_ignore_ascii_case(s.trim()))
            .map(|i| (i % cols, i / cols))
            .ok_or_else(|| format!("No cell named {s}"))
    };
    let (x, y, right, bottom) = if split {
        let (x, y) = locate(input)?;
        let first = all[y * cols + x];
        let w = first.get("span").and_then(|s| s.num(0)).unwrap_or(1.) as usize;
        let h = first.get("span").and_then(|s| s.num(1)).unwrap_or(1.) as usize;
        if w == 0 || h == 0 || (w == 1 && h == 1) {
            return Err("Enter the top-left cell of a merged range".into());
        }
        if w > cols - x || h > all.len() / cols - y {
            return Err("The span exceeds the table".into());
        }
        (x, y, x + w, y + h)
    } else {
        let (a, b) = input.split_once(':').ok_or("Enter a range such as A1:B2")?;
        let (x, y) = locate(a)?;
        let (u, v) = locate(b)?;
        if (x, y) == (u, v) {
            return Err("Select at least two cells".into());
        }
        (x.min(u), y.min(v), x.max(u) + 1, y.max(v) + 1)
    };
    let indices = || (y..bottom).flat_map(|r| (x..right).map(move |c| r * cols + c));
    let first = y * cols + x;
    let mut lines = Vec::new();
    for i in indices() {
        let cell = all[i];
        if split {
            if i != first && !covered(cell) {
                return Err("Inconsistent merged range".into());
            }
        } else {
            if cell.get("span").is_some_and(|s| s.num(0) != Some(1.) || s.num(1) != Some(1.)) {
                return Err("Split existing merged cells first".into());
            }
            let text = cell.arg(0);
            if !text.is_empty() {
                lines.push(text);
            }
        }
    }
    let mut next = table.clone();
    let mut cells = cells_mut(&mut next);
    for i in indices() {
        let cell = &mut cells[i];
        let span = if split {
            [1, 1]
        } else if i == first {
            [right - x, bottom - y]
        } else {
            [0, 0]
        };
        cell.set(list("span", span.map(|n| num(n as f64))));
        if !split {
            let text = cell.items_mut().get_mut(1).filter(|s| matches!(s, Sexpr::Atom(_))).ok_or("Missing cell text")?;
            *text = if i == first { quote(&lines.join("\n")) } else { quote("") };
        }
        cell.items_mut().retain(|n| n.key() != "render_cache");
    }
    layout_table(&mut next, None)?;
    *table = next;
    Ok(())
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
        ("table", "Merge range" | "Split cell") => merge_range(n, value, key == "Split cell")?,
        ("table", _) if key.starts_with("Width ") => return resize(n, 0, key, value),
        ("table", _) if key.starts_with("Height ") => return resize(n, 1, key, value),
        ("table", _) => {
            let across = across(n);
            let Some(cell) = cells_mut(n).into_iter().enumerate().find(|(i, _)| address(*i, across) == key) else { return Ok(false) };
            if covered(cell.1) { return Err("Split the merged cell before editing this address".into()); }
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
        ("target" | "point", "Size") => n.set(list("size", [num(positive(value)?)])),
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

/// A new text box, table or barcode, as KiCad writes them. `ends` are its corners, the last one
/// counting from the first; a table is cut into `cells`, columns by rows.
#[allow(clippy::too_many_arguments)]
pub(super) fn make(layer: &str, what: Plate, ends: [XY; 2], text: &str, height: f64, pen: f64, width: f64, cells: [usize; 2]) -> R<Sexpr> {
    let [a, b] = ends;
    for v in [a, b].concat() {
        units(v)?;
    }
    if !(height > 0. && height.is_finite() && pen > 0. && pen.is_finite() && width >= 0. && width.is_finite()) {
        return Err("Invalid text or line size".into());
    }
    if what == Plate::Point {
        let size = list("size", [num(crate::editors::tools::POINT)]);
        return Ok(list("point", [list("at", a.map(num)), size, list("layer", [quote(layer)]), fresh()]));
    }
    let size = [(b[0] - a[0]).abs(), (b[1] - a[1]).abs()];
    if size.iter().any(|s| *s < 1e-6) {
        return Err("It has no size".into());
    }
    let a = [a[0].min(b[0]), a[1].min(b[1])];
    let back = layer.starts_with("B.");
    let pair = |key: &str, p: XY| list(key, p.map(num));
    let line = || list("stroke", [list("width", [num(width)]), list("type", [atom("solid")])]);
    // `GetLegacyTextMargin` for a text and a line of KiCad's own size.
    let margins = || list("margins", [1.0025; 4].map(num));
    let just = |sides: &[&str]| list("justify", sides.iter().copied().chain(back.then_some("mirror")).map(atom));
    Ok(match what {
        Plate::Barcode if text.is_empty() => return Err("A barcode needs a text".into()),
        Plate::TextBox if text.is_empty() => return Err("The text is empty".into()),
        Plate::Point => return Err("A point has no size here".into()),
        Plate::Barcode => list(
            "barcode",
            [
                list("at", [num(a[0] + size[0] / 2.), num(a[1] + size[1] / 2.), num(0.)]),
                list("layer", [quote(layer)]),
                pair("size", size),
                list("text", [quote(text)]),
                list("text_height", [num(height)]),
                list("type", [atom("qr")]),
                list("ecc_level", [atom("L")]),
                list("hide", [atom("no")]),
                list("knockout", [atom("no")]),
                fresh(),
            ],
        ),
        Plate::TextBox => list(
            "gr_text_box",
            [
                quote(text),
                pair("start", a),
                pair("end", [a[0] + size[0], a[1] + size[1]]),
                margins(),
                list("layer", [quote(layer)]),
                fresh(),
                list("effects", [list("font", [pair("size", [height; 2]), list("thickness", [num(pen)])]), just(&["left", "top"])]),
                list("border", [atom("yes")]),
                line(),
                list("knockout", [atom("no")]),
            ],
        ),
        Plate::Table => {
            let [across, down] = cells;
            if across == 0 || down == 0 || across.saturating_mul(down) > 10_000 {
                return Err("A table has from 1 to 10 000 cells".into());
            }
            let cell = [size[0] / across as f64, size[1] / down as f64];
            let one = |i: usize| {
                let (col, row) = ((i % across) as f64, (i / across) as f64);
                let from = [a[0] + col * cell[0], a[1] + row * cell[1]];
                list(
                    "table_cell",
                    [
                        quote(""),
                        pair("start", from),
                        pair("end", [from[0] + cell[0], from[1] + cell[1]]),
                        margins(),
                        list("span", [atom("1"), atom("1")]),
                        list("layer", [quote(layer)]),
                        fresh(),
                        list("effects", [list("font", [pair("size", [1.27; 2])]), just(&["left"])]),
                        list("knockout", [atom("no")]),
                    ],
                )
            };
            let on = |key: &str| list(key, [atom("yes")]);
            list(
                "table",
                [
                    fresh(),
                    list("layer", [quote(layer)]),
                    list("column_count", [atom(&across.to_string())]),
                    list("border", [on("external"), on("header"), line()]),
                    list("separators", [on("rows"), on("cols"), line()]),
                    list("column_widths", vec![num(cell[0]); across]),
                    list("row_heights", vec![num(cell[1]); down]),
                    list("cells", (0..across * down).map(one)),
                ],
            )
        }
    })
}

/// Schematic boxes and cells use a position and a size, with margins in sheet units.
pub(super) fn sheet_plate(what: Plate, ends: [XY; 2], text: &str, height: f64, width: f64, cells: [usize; 2]) -> R<Sexpr> {
    if matches!(what, Plate::Barcode | Plate::Point) {
        return Err("Barcodes require a board".into());
    }
    let [a, b] = ends;
    let origin = [a[0].min(b[0]), a[1].min(b[1])];
    let size = [(a[0] - b[0]).abs(), (a[1] - b[1]).abs()];
    for v in [a, b, size, [height, width]].concat() {
        units(v)?;
    }
    if height <= 0. || width < 0. || size.iter().any(|s| *s < 1e-6) {
        return Err("Choose distinct corners and a positive text height".into());
    }
    let line = || list("stroke", [list("width", [num(width)]), list("type", [atom("solid")])]);
    let boxed = |at: XY, size: XY, cell: bool| {
        let margin = (height * 0.75).min(size[0].min(size[1]) / 4.);
        list(if cell { "table_cell" } else { "text_box" }, [
            quote(if cell { "" } else { text }),
            list("exclude_from_sim", [atom("no")]),
            list("at", [num(at[0]), num(at[1]), num(0.)]),
            list("size", size.map(num)),
            list("margins", [margin; 4].map(num)),
            if cell { list("span", [atom("1"), atom("1")]) } else { line() },
            list("fill", [list("type", [atom("none")])]),
            list("effects", [
                list("font", [list("size", [num(height), num(height)])]),
                list("justify", [atom("left"), atom("top")]),
            ]),
            fresh(),
        ])
    };
    if what == Plate::TextBox {
        if text.is_empty() {
            return Err("The text is empty".into());
        }
        return Ok(boxed(origin, size, false));
    }
    let [cols, rows] = cells;
    if cols == 0 || rows == 0 || cols.saturating_mul(rows) > 10_000 {
        return Err("A table has from 1 to 10 000 cells".into());
    }
    let step = [size[0] / cols as f64, size[1] / rows as f64];
    let cell = |i: usize| boxed([
        origin[0] + (i % cols) as f64 * step[0],
        origin[1] + (i / cols) as f64 * step[1],
    ], step, true);
    let on = |key: &str| list(key, [atom("yes")]);
    Ok(list("table", [
        list("column_count", [atom(&cols.to_string())]),
        list("border", [on("external"), on("header"), line()]),
        list("separators", [on("rows"), on("cols"), line()]),
        list("column_widths", vec![num(step[0]); cols]),
        list("row_heights", vec![num(step[1]); rows]),
        list("cells", (0..cols * rows).map(cell)),
        fresh(),
    ]))
}

#[test]
fn schematic_notes_and_cells() {
    let ends = [[45., 32.], [5., 20.]];
    let words = "Voltage µV\n±1%";
    let note = sheet_plate(Plate::TextBox, ends, words, 1.27, 0., [1, 1]).unwrap();
    assert_eq!(note.xy("at"), Some([5., 20.]));
    assert_eq!(note.xy("size"), Some([40., 12.]));
    assert_eq!(note.arg(0), words);
    let mut t = sheet_plate(Plate::Table, ends, "", 1.27, 0., [2, 3]).unwrap();
    assert!(set(&mut t, "B2", words).unwrap());
    assert_eq!(cells(&t)[3].xy("at"), Some([25., 24.]));
    assert_eq!(cells(&t)[3].arg(0), words);
    assert!(!t.compact().contains("(layer "));
    assert!(sheet_plate(Plate::Table, ends, "", 1.27, 0., [0, 2]).is_err());
}

#[test]
#[ignore = "KICAD_TEST_SHEET and real Blood library"]
fn schematic_notes_undo() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let before = doc.text().unwrap();
    for what in [Plate::Table, Plate::TextBox] {
        let id = doc.apply(&Edit::Plate {
            layer: String::new(), what, ends: [[10., 20.], [50., 32.]], text: "Notes".into(),
            height: 1.27, pen: 0.15, width: 0.15, cells: [2, 3],
        }).unwrap()[0];
        assert!(doc.scene().unwrap().items().iter().any(|item| item.id == id));
        let key = if what == Plate::Table { "B2" } else { "Text" };
        let fields = doc.properties(id).unwrap();
        assert!(fields.iter().any(|(k, v, _)| k == "X" && v == "10"));
        assert!(fields.iter().any(|(k, _, editable)| k == key && *editable));
        doc.apply(&Edit::SetProperty { id, key: key.into(), value: "Gain ±2%".into() }).unwrap();
        assert!(doc.text().unwrap().contains("Gain ±2%"));
        doc.undo().unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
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

#[cfg(test)]
mod table_box_tests {
    use super::*;
    use crate::editors::corners::{Figure, Grip};

    #[test]
    fn rotated_and_spanned_board_tables_pin_visual_origin_on_resize() {
        // 90-degree rotated board table: local +X goes along global -Y, local +Y goes along global +X.
        // Origin at [10, 20], w0=4, h0=2 => cell 0 center = [10 + 1, 20 - 2] = [11, 18].
        let mut rot = sexpr::parse(
            r#"(table (column_count 2) (layer "F.SilkS") (column_widths 4 6) (row_heights 2)
                (cells
                    (table_cell "A1" (start 9 17) (end 13 19) (angle 90))
                    (table_cell "B1" (start 8 12) (end 14 14) (angle 90))))"#,
        )
        .unwrap();
        let b0 = table_box(&rot).unwrap();
        assert!((b0.origin[0] - 10.).abs() < 1e-6 && (b0.origin[1] - 20.).abs() < 1e-6);
        let Figure::Table(b1) = Figure::Table(Box::new(b0.clone())).moved(Grip::Point(0), [10., 14.]) else { panic!() };
        assert!((b1.widths[0] - 6.).abs() < 1e-6);
        write_table_box(&mut rot, &b1).unwrap();
        let after = table_box(&rot).unwrap();
        assert!((after.origin[0] - 10.).abs() < 1e-5 && (after.origin[1] - 20.).abs() < 1e-5, "{after:?}");
        // Cell 0 center shifted by -1 along global Y (column axis), 0 along global X.
        let c0 = cells(&rot)[0];
        let (s, e) = (c0.xy("start").unwrap(), c0.xy("end").unwrap());
        let ctr = [(s[0] + e[0]) / 2., (s[1] + e[1]) / 2.];
        assert!((ctr[0] - 11.).abs() < 1e-5 && (ctr[1] - 17.).abs() < 1e-5, "{ctr:?}");

        // First cell spanning columns 1-2: origin stays pinned when column 0 grows.
        let mut spanned = sexpr::parse(
            r#"(table (column_count 2) (layer "F.SilkS") (column_widths 4 6) (row_heights 2 3)
                (cells
                    (table_cell "A1" (start 0 0) (end 10 2) (span 2 1))
                    (table_cell "" (start 4 0) (end 10 2))
                    (table_cell "A2" (start 0 2) (end 4 5))
                    (table_cell "B2" (start 4 2) (end 10 5))))"#,
        )
        .unwrap();
        let sb0 = table_box(&spanned).unwrap();
        assert!((sb0.origin[0]).abs() < 1e-6 && (sb0.origin[1]).abs() < 1e-6);
        let Figure::Table(sb1) = Figure::Table(Box::new(sb0)).moved(Grip::Point(0), [6., 0.]) else { panic!() };
        write_table_box(&mut spanned, &sb1).unwrap();
        let sb_after = table_box(&spanned).unwrap();
        assert!((sb_after.origin[0]).abs() < 1e-5 && (sb_after.origin[1]).abs() < 1e-5);
        assert_eq!(cells(&spanned)[0].xy("end"), Some([12., 2.]));
        assert_eq!(cells(&spanned)[3].xy("start"), Some([6., 2.]));
    }
}
