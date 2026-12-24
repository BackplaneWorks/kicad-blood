//! Drawing the boxes that stand for other sheets, their pins, and shapes on a sheet.
use super::board_edits::{Batch, fresh};
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use crate::editors::tools::Graphic;
use std::collections::HashSet;

const MIN: XY = [12.7, 3.81];

fn field<'a>(n: &'a Sexpr, key: &str) -> Option<&'a Sexpr> {
    n.all("property").find(|p| p.arg(0) == key)
}
fn font(size: f64) -> Sexpr {
    list("font", [list("size", [num(size), num(size)])])
}
/// Where a pin at `p` sits on the edge of a box, and the angle that says which edge.
fn on_edge(at: XY, size: XY, p: XY) -> (XY, f64) {
    let far = [at[0] + size[0], at[1] + size[1]];
    let q = [p[0].clamp(at[0], far[0]), p[1].clamp(at[1], far[1])];
    let off = |x: XY| (x[0] - p[0]).hypot(x[1] - p[1]);
    let sides = [([at[0], q[1]], 180.), ([far[0], q[1]], 0.), ([q[0], at[1]], 90.), ([q[0], far[1]], 270.)];
    sides.into_iter().min_by(|a, b| off(a.0).total_cmp(&off(b.0))).expect("four sides")
}
fn pin(name: &str, shape: &str, at: XY, angle: f64, size: f64) -> Sexpr {
    let side = if matches!(angle as i64, 0 | 90) { "right" } else { "left" };
    let effects = list("effects", [font(size), list("justify", [atom(side)])]);
    list("pin", [quote(&sheet_settings::filed_name(name)), atom(shape), list("at", [num(at[0]), num(at[1]), num(angle)]), fresh(), effects])
}
fn add_pin(sheet: &mut Sexpr, pin: Sexpr) {
    let after = sheet.items().iter().rposition(|c| c.key() == "pin").or(sheet.items().iter().rposition(|c| c.key() == "property"));
    let i = after.map_or(sheet.items().len(), |i| i + 1);
    sheet.items_mut().insert(i, pin);
}
fn has(sheet: &Sexpr, name: &str) -> bool {
    sheet.all("pin").any(|p| p.arg(0) == sheet_settings::filed_name(name))
}

/// Pins for these labels, outputs on the right and the rest on the left, below those there are.
fn line_up(sheet: &mut Sexpr, labels: &[(String, String)], size: f64, ratios: &autoplace::labels::Ratios) -> R<()> {
    const GRID: f64 = 1.27;
    let (Some(at), Some(mut room)) = (sheet.xy("at"), sheet.xy("size")) else { return Err("The sheet has no place".into()) };
    let pitch = ((size * 2.).max(2.54) / GRID).round() * GRID;
    let mut next = [at[1]; 2];
    for p in sheet.all("pin") {
        let side = match p.get("at").and_then(|a| a.num(2)) { Some(180.) => 0, Some(0.) => 1, _ => continue };
        next[side] = next[side].max(p.xy("at").map_or(at[1], |a| a[1]));
    }
    let mut sides = [vec![], vec![]];
    for l in labels.iter().filter(|l| !has(sheet, &l.0)) {
        sides[usize::from(l.1 == "output")].push(l);
    }
    let low = [0, 1].map(|i| next[i] + sides[i].len() as f64 * pitch);
    let need = low[0].max(low[1]) + pitch - at[1];
    let grown = need > room[1] + 1e-6;
    if grown {
        room[1] = need;
        // Pins on the lower edge go along with it.
        for p in sheet.items_mut().iter_mut().filter(|c| c.key() == "pin") {
            if let Some(a) = p.get_mut("at").filter(|a| a.num(2) == Some(270.)) {
                a.items_mut()[2] = num(at[1] + need);
            }
        }
        sheet.set(list("size", room.map(num)));
    }
    for (i, mut side) in sides.into_iter().enumerate() {
        side.sort();
        side.dedup_by(|a, b| a.0 == b.0);
        let mut y = (next[i] / GRID).round() * GRID;
        for (name, shape) in side {
            y += pitch;
            add_pin(sheet, pin(name, shape, [at[0] + room[0] * i as f64, y], if i == 0 { 180. } else { 0. }, size));
        }
    }
    if grown && sheet.flag("fields_autoplaced") {
        autoplace::labels::arrange(sheet, ratios);
    }
    Ok(())
}

