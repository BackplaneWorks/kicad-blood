//! What letters and lines look like, written the way KiCad does: for one item of a board or for many at once.
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use crate::canvas::XY;
use std::collections::HashMap;

/// Older files keep the pen of bold text as wide as it is drawn, newer ones as wide as without bold.
pub(crate) const PLAIN_PEN: f64 = 20260826.;
pub(crate) const BOLDER: f64 = 1.6;

/// What is known of a thing beside itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct About {
    /// Its place in the list of sorts, and that of a text that stands for a reference or a value.
    pub sort: usize,
    pub also: Option<usize>,
    /// The field's name.
    pub field: String,
    /// Of the part it belongs to.
    pub reference: Option<String>,
    pub library: String,
    pub power: bool,
    /// Its own and its owner's.
    pub uuids: [String; 2],
    /// The wire, junction or label that it is or is on: what a net goes by.
    pub wired: bool,
}
/// What a file says once for all of it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Manner {
    pub board: bool,
    /// Bold text has its wide pen written out.
    pub wide: bool,
    /// `hide` stands beside the effects and not in them.
    pub outside: bool,
}
impl Manner {
    pub(crate) fn of(tree: &Sexpr, board: bool) -> Self {
        let version = tree.get("version").and_then(|v| v.num(0)).unwrap_or(0.);
        let fields = || tree.items().iter().filter(|n| matches!(n.key(), "symbol" | "footprint" | "sheet")).flat_map(|n| n.all("property"));
        let inside = fields().any(|p| p.get("effects").is_some_and(|e| e.flag("hide")));
        Self { board, wide: version < PLAIN_PEN, outside: fields().any(|p| p.flag("hide")) || !inside }
    }
}

/// The settings of one layer class from Board Setup.
pub(crate) fn class_of(layer: &str) -> &'static str {
    match layer {
        "Edge.Cuts" => "board_outline",
        l if l.ends_with(".Cu") => "copper",
        l if l.ends_with(".SilkS") || l.ends_with(".Silkscreen") => "silk",
        l if l.ends_with(".CrtYd") || l.ends_with(".Courtyard") => "courtyard",
        l if l.ends_with(".Fab") => "fab",
        _ => "other",
    }
}
pub(crate) fn layer_of(n: &Sexpr) -> String {
    n.get("layer").or_else(|| n.get("layers")).map(|l| l.arg(0)).unwrap_or_default()
}

/// What is to be written; what is `None` stays.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Style {
    /// Everything else comes from here then: the layers' own settings.
    pub layers: Option<serde_json::Value>,
    pub layer: Option<String>,
    pub font: Option<String>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub pen: Option<f64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub visible: Option<bool>,
    pub named: Option<bool>,
    pub upright: Option<bool>,
    pub upwards: Option<bool>,
    /// The angle a label has and the side its words end on.
    pub points: Option<(f64, &'static str)>,
    /// Texts of a footprint go to its middle, by its uuid.
    pub centres: Option<std::rc::Rc<HashMap<String, XY>>>,
    pub mirror: Option<bool>,
    pub knockout: Option<bool>,
    pub across: Option<&'static str>,
    pub along: Option<&'static str>,
    pub colour: Option<Sexpr>,
    pub line: Option<f64>,
    pub kind: Option<String>,
    pub line_colour: Option<Sexpr>,
    pub fill: Option<Sexpr>,
    pub dot: Option<f64>,
}

