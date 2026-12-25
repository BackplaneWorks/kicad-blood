//! Symbol library format (`.kicad_sym`): drawing, tools and fields for `library::LibraryEditor`.
use super::{
    library::{Field, FieldKind, Kind, LibDoc, Pen, Problem, Tool, Unit, effects, field, font, id, number, shape_nodes, stroke_width},
    sexpr::{Sexpr, atom, list, num, quote},
};
use crate::canvas::{Item, Shape, XY};

const BODY: u32 = 0xe05252ff;
const FILL: u32 = 0x3a3520ff;
const PIN: u32 = 0xe05252ff;
const NAME: u32 = 0x4ec9b0ff;
const NUMBER: u32 = 0xd99a9aff;
const FIELD: u32 = 0x7fb2e5ff;
const HIDDEN: u32 = 0x64748bff;
const DEFAULT_STROKE: f64 = 0.1524;

pub const PIN_TYPES: &[&str] = &[
    "input", "output", "bidirectional", "tri_state", "passive", "free", "unspecified", "power_in", "power_out",
    "open_collector", "open_emitter", "no_connect",
];
pub const PIN_SHAPES: &[&str] = &[
    "line", "inverted", "clock", "inverted_clock", "input_low", "clock_low", "output_low", "edge_clock_high",
    "non_logic",
];

/// Fields every symbol and footprint has.
pub const OWN_FIELDS: &[&str] = &["Reference", "Value", "Footprint", "Datasheet", "Description"];

pub struct SymbolKind;

/// The unit and body style in a child symbol's name, `LM358_2_1`.
pub fn unit_of(child: &Sexpr) -> Option<Unit> {
    let name = child.arg(0);
    let mut end = name.rsplitn(3, '_');
    let (style, number) = (end.next()?.parse().ok()?, end.next()?.parse().ok()?);
    end.next()?;
    Some(Unit { number, style })
}

/// Style zero is common to every body. Modern libraries also record names
/// for styles whose geometry is still empty.
pub fn style_count(cell: &Sexpr) -> u32 {
    let declared = cell.get("body_styles").map_or(1, |s| {
        if s.arg(0) == "demorgan" { 2 } else { s.items().len().saturating_sub(1) as u32 }
    });
    cell.all("symbol").filter_map(unit_of).map(|u| u.style).max().unwrap_or(1).max(declared).max(1)
}

/// Clone every standard unit, including unit zero (common to all units),
/// but keep style-zero items shared. This is one undoable symbol edit.
pub fn add_alternate(cell: &mut Sexpr, legacy: bool) -> Result<(), String> {
    if cell.key() != "symbol" || cell.items().len() < 2 {
        return Err("Select a symbol first".into());
    }
    if cell.get("extends").is_some() {
        return Err("Create the alternate body on the base symbol".into());
    }
    if style_count(cell) > 1 {
        return Err("This symbol already has an alternate body".into());
    }
    let name = cell.arg(0);
    let copies: Vec<_> = cell.all("symbol").filter_map(|child| {
        let u = unit_of(child).filter(|u| u.style == 1)?;
        let mut copy = child.clone();
        copy.items_mut()[1] = quote(&format!("{name}_{}_2", u.number));
        for item in copy.items_mut() {
            if let Some(id) = item.get_mut("uuid") {
                *id = list("uuid", [super::library::uuid()]);
            }
        }
        Some(copy)
    }).collect();
    // KiCad >= 20250827 prunes drawings outside the declared style count.
    let styles = list("body_styles", [atom("demorgan")]);
    if let Some(old) = cell.get_mut("body_styles") {
        *old = styles;
    } else if !legacy {
        let pos = if cell.get("power").is_some() { 3 } else { 2 };
        cell.items_mut().insert(pos, styles);
    }
    if copies.is_empty() {
        cell.items_mut().push(list("symbol", [quote(&format!("{name}_1_2"))]));
    }
    let at = cell.items().iter().rposition(|c| c.key() == "symbol").map(|i| i + 1);
    if let Some(at) = at {
        cell.items_mut().splice(at..at, copies);
    }
    Ok(())
}

pub fn unit_count(cell: &Sexpr) -> u32 {
    cell.all("symbol").filter_map(unit_of).map(|u| u.number).max().unwrap_or(1).max(1)
}

pub fn units(doc: &LibDoc, cell: &Sexpr) -> u32 {
    if cell.get("extends").is_some() { doc.base(cell).map_or(1, |b| unit_count(&b)) } else { unit_count(cell) }
}

fn property(name: &str, value: &str, at: XY, hide: bool) -> Sexpr {
    let mut p = list("property", [quote(name), quote(value), list("at", [num(at[0]), num(at[1]), num(0.)])]);
    if hide {
        p.set(list("hide", [atom("yes")]));
    }
    p.set(font(1.27));
    p
}

pub fn blank(name: &str) -> Sexpr {
    let yes = |k| list(k, [atom("yes")]);
    list(
        "symbol",
        [
            quote(name),
            list("exclude_from_sim", [atom("no")]),
            yes("in_bom"),
            yes("on_board"),
            property("Reference", "U", [0., 2.54], false),
            property("Value", name, [0., -2.54], false),
            property("Footprint", "", [0., 0.], true),
            property("Datasheet", "", [0., 0.], true),
            property("Description", "", [0., 0.], true),
        ],
    )
}

