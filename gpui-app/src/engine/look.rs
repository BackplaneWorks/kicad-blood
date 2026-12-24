//! How a schematic draws its items: the colour, width and line style of an item itself, and else
//! those of its net's classes. Dashed lines of a board are here too.
use super::*;
use sexpr::Sexpr;

/// Behind everything on the canvas.
const PAPER: u32 = 0x0b0f14;
/// The line of a class or item that names none.
const LINE: f64 = 0.1524;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Look {
    /// As the canvas has them, with their opacity.
    color: Option<u32>,
    fill: Option<u32>,
    words: Option<u32>,
    width: Option<f64>,
    /// `solid`, `dash`, `dot`, `dash_dot` or `dash_dot_dot`, by number as in a project.
    style: Option<u8>,
}

/// The settings of a net class that say how its wires look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Class {
    color: Option<u32>,
    style: Option<u8>,
    wire: Option<f64>,
    bus: Option<f64>,
}

#[derive(Clone, Default)]
pub(super) struct Looks {
    own: HashMap<(u64, u64), Look>,
    /// In the order that counts: the first that says something is followed. `Default` is last.
    classes: Vec<(String, Class)>,
    /// Which class nets of such a name are in, and which net by itself.
    patterns: Vec<(String, regex::Regex)>,
    assigned: HashMap<String, Vec<String>>,
    /// Every wire, junction and label on a net, with what its classes make of it.
    nets: HashMap<u64, Class>,
    /// The revision and the copy of the sheet that `nets` was read for.
    pub(super) read: Option<(u64, Option<(String, String)>)>,
    /// The drawing changed though the sheet did not.
    pub(super) redrawn: bool,
    dash: f64,
    gap: f64,
}

/// A net class pattern as KiCad reads it: `*` and `?` for the whole name, or else an expression.
fn pattern(text: &str) -> Option<regex::Regex> {
    let plain = regex::escape(text).replace(r"\*", ".*").replace(r"\?", ".");
    let whole = |p: &str| regex::Regex::new(&format!("^(?s:{p})$")).ok();
    // An expression that is wrong counts for nothing beside the plain reading.
    match regex::Regex::new(text) {
        Ok(_) => whole(&format!("{plain}|{text}")),
        Err(_) => whole(&plain),
    }
}

/// A colour picked for white paper, lightened as far as it takes to be seen on the dark canvas.
fn legible(rgb: u32) -> u32 {
    let light = |c: u32| {
        let part = |shift: u32| {
            let v = f64::from(c >> shift & 0xff) / 255.;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0) + 0.05
    };
    let mix = |t: f64| [16, 8, 0].iter().fold(0, |all, &s| {
        let v = f64::from(rgb >> s & 0xff);
        all | ((v + (255. - v) * t).round() as u32) << s
    });
    (0..=20).map(|n| mix(f64::from(n) / 20.)).find(|&c| light(c) >= 6. * light(PAPER)).unwrap_or(0xffffff)
}

/// `(color r g b a)`; all zero means that none was picked.
fn picked(n: &Sexpr) -> Option<u32> {
    let c = n.get("color")?;
    let [r, g, b, a] = [0, 1, 2, 3].map(|i| c.num(i).unwrap_or(0.));
    shade([r, g, b], a)
}

fn shade(rgb: [f64; 3], a: f64) -> Option<u32> {
    let [r, g, b] = rgb.map(|v| v.round().clamp(0., 255.) as u32);
    (r | g | b != 0 || a > 0.).then(|| legible(r << 16 | g << 8 | b) << 8 | (a.clamp(0., 1.) * 255.).round() as u32)
}

/// `rgb(1, 2, 3)` or `rgba(1, 2, 3, 0.5)`, as a project has them.
fn css(text: &str) -> Option<u32> {
    let inside = text.split_once('(')?.1.split_once(')')?.0;
    let part: Vec<f64> = inside.split(',').map(|v| v.trim().parse()).collect::<Result<_, _>>().ok()?;
    shade([*part.first()?, *part.get(1)?, *part.get(2)?], part.get(3).copied().unwrap_or(1.)).filter(|c| c & 0xff != 0)
}

