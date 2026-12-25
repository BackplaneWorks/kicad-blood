//! Footprint format (`.kicad_mod`): drawing, tools and fields for `library::LibraryEditor`.
use super::{
    library::{Field, FieldKind, Kind, LibDoc, Pen, Problem, Tool, Unit, effects, field, font, id, shape_nodes, spin, stroke_width, uuid},
    sexpr::{Sexpr, atom, list, num, quote},
    symbol_editor::{OWN_FIELDS, next_number},
};
use crate::{
    canvas::{Item, Shape, XY},
    engine::{Dimension, dimensions::{self, DIMENSION}},
    theme::layer_color_u32,
};

const HOLE: u32 = crate::canvas::PAD_HOLE;
const THROUGH: u32 = 0xc9a227ff;
const NUMBER: u32 = 0xffffffff;

const PAD_TYPES: &[&str] = &["smd", "thru_hole", "np_thru_hole", "connect"];
/// Shapes that need nothing but a size. A custom or trapezoid pad keeps its shape until it is replaced.
const PAD_SHAPES: &[&str] = &["roundrect", "rect", "circle", "oval"];
pub const LAYERS: &[&str] = &["F.SilkS", "F.Fab", "F.CrtYd", "F.Cu", "B.SilkS", "B.Fab", "B.CrtYd", "B.Cu", "Edge.Cuts", "Dwgs.User", "Cmts.User"];
const PAD_LAYERS: &[&str] = &["*.Cu", "F.Cu", "B.Cu", "*.Mask", "F.Mask", "B.Mask", "F.Paste", "B.Paste"];
const CONNECTION: &[(&str, &str)] = &[("", "from zone"), ("0", "none"), ("1", "thermal"), ("2", "solid"), ("3", "thermal for holes")];

pub struct FootprintKind;

/// Puts these where `KiCad` writes them: drawings, then pads, then models.
pub(super) fn insert(cell: &mut Sexpr, made: Vec<Sexpr>) -> Vec<u64> {
    let last = ["zone", "group", "embedded_fonts", "embedded_files", "model"];
    let pads = made.iter().all(|n| n.key() == "pad");
    let before = |n: &Sexpr| last.contains(&n.key()) || (!pads && n.key() == "pad");
    let place = cell.items().iter().position(before).unwrap_or(cell.items().len());
    let ids = (place..place + made.len()).map(|i| id(0, i)).collect();
    cell.items_mut().splice(place..place, made);
    ids
}

fn color(layer: &str) -> u32 {
    layer_color_u32(layer) << 8 | 0xff
}

fn pad_color(n: &Sexpr) -> u32 {
    let layers: Vec<String> = n.get("layers").map(|l| l.items()[1..].iter().map(Sexpr::text).collect()).unwrap_or_default();
    let on = |l: &str| layers.iter().any(|x| x == l);
    if on("*.Cu") || on("F&B.Cu") {
        THROUGH
    } else if on("F.Cu") {
        color("F.Cu")
    } else if on("B.Cu") {
        color("B.Cu")
    } else {
        // An aperture or mask opening with no copper.
        layers.first().map_or(color("F.Paste"), |l| color(l)) & 0xffffff00 | 0x90
    }
}

/// Whether the inside of a drawing or of a pad's shape is copper too. KiCad fills a polygon that says nothing.
pub(super) fn is_filled(n: &Sexpr) -> bool {
    match n.get("fill") {
        Some(f) => f.get("type").map_or(f.arg(0), |t| t.arg(0)) != "none" && f.arg(0) != "no",
        None => n.key().ends_with("_poly") || n.key().starts_with("gr_") && stroke_width(n).unwrap_or(0.) == 0.,
    }
}
/// The copper of a pad where it lies in the footprint, its hole left out of account.
pub(super) fn pad_copper(n: &Sexpr) -> Vec<Shape> {
    let mut pen = Pen { items: vec![], y: 1. };
    draw_pad(&mut pen, 1, n);
    pen.items.into_iter().filter(|i| i.layer == 0).map(|i| i.shape).collect()
}