/// A shape as a sheet has it. One line is a polyline there.
fn shape(g: &Graphic, width: f64) -> R<Sexpr> {
    let at = |key: &str, p: XY| list(key, p.map(num));
    let (key, mut v) = match g {
        Graphic::Line(a, b) => ("polyline", vec![list("pts", [at("xy", *a), at("xy", *b)])]),
        Graphic::Poly(points) => {
            // Closed, as the tool draws it.
            let closed = points.iter().chain(points.first());
            ("polyline", vec![list("pts", closed.map(|p| at("xy", *p)))])
        }
        Graphic::Rect(a, b) => ("rectangle", vec![at("start", *a), at("end", *b)]),
        Graphic::Circle(c, r) => ("circle", vec![at("center", *c), list("radius", [num(*r)])]),
        Graphic::Ellipse(o) => (if o.part.is_some() { "ellipse_arc" } else { "ellipse" }, ellipses::nodes(o)),
        Graphic::Curve(v) => ("bezier", vec![list("pts", v.map(|p| at("xy", p)))]),
        Graphic::Arc(a, m, b) => ("arc", vec![at("start", *a), at("mid", *m), at("end", *b)]),
    };
    let tail = [list("stroke", [list("width", [num(width)]), list("type", [atom("default")])]), list("fill", [list("type", [atom("none")])]), fresh()];
    v.extend(if matches!(g, Graphic::Line(..)) { vec![tail[0].clone(), tail[2].clone()] } else { tail.to_vec() });
    Ok(list(key, v))
}

