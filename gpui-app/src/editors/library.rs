//! What the symbol and footprint editors share: the open file with its undo history, geometry on KiCad's
//! nodes, hit-testing, and the GPUI view. `symbol_editor` and `footprint_editor` say how each format draws,
//! which tools it has and which fields its items carry.
use super::{
    footprint_editor::FootprintKind,
    sexpr::{self, Sexpr, atom, list, num, quote},
    symbol_editor::SymbolKind,
};
use crate::{
    canvas::{self, Item, Rect, Scene, Shape, Viewport, XY},
    theme::Theme,
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, CursorStyle, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render, ScrollWheelEvent, SharedString, Window, div,
    prelude::*, px, uniform_list,
};
use std::{
    collections::BTreeSet,
    hash::{BuildHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

/// Where a node sits inside its symbol or footprint: `outer` is 0 for a direct child, else the index of the
/// unit that holds it; `inner` is the index within that list. Neither inner index is ever 0 (the keyword).
pub fn id(outer: usize, inner: usize) -> u64 {
    (outer as u64) << 32 | inner as u64
}

pub fn node(cell: &Sexpr, id: u64) -> Option<&Sexpr> {
    let (outer, inner) = ((id >> 32) as usize, id as u32 as usize);
    let parent = if outer == 0 { cell } else { cell.items().get(outer)? };
    parent.items().get(inner).filter(|n| !n.items().is_empty())
}

pub fn node_mut(cell: &mut Sexpr, id: u64) -> Option<&mut Sexpr> {
    node(cell, id)?;
    let (outer, inner) = ((id >> 32) as usize, id as u32 as usize);
    let parent = if outer == 0 { cell } else { &mut cell.items_mut()[outer] };
    parent.items_mut().get_mut(inner)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    /// A pin in a symbol, a pad in a footprint.
    Pin,
    Line,
    Rect,
    Circle,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Text,
    Number,
    Choice(&'static [&'static str]),
    /// `(key yes)`, a bare `key`, or absent.
    Flag,
}

/// One editable value: argument `index` of the list reached through `path`.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub label: String,
    pub path: Vec<&'static str>,
    pub index: usize,
    pub kind: FieldKind,
    pub value: String,
}

pub fn field(node: &Sexpr, label: &str, path: &[&'static str], index: usize, kind: FieldKind) -> Option<Field> {
    let value = if kind == FieldKind::Flag {
        let holder = node.at(&path[..path.len() - 1])?;
        if holder.flag(path[path.len() - 1]) { "yes".into() } else { "no".into() }
    } else {
        let at = node.at(path)?;
        let written = at.arg(index);
        if kind == FieldKind::Number && written.is_empty() { "0".into() } else { written }
    };
    Some(Field { label: label.into(), path: path.to_vec(), index, kind, value })
}

pub fn set_field(node: &mut Sexpr, f: &Field, value: &str) -> Result<(), String> {
    let missing = || format!("{} is no longer there", f.label);
    if f.kind == FieldKind::Flag {
        let (key, parents) = f.path.split_last().ok_or_else(missing)?;
        let mut n = node;
        for k in parents {
            n = n.get_mut(k).ok_or_else(missing)?;
        }
        n.items_mut().retain(|c| !matches!(c, Sexpr::Atom(a) if a == key));
        if value == "yes" || n.get(key).is_some() {
            n.set(list(key, [atom(if value == "yes" { "yes" } else { "no" })]));
        }
        return Ok(());
    }
    let token = match &f.kind {
        FieldKind::Number => {
            let v: f64 = value.trim().parse().map_err(|_| format!("{} must be a number", f.label))?;
            if !v.is_finite() || v.abs() > 10_000. {
                return Err(format!("{} is out of range", f.label));
            }
            if v <= 0. && matches!(f.path.last(), Some(&("size" | "drill"))) {
                return Err(format!("{} must be more than 0", f.label));
            }
            if v < 0. && matches!(f.path.last(), Some(&("length" | "radius" | "width"))) {
                return Err(format!("{} cannot be negative", f.label));
            }
            num(v)
        }
        FieldKind::Choice(options) if options.contains(&value) => atom(value),
        FieldKind::Choice(_) => return Err(format!("{value} is not a {}", f.label.to_lowercase())),
        _ => quote(value),
    };
    let mut n = node;
    for k in &f.path {
        n = n.get_mut(k).ok_or_else(missing)?;
    }
    let items = n.items_mut();
    while items.len() < f.index + 2 {
        items.push(num(0.));
    }
    items[f.index + 1] = token;
    Ok(())
}

/// What differs between the two formats.
pub trait Kind {
    fn tools(&self) -> &'static [(Tool, &'static str, &'static str)];
    /// Symbol files run Y up, footprints Y down like the canvas.
    fn y(&self) -> f64;
    fn grid(&self) -> f64;
    fn draw(&self, doc: &LibDoc, cell: &Sexpr, unit: Unit) -> Vec<Item>;
    /// A new node from the clicked points (file coordinates), and the id of the unit it belongs in.
    fn create(&self, cell: &mut Sexpr, tool: Tool, points: &[XY], unit: Unit) -> Option<u64>;
    /// The fields of an item, or of the whole symbol or footprint for `None`.
    fn fields(&self, cell: &Sexpr, id: Option<u64>) -> Vec<Field>;
    /// Called on every changed cell, to keep names that must agree in step.
    fn settle(&self, before: &Sexpr, after: &mut Sexpr);
}

/// The part of a multi-unit symbol on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit {
    pub number: u32,
    pub style: u32,
}

enum Change {
    Swap(Vec<(usize, Sexpr)>),
    Insert(usize, Sexpr),
    Remove(usize),
}

/// A symbol library (one cell per top-level node of the file) or a footprint (one cell: the file).
pub struct LibDoc {
    pub path: PathBuf,
    cells: Vec<Sexpr>,
    symbols: bool,
    undo: Vec<(Change, u64)>,
    redo: Vec<(Change, u64)>,
    state: u64,
    saved: u64,
    next: u64,
    on_disk: u64,
}