fn draw_pad(pen: &mut Pen, key: u64, n: &Sexpr) {
    let Some(at) = n.xy("at") else { return };
    let angle = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
    let size = n.xy("size").unwrap_or([0.; 2]);
    let drill = n.get("drill");
    let shift = drill.and_then(|d| d.xy("offset")).unwrap_or([0.; 2]);
    let paint = pad_color(n);
    // Pad-local millimetres to the canvas.
    let place = |p: XY| spin([at[0] + p[0], at[1] + p[1]], at, angle);
    let c = place(shift);
    let least = size[0].min(size[1]);
    let ratio = |k: &str, d: f64| n.get(k).and_then(|r| r.num(0)).unwrap_or(d);
    let polygon = |pts: &[XY]| Shape::Polygon(pts.iter().map(|p| place([p[0] + shift[0], p[1] + shift[1]])).collect(), 0.);
    let [w, h] = size.map(|v| v / 2.);
    let mut shape = n.arg(2);
    if shape == "custom" {
        shape = n.at(&["options", "anchor"]).map_or("circle".into(), |a| a.arg(0));
    }
    let chamfers: Vec<String> = n.get("chamfer").map(|c| c.items()[1..].iter().map(Sexpr::text).collect()).unwrap_or_default();
    match shape.as_str() {
        "circle" => pen.push(key, paint, Shape::Circle(c, w, 0.)),
        "oval" => pen.push(key, paint, Shape::Rect(c, size, angle, least / 2.)),
        "trapezoid" => {
            let [dy, dx] = n.xy("rect_delta").unwrap_or([0.; 2]).map(|v| v / 2.);
            pen.push(key, paint, polygon(&[[-w - dx, h + dy], [-w + dx, -h - dy], [w - dx, -h + dy], [w + dx, h - dy]]));
        }
        "roundrect" if !chamfers.is_empty() => {
            let k = ratio("chamfer_ratio", 0.) * least;
            let cut = |name: &str| if chamfers.iter().any(|c| c == name) { k } else { 0. };
            let (tl, tr, br, bl) = (cut("top_left"), cut("top_right"), cut("bottom_right"), cut("bottom_left"));
            let pts = [
                [-w + tl, -h], [w - tr, -h], [w, -h + tr], [w, h - br], [w - br, h], [-w + bl, h], [-w, h - bl], [-w, -h + tl],
            ];
            pen.push(key, paint, polygon(&pts));
        }
        "roundrect" => pen.push(key, paint, Shape::Rect(c, size, angle, ratio("roundrect_rratio", 0.25) * least)),
        _ => pen.push(key, paint, Shape::Rect(c, size, angle, 0.)),
    }
    for g in n.get("primitives").map(Sexpr::items).unwrap_or(&[]) {
        let mut g = g.clone();
        if g.items().is_empty() {
            continue;
        }
        // A rectangle's two corners do not survive an arbitrary turn.
        super::pad_shapes::turned(&mut g, "gr_", angle);
        // They are about the middle of the shape, which need not be where the hole is.
        super::library::transform(&mut g, &|p| place([p[0] + shift[0], p[1] + shift[1]]), 0.);
        let filled = is_filled(&g);
        pen.graphic(key, &g, paint, filled.then_some(paint), stroke_width(&g).unwrap_or(0.));
    }
    let bore = pen.items.len();
    if let Some(d) = drill {
        if d.arg(0) == "oval" {
            let x = d.num(1).unwrap_or(0.);
            let y = d.num(2).unwrap_or(x);
            pen.push(key, HOLE, Shape::Rect(at, [x, y], angle, x.min(y) / 2.));
        } else if let Some(d) = d.num(0) {
            pen.push(key, HOLE, Shape::Circle(at, d / 2., 0.));
        }
    }
    pen.items[bore..].iter_mut().for_each(|i| i.layer = crate::canvas::PAD_HOLE_LAYER);
    let number = n.arg(0);
    if !number.is_empty() && least > 0. {
        // Fits the pad along its longer side and stays readable from the bottom or the right.
        let tall = size[1] > size[0];
        let long = size[0].max(size[1]);
        let fit = (long * 0.8 / crate::canvas::text_width(&number).max(0.1)).min(least * 0.6).min(1.);
        let turn = (angle + if tall { 90. } else { 0. }).rem_euclid(180.);
        let first = pen.items.len();
        pen.text(key, NUMBER, c, &number, fit, turn, &[]);
        for item in &mut pen.items[first..] {
            item.layer = crate::canvas::PAD_NUMBER_LAYER;
        }
    }
}