/// Puts `new` where KiCad writes it: after what comes before it in `order`.
pub(crate) fn put(n: &mut Sexpr, new: Sexpr, order: &[&str]) {
    let key = new.key().to_owned();
    if n.get(&key).is_some() {
        return n.set(new);
    }
    let before = &order[..order.iter().position(|k| *k == key).unwrap_or(order.len())];
    let head = n.items().iter().rposition(|c| before.contains(&c.key())).map(|i| i + 1);
    // Or else after the key and the plain words that follow it.
    let at = head.unwrap_or_else(|| 1 + n.items().iter().skip(1).take_while(|c| matches!(c, Sexpr::Atom(_))).count());
    let at = at.min(n.items().len());
    n.items_mut().insert(at, new);
}
/// A mark that is written as a word or as a list.
pub(crate) fn mark(n: &mut Sexpr, key: &str, on: bool, order: &[&str]) {
    if n.flag(key) != on {
        n.items_mut().retain(|c| c.key() != key && !matches!(c, Sexpr::Atom(a) if a == key));
        if on {
            put(n, list(key, [atom("yes")]), order);
        }
    }
}
/// Whether a text of a footprint turns with it on its head. An older file has the word in the place.
pub(crate) fn is_free(n: &Sexpr) -> bool {
    n.flag("unlocked") || n.get("at").is_some_and(|at| at.flag("unlocked"))
}
/// Keeps a text of a footprint upright, or lets it turn.
pub(crate) fn stand(n: &mut Sexpr, upright: bool) {
    if let Some(at) = n.get_mut("at") {
        at.items_mut().retain(|c| !matches!(c, Sexpr::Atom(a) if a == "unlocked"));
    }
    mark(n, "unlocked", !upright, &IN_TEXT);
}
pub(crate) fn is_hidden(n: &Sexpr) -> bool {
    n.flag("hide") || n.get("effects").is_some_and(|e| e.flag("hide"))
}
/// Shows a field or hides it, with the word beside its effects or in them.
pub(crate) fn show(n: &mut Sexpr, on: bool, outside: bool) {
    if on != is_hidden(n) {
        return;
    }
    mark(n, "hide", false, &IN_TEXT);
    if let Some(e) = n.get_mut("effects") {
        mark(e, "hide", false, &[]);
    }
    match n.get_mut("effects").filter(|_| !outside) {
        _ if on => {}
        Some(e) => mark(e, "hide", true, &["font", "justify"]),
        None => mark(n, "hide", true, &IN_TEXT),
    }
}
pub(crate) const IN_FONT: [&str; 7] = ["face", "size", "line_spacing", "thickness", "bold", "italic", "color"];
pub(crate) const IN_TEXT: [&str; 10] = ["exclude_from_sim", "start", "end", "pts", "at", "unlocked", "layer", "show_name", "do_not_autoplace", "hide"];
pub(crate) const IN_STROKE: [&str; 3] = ["width", "type", "color"];

pub(crate) fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-7
}

