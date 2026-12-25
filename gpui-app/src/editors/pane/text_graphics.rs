//! Edit Text & Graphics Properties: the letters and lines of many items at once, on a board or on
//! all sheets of a schematic. What is meant and what is written follow KiCad's dialogs.
use super::*;
use crate::editors::text_style::{About, Manner, Style, layer_of};
use crate::editors::sexpr::{self, Sexpr, atom, list, num, quote};
use crate::{canvas::Shape, review_focus::glob};

/// The sorts of things in KiCad's order, by the names it has for them.
const BOARD: [&str; 7] =
    ["Reference designators", "Values", "Other footprint fields", "Footprint texts", "Footprint drawings", "Board texts", "Board drawings"];
const SHEET: [&str; 13] = [
    "Reference designators", "Values", "Other symbol fields", "Wires, junctions and wire labels", "Buses and bus labels", "Global labels",
    "Hierarchical labels", "Label fields", "Sheet names", "Other sheet fields", "Sheet pins", "Sheet frames", "Texts and drawings",
];

const LAYER: &str = "On layer";
const PART: &str = "Of part (R1*)";
const NET: &str = "On net (/SDA*)";
const POINTS: &str = "Labels point";
const CENTRE: &str = "Centre on the footprint";
const LIBRARY: &str = "From library (*:R_0603*)";
const FIELD: &str = "Field named";
const POWER: &str = "Parts";
const SHEETS: &str = "Sheets";
const HELD: &str = "Selected now";
const HOW: &str = "Set";
const COLOUR: &str = "Text colour (#rrggbb, none)";
const LINE_COLOUR: &str = "Line colour (#rrggbb, none)";
const FILL: &str = "Fill colour (#rrggbb, none)";
const PEN: &str = "Text pen (0: by size)";
const FONT: &str = "Font (KiCad Font, …)";
#[derive(Clone, Debug)]
struct Thing {
    about: About,
    node: Sexpr,
    /// Where it is: the sheet's number.
    file: usize,
}

fn uuid_of(n: &Sexpr) -> String {
    n.get("uuid").map(|u| u.arg(0)).unwrap_or_default()
}
fn is_shape(key: &str) -> bool {
    matches!(key, "line" | "rect" | "circle" | "arc" | "poly" | "curve")
}