fn digest(bytes: &[u8]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

impl LibDoc {
    pub fn open(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        Self::from_text(path, &text)
    }

    pub fn from_text(path: &Path, text: &str) -> Result<Self, String> {
        let root = sexpr::parse(text).map_err(|e| format!("{}: {e}", path.display()))?;
        let symbols = match root.key() {
            "kicad_symbol_lib" => true,
            "footprint" | "module" => false,
            other => return Err(format!("{} is not a symbol library or footprint ({other:?})", path.display())),
        };
        let cells = match root {
            Sexpr::List(items) if symbols => items,
            root => vec![root],
        };
        Ok(Self {
            path: path.into(),
            cells,
            symbols,
            undo: vec![],
            redo: vec![],
            state: 0,
            saved: 0,
            next: 0,
            on_disk: digest(text.as_bytes()),
        })
    }

    /// The symbols or the footprint in the file: cell index and name.
    pub fn parts(&self) -> Vec<(usize, String)> {
        let it = self.cells.iter().enumerate();
        if self.symbols {
            it.filter(|(_, c)| c.key() == "symbol").map(|(i, c)| (i, c.arg(0))).collect()
        } else {
            it.map(|(i, c)| (i, c.arg(0))).collect()
        }
    }

    pub fn cell(&self, i: usize) -> Option<&Sexpr> {
        self.cells.get(i)
    }

    pub fn dirty(&self) -> bool {
        self.state != self.saved
    }

    fn apply(&mut self, change: Change) -> Change {
        match change {
            Change::Swap(cells) => Change::Swap(
                cells.into_iter().map(|(i, new)| (i, std::mem::replace(&mut self.cells[i], new))).collect(),
            ),
            Change::Insert(i, c) => {
                self.cells.insert(i, c);
                Change::Remove(i)
            }
            Change::Remove(i) => Change::Insert(i, self.cells.remove(i)),
        }
    }

    fn commit(&mut self, change: Change) {
        let back = self.apply(change);
        self.undo.push((back, self.state));
        self.redo.clear();
        self.next += 1;
        self.state = self.next;
    }

    pub fn undo(&mut self) -> bool {
        let Some((change, state)) = self.undo.pop() else { return false };
        let forward = self.apply(change);
        self.redo.push((forward, std::mem::replace(&mut self.state, state)));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((change, state)) = self.redo.pop() else { return false };
        let back = self.apply(change);
        self.undo.push((back, std::mem::replace(&mut self.state, state)));
        true
    }

    /// One undo step. Nothing is recorded when `edit` fails or changes nothing.
    pub fn edit<T>(
        &mut self,
        kind: &dyn Kind,
        i: usize,
        edit: impl FnOnce(&mut Sexpr) -> Result<T, String>,
    ) -> Result<T, String> {
        let before = self.cells.get(i).ok_or("Nothing is open")?;
        let mut after = before.clone();
        let out = edit(&mut after)?;
        if after == *before {
            return Ok(out);
        }
        kind.settle(before, &mut after);
        let (old, new) = (before.arg(0), after.arg(0));
        let mut swap = Vec::new();
        if self.symbols && old != new {
            if new.is_empty() || new.contains(['/', ':']) {
                return Err("A symbol's name cannot be empty or contain / or :".into());
            }
            if self.parts().iter().any(|(_, n)| *n == new) {
                return Err(format!("This library already has a {new}"));
            }
            // Symbols derived from this one name it.
            for (k, c) in self.cells.iter().enumerate() {
                if k != i && c.get("extends").is_some_and(|e| e.arg(0) == old) {
                    let mut c = c.clone();
                    c.set(list("extends", [quote(&new)]));
                    swap.push((k, c));
                }
            }
        }
        swap.push((i, after));
        self.commit(Change::Swap(swap));
        Ok(out)
    }

    pub fn add_symbol(&mut self) -> Result<usize, String> {
        if !self.symbols {
            return Err("A .kicad_mod file holds one footprint".into());
        }
        let names: BTreeSet<String> = self.parts().into_iter().map(|(_, n)| n).collect();
        let name = std::iter::once("NewSymbol".to_string())
            .chain((2..).map(|n| format!("NewSymbol{n}")))
            .find(|n| !names.contains(n))
            .expect("an endless supply of names");
        self.commit(Change::Insert(self.cells.len(), super::symbol_editor::blank(&name)));
        Ok(self.cells.len() - 1)
    }

    pub fn remove_symbol(&mut self, i: usize) -> Result<(), String> {
        let name = match self.cells.get(i) {
            Some(c) if self.symbols && c.key() == "symbol" => c.arg(0),
            _ => return Err("Only a symbol in a library can be deleted".into()),
        };
        if let Some(d) = self.cells.iter().find(|c| c.get("extends").is_some_and(|e| e.arg(0) == name)) {
            return Err(format!("{} is derived from {name}, delete it first", d.arg(0)));
        }
        self.commit(Change::Remove(i));
        Ok(())
    }

    /// The symbol this one is derived from: in this file, or beside it in an unpacked `.kicad_symdir` library.
    pub fn base(&self, cell: &Sexpr) -> Option<Sexpr> {
        let mut name = cell.get("extends")?.arg(0);
        // KiCad allows one level today; the bound keeps a circular file from hanging the editor.
        for _ in 0..8 {
            let near = self.cells.iter().find(|c| c.key() == "symbol" && c.arg(0) == name).cloned();
            let found = near.or_else(|| {
                if name.contains(['/', '\\']) {
                    return None;
                }
                let file = self.path.parent()?.join(format!("{name}.kicad_sym"));
                let root = sexpr::parse(&std::fs::read_to_string(file).ok()?).ok()?;
                root.all("symbol").find(|s| s.arg(0) == name).cloned()
            })?;
            match found.get("extends") {
                Some(e) => name = e.arg(0),
                None => return Some(found),
            }
        }
        None
    }

    pub fn text(&self) -> String {
        if self.symbols { Sexpr::List(self.cells.clone()).to_file() } else { self.cells[0].to_file() }
    }

    /// Refuses when someone else changed the file since it was opened, unless `overwrite`.
    /// With nothing changed the file is left as it is, so its layout is not rewritten for no reason.
    pub fn save(&mut self, overwrite: bool) -> Result<(), String> {
        if !self.dirty() && self.path.exists() {
            return Ok(());
        }
        if !overwrite {
            let now = std::fs::read(&self.path).map_err(|e| format!("Cannot read {}: {e}", self.path.display()))?;
            if digest(&now) != self.on_disk {
                return Err(format!("{} changed on disk since it was opened", self.path.display()));
            }
        }
        self.save_as(&self.path.clone())
    }

    pub fn save_as(&mut self, path: &Path) -> Result<(), String> {
        let text = self.text();
        crate::engine::persist(path, text.as_bytes()).map_err(|e| format!("Cannot save {}: {e}", path.display()))?;
        self.path = path.into();
        self.on_disk = digest(text.as_bytes());
        self.saved = self.state;
        Ok(())
    }
}

/// A random version 4 UUID, as KiCad gives new footprint items.
pub fn uuid() -> Sexpr {
    let r = || std::hash::RandomState::new().hash_one(std::time::Instant::now());
    let v = (r() as u128) << 64 | r() as u128;
    let v = v & !(0xf << 76) & !(0x3 << 62) | 4 << 76 | 2 << 62;
    let h = format!("{v:032x}");
    quote(&format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

/// Apply `f` to every coordinate the item places in its parent, and turn it by `degrees` (visual, CCW).
pub fn transform(n: &mut Sexpr, f: &dyn Fn(XY) -> XY, degrees: f64) {
    let kind = n.key().to_string();
    // Free text in a symbol stores tenths of a degree.
    let unit = if kind == "text" { 10. } else { 1. };
    let turns = matches!(kind.as_str(), "pin" | "pad" | "text" | "fp_text" | "property");
    for c in n.items_mut().iter_mut().filter(|c| !c.items().is_empty()) {
        match c.key() {
            "at" | "start" | "mid" | "end" | "center" | "xy" => {
                let (Some(x), Some(y)) = (c.num(0), c.num(1)) else { continue };
                let [x, y] = f([x, y]);
                let angle = (c.key() == "at" && turns && degrees != 0.)
                    .then(|| num((c.num(2).unwrap_or(0.) + degrees * unit).rem_euclid(360. * unit)));
                let items = c.items_mut();
                items[1] = num(x);
                items[2] = num(y);
                match (angle, items.len()) {
                    (Some(a), 4..) => items[3] = a,
                    (Some(a), _) => items.push(a),
                    _ => {}
                }
            }
            "pts" | "arc" | "polygon" => transform(c, f, 0.),
            _ => {}
        }
    }
}

/// The item's anchor: the point rotation and placement refer to.
pub fn anchor(n: &Sexpr) -> Option<XY> {
    ["at", "center", "start"].iter().find_map(|k| n.xy(k)).or_else(|| n.get("pts")?.xy("xy"))
}

/// Drawing helpers in canvas coordinates; `y` is the file's vertical sign.
pub struct Pen {
    pub items: Vec<Item>,
    pub y: f64,
}

impl Pen {
    pub fn push(&mut self, id: u64, color: u32, shape: Shape) {
        self.items.push(Item { id, layer: 0, color, shape });
    }

    pub fn flip(&self, [x, y]: XY) -> XY {
        [x, y * self.y]
    }

    /// Text at a canvas point. `justify` holds KiCad's words; `~{X}` gets its overbar.
    pub fn text(&mut self, id: u64, color: u32, at: XY, text: &str, h: f64, angle: f64, justify: &[&str]) {
        let (s, c) = angle.to_radians().sin_cos();
        let place = |dx: f64, dy: f64| [at[0] + dx * c + dy * s, at[1] - dx * s + dy * c];
        let lines: Vec<&str> = text.split('\n').collect();
        let step = h * 1.62;
        for (i, line) in lines.iter().enumerate() {
            let (plain, bars) = overbars(line);
            if plain.is_empty() {
                continue;
            }
            let w = canvas::text_width(&plain) * h;
            let has = |k| justify.contains(&k);
            let dx = if has("left") { w / 2. } else if has("right") { -w / 2. } else { 0. };
            let block = step * (lines.len() - 1) as f64;
            let top = if has("top") { h / 2. } else if has("bottom") { -h / 2. - block } else { -block / 2. };
            let dy = top + i as f64 * step;
            for (a, b) in bars {
                let x = |n: usize| {
                    let head: String = plain.chars().take(n).collect();
                    dx - w / 2. + canvas::text_width(&head) * h
                };
                let bar = Shape::Line(place(x(a), dy - h * 0.73), place(x(b), dy - h * 0.73), h / 8.);
                self.push(id, color, bar);
            }
            self.push(id, color, Shape::Text(place(dx, dy), plain, h, angle));
        }
    }

    pub fn arc(&mut self, id: u64, color: u32, [a, m, b]: [XY; 3], w: f64) {
        self.push(id, color, arc_through(a, m, b, w));
    }

    /// A graphic item common to both formats. `fill` is the colour of its inside.
    pub fn graphic(&mut self, id: u64, n: &Sexpr, color: u32, fill: Option<u32>, w: f64) {
        let p = |k: &str| n.xy(k).map(|p| self.flip(p));
        let mut closed: Option<Vec<XY>> = None;
        match n.key().trim_start_matches("fp_").trim_start_matches("gr_") {
            "line" => {
                if let (Some(a), Some(b)) = (p("start"), p("end")) {
                    self.push(id, color, Shape::Line(a, b, w));
                }
            }
            "rect" | "rectangle" => {
                if let (Some([x, y]), Some([r, b])) = (p("start"), p("end")) {
                    closed = Some(vec![[x, y], [r, y], [r, b], [x, b]]);
                }
            }
            "circle" => {
                let radius = n.get("radius").and_then(|r| r.num(0));
                if let Some(c) = p("center") {
                    let r = radius.or_else(|| p("end").map(|e| (e[0] - c[0]).hypot(e[1] - c[1]))).unwrap_or(0.);
                    if let Some(f) = fill {
                        self.push(id, f, Shape::Circle(c, r, 0.));
                    }
                    self.push(id, color, Shape::Circle(c, r, w.max(0.01)));
                }
            }
            "arc" => match (p("start"), p("mid"), p("end")) {
                (Some(a), Some(m), Some(b)) => self.arc(id, color, [a, m, b], w),
                // Before KiCad 6 an arc was its centre, its first point and a clockwise angle.
                (Some(c), None, Some(a)) => {
                    let turn = n.get("angle").and_then(|a| a.num(0)).unwrap_or(0.);
                    let at = |t: f64| spin(a, c, -t);
                    self.arc(id, color, [a, at(turn / 2.), at(turn)], w);
                }
                _ => {}
            },
            "poly" | "polyline" => {
                let pts = self.points(n);
                let shut = pts.len() > 2 && (n.key() != "polyline" || pts.first() == pts.last());
                if shut {
                    closed = Some(pts);
                } else {
                    if let (Some(f), 3..) = (fill, pts.len()) {
                        self.push(id, f, Shape::Polygon(pts.clone(), 0.));
                    }
                    for s in pts.windows(2) {
                        self.push(id, color, Shape::Line(s[0], s[1], w));
                    }
                }
            }
            "curve" | "bezier" => {
                let q = self.points(n);
                if let [a, b, c, d] = q[..] {
                    let at = |t: f64| {
                        let u = 1. - t;
                        std::array::from_fn(|i| {
                            u * u * u * a[i] + 3. * u * u * t * b[i] + 3. * u * t * t * c[i] + t * t * t * d[i]
                        })
                    };
                    for k in 0..24 {
                        let line = Shape::Line(at(k as f64 / 24.), at((k + 1) as f64 / 24.), w);
                        self.push(id, color, line);
                    }
                }
            }
            _ => {}
        }
        if let Some(pts) = closed {
            if let Some(f) = fill {
                self.push(id, f, Shape::Polygon(pts.clone(), 0.));
            }
            // A zero stroke means "fill" to the canvas, and "as thin as you draw" to KiCad.
            self.push(id, color, Shape::Polygon(pts, w.max(0.01)));
        }
    }

    fn points(&self, n: &Sexpr) -> Vec<XY> {
        let mut out = Vec::new();
        for c in n.get("pts").map(Sexpr::items).unwrap_or(&[]) {
            if let (Some(x), Some(y)) = (c.num(0), c.num(1)) {
                out.push(self.flip([x, y]));
            } else if let (Some(a), Some(m), Some(b)) = (c.xy("start"), c.xy("mid"), c.xy("end")) {
                out.extend(flatten(&arc_through(self.flip(a), self.flip(m), self.flip(b), 0.)));
            }
        }
        out
    }
}

/// `p` turned about `c` by `degrees` counter-clockwise on screen (canvas coordinates, Y down).
pub fn spin(p: XY, c: XY, degrees: f64) -> XY {
    let (s, k) = degrees.to_radians().sin_cos();
    let (x, y) = (p[0] - c[0], p[1] - c[1]);
    [c[0] + x * k + y * s, c[1] - x * s + y * k]
}

fn arc_through(a: XY, m: XY, b: XY, w: f64) -> Shape {
    let (ax, ay, bx, by) = (m[0] - a[0], m[1] - a[1], b[0] - a[0], b[1] - a[1]);
    let d = 2. * (ax * by - ay * bx);
    if d.abs() < 1e-9 {
        return Shape::Line(a, b, w);
    }
    let (q, r) = (ax * ax + ay * ay, bx * bx + by * by);
    let c = [a[0] + (by * q - ay * r) / d, a[1] + (ax * r - bx * q) / d];
    let angle = |p: XY| (c[1] - p[1]).atan2(p[0] - c[0]).to_degrees();
    let (s, mid, end) = (angle(a), angle(m), angle(b));
    let (mid, end) = ((mid - s).rem_euclid(360.), (end - s).rem_euclid(360.));
    let sweep = if mid <= end { end } else { end - 360. };
    Shape::Arc(c, (a[0] - c[0]).hypot(a[1] - c[1]), s, sweep, w)
}

fn flatten(arc: &Shape) -> Vec<XY> {
    match *arc {
        Shape::Arc(c, r, start, sweep, _) => {
            let n = (sweep.abs() / 10.).ceil().max(1.) as usize;
            let at = |i| spin([c[0] + r, c[1]], c, start + sweep * i as f64 / n as f64);
            (0..=n).map(at).collect()
        }
        Shape::Line(a, b, _) => vec![a, b],
        _ => vec![],
    }
}

/// `~{RESET}/A` as `RESET/A` and the character ranges under a bar.
fn overbars(s: &str) -> (String, Vec<(usize, usize)>) {
    let (mut out, mut bars, mut open) = (String::new(), vec![], None);
    let mut rest = s;
    let mut n = 0;
    while let Some(c) = rest.chars().next() {
        if let (Some(r), None) = (rest.strip_prefix("~{"), open) {
            open = Some(n);
            rest = r;
            continue;
        }
        rest = &rest[c.len_utf8()..];
        if let ('}', Some(from)) = (c, open) {
            bars.push((from, n));
            open = None;
            continue;
        }
        out.push(c);
        n += 1;
    }
    (out, bars)
}

/// Height, justification words and visibility of an item that carries `(effects ...)`.
pub fn effects(n: &Sexpr) -> (f64, Vec<String>, bool) {
    let e = n.get("effects");
    let h = n.at(&["effects", "font", "size"]).and_then(|s| s.num(0)).unwrap_or(1.27);
    let words = e.and_then(|e| e.get("justify")).map(|j| j.items()[1..].iter().map(Sexpr::text).collect());
    (h, words.unwrap_or_default(), n.flag("hide") || e.is_some_and(|e| e.flag("hide")))
}

pub fn font(h: f64) -> Sexpr {
    list("effects", [list("font", [list("size", [num(h), num(h)])])])
}

pub fn stroke_width(n: &Sexpr) -> Option<f64> {
    n.at(&["stroke", "width"]).or_else(|| n.get("width")).and_then(|w| w.num(0))
}

fn to_segment(p: XY, a: XY, b: XY) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = dx * dx + dy * dy;
    let t = if len > 0. { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len).clamp(0., 1.) } else { 0. };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

fn distance(shape: &Shape, p: XY) -> f64 {
    let outline = |v: &[XY]| {
        (0..v.len()).map(|i| to_segment(p, v[i], v[(i + 1) % v.len()])).fold(f64::INFINITY, f64::min)
    };
    let inside = |v: &[XY]| {
        let mut odd = false;
        for i in 0..v.len() {
            let ([x, y], [r, b]) = (v[i], v[(i + 1) % v.len()]);
            if (y > p[1]) != (b > p[1]) && p[0] < (r - x) * (p[1] - y) / (b - y) + x {
                odd = !odd;
            }
        }
        odd
    };
    let boxed = |c: XY, [w, h]: XY, angle: f64| {
        let q = spin(p, c, -angle);
        let (dx, dy) = ((q[0] - c[0]).abs() - w / 2., (q[1] - c[1]).abs() - h / 2.);
        dx.max(0.).hypot(dy.max(0.))
    };
    match shape {
        Shape::Line(a, b, w) => to_segment(p, *a, *b) - w / 2.,
        Shape::Circle(c, r, w) => {
            let d = (p[0] - c[0]).hypot(p[1] - c[1]) - r;
            if *w == 0. { d } else { d.abs() - w / 2. }
        }
        Shape::Polygon(v, w) if *w == 0. => if inside(v) { 0. } else { outline(v) },
        Shape::Polygon(v, w) => outline(v) - w / 2.,
        Shape::Rect(c, size, angle, _) => boxed(*c, *size, *angle),
        Shape::Text(c, s, h, angle) => boxed(*c, [canvas::text_width(s) * h, *h], *angle),
        arc => flatten(arc).windows(2).map(|s| to_segment(p, s[0], s[1])).fold(f64::INFINITY, f64::min),
    }
}

fn area([x, y, r, b]: Rect) -> f64 {
    (r - x) * (b - y)
}

/// The item under the pointer; the smallest wins, so a pin inside a body can still be picked.
pub fn hit(items: &[Item], p: XY, slack: f64) -> Option<u64> {
    items
        .iter()
        .rev()
        .filter(|i| i.id != 0 && distance(&i.shape, p) <= slack)
        .min_by(|a, b| area(a.bounds()).total_cmp(&area(b.bounds())))
        .map(|i| i.id)
}

/// Items wholly inside `r`, or touching it when `crossing`.
pub fn within(items: &[Item], r: Rect, crossing: bool) -> BTreeSet<u64> {
    let (mut inside, mut out) = (BTreeSet::new(), BTreeSet::new());
    for i in items.iter().filter(|i| i.id != 0) {
        let b = i.bounds();
        if b[0] >= r[0] && b[1] >= r[1] && b[2] <= r[2] && b[3] <= r[3] {
            inside.insert(i.id);
        } else {
            let touches = b[0] <= r[2] && b[2] >= r[0] && b[1] <= r[3] && b[3] >= r[1];
            if touches && crossing {
                inside.insert(i.id);
            }
            out.insert(i.id);
        }
    }
    if crossing { inside } else { inside.difference(&out).copied().collect() }
}

enum Drag {
    Pan(gpui::Point<gpui::Pixels>),
    Move { from: XY, to: XY },
    Marquee { from: XY, to: XY, add: bool },
}

pub enum LibraryEvent {
    /// The dirty flag, title or open file may have changed.
    Changed,
}

/// The symbol or footprint editor. Mount it as a view; it handles its own keys while focused.
pub struct LibraryEditor {
    pub doc: LibDoc,
    kind: Box<dyn Kind>,
    theme: Theme,
    focus: FocusHandle,
    view: Viewport,
    scene: Scene,
    current: usize,
    unit: Unit,
    selected: BTreeSet<u64>,
    tool: Tool,
    points: Vec<XY>,
    drag: Option<Drag>,
    editing: Option<(usize, String)>,
    message: Option<String>,
    /// Save was refused because the file changed on disk; saving again overwrites it.
    conflict: bool,
}

impl EventEmitter<LibraryEvent> for LibraryEditor {}

impl Focusable for LibraryEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl LibraryEditor {
    pub fn open(path: &Path, cx: &mut App) -> Result<Entity<Self>, String> {
        let doc = LibDoc::open(path)?;
        Ok(cx.new(|cx| Self::new(doc, cx)))
    }

    /// For a document read on a background thread.
    pub fn new(doc: LibDoc, cx: &mut Context<Self>) -> Self {
        let kind: Box<dyn Kind> = if doc.symbols { Box::new(SymbolKind) } else { Box::new(FootprintKind) };
        let current = doc.parts().first().map_or(0, |p| p.0);
        let mut view = Viewport::default();
        view.grid_mm = kind.grid();
        let mut this = Self {
            doc,
            kind,
            theme: Theme::default(),
            focus: cx.focus_handle(),
            view,
            scene: Scene::default(),
            current,
            unit: Unit { number: 1, style: 1 },
            selected: BTreeSet::new(),
            tool: Tool::Select,
            points: vec![],
            drag: None,
            editing: None,
            message: None,
            conflict: false,
        };
        this.show(current, cx);
        this
    }

    pub fn dirty(&self) -> bool {
        self.doc.dirty()
    }

    pub fn title(&self) -> String {
        let name = self.doc.path.file_name().unwrap_or_default().to_string_lossy();
        format!("{name}{}", if self.dirty() { " *" } else { "" })
    }

    /// Show one symbol of the library, by the index `LibDoc::parts` gives.
    pub fn show(&mut self, cell: usize, cx: &mut Context<Self>) {
        self.current = cell;
        self.unit = Unit { number: 1, style: 1 };
        self.selected.clear();
        self.cancel();
        self.refresh(cx);
        self.view.fit(self.scene.bounds());
    }

    fn cancel(&mut self) {
        self.points.clear();
        self.drag = None;
        self.editing = None;
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let items = self.doc.cell(self.current).map(|c| self.kind.draw(&self.doc, c, self.unit)).unwrap_or_default();
        self.selected.retain(|id| items.iter().any(|i| i.id == *id));
        self.scene = Scene::new(items);
        self.sync(cx);
        cx.emit(LibraryEvent::Changed);
    }

    /// Selection and previews, without redrawing the part itself.
    fn sync(&mut self, cx: &mut Context<Self>) {
        self.scene.selected = self.selected.iter().copied().collect();
        self.scene.overlay = self.overlay();
        cx.notify();
    }

    fn overlay(&self) -> Vec<Item> {
        const GHOST: u32 = 0xcbf1ffc0;
        let line = |shape| Item { id: 0, layer: 0, color: GHOST, shape };
        let hair = 1.5 / self.view.px_per_mm();
        // The origin cross is in millimetres: the zoom is not known until the first layout. No width draws a hairline.
        let o = self.kind.grid();
        let mut out = vec![line(Shape::Line([-o, 0.], [o, 0.], 0.)), line(Shape::Line([0., -o], [0., o], 0.))];
        match &self.drag {
            Some(Drag::Move { from, to }) if from != to => {
                let d = [to[0] - from[0], to[1] - from[1]];
                let picked = self.scene.items().iter().filter(|i| self.selected.contains(&i.id));
                out.extend(picked.map(|i| Item { shape: super::tools::shifted(&i.shape, d), ..i.clone() }));
            }
            Some(Drag::Marquee { from: [x, y], to: [r, b], .. }) => {
                out.push(line(Shape::Polygon(vec![[*x, *y], [*r, *y], [*r, *b], [*x, *b]], hair)));
            }
            _ => {}
        }
        if let (Some(&a), Some(c)) = (self.points.last(), self.view.cursor.map(|c| self.view.snap(c))) {
            match self.tool {
                Tool::Line => {
                    out.extend(self.points.windows(2).map(|s| line(Shape::Line(s[0], s[1], hair))));
                    out.push(line(Shape::Line(a, c, hair)));
                }
                Tool::Rect => out.push(line(Shape::Polygon(vec![a, [c[0], a[1]], c, [a[0], c[1]]], hair))),
                Tool::Circle => {
                    out.push(line(Shape::Circle(a, (c[0] - a[0]).hypot(c[1] - a[1]).max(hair), hair)))
                }
                _ => {}
            }
        }
        out
    }

    fn attempt<T>(&mut self, cx: &mut Context<Self>, r: Result<T, String>) -> Option<T> {
        let ok = match r {
            Ok(v) => {
                self.message = None;
                Some(v)
            }
            Err(e) => {
                self.message = Some(e);
                None
            }
        };
        self.refresh(cx);
        ok
    }

    fn edit_selected(&mut self, cx: &mut Context<Self>, f: impl Fn(&mut Sexpr)) {
        let ids = self.selected.clone();
        let r = self.doc.edit(&*self.kind, self.current, |cell| {
            ids.iter().filter_map(|id| node_mut(cell, *id).map(&f)).for_each(drop);
            Ok(())
        });
        self.attempt(cx, r);
    }

    /// `delta` in canvas millimetres.
    pub fn move_selected(&mut self, [dx, dy]: XY, cx: &mut Context<Self>) {
        let dy = dy * self.kind.y();
        self.edit_selected(cx, |n| transform(n, &|[x, y]| [x + dx, y + dy], 0.));
    }

    fn pivot(&self) -> Option<XY> {
        let cell = self.doc.cell(self.current)?;
        if let (1, Some(id)) = (self.selected.len(), self.selected.first()) {
            return anchor(node(cell, *id)?);
        }
        let [x, y, r, b] = self.scene.selection_bounds()?;
        let [cx, cy] = self.view.snap([(x + r) / 2., (y + b) / 2.]);
        Some([cx, cy * self.kind.y()])
    }

    pub fn rotate_selected(&mut self, degrees: f64, cx: &mut Context<Self>) {
        let Some(c) = self.pivot() else { return };
        // `spin` works on a Y-down screen; a Y-up file turns the other way.
        let turn = degrees * self.kind.y();
        self.edit_selected(cx, |n| transform(n, &|p| spin(p, c, turn), degrees));
    }

    pub fn mirror_selected(&mut self, cx: &mut Context<Self>) {
        let Some([cx0, _]) = self.pivot() else { return };
        self.edit_selected(cx, |n| {
            transform(n, &|[x, y]| [2. * cx0 - x, y], 0.);
            if let ("pin", Some(at)) = (n.key().to_string().as_str(), n.get_mut("at")) {
                let a = at.num(2).unwrap_or(0.);
                if a.rem_euclid(180.) == 0. && at.items().len() > 3 {
                    at.items_mut()[3] = num((180. - a).rem_euclid(360.));
                }
            }
        });
    }

    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let ids = std::mem::take(&mut self.selected);
        let r = self.doc.edit(&*self.kind, self.current, |cell| {
            if ids.iter().any(|id| node(cell, *id).is_some_and(|n| n.key() == "property")) {
                return Err("Fields cannot be deleted here, hide them instead".into());
            }
            for id in ids.iter().rev() {
                let (outer, inner) = ((id >> 32) as usize, *id as u32 as usize);
                let parent = if outer == 0 { &mut *cell } else { &mut cell.items_mut()[outer] };
                parent.items_mut().remove(inner);
            }
            Ok(())
        });
        self.attempt(cx, r);
    }

    pub fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        let (ids, g) = (self.selected.clone(), self.view.grid_mm);
        let r = self.doc.edit(&*self.kind, self.current, |cell| {
            let mut made = BTreeSet::new();
            for i in ids {
                let Some(mut n) = node(cell, i).filter(|n| n.key() != "property").cloned() else { continue };
                transform(&mut n, &|[x, y]| [x + g, y + g], 0.);
                for key in ["uuid", "tstamp"] {
                    if let Some(u) = n.get_mut(key) {
                        u.items_mut()[1] = uuid();
                    }
                }
                let outer = (i >> 32) as usize;
                let parent = if outer == 0 { &mut *cell } else { &mut cell.items_mut()[outer] };
                parent.items_mut().push(n);
                made.insert(id(outer, parent.items().len() - 1));
            }
            Ok(made)
        });
        if let Ok(made) = &r {
            self.selected = made.clone();
        }
        self.attempt(cx, r);
    }

    pub fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let r = self.doc.save(self.conflict);
        self.conflict = r.is_err() && !self.conflict && self.doc.path.exists();
        let r = r.map_err(|e| if self.conflict { format!("{e}. Save again to overwrite it.") } else { e });
        let ok = self.attempt(cx, r).is_some();
        if ok {
            self.message = Some(format!("Saved {}", self.doc.path.display()));
        }
        ok
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.cancel();
        self.selected.clear();
        self.doc.undo();
        self.still_there(cx);
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.cancel();
        self.selected.clear();
        self.doc.redo();
        self.still_there(cx);
    }

    /// Undo can take away the symbol on screen.
    fn still_there(&mut self, cx: &mut Context<Self>) {
        let parts = self.doc.parts();
        if !parts.iter().any(|p| p.0 == self.current) {
            self.show(parts.last().map_or(0, |p| p.0), cx);
        } else {
            self.refresh(cx);
        }
    }

    fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.cancel();
        self.tool = tool;
        if tool != Tool::Select {
            self.selected.clear();
        }
        self.sync(cx);
    }

    /// Finish the shape under way with the points placed so far.
    fn finish(&mut self, cx: &mut Context<Self>) {
        let y = self.kind.y();
        let points: Vec<XY> = self.points.drain(..).map(|p| [p[0], p[1] * y]).collect();
        let (tool, unit) = (self.tool, self.unit);
        let kind = &*self.kind;
        let r = self.doc.edit(kind, self.current, |cell| Ok(kind.create(cell, tool, &points, unit)));
        if let Some(Some(id)) = self.attempt(cx, r) {
            self.selected = [id].into();
            self.sync(cx);
        }
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window);
        self.commit_field(cx);
        let raw = self.view.pointer(e.position);
        let at = self.view.snap(raw);
        if e.button != MouseButton::Left {
            self.drag = Some(Drag::Pan(e.position));
            return;
        }
        match self.tool {
            Tool::Select => {
                let add = e.modifiers.shift || e.modifiers.control;
                match hit(self.scene.items(), raw, 5. / self.view.px_per_mm()) {
                    Some(id) => {
                        if add {
                            if !self.selected.remove(&id) {
                                self.selected.insert(id);
                            }
                        } else if !self.selected.contains(&id) {
                            self.selected = [id].into();
                        }
                        self.drag = Some(Drag::Move { from: at, to: at });
                    }
                    None => {
                        if !add {
                            self.selected.clear();
                        }
                        self.drag = Some(Drag::Marquee { from: raw, to: raw, add });
                    }
                }
            }
            Tool::Pin | Tool::Text => {
                self.points = vec![at];
                self.finish(cx);
            }
            Tool::Rect | Tool::Circle => {
                if self.points.first() != Some(&at) {
                    self.points.push(at);
                }
                if self.points.len() == 2 {
                    self.finish(cx);
                }
            }
            Tool::Line => {
                if e.click_count > 1 && self.points.len() > 1 {
                    self.finish(cx);
                } else if self.points.last() != Some(&at) {
                    self.points.push(at);
                }
            }
        }
        self.sync(cx);
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let raw = self.view.pointer(e.position);
        let at = self.view.snap(raw);
        match &mut self.drag {
            Some(Drag::Pan(last)) => {
                let d = e.position - *last;
                *last = e.position;
                self.view.pan([f32::from(d.x) as f64, f32::from(d.y) as f64]);
            }
            Some(Drag::Move { to, .. }) => *to = at,
            Some(Drag::Marquee { to, .. }) => *to = raw,
            None => {}
        }
        self.sync(cx);
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        match self.drag.take() {
            Some(Drag::Move { from, to }) if from != to => self.move_selected([to[0] - from[0], to[1] - from[1]], cx),
            Some(Drag::Marquee { from: [x, y], to: [r, b], add }) => {
                // As in KiCad: left to right takes what is inside, right to left what it touches.
                let found = within(self.scene.items(), [x.min(r), y.min(b), x.max(r), y.max(b)], r < x);
                if !add {
                    self.selected.clear();
                }
                self.selected.extend(found);
            }
            _ => {}
        }
        self.sync(cx);
    }

    fn scroll(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let d = e.delta.pixel_delta(px(40.));
        self.view.zoom(e.position, (f32::from(d.y) as f64 * 0.005).exp());
        self.sync(cx);
    }

    /// Pointer position in the file's own axes, so it agrees with the X and Y fields.
    fn status(&self) -> String {
        let [x, y] = self.view.snap(self.view.cursor.unwrap_or_default());
        // Adding zero turns -0 into 0.
        format!("X {:.3}   Y {:.3}   Grid {} mm (N)", x + 0., y * self.kind.y() + 0., self.view.grid_mm)
    }

    fn fields(&self) -> Vec<Field> {
        let Some(cell) = self.doc.cell(self.current) else { return vec![] };
        match self.selected.len() {
            0 => self.kind.fields(cell, None),
            1 => self.kind.fields(cell, self.selected.first().copied()),
            _ => vec![],
        }
    }

    fn set(&mut self, f: &Field, value: &str, cx: &mut Context<Self>) {
        let target = self.selected.first().copied();
        let r = self.doc.edit(&*self.kind, self.current, |cell| match target {
            Some(id) => set_field(node_mut(cell, id).ok_or("The item is gone")?, f, value),
            // `property:Name` picks the symbol's or footprint's own field by name.
            None => match f.path.first().and_then(|p| p.strip_prefix("property:")) {
                Some("") => {
                    let named = |n: &&mut Sexpr| n.key() == "property" && n.arg(0) == f.label;
                    let n = cell.items_mut().iter_mut().find(named).ok_or("The field is gone")?;
                    n.items_mut()[2] = quote(value);
                    Ok(())
                }
                _ => set_field(cell, f, value),
            },
        });
        self.attempt(cx, r);
    }

    fn commit_field(&mut self, cx: &mut Context<Self>) {
        let Some((i, value)) = self.editing.take() else { return };
        if let Some(f) = self.fields().into_iter().nth(i).filter(|f| f.value != value) {
            self.set(&f, &value, cx);
        }
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let (ctrl, shift) = (k.modifiers.secondary(), k.modifiers.shift);
        if let Some((_, value)) = &mut self.editing {
            match k.key.as_str() {
                "enter" | "tab" => self.commit_field(cx),
                "escape" => self.editing = None,
                "backspace" => {
                    value.pop();
                }
                "v" if ctrl => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        value.push_str(t.trim_end_matches('\n'));
                    }
                }
                "c" if ctrl => cx.write_to_clipboard(ClipboardItem::new_string(value.clone())),
                "u" if ctrl => value.clear(),
                _ if !ctrl => value.push_str(k.key_char.as_deref().unwrap_or("")),
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let g = self.view.grid_mm;
        match (ctrl, k.key.as_str()) {
            (true, "z") if shift => self.redo(cx),
            (true, "z") => self.undo(cx),
            (true, "y") => self.redo(cx),
            (true, "s") if !shift => drop(self.save(cx)),
            (true, "d") => self.duplicate_selected(cx),
            (true, "a") => {
                self.selected = self.scene.items().iter().map(|i| i.id).filter(|i| *i != 0).collect();
                self.sync(cx);
            }
            (false, "escape") if self.points.is_empty() && self.drag.is_none() => self.set_tool(Tool::Select, cx),
            (false, "escape") => {
                self.cancel();
                self.sync(cx);
            }
            (false, "enter" | "end") if self.points.len() > 1 => self.finish(cx),
            (false, "delete" | "backspace") => self.delete_selected(cx),
            (false, "r") => self.rotate_selected(if shift { -90. } else { 90. }, cx),
            (false, "x") if self.kind.y() < 0. => self.mirror_selected(cx),
            (false, "home" | "f") => {
                self.view.fit(self.scene.bounds());
                cx.notify();
            }
            (false, "n") => {
                let steps: &[f64] = if self.kind.y() < 0. { &[1.27, 0.635, 0.254, 2.54] } else { &[0.05, 0.1, 0.25, 0.5, 1.] };
                let i = steps.iter().position(|s| *s == g).map_or(0, |i| (i + 1) % steps.len());
                self.view.grid_mm = steps[i];
                cx.notify();
            }
            (false, "left") => self.move_selected([-g, 0.], cx),
            (false, "right") => self.move_selected([g, 0.], cx),
            (false, "up") => self.move_selected([0., -g], cx),
            (false, "down") => self.move_selected([0., g], cx),
            (false, key) => match self.kind.tools().iter().find(|t| t.2.eq_ignore_ascii_case(key)) {
                Some(t) => self.set_tool(t.0, cx),
                None => return,
            },
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_parts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let parts = self.doc.parts();
        let button = |id: &'static str, label: &'static str| {
            div().id(id).px_2().py_1().cursor_pointer().text_color(t.accent()).hover(|s| s.bg(t.hover())).child(label)
        };
        div()
            .w(px(200.))
            .h_full()
            .flex()
            .flex_col()
            .bg(t.panel())
            .border_r_1()
            .border_color(t.line())
            .child(div().px_2().py_1().text_color(t.dim()).child(if parts.len() == 1 { "1 symbol".into() } else { format!("{} symbols", parts.len()) }))
            .child(
                uniform_list(
                    "parts",
                    parts.len(),
                    cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                        let t = &this.theme;
                        range
                            .map(|i| {
                                let (cell, name) = parts[i].clone();
                                let on = cell == this.current;
                                div()
                                    .id(i)
                                    .px_2()
                                    .py(px(3.))
                                    .cursor_pointer()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .when(on, |d| d.bg(t.active()))
                                    .hover(|s| s.bg(t.hover()))
                                    .child(name)
                                    .on_click(cx.listener(move |this, _, _, cx| this.show(cell, cx)))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1(),
            )
            .child(
                div()
                    .flex()
                    .border_t_1()
                    .border_color(t.line())
                    .child(button("new", "New").on_click(cx.listener(|this, _, _, cx| {
                        let r = this.doc.add_symbol();
                        if let Some(i) = this.attempt(cx, r) {
                            this.show(i, cx);
                        }
                    })))
                    .child(button("remove", "Delete").on_click(cx.listener(|this, _, _, cx| {
                        let r = this.doc.remove_symbol(this.current);
                        if this.attempt(cx, r).is_some() {
                            this.still_there(cx);
                        }
                    }))),
            )
    }

    fn render_fields(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let title = match self.selected.len() {
            0 => self.doc.cell(self.current).map(|c| c.arg(0)).unwrap_or_default(),
            1 => {
                let n = self.doc.cell(self.current).and_then(|c| node(c, *self.selected.first()?));
                let kind = n.map(|n| n.key().trim_start_matches("fp_").to_string()).unwrap_or_default();
                kind[..1.min(kind.len())].to_uppercase() + kind.get(1..).unwrap_or("")
            }
            n => format!("{n} items selected"),
        };
        let rows: Vec<AnyElement> = self
            .fields()
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let open = self.editing.as_ref().filter(|(at, _)| *at == i).map(|(_, v)| format!("{v}|"));
                let shown = open.clone().unwrap_or_else(|| if f.value.is_empty() { "-".into() } else { f.value.clone() });
                div()
                    .id(("field", i))
                    .px_2()
                    .py(px(3.))
                    .flex()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover()))
                    .when(open.is_some(), |d| d.bg(t.active()))
                    .child(div().w(px(88.)).flex_shrink_0().text_color(t.dim()).child(f.label.clone()))
                    .child(div().flex_1().min_w_0().overflow_hidden().child(SharedString::from(shown)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window);
                        this.commit_field(cx);
                        let next = match &f.kind {
                            FieldKind::Flag => Some(if f.value == "yes" { "no" } else { "yes" }),
                            FieldKind::Choice(o) => {
                                Some(o[o.iter().position(|v| *v == f.value).map_or(0, |i| (i + 1) % o.len())])
                            }
                            _ => None,
                        };
                        match next {
                            Some(v) => this.set(&f, v, cx),
                            None => this.editing = Some((i, f.value.clone())),
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .id("fields")
            .w(px(260.))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .bg(t.panel())
            .border_l_1()
            .border_color(t.line())
            .child(div().px_2().py_1().bg(t.raise()).overflow_hidden().child(title))
            .children(rows)
    }
}

impl Render for LibraryEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let symbols = self.doc.symbols;
        let units = self.doc.cell(self.current).map_or(1, |c| super::symbol_editor::units(&self.doc, c));
        let parts = symbols.then(|| self.render_parts(cx).into_any_element());
        let fields = self.render_fields(cx).into_any_element();
        let t = &self.theme;
        let mut bar = div().flex().items_center().px_1().bg(t.panel()).border_b_1().border_color(t.line());
        for (i, (tool, label, key)) in self.kind.tools().iter().enumerate() {
            let on = *tool == self.tool;
            bar = bar.child(
                div()
                    .id(("tool", i))
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.active()).text_color(t.accent()))
                    .hover(|s| s.bg(t.hover()))
                    .child(format!("{label} ({key})"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window);
                        this.set_tool(*tool, cx);
                    })),
            );
        }
        if units > 1 {
            bar = bar.child(
                div()
                    .id("unit")
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover()))
                    .child(format!("Unit {} of {units}", self.unit.number))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.unit.number = this.unit.number % units + 1;
                        this.selected.clear();
                        this.cancel();
                        this.refresh(cx);
                    })),
            );
        }
        bar = bar.child(div().flex_1()).child(div().px_2().text_color(t.dim()).child(self.title()));
        let middle = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .cursor(CursorStyle::Crosshair)
            .child(canvas::render(&self.view, &self.scene))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll_wheel(cx.listener(Self::scroll))
            .when_some(self.message.clone(), |d, m| {
                d.child(
                    div()
                        .absolute()
                        .left_2()
                        .right_2()
                        .bottom_2()
                        .px_2()
                        .py_1()
                        .bg(t.raise())
                        .border_1()
                        .border_color(t.line())
                        .text_color(t.warn())
                        .child(m),
                )
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg())
            .text_color(t.text())
            .text_size(px(12.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(bar)
            .child(div().flex().flex_1().min_h_0().children(parts).child(middle).child(fields))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .bg(t.panel())
                    .border_t_1()
                    .border_color(t.line())
                    .text_color(t.dim())
                    .child(self.status()),
            )
    }
}