impl Looks {
    fn read_project(&mut self, root: &Value) {
        let line = |key: &str, usual| root["schematic"]["drawing"][key].as_f64().unwrap_or(usual);
        self.dash = line("dashed_lines_dash_length_ratio", 12.);
        self.gap = line("dashed_lines_gap_length_ratio", 3.);
        let mils = |c: &Value, key: &str| c[key].as_f64().filter(|&w| w > 0.).map(|w| w * 0.0254);
        let net = &root["net_settings"];
        let word = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let mut classes = vec![];
        for c in net["classes"].as_array().into_iter().flatten() {
            let class = Class {
                color: c["schematic_color"].as_str().and_then(css),
                style: c["line_style"].as_u64().map(|s| s as u8),
                wire: mils(c, "wire_width"),
                bus: mils(c, "bus_width"),
            };
            let name = word(&c["name"]);
            classes.push(((name == "Default", c["priority"].as_i64().unwrap_or(i64::MAX), name), class));
        }
        classes.sort_by(|a, b| a.0.cmp(&b.0));
        self.classes = classes.into_iter().map(|((_, _, name), class)| (name, class)).collect();
        let patterns = net["netclass_patterns"].as_array().into_iter().flatten();
        self.patterns = patterns.filter_map(|p| Some((word(&p["netclass"]), pattern(p["pattern"].as_str()?)?))).collect();
        let assigned = net["netclass_assignments"].as_object().into_iter().flatten();
        // One name in older files, a list in newer ones.
        self.assigned = assigned.map(|(net, to)| {
            (net.clone(), to.as_array().map_or_else(|| vec![word(to)], |all| all.iter().map(word).collect()))
        }).collect();
    }
    fn classes_of(&self, net: &str) -> impl Iterator<Item = &(String, Class)> {
        let by_name = self.patterns.iter().filter(|(_, p)| p.is_match(net)).map(|(class, _)| class);
        let of: Vec<&String> = self.assigned.get(net).into_iter().flatten().chain(by_name).collect();
        self.classes.iter().filter(move |(name, _)| name == "Default" || of.contains(&name))
    }
    /// What all the classes of a net together say.
    fn class_of(&self, net: &str) -> Class {
        self.classes_of(net).fold(Class::default(), |all, (_, c)| Class {
            color: all.color.or(c.color),
            style: all.style.or(c.style),
            wire: all.wire.or(c.wire),
            bus: all.bus.or(c.bus),
        })
    }
}

impl Look {
    fn read(n: &Sexpr) -> Self {
        let stroke = n.get("stroke");
        let style = stroke.and_then(|s| s.get("type")).map(|t| t.arg(0));
        let fill = n.get("fill").filter(|f| f.get("type").is_none_or(|t| t.arg(0) != "none"));
        Self {
            // A junction has its colour outside.
            color: stroke.and_then(picked).or_else(|| picked(n)),
            fill: fill.and_then(picked),
            words: n.at(&["effects", "font"]).and_then(picked),
            width: stroke.and_then(|s| s.get("width")?.num(0)).filter(|&w| w > 0.),
            style: style.and_then(|s| ["solid", "dash", "dot", "dash_dot", "dash_dot_dot"].iter().position(|k| *k == s)).map(|k| k as u8),
        }
    }
}

/// The lengths of KiCad's marks and gaps for a line style.
fn marks(style: u8, w: f64, dash: f64, gap: f64) -> Vec<f64> {
    let (dash, dot, gap) = ((dash - 1.).max(1.) * w, 0.2 * w, (gap + 1.).max(1.) * w);
    match style {
        1 => vec![dash, gap],
        2 => vec![dot, gap],
        3 => vec![dash, gap, dot, gap],
        4 => vec![dash, gap, dot, gap, dot, gap],
        _ => vec![],
    }
}