impl Doc {
    pub(super) fn sheet_tree(&mut self) -> R<Sexpr> {
        sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())
    }
    /// A box for another sheet, with the lowest page numbers that are not among `pages`.
    pub(super) fn draw_sheet(&mut self, corner: XY, size: XY, name: &str, file: &str, pages: &[String]) -> R<Batch> {
        let (name, file) = (name.trim(), file.trim());
        if name.is_empty() || file.is_empty() {
            return Err("A sheet needs a name and a file".into());
        }
        let tree = self.sheet_tree()?;
        let paths = self.copies(&tree)?;
        let all = tree.all("sheet").flat_map(|s| s.get("instances")).flat_map(|i| i.all("project")).flat_map(|p| p.all("path"));
        let mut taken: HashSet<String> = pages.iter().cloned().chain(all.filter_map(|p| Some(p.get("page")?.arg(0)))).collect();
        let mut own = paths.clone();
        for path in own.items_mut().iter_mut().filter(|p| p.key() == "project").flat_map(|p| p.items_mut()).filter(|p| p.key() == "path") {
            let page = (1..).map(|n| n.to_string()).find(|n| !taken.contains(n)).expect("endless numbers");
            *path = list("path", [quote(&path.arg(0)), list("page", [quote(&page)])]);
            taken.insert(page);
        }
        let words = |key: &str, value: &str| list("property", [quote(key), quote(value), list("at", [num(corner[0]), num(corner[1]), num(0.)]), list("effects", [font(self.letter())])]);
        let mut n = list(
            "sheet",
            [
                list("at", corner.map(num)),
                list("size", [num(size[0].max(MIN[0])), num(size[1].max(MIN[1]))]),
                list("exclude_from_sim", [atom("no")]),
                list("in_bom", [atom("yes")]),
                list("on_board", [atom("yes")]),
                list("dnp", [atom("no")]),
                list("stroke", [list("width", [num(0.1524)]), list("type", [atom("solid")])]),
                list("fill", [list("color", [0., 0., 0., 0.].map(num))]),
                fresh(),
                words("Sheetname", name),
                words("Sheetfile", file),
                own,
            ],
        );
        autoplace::labels::arrange(&mut n, &self.ratios());
        let mut one = [n];
        clipboard::fit_pasted_sheets(&mut one, &tree, &paths, &self.folder, &HashMap::new())?;
        Ok(Batch { put: one.into(), ..Batch::default() })
    }
    /// The height of new letters, in mm.
    pub(super) fn letter(&self) -> f64 {
        let project = fs::read(self.folder.join(format!("{}.kicad_pro", self.copy().0))).ok();
        let project: Value = project.and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or_default();
        project["schematic"]["drawing"]["default_text_size"].as_f64().filter(|v| *v > 0.).unwrap_or(50.) * 0.0254
    }
    /// A pin on the nearest edge of the sheet at `at`.
    pub(super) fn sheet_pin(&mut self, at: XY, name: &str, shape: &str) -> R<Batch> {
        const NEAR: f64 = 2.54;
        let tree = self.sheet_tree()?;
        let over = |s: &&Sexpr| s.xy("at").zip(s.xy("size")).is_some_and(|(a, z)| (0..2).all(|i| at[i] >= a[i] - NEAR && at[i] <= a[i] + z[i] + NEAR));
        let off = |s: &&Sexpr| {
            let (a, z) = (s.xy("at").unwrap_or_default(), s.xy("size").unwrap_or_default());
            let (p, _) = on_edge(a, z, at);
            (p[0] - at[0]).hypot(p[1] - at[1])
        };
        let mut sheet = tree.all("sheet").filter(over).min_by(|a, b| off(a).total_cmp(&off(b))).ok_or("Click on the edge of a sheet")?.clone();
        if has(&sheet, name) {
            return Err(format!("{} has a pin {name} already", field(&sheet, "Sheetname").map(|p| p.arg(1)).unwrap_or_default()));
        }
        let (p, angle) = on_edge(sheet.xy("at").unwrap_or_default(), sheet.xy("size").unwrap_or_default(), at);
        add_pin(&mut sheet, pin(name, shape, p, angle, self.letter()));
        Ok(Batch { put: vec![sheet], join: true, ..Batch::default() })
    }
    /// A pin for each of these labels of the sheet inside, those that have none.
    pub(super) fn sheet_pins(&mut self, id: u64, labels: &[(String, String)]) -> R<Batch> {
        let t = self.get(id)?;
        let mut n = self.expression(t)?;
        if n.key() != "sheet" {
            return Err("Select a sheet".into());
        }
        if labels.iter().all(|l| has(&n, &l.0)) {
            return Err("Every label inside has its pin".into());
        }
        line_up(&mut n, labels, self.letter(), &self.ratios())?;
        Ok(Batch { put: vec![n], join: true, ..Batch::default() })
    }
    pub(super) fn sheet_shape(&self, g: &Graphic, width: f64) -> R<Batch> {
        if !width.is_finite() || width < 0. {
            return Err("Invalid line width".into());
        }
        Ok(Batch { put: vec![shape(g, width)?], ..Batch::default() })
    }
    /// A flag that puts the net it stands on into a class.
    pub(super) fn class_flag(&self, at: XY, class: &str) -> Sexpr {
        let size = self.letter();
        let words = |key: &str, value: &str, italic: bool| {
            let mut f = font(size);
            if italic {
                f.items_mut().push(list("italic", [atom("yes")]));
            }
            list("property", [quote(key), quote(value), list("at", [num(at[0]), num(at[1]), num(0.)]), list("effects", [f, list("justify", [atom("left")])])])
        };
        let mut n = list(
            "netclass_flag",
            [
                quote(""),
                list("length", [num(2.54)]),
                list("shape", [atom("round")]),
                list("at", [num(at[0]), num(at[1]), num(0.)]),
                list("effects", [font(size), list("justify", [atom("left"), atom("bottom")])]),
                fresh(),
                words("Netclass", class, false),
                words("Component Class", "", true),
            ],
        );
        autoplace::labels::arrange(&mut n, &self.ratios());
        n
    }
}

#[cfg(test)]
#[path = "sheet_symbols_tests.rs"]
mod tests;