impl Kind for FootprintKind {
    fn tools(&self) -> &'static [(Tool, &'static str, &'static str)] {
        &[
            (Tool::Select, "Select", "Esc"),
            (Tool::Pin, "Pad", "P"),
            (Tool::Line, "Line", "L"),
            (Tool::Rect, "Rectangle", "B"),
            (Tool::Circle, "Circle", "C"),
            (Tool::Arc, "Arc", "A"),
            (Tool::Curve, "Curve", "J"),
            (Tool::Ellipse, "Ellipse", "E"),
            (Tool::EllipseArc, "Elliptical arc", "I"),
            (Tool::Polygon, "Polygon", "G"),
            (Tool::Text, "Text", "T"),
            (Tool::Dimension(dimensions::Kind::Aligned), "Dimension", "D"),
            (Tool::Number, "Number pads in order", "U"),
            (Tool::Origin, "Set origin", "O"),
        ]
    }

    fn y(&self) -> f64 {
        1.
    }

    fn grid(&self) -> f64 {
        0.1
    }

    fn draw(&self, doc: &LibDoc, cell: &Sexpr, _: Unit) -> Vec<Item> {
        let mut pen = Pen { items: vec![], y: self.y() };
        let reference = cell.all("property").find(|p| p.arg(0) == "Reference").map_or("REF**".into(), |p| p.arg(1));
        // Back to front: pads lie between the back and front drawings.
        for pass in 0..3 {
            for (i, n) in cell.items().iter().enumerate() {
                let key = id(0, i);
                let layer = n.get("layer").map(|l| l.arg(0)).unwrap_or_default();
                if n.key() == "pad" {
                    if pass == 1 {
                        draw_pad(&mut pen, key, n);
                    }
                    continue;
                }
                if pass != if layer.starts_with("B.") { 0 } else { 2 } {
                    continue;
                }
                match n.key() {
                    "fp_text" | "property" => {
                        let Some(at) = n.xy("at").filter(|_| !effects(n).2) else { continue };
                        let angle = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
                        let text = n.arg(1).replace("${REFERENCE}", &reference).replace("%R", &reference);
                        pen.words((key, color(&layer)), at, n, &text, angle, doc.heavy());
                    }
                    "dimension" => {
                        let Some(d) = Dimension::read(n) else { continue };
                        d.shapes().into_iter().for_each(|s| pen.push(key, color(&layer), s));
                        if let Some(t) = n.get("gr_text").filter(|_| d.kind != dimensions::Kind::Center) {
                            pen.words((key, color(&layer)), d.words.at, t, &d.words.text, d.words.angle, doc.heavy());
                        }
                    }
                    "zone" => {
                        for outline in n.all("polygon") {
                            let mut g = outline.clone();
                            g.items_mut()[0] = atom("fp_poly");
                            pen.graphic(key, &g, 0xc2c2c2a0, None, 0.05);
                        }
                    }
                    k if k.starts_with("fp_") => {
                        let filled = matches!(n.get("fill"), Some(f) if matches!(f.arg(0).as_str(), "yes" | "solid"))
                            || n.at(&["fill", "type"]).is_some_and(|t| t.arg(0) == "solid")
                            || (k == "fp_poly" && n.get("fill").is_none());
                        let c = color(&layer);
                        let first = pen.items.len();
                        pen.graphic(key, n, c, filled.then_some(c), stroke_width(n).unwrap_or(0.12));
                        pen.dash(first, n);
                    }
                    _ => {}
                }
            }
        }
        pen.items
    }

    fn create(&self, cell: &mut Sexpr, tool: Tool, p: &[XY], _: Unit, layer: &str) -> Option<u64> {
        let a = *p.first()?;
        let at = |k: &str, p: XY| list(k, p.map(num));
        let mut made = Vec::new();
        let finish = |key: &str, shape: Vec<Sexpr>, closed: bool| {
            // KiCad's default line width for the layer.
            let width = match layer {
                l if l.ends_with("CrtYd") || l == "Edge.Cuts" => 0.05,
                l if l.ends_with("SilkS") => 0.12,
                l if l.ends_with("Cu") => 0.2,
                _ => 0.1,
            };
            let stroke = list("stroke", [list("width", [num(width)]), list("type", [atom("solid")])]);
            let fill = closed.then(|| list("fill", [atom("no")]));
            let tail = [list("layer", [quote(layer)]), list("uuid", [uuid()])];
            list(key, shape.into_iter().chain([stroke]).chain(fill).chain(tail))
        };
        match tool {
            Tool::Pin => {
                let number = next_number(cell.all("pad"));
                // Like KiCad, a new pad repeats the last one.
                let mut pad = cell.all("pad").last().cloned().unwrap_or_else(|| {
                    let layers = ["F.Cu", "F.Mask", "F.Paste"].map(quote);
                    let shape = [quote("1"), atom("smd"), atom("roundrect"), at("at", a), at("size", [1., 1.])];
                    let rest = [list("layers", layers), list("roundrect_rratio", [num(0.25)])];
                    list("pad", shape.into_iter().chain(rest))
                });
                let turn = pad.get("at").and_then(|a| a.num(2)).filter(|t| *t != 0.);
                pad.items_mut()[1] = quote(&number);
                pad.set(list("at", a.into_iter().chain(turn).map(num)));
                pad.items_mut().retain(|n| !matches!(n.key(), "uuid" | "tstamp" | "net"));
                pad.set(list("uuid", [uuid()]));
                made.push(pad);
            }
            Tool::Line => {
                made.extend(p.windows(2).map(|s| finish("fp_line", vec![at("start", s[0]), at("end", s[1])], false)))
            }
            Tool::Rect if p.len() == 2 => made.push(finish("fp_rect", vec![at("start", a), at("end", p[1])], true)),
            Tool::Circle if p.len() == 2 => made.push(finish("fp_circle", vec![at("center", a), at("end", p[1])], true)),
            Tool::Arc if p.len() == 3 => {
                made.push(finish("fp_arc", vec![at("start", a), at("mid", p[2]), at("end", p[1])], false))
            }
            Tool::Curve | Tool::Ellipse | Tool::EllipseArc => {
                let key = match tool {
                    Tool::Curve => "fp_curve",
                    Tool::Ellipse => "fp_ellipse",
                    _ => "fp_ellipse_arc",
                };
                made.push(finish(key, shape_nodes(tool, p, 1.)?, tool == Tool::Ellipse));
            }
            Tool::Polygon if p.len() > 2 => {
                made.push(finish("fp_poly", vec![list("pts", p.iter().map(|p| at("xy", *p)))], true))
            }
            Tool::Dimension(kind) if p.len() > 1 => {
                let d = dimensions::Style::default().start(kind, layer, a).drawn(p[1], p.get(2).copied());
                if !d.flat() {
                    made.push(d.node(layer, list("uuid", [uuid()])));
                }
            }
            Tool::Text => {
                let head = [atom("user"), quote("Text"), list("at", [num(a[0]), num(a[1]), num(0.)])];
                let tail = [list("layer", [quote(layer)]), list("uuid", [uuid()]), font(1.)];
                made.push(list("fp_text", head.into_iter().chain(tail)));
            }
            _ => {}
        }
        insert(cell, made).pop()
    }

    fn holder(&self, _: &mut Sexpr, _: Unit) -> usize {
        0
    }

    fn rows(&self, cell: &Sexpr) -> Vec<(u64, u32)> {
        cell.items().iter().enumerate().filter(|(_, n)| n.key() == "pad").map(|(i, _)| (id(0, i), 0)).collect()
    }

    fn columns(&self) -> &'static [(&'static str, f32)] {
        &[("Number", 70.), ("Type", 110.), ("Shape", 90.), ("X", 70.), ("Y", 70.), ("Angle", 60.), ("Width", 70.), ("Height", 70.), ("Drill", 60.)]
    }

    fn check(&self, cell: &Sexpr) -> Vec<Problem> {
        let mut out = Vec::new();
        let mut say = |error, text: String, id| out.push(Problem { error, text, id });
        let attr = |w: &str| cell.get("attr").is_some_and(|a| a.items().iter().any(|i| i.text() == w));
        let pads: Vec<_> = cell.items().iter().enumerate().filter(|(_, n)| n.key() == "pad").collect();
        let any = |t: &str| pads.iter().any(|(_, p)| p.arg(1) == t);
        if attr("smd") && any("thru_hole") {
            say(false, "It is marked SMD but has through-hole pads".into(), None);
        }
        if attr("through_hole") && any("smd") && !any("thru_hole") {
            say(false, "It is marked through hole but has only SMD pads".into(), None);
        }
        for (i, p) in &pads {
            let (n, key) = (p.arg(0), Some(id(0, *i)));
            let on = |test: &dyn Fn(&str) -> bool| p.get("layers").is_some_and(|l| l.items()[1..].iter().any(|l| test(&l.text())));
            let hole = p.get("drill").map(|d| if d.arg(0) == "oval" { [d.num(1), d.num(2).or(d.num(1))] } else { [d.num(0); 2] });
            let hole = hole.and_then(|[x, y]| Some([x?, y?]));
            let size = p.xy("size").unwrap_or([0.; 2]);
            match p.arg(1).as_str() {
                "thru_hole" if hole.is_none() => say(true, format!("Through-hole pad {n} has no hole"), key),
                "thru_hole" if hole.is_some_and(|h| h[0] >= size[0] || h[1] >= size[1]) => {
                    say(false, format!("The hole in pad {n} leaves no copper around it"), key)
                }
                "np_thru_hole" if hole.is_none() => say(true, "A mounting hole has no drill size".into(), key),
                "smd" if hole.is_some() => say(true, format!("SMD pad {n} has a hole"), key),
                "smd" if on(&|l| l == "F.Cu") && on(&|l| l == "B.Cu") => {
                    say(true, format!("SMD pad {n} is on both sides"), key)
                }
                "smd" if on(&|l| l == "F.Cu") && on(&|l| l == "B.Mask" || l == "B.Paste")
                    || p.arg(1) == "smd" && on(&|l| l == "B.Cu") && on(&|l| l == "F.Mask" || l == "F.Paste") =>
                {
                    say(false, format!("Pad {n} has its mask or paste on the other side"), key)
                }
                _ => {}
            }
        }
        let mut courtyards = 0;
        for side in ["F.CrtYd", "B.CrtYd"] {
            let parts: Vec<_> = cell.items().iter().enumerate()
                .filter(|(_, n)| n.key().starts_with("fp_") && n.get("layer").is_some_and(|l| l.arg(0) == side)).collect();
            courtyards += parts.len();
            // Every end of a line or arc must meet exactly one other.
            let ends: Vec<_> = parts.iter().filter(|(_, n)| matches!(n.key(), "fp_line" | "fp_arc"))
                .flat_map(|(i, n)| ["start", "end"].into_iter().filter_map(|k| Some((*i, n.xy(k)?)))).collect();
            let near = |a: XY, b: XY| (a[0] - b[0]).hypot(a[1] - b[1]) < 0.005;
            if let Some((i, _)) = ends.iter().find(|(_, p)| ends.iter().filter(|(_, q)| near(*p, *q)).count() != 2) {
                say(true, format!("The courtyard on {side} is not a closed outline"), Some(id(0, *i)));
            }
        }
        if courtyards == 0 && !attr("allow_missing_courtyard") {
            say(false, "There is no courtyard".into(), None);
        }
        out
    }

    fn fields(&self, cell: &Sexpr, at: Option<u64>) -> Vec<Field> {
        use FieldKind::*;
        let Some(at) = at else {
            let head = [field(cell, "Name", &[], 0, Text), field(cell, "Description", &["descr"], 0, Text), field(cell, "Tags", &["tags"], 0, Text)];
            let taken = |p: &&Sexpr| p.arg(0) != "Description" || cell.get("descr").is_none();
            let props = cell.all("property").filter(taken).map(|p| Field {
                label: p.arg(0),
                path: vec!["property:"],
                index: 1,
                kind: Text,
                value: p.arg(1),
            });
            const TYPES: &[&str] = &["smd", "through_hole"];
            let word = |l, w, group| field(cell, l, &["attr"], 0, Word(w, group));
            let settings = [
                word("SMD", "smd", TYPES),
                word("Through hole", "through_hole", TYPES),
                word("Not in schematic", "board_only", &[]),
                word("Not in position files", "exclude_from_pos_files", &[]),
                word("Not in BOM", "exclude_from_bom", &[]),
                word("No courtyard", "allow_missing_courtyard", &[]),
                word("Do not populate", "dnp", &[]),
                field(cell, "Clearance", &["clearance"], 0, Optional),
                field(cell, "Mask margin", &["solder_mask_margin"], 0, Optional),
                field(cell, "Paste margin", &["solder_paste_margin"], 0, Optional),
                field(cell, "Zone connection", &["zone_connect"], 0, Named(CONNECTION)),
            ];
            return head.into_iter().flatten().chain(props).chain(settings.into_iter().flatten()).collect();
        };
        let Some(n) = super::library::node(cell, at) else { return vec![] };
        let f = |l: &str, p: &[&'static str], i, k| field(n, l, p, i, k);
        let xy = [f("X", &["at"], 0, Number), f("Y", &["at"], 1, Number), f("Angle", &["at"], 2, Number)];
        let mut out: Vec<Option<Field>> = Vec::new();
        match n.key() {
            "pad" => {
                out.extend([f("Number", &[], 0, Text), f("Type", &[], 1, Choice(PAD_TYPES))]);
                if PAD_SHAPES.contains(&n.arg(2).as_str()) {
                    out.push(f("Shape", &[], 2, Choice(PAD_SHAPES)));
                }
                out.extend(xy);
                out.extend([f("Width", &["size"], 0, Number), f("Height", &["size"], 1, Number)]);
                if n.arg(2) == "roundrect" {
                    out.push(f("Corner ratio", &["roundrect_rratio"], 0, Number));
                }
                match n.get("drill").map(|d| d.arg(0)) {
                    Some(o) if o == "oval" => {
                        out.push(f("Slot width", &["drill"], 1, Number));
                        out.push(f("Slot height", &["drill"], 2, Number));
                    }
                    Some(_) => out.push(f("Drill", &["drill"], 0, Number)),
                    None => {}
                }
                out.extend([
                    f("Clearance", &["clearance"], 0, Optional),
                    f("Mask margin", &["solder_mask_margin"], 0, Optional),
                    f("Paste margin", &["solder_paste_margin"], 0, Optional),
                    f("Zone connection", &["zone_connect"], 0, Named(CONNECTION)),
                    f("Thermal gap", &["thermal_gap"], 0, Optional),
                    f("Thermal spoke", &["thermal_bridge_width"], 0, Optional),
                    f("Length in package", &["die_length"], 0, Optional),
                ]);
                out.extend(PAD_LAYERS.iter().map(|l| f(l, &["layers"], 0, Word(l, &[]))));
            }
            "model" => {
                out.push(f("Path", &[], 0, Text));
                for (l, k) in [("Offset", "offset"), ("Scale", "scale"), ("Rotation", "rotate")] {
                    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                        out.push(f(&format!("{l} {axis}"), &[k, "xyz"], i, Number));
                    }
                }
                out.push(f("Hidden", &["hide"], 0, Flag));
            }
            "fp_text" | "property" => {
                if n.key() == "property" && !OWN_FIELDS.contains(&n.arg(0).as_str()) {
                    out.push(f("Name", &[], 0, Text));
                }
                out.push(f("Text", &[], 1, Text));
                out.extend(xy);
                out.extend([
                    f("Layer", &["layer"], 0, Choice(LAYERS)),
                    f("Text height", &["effects", "font", "size"], 0, Number),
                    f("Text width", &["effects", "font", "size"], 1, Number),
                    f("Thickness", &["effects", "font", "thickness"], 0, Number),
                    f("Hidden", &["hide"], 0, Flag),
                ]);
            }
            "dimension" => {
                let setting = |(key, value): (&str, String)| {
                    let choices = Dimension::choices(key);
                    let kind = if choices.is_empty() { Text } else { Choice(choices) };
                    Some(Field { label: key.into(), path: vec![DIMENSION], index: 0, kind, value })
                };
                out.extend(Dimension::read(n).into_iter().flat_map(|d| d.properties()).map(setting));
                out.push(f("Layer", &["layer"], 0, Choice(LAYERS)));
            }
            _ => {
                for (l, k) in [("Start", "start"), ("Mid", "mid"), ("End", "end"), ("Centre", "center")] {
                    out.push(f(&format!("{l} X"), &[k], 0, Number));
                    out.push(f(&format!("{l} Y"), &[k], 1, Number));
                }
                for (l, k) in [("Major radius", "major_radius"), ("Minor radius", "minor_radius"), ("Rotation", "rotation_angle"), ("Start angle", "start_angle"), ("End angle", "end_angle")] {
                    out.push(f(l, &[k], 0, Number));
                }
                out.push(f("Line width", &["stroke", "width"], 0, Number).or_else(|| f("Line width", &["width"], 0, Number)));
                if n.get("stroke").is_some() {
                    out.push(f("Line style", &["stroke", "type"], 0, super::library::LINES));
                }
                out.push(f("Layer", &["layer"], 0, Choice(LAYERS)));
                if matches!(n.key(), "fp_rect" | "fp_circle" | "fp_poly" | "fp_ellipse") {
                    out.push(f("Filled", &["fill"], 0, Flag));
                }
            }
        }
        out.into_iter().flatten().collect()
    }

    fn settle(&self, before: &Sexpr, after: &mut Sexpr) {
        // The text of a dimension is on its layer and goes by its identity.
        for d in after.items_mut().iter_mut().filter(|n| n.key() == "dimension") {
            let own: Vec<Sexpr> = ["layer", "uuid"].iter().filter_map(|k| d.get(k).cloned()).collect();
            if let Some(t) = d.get_mut("gr_text") {
                own.into_iter().filter(|n| t.get(n.key()).is_some_and(|o| o != n)).collect::<Vec<_>>().into_iter().for_each(|n| t.set(n));
            }
        }
        let pads = |c: &Sexpr| c.all("pad").map(|p| p.arg(1)).collect::<Vec<_>>();
        if pads(before) == pads(after) {
            return;
        }
        // A pad turned into another type needs that type's layers, and a hole or none.
        let before: Vec<Sexpr> = before.all("pad").cloned().collect();
        let count = after.all("pad").count();
        for (i, p) in after.items_mut().iter_mut().filter(|n| n.key() == "pad").enumerate() {
            if count != before.len() || before[i].arg(1) == p.arg(1) {
                continue;
            }
            let hole = p.arg(1).ends_with("thru_hole");
            let layers: &[&str] = if hole { &["*.Cu", "*.Mask"] } else if p.arg(1) == "smd" { &["F.Cu", "F.Mask", "F.Paste"] } else { &["F.Cu", "F.Mask"] };
            p.set(list("layers", layers.iter().map(|l| quote(l))));
            if !hole {
                p.items_mut().retain(|n| n.key() != "drill");
            } else if p.get("drill").is_none() {
                let least = p.xy("size").map_or(1., |s| s[0].min(s[1]));
                // After `size`, where KiCad writes it.
                let at = p.items().iter().position(|n| n.key() == "size").map_or(p.items().len(), |i| i + 1);
                p.items_mut().insert(at, list("drill", [num((least * 0.6 * 100.).round() / 100.)]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::library::{hit, node, node_mut, set_field, transform};
    use std::path::Path;

    const FP: &str = r#"(footprint "T" (version 20260206) (layer "F.Cu") (fp_line (start -2 -2) (end 2 -2) (stroke (width 0.12) (type solid)) (layer "F.SilkS")) (pad "1" smd rect (at -1 0) (size 1 2) (layers "F.Cu" "F.Mask")) (pad "2" smd rect (at 1 0 90) (size 1 2) (layers "F.Cu" "F.Mask")) (model "x.step" (offset (xyz 0 0 0))))"#;
    const UNIT: Unit = Unit { number: 1, style: 1 };

    fn doc() -> LibDoc {
        LibDoc::from_text(Path::new("t.kicad_mod"), FP).unwrap()
    }

    fn pad(d: &LibDoc, at: XY) -> Option<u64> {
        hit(&FootprintKind.draw(d, d.cell(0).unwrap(), UNIT), at, 0.01)
    }

    #[test]
    fn pad_numbers_share_the_pad_id_but_not_its_selection_colour() {
        let d = doc();
        let items = FootprintKind.draw(&d, d.cell(0).unwrap(), UNIT);
        let id = pad(&d, [-1., 0.]).unwrap();
        assert!(items.iter().any(|i| i.id == id && i.layer == crate::canvas::PAD_NUMBER_LAYER
            && matches!(&i.shape, Shape::Text(_, n, _, _) if n == "1")));
    }

    #[test]
    fn a_footprint_in_a_library_wrapper_keeps_it() {
        let text = format!("(kicad_footprint_lib (version 20261031) (generator \"t\") {FP})");
        let mut d = LibDoc::from_text(Path::new("t.kicad_mod"), &text).unwrap();
        let (cell, name) = d.parts().remove(0);
        assert_eq!((d.parts().len(), name.as_str()), (1, "T"));
        d.edit(&FootprintKind, cell, |c| Ok(FootprintKind.create(c, Tool::Pin, &[[3., 0.]], UNIT, ""))).unwrap();
        let again = LibDoc::from_text(Path::new("t.kicad_mod"), &d.text()).unwrap();
        assert!(again.text().starts_with("(kicad_footprint_lib"));
        assert_eq!(again.cell(cell).unwrap().all("pad").count(), 3);
        assert!(LibDoc::from_text(Path::new("t.kicad_mod"), "(kicad_footprint_lib (version 1))").is_err());
    }

    #[test]
    fn a_dimension_is_drawn_and_has_its_settings() {
        let shape = dimensions::Style::default().start(dimensions::Kind::Aligned, "F.Fab", [-2., 2.]).drawn([2., 2.], Some([0., 5.]));
        let node = shape.node("F.Fab", list("uuid", [quote("u")]));
        let text = FP.replacen("(model", &format!("{} (model", node.compact()), 1);
        let d = LibDoc::from_text(Path::new("t.kicad_mod"), &text).unwrap();
        let cell = d.cell(0).unwrap();
        let bar = pad(&d, [-1., 5.]).unwrap();
        assert_eq!(super::super::library::node(cell, bar).unwrap().key(), "dimension");
        let fields = FootprintKind.fields(cell, Some(bar));
        let value = |label: &str| fields.iter().find(|f| f.label == label).map(|f| f.value.clone());
        assert_eq!((value("Text place").as_deref(), value("Layer").as_deref()), (Some("outside"), Some("F.Fab")));
        assert!(super::super::library::anchor(super::super::library::node(cell, bar).unwrap()) == Some([-2., 2.]));
        // Its text follows it to another layer.
        let mut d = d;
        let f = fields.iter().find(|f| f.label == "Layer").unwrap().clone();
        d.edit(&FootprintKind, 0, |c| set_field(node_mut(c, bar).unwrap(), &f, "F.SilkS")).unwrap();
        assert_eq!(super::super::library::node(d.cell(0).unwrap(), bar).unwrap().at(&["gr_text", "layer"]).unwrap().arg(0), "F.SilkS");
    }

    #[test]
    fn a_dimension_is_drawn_moved_turned_and_set() {
        use super::super::library::{mirror, spin};
        let mut d = doc();
        let make = |d: &mut LibDoc, kind, p: &[XY]| d.edit(&FootprintKind, 0, |c| Ok(FootprintKind.create(c, Tool::Dimension(kind), p, UNIT, "F.Fab"))).unwrap();
        assert_eq!(make(&mut d, dimensions::Kind::Leader, &[[1., 1.], [1., 1.]]), None);
        for kind in dimensions::Kind::ALL {
            let p: &[XY] = &[[-2., 2.], [2., 2.], [0., 5.]];
            let made = make(&mut d, kind, &p[..Tool::Dimension(kind).points().unwrap()]).unwrap();
            assert_eq!(Dimension::read(node(d.cell(0).unwrap(), made).unwrap()).unwrap().kind, kind);
        }
        assert_eq!(d.cell(0).unwrap().items().last().unwrap().key(), "model");
        let bar = pad(&d, [-1., 5.]).unwrap();
        let of = |d: &LibDoc| Dimension::read(node(d.cell(0).unwrap(), bar).unwrap()).unwrap();
        let was = of(&d);
        let near = |a: XY, b: XY| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-5;
        let mut change = |f: &dyn Fn(&mut Sexpr)| {
            d.edit(&FootprintKind, 0, |c| Ok(f(node_mut(c, bar).unwrap()))).unwrap();
            of(&d)
        };
        // Its text goes with it.
        let now = change(&|n| transform(n, &|[x, y]| [x + 1., y + 2.], 0.));
        assert!(near(now.start, [-1., 4.]) && near(now.words.at, [was.words.at[0] + 1., was.words.at[1] + 2.]));
        let now = change(&|n| transform(n, &|p| spin(p, [0., 0.], 90.), 90.));
        assert!(near(now.start, [4., 1.]) && now.words.angle == 90., "{now:?}");
        let now = change(&|n| mirror(n, [0., 0.], false));
        assert!(near(now.start, [-4., 1.]) && now.bar().0[0] < -4., "{now:?}");
        let set = |label: &'static str, value: &'static str| Field { label: label.into(), path: vec![DIMENSION], index: 0, kind: FieldKind::Text, value: value.into() };
        let now = change(&|n| set_field(n, &set("Text height", ""), "2").unwrap());
        assert_eq!(now.words.size, [2., 2.]);
        assert_eq!(change(&|n| set_field(n, &set("Prefix", ""), "~").unwrap()).words.text, "~4");
        assert!(set_field(node_mut(&mut d.cell(0).unwrap().clone(), bar).unwrap(), &set("Net", ""), "GND").is_err());
    }

    #[test]
    fn a_turned_pad_is_picked_where_it_is_drawn() {
        let d = doc();
        assert!(pad(&d, [1.9, 0.]).is_some());
        assert!(pad(&d, [1., 0.9]).is_none());
        assert!(pad(&d, [-1., 0.9]).is_some());
    }

    #[test]
    fn a_new_pad_copies_the_last_and_goes_before_the_model() {
        let mut d = doc();
        let made = d.edit(&FootprintKind, 0, |c| Ok(FootprintKind.create(c, Tool::Pin, &[[3., 0.]], UNIT, "F.SilkS"))).unwrap();
        let n = node(d.cell(0).unwrap(), made.unwrap()).unwrap();
        assert!(n.compact().starts_with(r#"(pad "3" smd rect (at 3 0 90) (size 1 2) (layers "F.Cu" "F.Mask") (uuid ""#));
        assert_eq!(d.cell(0).unwrap().items().last().unwrap().key(), "model");
    }

    #[test]
    fn changing_a_pads_type_brings_its_layers_and_hole() {
        let mut d = doc();
        let p = pad(&d, [-1., 0.]).unwrap();
        let kind = |d: &LibDoc| FootprintKind.fields(d.cell(0).unwrap(), Some(p)).remove(1);
        let f = kind(&d);
        d.edit(&FootprintKind, 0, |c| set_field(node_mut(c, p).unwrap(), &f, "thru_hole")).unwrap();
        let n = node(d.cell(0).unwrap(), p).unwrap().compact();
        assert_eq!(n, r#"(pad "1" thru_hole rect (at -1 0) (size 1 2) (drill 0.6) (layers "*.Cu" "*.Mask"))"#);
        let f = kind(&d);
        d.edit(&FootprintKind, 0, |c| set_field(node_mut(c, p).unwrap(), &f, "smd")).unwrap();
        assert!(node(d.cell(0).unwrap(), p).unwrap().get("drill").is_none());
    }

    #[test]
    fn attributes_layers_and_margins_come_and_go() {
        let mut d = doc();
        let set = |d: &mut LibDoc, at: Option<u64>, label: &str, value: &str| {
            let f = FootprintKind.fields(d.cell(0).unwrap(), at).into_iter().find(|f| f.label == label).unwrap();
            d.edit(&FootprintKind, 0, |c| set_field(match at { Some(i) => node_mut(c, i).unwrap(), None => c }, &f, value)).unwrap();
        };
        set(&mut d, None, "SMD", "yes");
        set(&mut d, None, "Not in BOM", "yes");
        set(&mut d, None, "Through hole", "yes");
        assert_eq!(d.cell(0).unwrap().get("attr").unwrap().compact(), "(attr exclude_from_bom through_hole)");
        set(&mut d, None, "Zone connection", "solid");
        set(&mut d, None, "Clearance", "0.2");
        set(&mut d, None, "Zone connection", "from zone");
        let c = d.cell(0).unwrap();
        assert!(c.get("zone_connect").is_none() && c.get("clearance").unwrap().arg(0) == "0.2");
        let p = pad(&d, [-1., 0.]).unwrap();
        set(&mut d, Some(p), "F.Paste", "yes");
        let n = node(d.cell(0).unwrap(), p).unwrap();
        assert_eq!(n.get("layers").unwrap().compact(), r#"(layers "F.Cu" "F.Mask" "F.Paste")"#);
    }

    #[test]
    fn checks_find_an_open_courtyard_and_a_missing_hole() {
        let mut d = doc();
        let texts = |d: &LibDoc| FootprintKind.check(d.cell(0).unwrap()).into_iter().map(|p| p.text).collect::<Vec<_>>();
        assert_eq!(texts(&d), ["There is no courtyard"]);
        let draw = |d: &mut LibDoc, tool, p: &[XY]| {
            d.edit(&FootprintKind, 0, |c| Ok(FootprintKind.create(c, tool, p, UNIT, "F.CrtYd"))).unwrap();
        };
        draw(&mut d, Tool::Line, &[[-3., -3.], [3., -3.], [3., 3.]]);
        assert_eq!(texts(&d), ["The courtyard on F.CrtYd is not a closed outline"]);
        draw(&mut d, Tool::Line, &[[3., 3.], [-3., 3.], [-3., -3.]]);
        assert!(texts(&d).is_empty());
        let made = d.cell(0).unwrap().all("fp_line").last().unwrap().compact();
        assert!(made.contains("(width 0.05)") && made.contains(r#"(layer "F.CrtYd")"#));
    }

    #[test]
    fn a_mirrored_pad_covers_the_mirror_of_what_it_covered() {
        let text = r#"(footprint "T" (pad "1" smd roundrect (at 2 1 30) (size 2 1) (drill (offset 0.3 0.2)) (layers "F.Cu") (roundrect_rratio 0) (chamfer_ratio 0.4) (chamfer top_left)))"#;
        let d = LibDoc::from_text(Path::new("t.kicad_mod"), text).unwrap();
        let mut m = d.cell(0).unwrap().clone();
        let points = |c: &Sexpr| match &FootprintKind.draw(&d, c, UNIT)[0].shape {
            Shape::Polygon(p, _) => {
                let mut p: Vec<_> = p.iter().map(|p| p.map(|v| (v * 1e6).round() as i64)).collect();
                p.sort();
                p.dedup();
                p
            }
            _ => panic!(),
        };
        for vertical in [false, true] {
            let mut want: Vec<_> = points(&m).iter().map(|[x, y]| if vertical { [*x, -y] } else { [-x, *y] }).collect();
            want.sort();
            crate::editors::library::mirror(node_mut(&mut m, id(0, 2)).unwrap(), [0., 0.], vertical);
            assert_eq!(points(&m), want);
        }
    }

    #[test]
    fn moving_leaves_the_model_and_other_items_alone() {
        let mut d = doc();
        let p = pad(&d, [-1., 0.]).unwrap();
        let before = d.text();
        d.edit(&FootprintKind, 0, |c| {
            transform(node_mut(c, p).unwrap(), &|[x, y]| [x + 0.1, y - 0.1], 0.);
            Ok(())
        })
        .unwrap();
        let after = d.text();
        let changed: Vec<_> = before.lines().zip(after.lines()).filter(|(a, b)| a != b).collect();
        assert_eq!(changed, [("\t\t(at -1 0)", "\t\t(at -0.9 -0.1)")]);
    }
}