/// Shows every thing of a top-level item of a file, to look at it or to change it.
fn visit(item: &mut Sexpr, board: bool, each: &mut dyn FnMut(About, &mut Sexpr)) {
    let own = uuid_of(item);
    let wired = matches!(item.key(), "wire" | "bus" | "bus_entry" | "junction" | "label" | "global_label" | "hierarchical_label" | "netclass_flag" | "directive_label");
    let field = |n: &Sexpr, key: &str| n.all("property").find(|p| p.arg(0) == key).map(|p| p.arg(1));
    let key = item.key().to_owned();
    let about = |sort: usize| About { sort, uuids: [own.clone(), String::new()], wired, ..About::default() };
    if board {
        let part = match key.as_str() {
            "footprint" => About { reference: Some(field(item, "Reference").unwrap_or_default()), library: item.arg(0), ..about(0) },
            // A table's cells are texts.
            "table" => {
                if let Some(cells) = item.get_mut("cells") {
                    for cell in cells.items_mut().iter_mut().filter(|c| c.key() == "table_cell") {
                        let uuids = [uuid_of(cell), own.clone()];
                        each(About { uuids, ..about(5) }, cell);
                    }
                }
                return;
            }
            "gr_text" | "gr_text_box" => return each(about(5), item),
            "dimension" => return each(about(6), item),
            k if k.strip_prefix("gr_").is_some_and(is_shape) => return each(about(6), item),
            _ => return,
        };
        for n in item.items_mut() {
            // A text that repeats the reference goes with the references.
            let stands = |text: &str| match text { "${REFERENCE}" => Some(0), "${VALUE}" => Some(1), _ => None };
            let (sort, also) = match n.key() {
                "property" => match n.arg(0).as_str() {
                    "Reference" => (0, None),
                    "Value" => (1, None),
                    _ => (2, stands(&n.arg(1))),
                },
                "fp_text" => (3, stands(&n.arg(1))),
                "fp_text_box" => (3, stands(&n.arg(0))),
                "dimension" => (4, None),
                k if k.strip_prefix("fp_").is_some_and(is_shape) => (4, None),
                _ => continue,
            };
            let name = if sort < 3 { n.arg(0) } else { String::new() };
            each(About { sort, also, field: name, uuids: [uuid_of(n), own.clone()], ..part.clone() }, n);
        }
        return;
    }
    let is_bus = |name: String| name.contains('[') || !crate::engine::members(&name, &HashMap::new()).is_empty() || name.starts_with('{');
    let sort = match key.as_str() {
        "wire" | "junction" => 3,
        "bus" => 4,
        "bus_entry" => 3,
        "label" => if is_bus(item.arg(0)) { 4 } else { 3 },
        "global_label" => 5,
        "hierarchical_label" => 6,
        // Only its fields are texts.
        "netclass_flag" | "directive_label" => 7,
        "text" | "text_box" | "polyline" | "rectangle" | "circle" | "arc" | "bezier" => 12,
        "symbol" => {
            let reference = field(item, "Reference").unwrap_or_default();
            let part = About { power: reference.starts_with('#'), reference: Some(reference), library: item.get("lib_id").map(|l| l.arg(0)).unwrap_or_default(), ..about(0) };
            for n in item.items_mut().iter_mut().filter(|n| n.key() == "property" && !n.arg(0).starts_with("ki_")) {
                let sort = match n.arg(0).as_str() { "Reference" => 0, "Value" => 1, _ => 2 };
                each(About { sort, field: n.arg(0), ..part.clone() }, n);
            }
            return;
        }
        "sheet" => {
            each(about(11), item);
            for n in item.items_mut() {
                let sort = match n.key() {
                    "pin" => 10,
                    "property" if matches!(n.arg(0).as_str(), "Sheetname" | "Sheet name") => 8,
                    "property" => 9,
                    _ => continue,
                };
                let name = if sort == 10 { String::new() } else { n.arg(0) };
                each(About { sort, field: name, ..about(0) }, n);
            }
            return;
        }
        _ => return,
    };
    if sort != 7 {
        each(about(sort), item);
    }
    if matches!(sort, 3..=7) {
        for n in item.items_mut().iter_mut().filter(|n| n.key() == "property") {
            each(About { sort: 7, field: n.arg(0), ..about(0) }, n);
        }
    }
}

/// `#rrggbb` as a sheet writes it; `none` is no colour of its own.
fn colour(text: &str) -> Option<Sexpr> {
    if text.eq_ignore_ascii_case("none") {
        return Some(list("color", [0., 0., 0., 0.].map(num)));
    }
    let hex = text.trim_start_matches('#');
    let v = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6)?;
    Some(list("color", [f64::from(v >> 16), f64::from(v >> 8 & 255), f64::from(v & 255), 1.].map(num)))
}

/// What the form for texts and drawings knows.
#[derive(Default)]
pub(super) struct Ink {
    things: Vec<Thing>,
    manners: Vec<Manner>,
    /// Those of the items that are selected.
    held: BTreeSet<String>,
    /// The file on the canvas.
    here: usize,
    /// The names of the nets each wire and label is on, by file, once they are asked for.
    nets: Option<Vec<HashMap<String, Vec<String>>>>,
    /// The middle of each footprint as places of its texts are written.
    centres: std::rc::Rc<HashMap<String, XY>>,
    /// Settings by layer from Board Setup.
    defaults: serde_json::Value,
    /// What pressing Apply does, in words, worked out when something changed.
    outcome: Option<Result<String, String>>,
}