fn draw_pin(pen: &mut Pen, key: u64, n: &Sexpr, offset: f64, hide_names: bool, hide_numbers: bool) {
    let Some(at) = n.xy("at").map(|p| pen.flip(p)) else { return };
    let angle = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
    let len = n.get("length").and_then(|l| l.num(0)).unwrap_or(2.54);
    let (s, c) = angle.to_radians().sin_cos();
    // `along` runs from the wire end towards the body, `side` to its left on screen.
    let place = |along: f64, side: f64| [at[0] + along * c - side * s, at[1] - along * s - side * c];
    let hidden = n.flag("hide");
    let tint = |on: u32| if hidden { HIDDEN } else { on };
    let line = |pen: &mut Pen, a: XY, b: XY| pen.push(key, tint(PIN), Shape::Line(a, b, DEFAULT_STROKE));
    let shape = n.arg(1);
    let bubble = matches!(shape.as_str(), "inverted" | "inverted_clock");
    let r = 0.635;
    line(pen, at, place(if bubble { len - 2. * r } else { len }, 0.));
    pen.push(key, tint(PIN), Shape::Circle(at, 0.25, 0.05));
    if bubble {
        pen.push(key, tint(PIN), Shape::Circle(place(len - r, 0.), r, DEFAULT_STROKE));
    }
    if matches!(shape.as_str(), "clock" | "inverted_clock" | "clock_low" | "edge_clock_high") {
        line(pen, place(len, r), place(len + 2. * r, 0.));
        line(pen, place(len + 2. * r, 0.), place(len, -r));
    }
    // Low markers lean on the upper side of the line whichever way the pin points.
    let up = if (90. ..270.).contains(&angle.rem_euclid(360.)) { -1. } else { 1. };
    match shape.as_str() {
        "input_low" | "clock_low" => {
            line(pen, place(len - 2. * r, 0.), place(len - 2. * r, 2. * r * up));
            line(pen, place(len - 2. * r, 2. * r * up), place(len, 0.));
        }
        "output_low" => line(pen, place(len, 2. * r * up), place(len - 2. * r, 0.)),
        "non_logic" => {
            line(pen, place(len - r, -r), place(len + r, r));
            line(pen, place(len - r, r), place(len + r, -r));
        }
        _ => {}
    }
    if n.arg(0) == "no_connect" {
        let k = 0.4;
        line(pen, [at[0] - k, at[1] - k], [at[0] + k, at[1] + k]);
        line(pen, [at[0] - k, at[1] + k], [at[0] + k, at[1] - k]);
    }
    // A hidden, zero-length power pin sits on the power glyph. Its labels
    // would obscure that drawing. Keep the selectable ring and the pin table.
    if hidden && len == 0. { return; }
    let upright = if (c.abs()) < 0.5 { 90. } else { 0. };
    let label = |k: &str| {
        let l = n.get(k)?;
        let h = l.at(&["effects", "font", "size"]).and_then(|s| s.num(0)).unwrap_or(1.27);
        Some((l.arg(0), h)).filter(|(t, h)| !t.is_empty() && t != "~" && *h > 0.)
    };
    let above = |h: f64| (h / 2. + 0.25) * up;
    if let (false, Some((text, h))) = (hide_names, label("name")) {
        if offset > 0. {
            // Text reads left to right (or bottom to top), so a pin pointing left or down ends at its body.
            let forward = matches!(angle.rem_euclid(360.) as i32, 0..90 | 90..180);
            let side = if forward { "left" } else { "right" };
            pen.text(key, tint(NAME), place(len + offset, 0.), &text, h, upright, &[side]);
        } else {
            pen.text(key, tint(NAME), place(len / 2., above(h)), &text, h, upright, &[]);
        }
    }
    if let (false, Some((text, h))) = (hide_numbers, label("number")) {
        let side = if offset > 0. || hide_names { above(h) } else { -above(h) };
        pen.text(key, tint(NUMBER), place(len / 2., side), &text, h, upright, &[]);
    }
}