impl Style {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    /// Writes it to one thing. What it has not (a line no letters, say) is left out.
    pub(crate) fn write(&self, about: &About, n: &mut Sexpr, manner: Manner) {
        if let Some(defaults) = &self.layers {
            let class = class_of(&layer_of(n));
            let size = |key: &str, usual: f64| defaults[format!("{class}_{key}")].as_f64().unwrap_or(usual);
            let style = Self {
                width: Some(size("text_size_h", 1.)),
                height: Some(size("text_size_v", 1.)),
                pen: Some(size("text_thickness", 0.15)),
                italic: Some(defaults[format!("{class}_text_italic")].as_bool().unwrap_or(false)),
                upright: Some(defaults[format!("{class}_text_upright")].as_bool().unwrap_or(false)),
                line: Some(size("line_width", 0.1)),
                ..Self::default()
            };
            style.write(about, n, manner);
            if let Some(mut dimension) = crate::engine::Dimension::read(n) {
                // PCB_DIMENSION_BASE::StyleFromSettings leaves the arrow and extension alone.
                let d = crate::engine::dimensions::Style::read(defaults);
                dimension.units = d.units;
                dimension.unit_style = d.unit_style;
                dimension.precision = d.precision;
                dimension.short = d.short;
                dimension.place = d.place;
                dimension.turns = d.turns;
                dimension.settle();
                dimension.write(n);
            }
            return;
        }
        if let Some(layer) = &self.layer {
            // Whether it is cut out of a block stands behind the layer's name.
            let cut = n.get("layer").filter(|l| l.flag("knockout")).map(|_| atom("knockout"));
            let new = list("layer", std::iter::once(quote(layer)).chain(cut));
            match n.items().iter().position(|c| matches!(c.key(), "layer" | "layers")) {
                Some(i) => n.items_mut()[i] = new,
                None => put(n, new, &IN_TEXT),
            }
        }
        if about.reference.is_some() && manner.board && n.get("effects").is_some() && let Some(on) = self.upright {
            stand(n, on);
        }
        if n.key() == "property" {
            if let Some(on) = self.visible {
                show(n, on, manner.outside);
            }
            if let Some(on) = self.named && n.flag("show_name") != on {
                n.items_mut().retain(|c| c.key() != "show_name");
                put(n, list("show_name", [atom(if on { "yes" } else { "no" })]), &IN_TEXT);
            }
        }
        if let Some(centres) = &self.centres && matches!(n.key(), "property" | "fp_text")
            && let (Some(&[x, y]), Some(at)) = (centres.get(&about.uuids[1]), n.get_mut("at"))
            && !(at.num(0).is_some_and(|v| (v - x).abs() < 1.5e-6) && at.num(1).is_some_and(|v| (v - y).abs() < 1.5e-6))
        {
            at.items_mut()[1] = num(x);
            at.items_mut()[2] = num(y);
            n.items_mut().retain(|c| c.key() != "render_cache");
        }
        if let Some((angle, side)) = self.points && matches!(n.key(), "label" | "global_label" | "hierarchical_label") {
            if let Some(at) = n.get_mut("at").filter(|at| at.items().len() > 3 && at.num(2) != Some(angle)) {
                at.items_mut()[3] = num(angle);
            }
            if let Some(e) = n.get_mut("effects") {
                let rest: Vec<Sexpr> = e.get("justify").into_iter().flat_map(|j| j.items().iter().skip(1)).filter(|w| !matches!(w.text().as_str(), "left" | "right")).cloned().collect();
                put(e, list("justify", std::iter::once(atom(side)).chain(rest)), &["font", "justify"]);
            }
        }
        // Labels and sheet pins point where they stand; only fields and texts are free to turn.
        if matches!(n.key(), "property" | "text") && !manner.board {
            if let (Some(up), Some(at)) = (self.upwards, n.get_mut("at")) && at.items().len() > 3 && (at.num(2).unwrap_or(0.).rem_euclid(180.) > 45.) != up {
                at.items_mut()[3] = num(if up { 90. } else { 0. });
            }
            if self.across.is_some() || self.along.is_some() {
                self.align(n);
            }
        }
        if manner.board && n.get("effects").is_some() {
            let before = n.get("effects").cloned();
            if self.across.is_some() || self.along.is_some() || self.mirror.is_some() {
                self.align(n);
            }
            if let (Some(on), Some(l)) = (self.knockout, n.get_mut("layer")) {
                l.items_mut().retain(|w| !matches!(w, Sexpr::Atom(a) if a == "knockout"));
                l.items_mut().extend(on.then(|| atom("knockout")));
            }
            if n.get("effects") != before.as_ref() {
                n.items_mut().retain(|c| c.key() != "render_cache");
            }
        }
        self.letters(n, manner);
        // A dimension's text is a text of its own, its lines have their width in its style.
        if n.key() == "dimension" {
            if let Some(text) = n.get_mut("gr_text") {
                self.letters(text, manner);
            }
            if let (Some(w), Some(style)) = (self.line, n.get_mut("style")) {
                style.set(list("thickness", [num(w)]));
            }
        }
        self.lines(n);
    }
    pub(crate) fn align(&self, n: &mut Sexpr) {
        let Some(e) = n.get_mut("effects") else { return };
        let old: Vec<String> = e.get("justify").map(|j| j.items().iter().skip(1).map(Sexpr::text).collect()).unwrap_or_default();
        let one = |new: Option<&'static str>, words: [&'static str; 2]| match new {
            Some(w) => Some(w).filter(|w| words.contains(w)),
            None => words.into_iter().find(|w| old.iter().any(|o| o == w)),
        };
        let words = [one(self.across, ["left", "right"]), one(self.along, ["top", "bottom"]), self.mirror.unwrap_or(old.iter().any(|o| o == "mirror")).then_some("mirror")];
        e.items_mut().retain(|c| c.key() != "justify");
        let words: Vec<Sexpr> = words.into_iter().flatten().map(atom).collect();
        if !words.is_empty() {
            put(e, list("justify", words), &["font", "justify"]);
        }
    }
    fn letters(&self, n: &mut Sexpr, manner: Manner) {
        let Some(font) = n.get_mut("effects").and_then(|e| e.get_mut("font")) else { return };
        let before = font.clone();
        if let Some(name) = &self.font {
            font.items_mut().retain(|c| c.key() != "face");
            if !matches!(name.to_lowercase().as_str(), "kicad font" | "kicad" | "none" | "default") {
                put(font, list("face", [quote(name)]), &IN_FONT);
            }
        }
        // The height comes first in a file.
        let [h, w] = font.xy("size").unwrap_or([1.27; 2]);
        let new = [self.height.unwrap_or(h), self.width.unwrap_or(w)];
        if !close(new[0], h) || !close(new[1], w) {
            put(font, list("size", new.map(num)), &IN_FONT);
        }
        let bold = self.bold.unwrap_or_else(|| font.flag("bold"));
        let wide = |bold: bool, font: &Sexpr| if bold && manner.wide && font.get("face").is_none() { BOLDER } else { 1. };
        let was = font.get("thickness").and_then(|t| t.num(0)).filter(|&t| t > 0.);
        let plain = was.map(|t| t / wide(before.flag("bold"), &before));
        let pen = match self.pen {
            Some(p) => Some(p).filter(|&p| p > 0.),
            None => plain,
        }.map(|p| p * wide(bold, font));
        match pen {
            Some(p) if was.is_none_or(|t| !close(t, p)) => put(font, list("thickness", [num((p * 1e6).round() / 1e6)]), &IN_FONT),
            None if self.pen.is_some() => font.items_mut().retain(|c| c.key() != "thickness"),
            _ => {}
        }
        mark(font, "bold", bold, &IN_FONT);
        if let Some(on) = self.italic {
            mark(font, "italic", on, &IN_FONT);
        }
        if let Some(c) = &self.colour && !manner.board {
            // None is the colour of its layer or class.
            font.items_mut().retain(|c| c.key() != "color");
            if c.num(3) != Some(0.) {
                put(font, c.clone(), &IN_FONT);
            }
        }
        if *font != before {
            // The outlines saved for the old letters.
            n.items_mut().retain(|c| c.key() != "render_cache");
        }
    }
    fn lines(&self, n: &mut Sexpr) {
        if n.key() == "junction" {
            if let Some(d) = self.dot {
                n.set(list("diameter", [num(d)]));
            }
            if let Some(c) = &self.line_colour {
                n.set(c.clone());
            }
            return;
        }
        if let Some(w) = self.line && n.key() != "table_cell" {
            // Boards of old have the width by itself.
            let old = n.get("stroke").is_none() && n.get("width").is_some();
            if old { n.set(list("width", [num(w)])) } else if let Some(s) = n.get_mut("stroke") { put(s, list("width", [num(w)]), &IN_STROKE) }
        }
        if let Some(s) = n.get_mut("stroke") {
            if let Some(kind) = &self.kind {
                put(s, list("type", [atom(kind)]), &IN_STROKE);
            }
            if let Some(c) = &self.line_colour {
                s.items_mut().retain(|c| c.key() != "color");
                if c.num(3) != Some(0.) {
                    put(s, c.clone(), &IN_STROKE);
                }
            }
        }
        if let (Some(c), Some(f)) = (&self.fill, n.get_mut("fill")) {
            let none = c.num(3) == Some(0.);
            if f.get("type").is_some() {
                *f = if none { list("fill", [list("type", [atom("none")])]) } else { list("fill", [list("type", [atom("color")]), c.clone()]) };
            } else {
                f.set(c.clone());
            }
        }
    }
}