/// The parts of a line that such marks leave.
fn cut(line: &[XY], marks: &[f64]) -> Vec<[XY; 2]> {
    let (mut out, mut k, mut left) = (vec![], 0, marks.first().copied().unwrap_or(f64::INFINITY));
    for pair in line.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        let whole = (b[0] - a[0]).hypot(b[1] - a[1]);
        let at = |d: f64| [0, 1].map(|i| a[i] + (b[i] - a[i]) * d / whole);
        let mut done = 0.;
        while whole - done > 1e-9 {
            let step = left.min(whole - done);
            if k % 2 == 0 {
                out.push([at(done), at(done + step)]);
            }
            done += step;
            left -= step;
            if left <= 1e-9 {
                k = (k + 1) % marks.len();
                left = marks[k];
            }
        }
        // Even a wrong file must not fill the memory.
        if out.len() > 100_000 {
            break;
        }
    }
    out
}

/// The outline of a shape as one line, for cutting.
fn outline(shape: &Shape) -> Option<(Vec<XY>, f64)> {
    let round = |c: &XY, r: f64, from: f64, sweep: f64| {
        let n = (sweep.abs() / 3.).ceil().max(8.) as usize;
        (0..=n).map(|i| {
            let (s, k) = (from + sweep * i as f64 / n as f64).to_radians().sin_cos();
            [c[0] + r * k, c[1] + r * s]
        }).collect()
    };
    Some(match shape {
        Shape::Line(a, b, w) => (vec![*a, *b], *w),
        Shape::Polygon(v, w) if *w > 0. && v.len() > 1 => (v.iter().chain(v.first()).copied().collect(), *w),
        Shape::Circle(c, r, w) if *w > 0. => (round(c, *r, 0., 360.), *w),
        Shape::Arc(c, r, from, sweep, w) => (round(c, *r, *from, *sweep), *w),
        _ => return None,
    })
}

impl Doc {
    /// Reads what the sheet gives its own items, and once what its project gives the classes.
    pub(super) fn read_looks(&mut self) -> R<()> {
        if self.kind != KB_DOC_SCHEMATIC {
            return Ok(());
        }
        if self.looks.read.is_none() {
            self.looks.read_project(&self.root_project());
        }
        let tree = sexpr::parse(&String::from_utf8_lossy(&self.render()?)).map_err(|e| e.to_string())?;
        let known = |n: &&Sexpr| !matches!(n.key(), "symbol" | "lib_symbols" | "sheet_instances");
        self.looks.own = tree.items().iter().filter(known).filter_map(|n| {
            let look = Look::read(n);
            (look != Look::default()).then_some((uuid_words(&n.get("uuid")?.arg(0))?, look))
        }).collect();
        Ok(())
    }

    /// The project file of the schematic that this sheet belongs to.
    fn root_project(&self) -> Value {
        let own = self.folder.join(format!("{}.kicad_pro", self.project));
        let read = |p: &Path| serde_json::from_slice(&fs::read(p).ok()?).ok();
        read(&own).or_else(|| {
            // A sheet inside: the project beside it, or in the folder above.
            [Some(self.folder.as_path()), self.folder.parent()].into_iter().flatten().find_map(|dir| {
                let files = dir.read_dir().ok()?.flatten().map(|f| f.path());
                files.filter(|p| p.extension().is_some_and(|e| e == "kicad_pro")).min().and_then(|p| read(&p))
            })
        }).unwrap_or_default()
    }

    /// Whether any class of the project changes how a wire looks.
    fn classes_show(&self) -> bool {
        let looks = &self.looks;
        looks.classes.iter().any(|(_, c)| c.color.is_some() || c.style.is_some_and(|s| s > 0) || c.wire.is_some_and(|w| (w - LINE).abs() > 1e-6))
    }

    /// Whether the wires may be on other nets, or the classes other ones, than they are drawn for.
    pub(super) fn classes_stale(&self) -> bool {
        self.kind == KB_DOC_SCHEMATIC && self.classes_show() && self.looks.read != Some((self.rev, self.here.clone()))
    }