impl Form {
    pub(super) fn outcome(&self) -> Result<String, String> {
        match &self.ink.outcome {
            Some(o) => o.clone(),
            None if self.kind == Kind::Import => self.import_said().unwrap_or_else(|| Err(String::new())),
            None => self.edit().map(|e| e.1),
        }
    }
    /// Works out anew what would change.
    pub(super) fn settle(&mut self) {
        match self.kind {
            Kind::Ink => self.ink.outcome = Some(self.ink_outcome()),
            Kind::Renew | Kind::Exchange => self.ink.outcome = Some(self.symbols_outcome()),
            Kind::RenewParts | Kind::ExchangeParts => self.ink.outcome = Some(self.parts_outcome()),
            Kind::Import => self.settle_import(),
            Kind::CleanUp => self.ink.outcome = Some(self.tidy_outcome()),
            Kind::Neaten => self.ink.outcome = Some(self.neat_outcome()),
            Kind::Pad => self.settle_pad(),
            Kind::Outset => self.ink.outcome = Some(self.outset_outcome()),
            Kind::Options => self.ink.outcome = Some(self.options_said()),
            _ => {}
        }
    }
    fn is_board(&self) -> bool {
        self.ink.manners.first().is_some_and(|m| m.board)
    }
    fn sorts(&self) -> &'static [&'static str] {
        if self.is_board() { &BOARD } else { &SHEET }
    }
    /// What is typed in a line, if anything is.
    fn given(&self, name: &str) -> Option<&str> {
        self.typed(name).ok().filter(|t| !t.is_empty())
    }
    pub(super) fn lay_out_ink(&mut self, layers: &[(String, bool)]) {
        let board = self.is_board();
        self.head("What to change");
        for (i, name) in self.sorts().iter().enumerate() {
            if self.ink.things.iter().any(|t| t.about.sort == i || t.about.also == Some(i)) {
                self.tick(*name, false);
            }
        }
        self.head("Only those");
        if !self.ink.held.is_empty() {
            self.tick(HELD, true);
        }
        if board {
            let used: BTreeSet<String> = self.ink.things.iter().map(|t| layer_of(&t.node)).collect();
            self.one(LAYER, "any", layers.iter().map(|l| l.0.clone()).filter(|l| used.contains(l)));
        } else {
            if self.ink.manners.len() > 1 {
                self.one(SHEETS, "all of the project", ["only this one".into()]);
            }
            let names: BTreeSet<String> = self.ink.things.iter().map(|t| t.about.field.clone()).filter(|f| !f.is_empty()).collect();
            self.one(FIELD, "any", names);
            self.one(POWER, "any", ["no power symbols".into(), "only power symbols".into()]);
            self.text(NET, "");
        }
        self.text(PART, "");
        self.text(LIBRARY, "");
        self.head("Change to (what is left empty stays)");
        if board {
            self.one(HOW, "what is typed here", ["what Board Setup has for the layer".into()]);
        }
        let from = self.fields.len();
        let yes = |f: &mut Self, name: &str| f.one(name, KEEP, ["yes".into(), "no".into()]);
        if board {
            self.one("Layer", KEEP, layers.iter().map(|l| l.0.clone()));
            for name in [FONT, "Text width", "Text height", PEN] {
                self.text(name, "");
            }
        } else {
            for name in [FONT, "Text size"] {
                self.text(name, "");
            }
        }
        for name in ["Bold", "Italic", "Visible (fields)"] {
            yes(self, name);
        }
        if board {
            yes(self, "Keep upright (footprints)");
            self.tick(CENTRE, false);
            self.text("Line width", "");
        } else {
            yes(self, "Show the field's name");
            self.one("Runs (fields and texts)", KEEP, ["across".into(), "upwards".into()]);
            self.one(POINTS, KEEP, POINTING.map(|p| p.0.to_owned()));
            self.one("Aligned across", KEEP, ["left".into(), "centre".into(), "right".into()]);
            self.one("Aligned along", KEEP, ["top".into(), "centre".into(), "bottom".into()]);
            self.text(COLOUR, "");
            self.text("Line width (0: by class)", "");
            self.one("Line style", KEEP, LINES.map(|l| l.0.to_owned()));
            self.text(LINE_COLOUR, "");
            self.text(FILL, "");
            self.text("Junction size (0: by setup)", "");
        }
        if board {
            for f in &mut self.fields[from..] {
                f.when = Some((HOW, 0));
            }
        }
        self.active = self.fields.iter().position(|f| !matches!(f.value, Value::Head)).unwrap_or(0);
        self.settle();
    }
    fn style(&self) -> Result<Style, String> {
        let size = |name: &str, least: f64| match self.given(name) {
            None => Ok(None),
            Some(_) => self.long(name).and_then(|v| match v {
                v if v == 0. && least == 0. || (least.max(0.001)..=250.).contains(&v) => Ok(Some(v)),
                _ => Err(format!("{name} goes from {} to 250 mm", mm(least))),
            }),
        };
        let yes = |name: &str| self.chosen(name).map(|v| v == "yes");
        let paint = |name: &str| self.given(name).map(|t| colour(t).ok_or_else(|| format!("{t} is not a colour like #1f6feb"))).transpose();
        let word = |name: &str, words: [&'static str; 3]| self.chosen(name).and_then(|v| words.into_iter().find(|w| *w == v));
        let font = self.given(FONT).map(str::to_owned);
        let common = Style { font, bold: yes("Bold"), italic: yes("Italic"), visible: yes("Visible (fields)"), ..Style::default() };
        if self.is_board() {
            if self.index(HOW) == 1 {
                return Ok(Style { layers: Some(self.ink.defaults.clone()), ..Style::default() });
            }
            return Ok(Style {
                layer: self.chosen("Layer").map(str::to_owned),
                width: size("Text width", 0.001)?,
                height: size("Text height", 0.001)?,
                pen: size(PEN, 0.)?,
                upright: yes("Keep upright (footprints)"),
                centres: self.is(CENTRE).then(|| self.ink.centres.clone()),
                line: size("Line width", 0.)?,
                ..common
            });
        }
        let text = size("Text size", 0.001)?;
        Ok(Style {
            width: text,
            height: text,
            named: yes("Show the field's name"),
            upwards: self.chosen("Runs (fields and texts)").map(|v| v == "upwards"),
            points: self.chosen(POINTS).and_then(|v| POINTING.iter().find(|p| p.0 == v)).map(|p| p.1),
            across: word("Aligned across", ["left", "centre", "right"]),
            along: word("Aligned along", ["top", "centre", "bottom"]),
            colour: paint(COLOUR)?,
            line: size("Line width (0: by class)", 0.)?,
            kind: self.chosen("Line style").and_then(|v| LINES.iter().find(|l| l.0 == v)).map(|l| l.1.to_owned()),
            line_colour: paint(LINE_COLOUR)?,
            fill: paint(FILL)?,
            dot: size("Junction size (0: by setup)", 0.)?,
            ..common
        })
    }
    /// Whether the ticks and filters let a thing through.
    fn lets(&self, a: &About, n: &Sexpr, file: usize) -> bool {
        let ticked = |s: usize| self.is(self.sorts()[s]);
        let like = |name: &str, text: &str| self.given(name).is_none_or(|p| glob(&p.to_lowercase(), &text.to_lowercase()));
        (ticked(a.sort) || a.also.is_some_and(ticked))
            && (!self.is(HELD) || a.uuids.iter().any(|u| self.ink.held.contains(u)))
            && self.chosen(LAYER).is_none_or(|l| layer_of(n) == l)
            && (self.chosen(SHEETS).is_none() || file == self.ink.here)
            && self.chosen(FIELD).is_none_or(|f| a.field == f)
            && match (self.chosen(POWER), &a.reference) {
                (Some(v), Some(_)) => a.power == (v == "only power symbols"),
                _ => true,
            }
            // Parts and sheets are on no net, as in KiCad.
            && self.given(NET).is_none_or(|_| a.wired && self.ink.nets.as_ref().is_some_and(|n| {
                n.get(file).and_then(|n| n.get(&a.uuids[0])).is_some_and(|names| names.iter().any(|name| like(NET, name)))
            }))
            // As in KiCad, these say nothing about what belongs to no part.
            && a.reference.as_ref().is_none_or(|r| like(PART, r) && like(LIBRARY, &a.library))
    }
    fn ink_outcome(&self) -> Result<String, String> {
        let style = self.style()?;
        if !self.sorts().iter().any(|s| self.is(s)) {
            return Err("Tick what to change".into());
        }
        if style.is_empty() {
            return Err("Type or choose what to change them to".into());
        }
        let (mut meant, mut changed) = (0, 0);
        for t in self.ink.things.iter().filter(|t| self.lets(&t.about, &t.node, t.file)) {
            let mut now = t.node.clone();
            style.write(&t.about, &mut now, self.ink.manners[t.file]);
            meant += 1;
            changed += usize::from(now != t.node);
        }
        match (meant, changed) {
            (0, _) => Err("No item is like that".into()),
            (n, 0) => Err(format!("{} like that already", if n == 1 { "The one item is".into() } else { format!("All {n} items are") })),
            (n, c) if n == c => Ok(format!("{} will change", counted(c, "item"))),
            (n, c) => Ok(format!("{c} of {n} items will change")),
        }
    }
    /// The top-level items of a file as they are to be written.
    fn inked(&self, tree: &mut Sexpr, file: usize) -> Result<Vec<Sexpr>, String> {
        let (style, manner) = (self.style()?, Manner::of(tree, self.is_board()));
        let mut out = vec![];
        for item in tree.items_mut() {
            let mut changed = false;
            visit(item, manner.board, &mut |about, n| if self.lets(&about, n, file) {
                let before = n.clone();
                style.write(&about, n, manner);
                changed |= before != *n;
            });
            if changed {
                out.push(item.clone());
            }
        }
        Ok(out)
    }
}
/// Where a label's words go from its point, with the angle and the side that says so in a file.
const POINTING: [(&str, (f64, &str)); 4] = [("right", (0., "left")), ("up", (90., "left")), ("left", (180., "right")), ("down", (270., "right"))];
const LINES: [(&str, &str); 6] =
    [("by class", "default"), ("solid", "solid"), ("dashed", "dash"), ("dotted", "dot"), ("dash, dot", "dash_dot"), ("dash, dot, dot", "dash_dot_dot")];