fn draw_units(pen: &mut Pen, cell: &Sexpr, unit: Unit, own: bool, heavy: f64) {
    let names = cell.get("pin_names");
    let offset = names.and_then(|n| n.get("offset")).and_then(|o| o.num(0)).unwrap_or(0.508);
    let hide_names = names.is_some_and(|n| n.flag("hide"));
    let hide_numbers = cell.get("pin_numbers").is_some_and(|n| n.flag("hide"));
    let shown = |a: u32, b: u32| a == 0 || a == b;
    let parts: Vec<_> = cell
        .items()
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.key() == "symbol" && unit_of(c).is_some_and(|u| shown(u.number, unit.number) && shown(u.style, unit.style))
        })
        .collect();
    // Filled bodies go under everything, then graphics, then pins.
    for pass in 0..3 {
        for (outer, part) in &parts {
            for (inner, n) in part.items().iter().enumerate() {
                let key = if own { id(*outer, inner) } else { 0 };
                let filled = n.at(&["fill", "type"]).is_some_and(|t| matches!(t.arg(0).as_str(), "background" | "color"));
                match n.key() {
                    "" | "unit_name" => {}
                    "pin" if pass == 2 => draw_pin(pen, key, n, offset, hide_names, hide_numbers),
                    "text" if pass == 2 => {
                        let hide = effects(n).2;
                        let Some(at) = n.xy("at").map(|p| pen.flip(p)) else { continue };
                        let angle = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.) / 10.;
                        let own = n.at(&["effects", "font"]).and_then(crate::engine::picked);
                        pen.words((key, if hide { HIDDEN } else { own.unwrap_or(BODY) }), at, n, &n.arg(0), angle, heavy);
                    }
                    "pin" | "text" => {}
                    _ if pass == usize::from(!filled) => {
                        let w = stroke_width(n).filter(|w| *w > 0.).unwrap_or(DEFAULT_STROKE);
                        let own = |k| n.get(k).and_then(crate::engine::picked);
                        let line = own("stroke").unwrap_or(BODY);
                        let fill = n.at(&["fill", "type"]).and_then(|t| match t.arg(0).as_str() {
                            "background" => Some(FILL),
                            "outline" => Some(line),
                            "color" => own("fill"),
                            _ => None,
                        });
                        let first = pen.items.len();
                        pen.graphic(key, n, line, fill, w);
                        if let Some(kind) = n.at(&["fill", "type"]).map(|t| t.arg(0))
                            && matches!(kind.as_str(), "hatch" | "reverse_hatch" | "cross_hatch")
                        {
                            // Open polylines are a series of line segments. Close
                            // only their fill, leaving the stroke as drawn.
                            let polygon;
                            let outline = match &pen.items[first..] {
                                [item] if matches!(item.shape, Shape::Polygon(..) | Shape::Circle(..)) => &item.shape,
                                lines if n.key() == "polyline" && lines.len() >= 2 => {
                                    let mut pts: Vec<_> = lines.iter().filter_map(|i| match i.shape {
                                        Shape::Line(a, ..) => Some(a),
                                        _ => None,
                                    }).collect();
                                    if let Shape::Line(_, b, _) = lines.last().unwrap().shape {
                                        pts.push(b);
                                    }
                                    polygon = Shape::Polygon(pts.into(), w);
                                    &polygon
                                }
                                _ => continue,
                            };
                            let lines = crate::engine::symbol_hatch(&kind, outline, own("fill").unwrap_or(line));
                            pen.dash(first, n);
                            for (shape, color) in lines {
                                pen.push(key, color, shape);
                            }
                        } else {
                            pen.dash(first, n);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The child symbol new items of this unit go in, made if the symbol has none.
pub fn holder(cell: &mut Sexpr, unit: Unit) -> usize {
    let name = format!("{}_{}_{}", cell.arg(0), unit.number, unit.style);
    let found = cell.items().iter().position(|c| c.key() == "symbol" && unit_of(c) == Some(unit));
    found.unwrap_or_else(|| {
        // Units sit before `embedded_fonts`, which KiCad writes last.
        let at = cell.items().iter().position(|c| c.key() == "embedded_fonts").unwrap_or(cell.items().len());
        cell.items_mut().insert(at, list("symbol", [quote(&name)]));
        at
    })
}

fn style(width: f64, fill: &str) -> [Sexpr; 2] {
    [
        list("stroke", [list("width", [num(width)]), list("type", [atom("default")])]),
        list("fill", [list("type", [atom(fill)])]),
    ]
}

fn xy(key: &str, p: XY) -> Sexpr {
    list(key, p.map(num))
}

/// One past the highest whole pin or pad number in use.
pub fn next_number<'a>(used: impl Iterator<Item = &'a Sexpr>) -> String {
    let top = used.filter_map(|n| n.arg(0).parse::<u32>().ok()).max().unwrap_or(0);
    (top + 1).to_string()
}

/// A passive pin that points right, with the usual sizes.
pub fn new_pin(number: &str, at: XY) -> Sexpr {
    let label = |k: &str, t: &str| list(k, [quote(t), font(1.27)]);
    list("pin", [
        atom("passive"), atom("line"), list("at", [num(at[0]), num(at[1]), num(0.)]), list("length", [num(2.54)]),
        label("name", ""), label("number", number),
    ])
}

pub fn pin_fields(n: &Sexpr) -> Vec<Field> {
    use FieldKind::*;
    let f = |l: &str, p: &[&'static str], i, k| field(n, l, p, i, k);
    [
        f("Number", &["number"], 0, Text),
        f("Name", &["name"], 0, Text),
        f("Type", &[], 0, Choice(PIN_TYPES)),
        f("Shape", &[], 1, Choice(PIN_SHAPES)),
        f("X", &["at"], 0, Number),
        f("Y", &["at"], 1, Number),
        f("Angle", &["at"], 2, Choice(&["0", "90", "180", "270"])),
        f("Length", &["length"], 0, Number),
        f("Number size", &["number", "effects", "font", "size"], 0, Number),
        f("Name size", &["name", "effects", "font", "size"], 0, Number),
        f("Hidden", &["hide"], 0, Flag),
    ].into_iter().flatten().collect()
}

impl Kind for SymbolKind {
    fn tools(&self) -> &'static [(Tool, &'static str, &'static str)] {
        &[
            (Tool::Select, "Select", "Esc"),
            (Tool::Pin, "Pin", "P"),
            (Tool::Line, "Line", "L"),
            (Tool::Rect, "Rectangle", "B"),
            (Tool::Circle, "Circle", "C"),
            (Tool::Arc, "Arc", "A"),
            (Tool::Curve, "Curve", "J"),
            (Tool::Ellipse, "Ellipse", "E"),
            (Tool::EllipseArc, "Elliptical arc", "I"),
            (Tool::Polygon, "Polygon", "G"),
            (Tool::Text, "Text", "T"),
            (Tool::Number, "Number pins in order", "U"),
            (Tool::Origin, "Set origin", "O"),
        ]
    }

    fn y(&self) -> f64 {
        -1.
    }

    fn grid(&self) -> f64 {
        1.27
    }

    fn draw(&self, doc: &LibDoc, cell: &Sexpr, unit: Unit) -> Vec<Item> {
        let mut pen = Pen { items: vec![], y: self.y() };
        if cell.get("extends").is_some() {
            // The body belongs to the symbol this is derived from, so it shows but cannot be picked.
            if let Some(base) = doc.base(cell) {
                draw_units(&mut pen, &base, unit, false, doc.heavy());
            }
        } else {
            draw_units(&mut pen, cell, unit, true, doc.heavy());
        }
        for (i, p) in cell.items().iter().enumerate().filter(|(_, n)| n.key() == "property") {
            let Some(at) = p.xy("at").map(|p| pen.flip(p)) else { continue };
            if !effects(p).2 {
                let angle = p.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
                let own = p.at(&["effects", "font"]).and_then(crate::engine::picked);
                pen.words((id(0, i), own.unwrap_or(FIELD)), at, p, &p.arg(1), angle, doc.heavy());
            }
        }
        pen.items
    }

    fn create(&self, cell: &mut Sexpr, tool: Tool, p: &[XY], unit: Unit, _: &str) -> Option<u64> {
        if cell.get("extends").is_some() {
            return None;
        }
        let a = *p.first()?;
        let node = match tool {
            Tool::Pin => {
                let pins = || cell.all("symbol").flat_map(|s| s.all("pin"));
                let number = next_number(pins().filter_map(|p| p.get("number")));
                // Like KiCad, a new pin repeats the last one's type, length and direction.
                let last = pins().last();
                let copy = |k: &str, d: f64| last.and_then(|l| l.get(k)?.num(0)).unwrap_or(d);
                let angle = last.and_then(|l| l.get("at")?.num(2)).unwrap_or(0.);
                let etype = last.map_or("passive".into(), |l| l.arg(0));
                let label = |k: &str, t: &str| list(k, [quote(t), font(1.27)]);
                list(
                    "pin",
                    [
                        atom(&etype),
                        atom("line"),
                        list("at", [num(a[0]), num(a[1]), num(angle)]),
                        list("length", [num(copy("length", 2.54))]),
                        label("name", ""),
                        label("number", &number),
                    ],
                )
            }
            Tool::Line if p.len() > 1 => {
                let pts = list("pts", p.iter().map(|p| xy("xy", *p)));
                list("polyline", std::iter::once(pts).chain(style(0., "none")))
            }
            Tool::Rect if p.len() == 2 => {
                list("rectangle", [xy("start", a), xy("end", p[1])].into_iter().chain(style(0.254, "background")))
            }
            Tool::Circle if p.len() == 2 => {
                let r = (p[1][0] - a[0]).hypot(p[1][1] - a[1]);
                list("circle", [xy("center", a), list("radius", [num(r)])].into_iter().chain(style(0.254, "none")))
            }
            Tool::Arc if p.len() == 3 => {
                let points = [xy("start", a), xy("mid", p[2]), xy("end", p[1])];
                list("arc", points.into_iter().chain(style(0.254, "none")))
            }
            Tool::Curve | Tool::Ellipse | Tool::EllipseArc => {
                let key = match tool {
                    Tool::Curve => "bezier",
                    Tool::Ellipse => "ellipse",
                    _ => "ellipse_arc",
                };
                list(key, shape_nodes(tool, p, self.y())?.into_iter().chain(style(0.254, "none")))
            }
            Tool::Polygon if p.len() > 2 => {
                let pts = list("pts", p.iter().chain([&a]).map(|p| xy("xy", *p)));
                list("polyline", std::iter::once(pts).chain(style(0.254, "background")))
            }
            Tool::Text => list("text", [quote("Text"), list("at", [num(a[0]), num(a[1]), num(0.)]), font(1.27)]),
            _ => return None,
        };
        let outer = holder(cell, unit);
        let parent = &mut cell.items_mut()[outer];
        // KiCad writes a unit's graphics before its pins.
        let at = match tool {
            Tool::Pin => parent.items().len(),
            _ => parent.items().iter().position(|n| n.key() == "pin").unwrap_or(parent.items().len()),
        };
        parent.items_mut().insert(at, node);
        Some(id(outer, at))
    }

    fn holder(&self, cell: &mut Sexpr, unit: Unit) -> usize {
        holder(cell, unit)
    }

    fn rows(&self, cell: &Sexpr) -> Vec<(u64, u32)> {
        let parts = cell.items().iter().enumerate().filter_map(|(o, c)| Some((o, c, unit_of(c).filter(|_| c.key() == "symbol")?)));
        parts
            .flat_map(|(o, c, u)| {
                let pins = c.items().iter().enumerate().filter(|(_, n)| n.key() == "pin");
                pins.map(move |(i, _)| (id(o, i), u.number))
            })
            .collect()
    }

    fn columns(&self) -> &'static [(&'static str, f32)] {
        &[("Number", 70.), ("Name", 150.), ("Type", 110.), ("Shape", 110.), ("X", 70.), ("Y", 70.), ("Angle", 60.), ("Length", 60.), ("Hidden", 60.), ("Number size", 80.), ("Name size", 70.)]
    }

    fn check(&self, cell: &Sexpr) -> Vec<Problem> {
        let mut out = Vec::new();
        let mut say = |error, text: String, id| out.push(Problem { error, text, id });
        let reference = cell.all("property").find(|p| p.arg(0) == "Reference").map(|p| p.arg(1)).unwrap_or_default();
        if reference.is_empty() {
            say(false, "The reference is empty".into(), None);
        } else if reference.ends_with(|c: char| c.is_ascii_digit() || c == '?') {
            say(false, format!("The reference prefix {reference} ends in a digit or ?"), None);
        }
        if cell.get("extends").is_some() {
            return out;
        }
        let pins: Vec<_> = self.rows(cell).into_iter().filter_map(|(id, unit)| {
            let style = unit_of(&cell.items()[(id >> 32) as usize])?.style;
            Some((id, unit, style, super::library::node(cell, id)?))
        }).collect();
        let jumpers = cell.flag("duplicate_pin_numbers_are_jumpers");
        let mut seen: std::collections::HashMap<String, (u32, u32)> = Default::default();
        for &(id, unit, style, pin) in &pins {
            let n = number(pin).unwrap_or_default();
            if let Some(&(u, s)) = seen.get(&n) {
                // The same pin drawn again in the other body style is not a duplicate.
                if !jumpers && !n.is_empty() && (s == style || s == 0 || style == 0) {
                    let place = if u == unit { String::new() } else { format!(" (units {u} and {unit})") };
                    say(true, format!("Pin number {n} is used more than once{place}"), Some(id));
                }
            } else {
                seen.insert(n.clone(), (unit, style));
            }
            let off = |v: f64| ((v / 1.27).round() * 1.27 - v).abs() > 1e-6;
            if pin.xy("at").is_some_and(|p| off(p[0]) || off(p[1])) {
                say(false, format!("Pin {n} is off the 1.27 mm grid, so wires will miss it"), Some(id));
            }
        }
        if cell.get("power").is_some() {
            match &pins[..] {
                [(id, _, _, pin)] => {
                    if !matches!(pin.arg(0).as_str(), "power_in" | "power_out") {
                        say(false, "A power symbol's pin should be a power input or output".into(), Some(*id));
                    }
                }
                pins => say(true, format!("A power symbol should have one pin, not {}", pins.len()), None),
            }
        }
        out
    }

    fn fields(&self, cell: &Sexpr, at: Option<u64>) -> Vec<Field> {
        use FieldKind::*;
        let Some(at) = at else {
            let name = field(cell, "Name", &[], 0, Text);
            let props = cell.all("property").map(|p| Field {
                label: p.arg(0),
                path: vec!["property:"],
                index: 1,
                kind: Text,
                value: p.arg(1),
            });
            let mut settings = vec![
                field(cell, "In BOM", &["in_bom"], 0, Flag),
                field(cell, "On board", &["on_board"], 0, Flag),
                field(cell, "Not simulated", &["exclude_from_sim"], 0, Flag),
            ];
            if cell.get("extends").is_none() {
                settings.extend([
                    field(cell, "Power symbol", &["power"], 0, Named(&[("", "no"), ("global", "global"), ("local", "local")])),
                    field(cell, "Hide pin names", &["pin_names", "hide"], 0, Flag),
                    field(cell, "Hide numbers", &["pin_numbers", "hide"], 0, Flag),
                    field(cell, "Name offset", &["pin_names", "offset"], 0, Optional),
                ]);
            }
            return name.into_iter().chain(props).chain(settings.into_iter().flatten()).collect();
        };
        let Some(n) = super::library::node(cell, at) else { return vec![] };
        let f = |l: &str, p: &[&'static str], i, k| field(n, l, p, i, k);
        let xy = [f("X", &["at"], 0, Number), f("Y", &["at"], 1, Number)];
        let mut out: Vec<Option<Field>> = Vec::new();
        match n.key() {
            "pin" => return pin_fields(n),
            "property" => {
                if !OWN_FIELDS.contains(&n.arg(0).as_str()) {
                    out.push(f("Name", &[], 0, Text));
                }
                out.push(f("Value", &[], 1, Text));
                out.extend(xy);
                out.extend([
                    f("Angle", &["at"], 2, Number),
                    f("Text height", &["effects", "font", "size"], 0, Number),
                    f("Text width", &["effects", "font", "size"], 1, Number),
                    f("Text color", &["effects", "font", "color"], 0, Color),
                    f("Bold", &["effects", "font", "bold"], 0, Flag),
                    f("Italic", &["effects", "font", "italic"], 0, Flag),
                    f("Hidden", &["hide"], 0, Flag),
                ]);
            }
            "text" => {
                out.push(f("Text", &[], 0, Text));
                out.extend(xy);
                out.push(f("Text height", &["effects", "font", "size"], 0, Number));
                out.push(f("Text width", &["effects", "font", "size"], 1, Number));
                out.push(f("Text color", &["effects", "font", "color"], 0, Color));
                out.push(f("Bold", &["effects", "font", "bold"], 0, Flag));
                out.push(f("Italic", &["effects", "font", "italic"], 0, Flag));
            }
            _ => {
                for (l, k) in [("Start", "start"), ("Mid", "mid"), ("End", "end"), ("Centre", "center")] {
                    out.push(f(&format!("{l} X"), &[k], 0, Number));
                    out.push(f(&format!("{l} Y"), &[k], 1, Number));
                }
                out.push(f("Radius", &["radius"], 0, Number));
                for (l, k) in [("Major radius", "major_radius"), ("Minor radius", "minor_radius"), ("Rotation", "rotation_angle"), ("Start angle", "start_angle"), ("End angle", "end_angle")] {
                    out.push(f(l, &[k], 0, Number));
                }
                out.push(f("Line width", &["stroke", "width"], 0, Number));
                if n.get("stroke").is_some() {
                    out.push(f("Line style", &["stroke", "type"], 0, super::library::LINES));
                    out.push(f("Line color", &["stroke", "color"], 0, Color));
                }
                let fills: &'static [&str] = match n.key() {
                    "rectangle" | "circle" | "polyline" => &[
                        "none", "outline", "background", "color", "hatch", "reverse_hatch", "cross_hatch",
                    ],
                    _ => &["none", "outline", "background", "color"],
                };
                out.push(f("Fill", &["fill", "type"], 0, Choice(fills)));
                out.push(f("Fill color", &["fill", "color"], 0, Color));
            }
        }
        out.into_iter().flatten().collect()
    }

    fn settle(&self, before: &Sexpr, after: &mut Sexpr) {
        let (old, new) = (before.arg(0), after.arg(0));
        if old == new || new.is_empty() {
            return;
        }
        for c in after.items_mut().iter_mut().filter(|c| c.key() == "symbol") {
            if let Some(u) = unit_of(c) {
                c.items_mut()[1] = quote(&format!("{new}_{}_{}", u.number, u.style));
            }
        }
        // The Value field follows the name until someone gives it a value of its own.
        for p in after.items_mut().iter_mut().filter(|c| c.key() == "property") {
            if p.arg(0) == "Value" && p.arg(1) == old {
                p.items_mut()[2] = quote(&new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::library::{hit, mirror, node, node_mut, set_field, spin, transform};
    use std::path::Path;

    const LIB: &str = r#"(kicad_symbol_lib (version 20251024) (generator "t") (symbol "A" (property "Reference" "U" (at 0 5.08 0) (effects (font (size 1.27 1.27)))) (property "Value" "A" (at 0 -5.08 0) (effects (font (size 1.27 1.27)))) (symbol "A_0_1" (rectangle (start -5.08 2.54) (end 5.08 -2.54) (stroke (width 0.254) (type default)) (fill (type background)))) (symbol "A_1_1" (pin input line (at -7.62 1.27 0) (length 2.54) (name "~{EN}" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))) (symbol "B" (extends "A") (property "Value" "B" (at 0 0 0) (effects (font (size 1.27 1.27))))))"#;
    const UNIT: Unit = Unit { number: 1, style: 1 };

    fn doc() -> LibDoc {
        LibDoc::from_text(Path::new("t.kicad_sym"), LIB).unwrap()
    }

    #[test]
    fn hatched_body_is_still_one_graphic() {
        for (kind, count) in [("hatch", 3), ("reverse_hatch", 3), ("cross_hatch", 6)] {
            let raw = LIB.replace("type background", &format!("type {kind}"));
            let d = LibDoc::from_text(Path::new("t.kicad_sym"), &raw).unwrap();
            let cell = d.cell(d.parts()[0].0).unwrap();
            let items = SymbolKind.draw(&d, cell, UNIT);
            let body = items.iter().find(|i| matches!(i.shape, Shape::Polygon(..))).unwrap();
            assert_eq!(items.iter().filter(|i| i.id == body.id &&
                matches!(i.shape, Shape::Line(_, _, w) if (w-0.127).abs()<1e-8)).count(), count);
            assert_eq!(hit(&items, [0., 0.], 0.01), Some(body.id));
        }
    }

    #[test]
    fn shapes_have_colors_and_line_styles_of_their_own() {
        let mut d = doc();
        let a = d.parts()[0].0;
        let before = d.text();
        let body = SymbolKind.draw(&d, d.cell(a).unwrap(), UNIT).iter().find(|i| matches!(i.shape, Shape::Polygon(..))).unwrap().id;
        let get = |d: &LibDoc, label: &str| SymbolKind.fields(d.cell(a).unwrap(), Some(body)).into_iter().find(|f| f.label == label).unwrap();
        let set = |d: &mut LibDoc, label: &str, value: &str| {
            let f = get(d, label);
            d.edit(&SymbolKind, a, |c| set_field(node_mut(c, body).unwrap(), &f, value))
        };
        assert_eq!(["Line color", "Fill color", "Line style"].map(|l| get(&d, l).value), ["default"; 3]);
        assert!(set(&mut d, "Fill color", "red").unwrap_err().contains("#RRGGBB"));
        set(&mut d, "Fill color", "#C8E6C9").unwrap();
        set(&mut d, "Line color", "#1B5E2080").unwrap();
        set(&mut d, "Line style", "dash-dot").unwrap();
        let text = node(d.cell(a).unwrap(), body).unwrap().compact();
        assert!(text.contains("(stroke (width 0.254) (type dash_dot) (color 27 94 32 0.501961)) (fill (type color) (color 200 230 201 1))"), "{text}");
        let items = SymbolKind.draw(&d, d.cell(a).unwrap(), UNIT);
        assert!(items.iter().any(|i| i.id == body && i.color == 0xc8e6c9ff));
        assert!(items.iter().filter(|i| i.id == body && matches!(i.shape, Shape::Line(..))).count() > 4);
        // Between two marks it is still there to be clicked.
        for x in 0..40 {
            assert_eq!(hit(&items, [-5. + 0.05 * f64::from(x), 2.54], 0.01), Some(body));
        }
        if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
            std::fs::write(Path::new(&out).join("colors.kicad_sym"), d.text()).unwrap();
        }
        // Another kind of fill has no colour, but a hatch keeps it.
        set(&mut d, "Fill", "hatch").unwrap();
        assert_eq!(get(&d, "Fill color").value, "#C8E6C9");
        set(&mut d, "Fill color", "#010203").unwrap();
        assert_eq!(get(&d, "Fill").value, "hatch");
        set(&mut d, "Fill", "background").unwrap();
        assert_eq!(get(&d, "Fill color").value, "default");
        while d.undo() {}
        assert_eq!(d.text(), before);
    }

    #[test]
    fn legacy_alternate_needs_no_new_tokens() {
        let mut d = doc();
        let a = d.parts()[0].0;
        d.edit(&SymbolKind, a, |c| add_alternate(c, true)).unwrap();
        let c = d.cell(a).unwrap();
        assert_eq!(style_count(c), 2);
        assert!(c.get("body_styles").is_none());
        assert!(add_alternate(&mut atom("kicad_symbol_lib"), true).is_err());
    }

    #[test]
    fn alternate_copies_all_units_without_duplicating_shared_items() {
        let mut d = doc();
        let a = d.parts()[0].0;
        let b = d.parts()[1].0;
        d.edit(&SymbolKind, a, |c| {
            holder(c, Unit { number: 2, style: 1 });
            holder(c, Unit { number: 1, style: 0 });
            Ok(())
        }).unwrap();
        let before = d.text();
        assert!(d.edit(&SymbolKind, b, |c| add_alternate(c, false)).is_err());
        d.edit(&SymbolKind, a, |c| add_alternate(c, false)).unwrap();
        let c = d.cell(a).unwrap();
        assert_eq!(style_count(c), 2);
        assert_eq!(c.get("body_styles").unwrap().arg(0), "demorgan");
        assert_eq!(c.all("symbol").count(), 7);
        assert_eq!(c.all("symbol").filter(|n| n.arg(0) == "A_1_0").count(), 1);
        assert!(c.all("symbol").any(|n| n.arg(0) == "A_2_2"));
        assert_eq!(style_count(&d.base(d.cell(b).unwrap()).unwrap()), 2);
        let alt = SymbolKind.draw(&d, c, Unit { number: 1, style: 2 });
        let id = hit(&alt, [-6.5, -1.27], 0.1).unwrap();
        assert_eq!(c.items()[(id >> 32) as usize].arg(0), "A_1_2");
        assert!(d.edit(&SymbolKind, a, |c| add_alternate(c, false)).is_err());
        assert!(d.undo());
        assert_eq!(d.text(), before);
        assert!(d.redo());
        assert_eq!(style_count(d.cell(a).unwrap()), 2);
    }

    #[test]
    fn a_pin_is_drawn_above_the_origin_and_can_be_picked() {
        let d = doc();
        let a = d.parts()[0].0;
        let items = SymbolKind.draw(&d, d.cell(a).unwrap(), UNIT);
        // File Y runs up, the canvas's runs down.
        let pin = hit(&items, [-6.5, -1.27], 0.1).unwrap();
        assert_eq!(node(d.cell(a).unwrap(), pin).unwrap().key(), "pin");
        // A derived symbol shows its parent's body, but only its own fields are its to edit.
        let b = d.parts()[1].0;
        let items = SymbolKind.draw(&d, d.cell(b).unwrap(), UNIT);
        assert!(items.iter().any(|i| matches!(i.shape, Shape::Polygon(..))));
        assert_eq!(hit(&items, [-6.5, -1.27], 0.1), None);
    }

    #[test]
    fn renaming_carries_units_value_and_derived_symbols_and_undoes_whole() {
        let mut d = doc();
        let before = d.text();
        let a = d.parts()[0].0;
        let name = SymbolKind.fields(d.cell(a).unwrap(), None).remove(0);
        d.edit(&SymbolKind, a, |c| set_field(c, &name, "LM358")).unwrap();
        let s = d.text();
        for want in ["\"LM358_0_1\"", "\"LM358_1_1\"", "(extends \"LM358\")", "\"Value\" \"LM358\""] {
            assert!(s.contains(want), "{want}");
        }
        assert!(d.dirty() && d.undo());
        assert_eq!(d.text(), before);
        assert!(!d.dirty() && d.redo() && d.dirty());
        assert!(d.edit(&SymbolKind, a, |c| set_field(c, &name, "B")).unwrap_err().contains("already"));
    }

    #[test]
    fn new_pins_number_themselves_and_turn_with_the_file_axis() {
        let mut d = doc();
        let a = d.parts()[0].0;
        let pin = d.edit(&SymbolKind, a, |c| Ok(SymbolKind.create(c, Tool::Pin, &[[7.62, 0.]], UNIT, ""))).unwrap().unwrap();
        assert_eq!(node(d.cell(a).unwrap(), pin).unwrap().get("number").unwrap().arg(0), "2");
        d.edit(&SymbolKind, a, |c| {
            // 90 degrees counter-clockwise about the origin puts a point on the right at the top.
            transform(node_mut(c, pin).unwrap(), &|p| spin(p, [0., 0.], -90.), 90.);
            Ok(())
        })
        .unwrap();
        assert_eq!(node(d.cell(a).unwrap(), pin).unwrap().get("at").unwrap().compact(), "(at 0 7.62 90)");
    }

    #[test]
    fn settings_are_written_the_way_kicad_reads_them() {
        let mut d = doc();
        let a = d.parts()[0].0;
        let set = |d: &mut LibDoc, label: &str, value: &str| {
            let f = SymbolKind.fields(d.cell(a).unwrap(), None).into_iter().find(|f| f.label == label).unwrap();
            d.edit(&SymbolKind, a, |c| set_field(c, &f, value)).unwrap();
        };
        let before = d.text();
        set(&mut d, "Power symbol", "global");
        set(&mut d, "Hide pin names", "yes");
        set(&mut d, "Name offset", "1");
        let s = d.cell(a).unwrap().compact();
        assert!(s.starts_with(r#"(symbol "A" (power global) (pin_names (hide yes) (offset 1)) (property"#), "{s}");
        set(&mut d, "Power symbol", "no");
        assert!(d.cell(a).unwrap().get("power").is_none());
        while d.undo() {}
        assert_eq!(d.text(), before);
    }

    #[test]
    fn checks_find_duplicate_and_off_grid_pins() {
        let mut d = doc();
        let a = d.parts()[0].0;
        assert_eq!(SymbolKind.check(d.cell(a).unwrap()), []);
        let pin = d.edit(&SymbolKind, a, |c| {
            let pin = SymbolKind.create(c, Tool::Pin, &[[7., 0.]], UNIT, "").unwrap();
            crate::editors::library::set_number(node_mut(c, pin).unwrap(), "1");
            Ok(pin)
        }).unwrap();
        let found = SymbolKind.check(d.cell(a).unwrap());
        assert_eq!(found.iter().map(|p| (p.error, p.id)).collect::<Vec<_>>(), [(true, Some(pin)), (false, Some(pin))]);
    }

    #[test]
    fn mirroring_turns_only_the_pins_that_point_that_way() {
        let mut pin = crate::editors::sexpr::parse("(pin input line (at -5 2 0))").unwrap();
        mirror(&mut pin, [0., 0.], false);
        assert_eq!(pin.compact(), "(pin input line (at 5 2 180))");
        mirror(&mut pin, [0., 0.], true);
        assert_eq!(pin.compact(), "(pin input line (at 5 -2 180))");
    }

    #[test]
    fn a_symbol_with_children_cannot_be_deleted() {
        let mut d = doc();
        let (a, b) = (d.parts()[0].0, d.parts()[1].0);
        assert!(d.remove_symbol(a).is_err());
        d.remove_symbol(b).unwrap();
        d.remove_symbol(a).unwrap();
        assert!(d.parts().is_empty());
        d.undo();
        d.undo();
        assert_eq!(d.parts().len(), 2);
    }

    #[test]
    fn saving_without_a_change_leaves_the_file_alone_and_never_hides_someone_elses() {
        let path = std::env::temp_dir().join(format!("kb-save-{}.kicad_sym", std::process::id()));
        std::fs::write(&path, LIB).unwrap();
        let read = || std::fs::read_to_string(&path).unwrap();
        let mut d = LibDoc::open(&path).unwrap();
        d.add_symbol().unwrap();
        d.undo();
        let mut seen = None;
        d.save(&mut seen).unwrap();
        assert_eq!(read(), LIB);
        d.add_symbol().unwrap();
        std::fs::write(&path, "(kicad_symbol_lib)").unwrap();
        assert!(d.save(&mut seen).unwrap_err().contains("changed on disk"));
        assert_eq!(read(), "(kicad_symbol_lib)");
        // Changed once more before the second save: that was not seen yet, so it is refused too.
        std::fs::write(&path, "(kicad_symbol_lib (version 1))").unwrap();
        assert!(d.save(&mut seen).unwrap_err().contains("changed on disk"));
        assert_eq!(read(), "(kicad_symbol_lib (version 1))");
        d.save(&mut seen).unwrap();
        assert!(!d.dirty() && read().contains("NewSymbol"));
        // What was agreed to for one change does not hold for a later one.
        assert_eq!(seen, None);
        d.add_symbol().unwrap();
        std::fs::write(&path, "(kicad_symbol_lib)").unwrap();
        assert!(d.save(&mut seen).is_err());
        assert_eq!(read(), "(kicad_symbol_lib)");
        std::fs::remove_file(&path).unwrap();
    }
}