    /// Works out again which class each wire has, and draws it so. It takes longer than an edit may,
    /// so it is asked for on its own. False if nothing changed.
    pub(super) fn show_classes(&mut self) -> R<bool> {
        let now = Some((self.rev, self.here.clone()));
        if self.kind != KB_DOC_SCHEMATIC || self.looks.read == now {
            return Ok(false);
        }
        // Set first, so that a sheet whose nets cannot be read is not tried over and over.
        self.looks.read = now;
        let mut nets = HashMap::new();
        if self.classes_show() {
            let items = self.sheet_items()?;
            let mut known: HashMap<&str, Class> = HashMap::new();
            for (id, net) in &items {
                let all = *known.entry(net).or_insert_with(|| self.looks.class_of(net));
                nets.insert(*id, all);
            }
        }
        if self.looks.nets == nets {
            return Ok(false);
        }
        self.looks.nets = nets;
        self.looks.redrawn = true;
        self.refresh()?;
        Ok(true)
    }

    /// How the shapes of one record are drawn, in KiCad's order: its own look, its class, its layer.
    pub(super) fn styled(&self, p: &kicad_scene_Prim, id: u64, layer: u32, shape: Shape) -> Vec<(Shape, u32)> {
        let t = self.items[p.item as usize];
        if self.kind == KB_DOC_BOARD {
            return if p.flags & KB_FLAG_DASHED == 0 { vec![(shape, layer)] } else {
                let own = self.expression(t).map(|n| Look::read(&n)).unwrap_or_default();
                dashed(shape, own.style.unwrap_or(1), 12., 3.).into_iter().map(|s| (s, layer)).collect()
            };
        }
        if self.kind != KB_DOC_SCHEMATIC {
            return vec![(shape, layer)];
        }
        let own = self.looks.own.get(&(t.uuid_hi, t.uuid_lo)).copied().unwrap_or_default();
        let wired = matches!(t.kind, KB_ITEM_WIRE | KB_ITEM_BUS | KB_ITEM_JUNCTION | KB_ITEM_LABEL);
        let class = if wired { self.looks.nets.get(&id).copied().unwrap_or_default() } else { Class::default() };
        if shape.is_text() {
            return vec![(shape, own.words.or(class.color).unwrap_or(layer))];
        }
        match t.kind {
            // The box around a label keeps the colour of its kind.
            KB_ITEM_LABEL => return vec![(shape, own.words.unwrap_or(layer))],
            KB_ITEM_JUNCTION => return vec![(shape, own.color.or(class.color).unwrap_or(layer))],
            _ => {}
        }
        if p.flags & KB_FLAG_FILLED != 0 {
            return vec![(shape, own.fill.unwrap_or(layer))];
        }
        let color = own.color.or(class.color).unwrap_or(layer);
        let wide = if t.kind == KB_ITEM_BUS { class.bus } else { class.wire };
        let shape = match (shape, own.width.or(wide)) {
            (Shape::Line(a, b, _), Some(w)) if wired => Shape::Line(a, b, w),
            (shape, _) => shape,
        };
        let style = own.style.or(class.style).unwrap_or((p.flags & KB_FLAG_DASHED != 0) as u8);
        dashed(shape, style, self.looks.dash, self.looks.gap).into_iter().map(|s| (s, color)).collect()
    }
}

/// The shape in pieces if its line is not to be solid.
fn dashed(shape: Shape, style: u8, dash: f64, gap: f64) -> Vec<Shape> {
    if style == 0 {
        return vec![shape];
    }
    let Some((line, w)) = outline(&shape) else { return vec![shape] };
    let marks = marks(style, w, dash, gap);
    if marks.is_empty() {
        return vec![shape];
    }
    cut(&line, &marks).into_iter().map(|[a, b]| Shape::Line(a, b, w)).collect()
}

#[cfg(test)]
#[path = "look_tests.rs"]
mod tests;