/// Around an arc from one angle over so many degrees, and not around its whole circle.
fn around(shape: &Shape) -> Option<Rect> {
    match shape {
        Shape::Text(..) | Shape::Strokes(..) => None,
        Shape::Arc(c, r, from, sweep, w) => {
            let (a, b) = (from.min(from + sweep), from.max(from + sweep));
            let quarters = (0..=8).map(|k| (a / 90.).ceil() * 90. + 90. * f64::from(k)).take_while(|q| *q < b);
            let points = [a, b].into_iter().chain(quarters).map(|d| {
                let (s, k) = (-d).to_radians().sin_cos();
                [c[0] + r * k, c[1] + r * s]
            });
            let h = w / 2.;
            points.map(|[x, y]| [x - h, y - h, x + h, y + h]).reduce(joined)
        }
        shape => Some(crate::canvas::Item { id: 0, layer: 0, color: 0, shape: shape.clone() }.bounds()),
    }
}
fn joined(a: Rect, b: Rect) -> Rect {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The middle of what a footprint has beside its texts, where KiCad puts a text that is centred,
/// as the footprint has it. `boxes` are around its drawings and pads, by layer.
fn middle(fp: &Sexpr, boxes: &HashMap<String, Rect>) -> Option<XY> {
    let turned = fp.get("transform");
    let place = turned.and_then(|t| t.xy("translate")).or_else(|| fp.xy("at"))?;
    let angle = turned.and_then(|t| t.get("rotate")?.num(0)).or_else(|| fp.get("at")?.num(2)).unwrap_or(0.);
    let scale = turned.and_then(|t| t.xy("scale")).unwrap_or([1.; 2]);
    let words = |n: &Sexpr| n.items().iter().skip(1).map(Sexpr::text).collect::<Vec<_>>();
    let drawn = |n: &&Sexpr| matches!(n.key(), "pad" | "zone") || n.key().starts_with("fp_") && n.key() != "fp_text";
    // What belongs to one side of a board has its notes left out.
    let sided = fp.items().iter().filter(drawn).any(|n| {
        ["layer", "layers"].iter().filter_map(|k| n.get(k)).flat_map(words).any(|l| ["F.", "B.", "*."].iter().any(|s| l.starts_with(s)))
    });
    let private = fp.get("private_layers").map(words).unwrap_or_default();
    // Never less than a small box around its place.
    let [x, y] = place;
    let all = boxes.iter().filter(|(l, _)| !private.contains(l) && !(sided && NOTES.contains(&l.as_str()))).map(|(_, b)| *b);
    let all = all.fold([x - 0.25, y - 0.25, x + 0.25, y + 0.25], joined);
    let (dx, dy) = ((all[0] + all[2]) / 2. - x, (all[1] + all[3]) / 2. - y);
    let (s, c) = angle.to_radians().sin_cos();
    let fine = |v: f64| (v * 1e6).round() / 1e6 + 0.;
    Some([fine((dx * c - dy * s) / scale[0]), fine((dx * s + dy * c) / scale[1])])
}
const NOTES: [&str; 4] = ["Cmts.User", "Dwgs.User", "Eco1.User", "Eco2.User"];

fn middles(tree: &Sexpr, scene: &Scene, layers: &[LayerInfo], doc: &Document) -> HashMap<String, XY> {
    let names: HashMap<i32, &str> = layers.iter().map(|l| (l.id, l.name.as_str())).collect();
    let mut by_id: HashMap<u64, HashMap<String, Rect>> = HashMap::new();
    for item in scene.items() {
        if let Some(b) = around(&item.shape) {
            let name = names.get(&item.layer).copied().unwrap_or_default();
            let boxes = by_id.entry(item.id).or_default();
            match boxes.get_mut(name) {
                Some(a) => *a = joined(*a, b),
                None => { boxes.insert(name.to_owned(), b); }
            }
        }
    }
    let boxes: HashMap<String, _> = by_id.into_iter().filter_map(|(id, b)| Some((doc.uuid(id).ok()?, b))).collect();
    let none = HashMap::new();
    tree.all("footprint").filter_map(|fp| {
        let id = uuid_of(fp);
        let middle = middle(fp, boxes.get(&id).unwrap_or(&none))?;
        Some((id, middle))
    }).collect()
}

impl KicadBloodPane {
    fn footprint_middles(&mut self, tree: &Sexpr) -> Result<HashMap<String, XY>, String> {
        let sheet = self.sheet()?;
        Ok(middles(tree, &sheet.scene, &sheet.layers, &sheet.doc))
    }
    /// What changes for the form that is open. The nets are read the first time that one is typed.
    pub(super) fn settle_bulk(&mut self) {
        let wanted = self.bulk.as_ref().is_some_and(|f| f.kind == Kind::Ink && f.given(NET).is_some() && f.ink.nets.is_none());
        if wanted {
            let nets = self.ink_nets();
            if let Some(form) = self.bulk.as_mut() {
                match nets {
                    Ok(nets) => form.ink.nets = Some(nets),
                    Err(e) => form.error = e,
                }
            }
        }
        self.settle_own();
        if let Some(form) = self.bulk.as_mut() {
            form.settle();
        }
    }
    /// The nets of every wire and label, in all the places where its sheet is.
    fn ink_nets(&mut self) -> Result<Vec<HashMap<String, Vec<String>>>, String> {
        let tree = self.hierarchy.tree.clone().ok_or("Open a schematic first")?;
        let project = tree.root_file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        tree.unique_files().iter().map(|file| {
            let mut other = None;
            let doc = match self.open_schematics().find(|s| is_file(file, s.doc.path())) {
                Some(sheet) => &mut sheet.doc,
                None => other.insert(Document::open_shared(file)?),
            };
            let shown = doc.shown_copy();
            let mut all: HashMap<String, Vec<String>> = HashMap::new();
            let mut read = || -> Result<(), String> {
                for node in tree.find_by_file(file) {
                    doc.show_copy(&project, &tree.kicad_instance_path(node))?;
                    for (uuid, net) in doc.item_nets()? {
                        let names = all.entry(uuid).or_default();
                        if !names.contains(&net) {
                            names.push(net);
                        }
                    }
                }
                Ok(())
            };
            let done = read();
            if let Some((project, path)) = shown {
                doc.show_copy(&project, &path)?;
            }
            done.map(|()| all)
        }).collect()
    }
    /// The board, or every sheet of the schematic, as they are now.
    fn ink_files(&mut self) -> Result<Vec<(PathBuf, Sexpr)>, String> {
        match self.mode() {
            EditorMode::Schematic => self.sheets_now(),
            EditorMode::Pcb => {
                let doc = &mut self.sheet()?.doc;
                let mut tree = sexpr::parse(&doc.text()?).map_err(|e| format!("{e:?}"))?;
                // Tracks and zones have neither letters nor lines of their own, and are most of it.
                tree.items_mut().retain(|n| !matches!(n.key(), "segment" | "via" | "arc" | "zone"));
                Ok(vec![(doc.path().to_owned(), tree)])
            }
            _ => Err("This works on a board or a schematic".into()),
        }
    }
    pub(super) fn open_ink(&mut self) -> Result<(), String> {
        let board = self.mode() == EditorMode::Pcb;
        let mut files = self.ink_files()?;
        let sheet = self.sheet()?;
        if sheet.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        let path = sheet.doc.path().to_owned();
        let held = sheet.tools.selection.iter().filter_map(|&id| sheet.doc.uuid(id).ok()).filter(|u| !u.is_empty()).collect();
        let mut layers: Vec<_> = sheet.layers.iter().collect();
        layers.sort_by_key(|l| (!l.copper, l.copper && l.name == BACK, l.copper && l.name != FRONT));
        let layers: Vec<(String, bool)> = layers.into_iter().map(|l| (l.name.clone(), l.copper)).collect();
        let revision = sheet.doc.revision();
        let mut ink = Ink { held, here: files.iter().position(|(f, _)| is_file(f, &path)).unwrap_or(0), ..Ink::default() };
        for (file, (_, tree)) in files.iter_mut().enumerate() {
            ink.manners.push(Manner::of(tree, board));
            for item in tree.items_mut() {
                visit(item, board, &mut |about, n| ink.things.push(Thing { about, node: n.clone(), file }));
            }
        }
        if board {
            let project = std::fs::read(path.with_extension("kicad_pro")).unwrap_or_default();
            let project: serde_json::Value = serde_json::from_slice(&project).unwrap_or_default();
            ink.defaults = project["board"]["design_settings"]["defaults"].clone();
        }
        if board && let Some((_, tree)) = files.first() {
            ink.centres = std::rc::Rc::new(self.footprint_middles(tree)?);
        }
        let mut form = Form { ink, ..Form::new(Kind::Ink, path, revision) };
        form.lay_out_ink(&layers);
        self.bulk = Some(form);
        Ok(())
    }
    pub(super) fn apply_ink(&mut self) -> Result<(), String> {
        let mut files = self.ink_files()?;
        let Some(form) = self.bulk.as_ref() else { return Ok(()) };
        form.outcome()?;
        let mut edits: HashMap<PathBuf, Vec<Sexpr>> = HashMap::new();
        for (i, (file, tree)) in files.iter_mut().enumerate() {
            let items = form.inked(tree, i)?;
            if !items.is_empty() {
                edits.insert(file.clone(), items);
            }
        }
        const WHAT: &str = "Edit text and graphics";
        if form.is_board() {
            let items = edits.into_values().next().ok_or("The board changed meanwhile: no item is like that now")?;
            let sheet = self.sheet()?;
            sheet.doc.rewrite(WHAT, &items)?;
            sheet.refresh()?;
            return self.refresh(EditorMode::Pcb);
        }
        let mut names: Vec<PathBuf> = edits.keys().cloned().collect();
        names.sort();
        self.on_sheets(&names, |file, doc| doc.rewrite(WHAT, &edits[file]))
    }
}

#[cfg(test)]
#[path = "text_graphics_tests.rs"]
mod tests;

#[cfg(test)]
mod dimension_tests {
    use super::{About, Manner, Style, list, quote};

    #[test]
    fn dimension_defaults_refresh_the_measurement_but_preserve_arrow_and_offset() {
        use crate::engine::dimensions;
        let d = dimensions::Style::default().start(dimensions::Kind::Aligned, "F.Fab", [0., 0.])
            .drawn([25.4, 0.], Some([0., -5.]));
        let mut n = d.node("F.Fab", list("uuid", [quote("12345678-1234-1234-1234-123456789abc")]));
        let defaults = serde_json::json!({
            "dimension_units": 0, "dimension_precision": 2,
            "dimensions": {"suppress_zeroes": false, "arrow_length": 900000, "extension_offset": 0, "text_position": 1}
        });
        let style = Style { layers: Some(defaults), ..Style::default() };
        style.write(&About::default(), &mut n, Manner { board: true, ..Manner::default() });
        let changed = dimensions::Dimension::read(&n).unwrap();
        assert_eq!(changed.words.text, "1.00");
        assert_eq!((changed.place, changed.arrow, changed.gap), (1, d.arrow, d.gap));
    }
}
