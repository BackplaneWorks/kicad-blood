//! Changes to many items at once: Edit Tracks & Vias, Global Deletions, Swap Layers, and in
//! `arrange` those that put items in place. One form with ticks, lists and lines to type in does
//! them all, and says what it is about to change before it does.
use super::*;
use crate::engine::{Class, Line, NetSizes, Spot};
use board_setup::{Clip, TextBox};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use crate::editors::tools::Place;
use ui::{Icon, icon};

#[path = "arrange.rs"]
mod arrange;
#[path = "teardrops.rs"]
mod drops;
#[path = "pad.rs"]
mod pad;
#[path = "item_form.rs"]
mod item_form;
#[path = "cleanup.rs"]
mod cleanup;
#[path = "cleanup_drawings.rs"]
mod cleanup_drawings;
#[path = "options.rs"]
mod options;
#[path = "renew.rs"]
mod renew;
#[path = "renew_parts.rs"]
mod renew_parts;
#[path = "convert.rs"]
mod convert;
#[path = "outset.rs"]
mod outset;
#[path = "via_stacks.rs"]
mod via_stacks;
#[path = "text_graphics.rs"]
mod text_graphics;
#[path = "import_drawing.rs"]
mod import_drawing;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Tracks,
    Delete,
    CleanUp,
    /// Edit Teardrops.
    Drops,
    /// Pad Properties.
    Pad,
    /// Properties of what is selected.
    Own,
    /// Cleanup Graphics.
    Neaten,
    /// Outset Items.
    Outset,
    /// Create from Selection.
    Convert,
    /// Microvia stack properties.
    Stack,
    /// Editing Options, which change no document.
    Options,
    Layers,
    Move,
    Relative,
    Array,
    /// The same form, on the circle.
    Ring,
    /// Texts and drawings.
    Ink,
    /// A drawing from a file.
    Import,
    /// Update Symbols from Library.
    Renew,
    /// Change Symbols.
    Exchange,
    /// Update Footprints from Library.
    RenewParts,
    /// Change Footprints.
    ExchangeParts,
}
impl Kind {
    fn title(self) -> (&'static str, Icon, &'static str) {
        match self {
            Self::Tracks => ("Edit Tracks & Vias", Icon::RouteTrack, "Apply"),
            Self::Drops => ("Edit Teardrops", Icon::Teardrop, "Apply"),
            Self::Pad => ("Pad Properties", Icon::Properties, "Apply"),
            Self::Own => ("Properties", Icon::Properties, "Apply"),
            Self::CleanUp => ("Cleanup Tracks & Vias", Icon::Merge, "Clean Up"),
            Self::Neaten => ("Cleanup Graphics", Icon::Merge, "Clean Up"),
            Self::Outset => ("Outset Items", Icon::Polygon, "Draw"),
            Self::Convert => ("Create from Selection", Icon::Polygon, "Create"),
            Self::Stack => ("Microvia Stack", Icon::ViaStack, "Apply"),
            Self::Options => ("Editing Options", Icon::Settings, "Set"),
            Self::Delete => ("Global Deletions", Icon::Delete, "Delete"),
            Self::Layers => ("Swap Layers", Icon::Layers, "Swap"),
            Self::Move => ("Move Exactly", Icon::Move, "Move"),
            Self::Relative => ("Position Relative To", Icon::Move, "Move"),
            Self::Array | Self::Ring => ("Create Array", Icon::Array, "Create"),
            Self::Ink => ("Edit Text & Graphics", Icon::Text, "Apply"),
            Self::Import => ("Import Graphics", Icon::Import, "Import"),
            Self::Renew => ("Update Symbols from Library", Icon::Replace, "Update"),
            Self::Exchange => ("Change Symbols", Icon::Replace, "Change"),
            Self::RenewParts => ("Update Footprints from Library", Icon::Replace, "Update"),
            Self::ExchangeParts => ("Change Footprints", Icon::Replace, "Change"),
        }
    }
    /// It works on what is selected.
    fn places(self) -> bool {
        matches!(self, Self::Move | Self::Relative | Self::Array | Self::Ring)
    }
}

#[derive(Clone, Debug)]
enum Value {
    Head,
    Tick(bool),
    /// One of a list. The first is to leave it alone.
    One(Vec<String>, usize),
    Text(TextBox),
}
#[derive(Clone, Debug)]
struct Field {
    name: String,
    value: Value,
    /// Only while the list of this name is at this place.
    when: Option<(&'static str, usize)>,
}
impl Field {
    fn new(name: impl Into<String>, value: Value) -> Self {
        Self { name: name.into(), value, when: None }
    }
    /// A choice as it is shown. Nets are as they are read, `/` for the `{slash}` of the file.
    fn said(&self, choice: &str) -> String {
        if matches!(self.name.as_str(), "Net" | "On net") { crate::engine::net_shown(choice) } else { choice.to_owned() }
    }
}

const VIA_FIELDS: [&str; 9] = [
    "Copper on",
    "Front tented",
    "Back tented",
    "Front covered",
    "Back covered",
    "Front plugged",
    "Back plugged",
    "Capped",
    "Filled",
];

#[derive(Clone, Copy)]
pub(super) enum Action {
    /// Tick it, open its list or type in it.
    Press(usize),
    Pick(usize),
    Apply,
    Cancel,
}

/// The list that is open, with what was typed to find something in it and the row the keys are on.
#[derive(Default)]
struct Open {
    typed: String,
    at: usize,
}

pub(super) struct Form {
    kind: Kind,
    path: PathBuf,
    revision: u64,
    lines: Vec<Line>,
    selected: BTreeSet<u64>,
    classes: HashMap<String, NetSizes>,
    /// The sizes from Board Setup.
    widths: Vec<f64>,
    vias: Vec<(f64, f64)>,
    fields: Vec<Field>,
    active: usize,
    open: Option<Open>,
    error: String,
    scroll: ScrollHandle,
    ground: arrange::Ground,
    ink: text_graphics::Ink,
    drops: drops::Drops,
    pads: pad::Pads,
    own: item_form::Own,
    tidy: cleanup::Tidy,
    neat: cleanup_drawings::Neat,
    brought: import_drawing::Brought,
    outset: outset::Outsets,
    convert: convert::Converts,
    stacks: via_stacks::Stacks,
    symbols: renew::Symbols,
    parts: renew_parts::Parts,
}

const KEEP: &str = "leave as it is";
const CLASS: &str = "as the net class has it";

/// A size as it is shown and compared here.
fn mm(v: f64) -> String {
    tool_options::shown(v, false)
}
fn counted(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// A new size and drill for a via, in an order that never has the drill wider than the via.
pub(super) fn via_sizes(id: u64, old_drill: f64, size: f64, drill: f64) -> [(u64, String, String); 2] {
    let size_is = (id, "Size".to_owned(), format!("{size} mm"));
    let drill_is = (id, "Drill".to_owned(), format!("{drill} mm"));
    if size > old_drill { [size_is, drill_is] } else { [drill_is, size_is] }
}

impl Form {
    fn new(kind: Kind, path: PathBuf, revision: u64) -> Self {
        Self {
            kind,
            path,
            revision,
            lines: vec![],
            selected: BTreeSet::new(),
            classes: HashMap::new(),
            widths: vec![],
            vias: vec![],
            fields: vec![],
            active: 0,
            open: None,
            error: String::new(),
            scroll: ScrollHandle::new(),
            ground: Default::default(),
            ink: Default::default(),
            drops: Default::default(),
            pads: Default::default(),
            own: Default::default(),
            tidy: Default::default(),
            neat: Default::default(),
            brought: Default::default(),
            outset: Default::default(),
            convert: Default::default(),
            stacks: Default::default(),
            symbols: Default::default(),
            parts: Default::default(),
        }
    }
    fn tick(&mut self, name: impl Into<String>, on: bool) {
        self.fields.push(Field::new(name, Value::Tick(on)));
    }
    fn head(&mut self, name: &str) {
        self.fields.push(Field::new(name, Value::Head));
    }
    fn one(&mut self, name: impl Into<String>, first: &str, rest: impl IntoIterator<Item = String>) {
        let all = [first.to_owned()].into_iter().chain(rest).collect();
        self.fields.push(Field::new(name, Value::One(all, 0)));
    }
    fn is(&self, name: &str) -> bool {
        self.fields.iter().any(|f| f.name == name && matches!(f.value, Value::Tick(true)))
    }
    /// What was chosen, unless that is the first of the list.
    fn chosen(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|f| f.name == name).and_then(|f| match &f.value {
            Value::One(all, i) if *i > 0 => Some(all[*i].as_str()),
            _ => None,
        })
    }

    fn shows(&self, i: usize) -> bool {
        self.fields[i].when.is_none_or(|(name, at)| self.fields.iter().any(|f| f.name == name && matches!(f.value, Value::One(_, now) if now == at)))
    }

    fn lay_out(&mut self, layers: &[(String, bool)]) {
        let copper = || layers.iter().filter(|l| l.1).map(|l| l.0.clone());
        let used = |of: &dyn Fn(&Line) -> Option<String>| self.lines.iter().filter_map(of).collect::<BTreeSet<_>>();
        let count = |c: Class| self.lines.iter().filter(|l| l.class == c).count();
        match self.kind {
            Kind::Tracks => {
                let nets = used(&|l| (l.class == Class::Track || l.class.via()).then(|| l.net.clone()).filter(|n| !n.is_empty()));
                let classes: BTreeSet<String> = self.classes.values().map(|c| c.class.clone()).filter(|c| !c.is_empty()).collect();
                let sizes = |via: bool| {
                    let mut all: Vec<f64> = self.lines.iter().filter(|l| if via { l.class.via() } else { l.class == Class::Track }).map(|l| l.size).collect();
                    all.sort_by(f64::total_cmp);
                    all.dedup();
                    all.into_iter().map(mm).collect::<Vec<_>>()
                };
                let (widths, vias) = (sizes(false), sizes(true));
                let found = VIAS.map(|(c, name)| (count(c), name));
                let tracks = count(Class::Track);
                self.head("What to change");
                self.tick("Tracks", tracks > 0);
                for (n, name) in found {
                    if n > 0 || name == VIAS[0].1 {
                        self.tick(name, n > 0);
                    }
                }
                self.head("Only those");
                if !self.selected.is_empty() {
                    self.tick("Selected now", false);
                }
                self.one("On net", "any", nets);
                self.one("In net class", "any", classes);
                self.one("On layer", "any", copper());
                self.one("With track width", "any", widths);
                self.one("With via size", "any", vias);
                self.head("Change to");
                let own: Vec<String> = [CLASS.to_owned()].into_iter().chain(self.widths.iter().map(|w| mm(*w))).collect();
                self.one("Track width", KEEP, own);
                let own: Vec<String> = [CLASS.to_owned()].into_iter().chain(self.vias.iter().map(|(s, d)| format!("{} / {}", mm(*s), mm(*d)))).collect();
                self.one("Via size / drill", KEEP, own);
                self.one("Track layer", KEEP, copper());
                for key in VIA_FIELDS {
                    self.one(key, KEEP, crate::engine::pads::via_choices(key, &[]));
                }
            }
            Kind::Delete => {
                let found = SORTS.map(|(name, is)| (self.lines.iter().filter(|l| is(l)).count(), name));
                self.head("What to delete");
                self.tick(ALL, false);
                for (n, name) in found {
                    if n > 0 {
                        self.tick(name, false);
                    }
                }
                self.head("Only those");
                self.one("On layer", "any", layers.iter().map(|l| l.0.clone()));
                self.head("Lock filters");
                for label in LOCK_FILTERS {
                    if label == DEFAULT_LOCK || self.lines.iter().any(|l| lock_filter(l.class) == label) {
                        let choices = ["unlocked only", "locked only", "both"];
                        if label == DEFAULT_LOCK {
                            self.one(label, choices[0], choices[1..].iter().copied().map(String::from));
                        } else {
                            self.one(label, "use default", choices.map(String::from));
                        }
                    }
                }
            }
            Kind::CleanUp => self.lay_out_cleanup(copper()),
            Kind::Drops => self.lay_out_drops(copper()),
            Kind::Pad => self.lay_out_pad(),
            Kind::Own => {}
            Kind::Neaten => self.lay_out_neat(),
            Kind::Outset | Kind::Convert | Kind::Stack | Kind::Options => {}
            Kind::Layers => {
                for (group, on) in [("Copper", true), ("Other layers", false)] {
                    self.head(group);
                    for (name, _) in layers.iter().filter(|l| l.1 == on) {
                        let others = layers.iter().filter(|l| l.1 == on && l.0 != *name).map(|l| l.0.clone());
                        self.one(name.clone(), "stays", others);
                    }
                }
            }
            _ => self.lay_out_places(),
        }
        // The first to type in, where there is one.
        let first = |is: fn(&Value) -> bool| (0..self.fields.len()).find(|&i| self.shows(i) && is(&self.fields[i].value));
        self.active = first(|v| matches!(v, Value::Text(_))).or_else(|| first(|v| !matches!(v, Value::Head))).unwrap_or(0);
    }

    /// The tracks and vias that the filters let through.
    fn meant(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(|l| {
            let class = match l.class {
                Class::Track => self.is("Tracks"),
                c => VIAS.iter().any(|v| v.0 == c && self.is(v.1)),
            };
            class
                && (!self.is("Selected now") || self.selected.contains(&l.id))
                && self.chosen("On net").is_none_or(|n| l.net == n)
                && self.chosen("In net class").is_none_or(|c| self.classes.get(&l.net).is_some_and(|k| k.class == c))
                // A via counts by the layer it starts on, as in KiCad.
                && self.chosen("On layer").is_none_or(|y| l.layers.first().is_some_and(|f| f == y))
                && (l.class != Class::Track || self.chosen("With track width").is_none_or(|w| mm(l.size) == w))
                && (l.class == Class::Track || self.chosen("With via size").is_none_or(|s| mm(l.size) == s))
        })
    }
    fn new_width(&self, l: &Line) -> Option<f64> {
        match self.chosen("Track width")? {
            CLASS => self.classes.get(&l.net)?.width,
            text => self.widths.iter().copied().find(|w| mm(*w) == text),
        }
    }
    fn new_via(&self, l: &Line) -> Option<(f64, f64)> {
        let class = || self.classes.get(&l.net);
        match self.chosen("Via size / drill")? {
            // A microvia only ever has the size of its class.
            _ if l.class == Class::Micro => class()?.micro,
            CLASS => class()?.via,
            text => self.vias.iter().copied().find(|(s, d)| format!("{} / {}", mm(*s), mm(*d)) == text),
        }
    }
    /// The edit, and in words what it does to how many. An error when there is nothing to do.
    fn edit(&self) -> Result<(Edit, String), String> {
        let differs = |a: f64, b: f64| (a - b).abs() > 1e-7;
        match self.kind {
            Kind::Tracks => {
                if ["Track width", "Via size / drill", "Track layer"].into_iter().chain(VIA_FIELDS).all(|n| self.chosen(n).is_none()) {
                    return Err("Choose what to change them to".into());
                }
                let (mut changes, mut tracks, mut vias) = (vec![], 0, 0);
                for l in self.meant() {
                    let before = changes.len();
                    if l.class == Class::Track {
                        if let Some(w) = self.new_width(l).filter(|w| differs(*w, l.size)) {
                            changes.push((l.id, "Width".to_owned(), format!("{w} mm")));
                        }
                        if let Some(y) = self.chosen("Track layer").filter(|y| l.layers.first().is_none_or(|f| f != y)) {
                            changes.push((l.id, "Layer".to_owned(), y.to_owned()));
                        }
                        tracks += usize::from(changes.len() > before);
                    } else {
                        if let Some((s, d)) = self.new_via(l).filter(|v| differs(v.0, l.size) || differs(v.1, l.drill)) {
                            changes.extend(via_sizes(l.id, l.drill, s, d));
                        }
                        for key in VIA_FIELDS {
                            if let Some(value) = self.chosen(key) {
                                changes.push((l.id, key.to_owned(), value.to_owned()));
                            }
                        }
                        vias += usize::from(changes.len() > before);
                    }
                }
                let what = match (tracks, vias) {
                    (0, 0) => return Err("Nothing to change: no track or via is meant, or they are like that already".into()),
                    (t, 0) => counted(t, "track"),
                    (0, v) => counted(v, "via"),
                    (t, v) => format!("{} and {}", counted(t, "track"), counted(v, "via")),
                };
                Ok((Edit::SetProperties { changes }, format!("{what} will change")))
            }
            Kind::Delete => {
                let all = self.is(ALL);
                let layer = self.chosen("On layer").filter(|_| !all);
                let default = self.chosen(DEFAULT_LOCK);
                let mut filtered = false;
                let (mut ids, mut left) = (vec![], 0);
                let mut parts: BTreeMap<usize, usize> = BTreeMap::new();
                for l in &self.lines {
                    let sort = SORTS.iter().position(|s| s.1(l));
                    let ticked = sort.is_some_and(|s| self.is(SORTS[s].0));
                    if !all && (!ticked || layer.is_some_and(|y| !l.on(y))) {
                        continue;
                    }
                    let meant = match self.chosen(lock_filter(l.class)).or(default) {
                        Some("locked only") => l.locked,
                        Some("both") => true,
                        _ => !l.locked,
                    };
                    if !meant {
                        filtered = true;
                        left += usize::from(l.locked);
                        continue;
                    }
                    ids.push(l.id);
                    *parts.entry(sort.unwrap_or(SORTS.len())).or_default() += 1;
                }
                if ids.is_empty() {
                    return Err(if filtered { "No items match the lock filters" } else { "Tick what to delete" }.into());
                }
                let names = parts.into_iter().map(|(s, n)| counted(n, ONE.get(s).unwrap_or(&"other item")));
                let left = if left > 0 { format!(". {} {}", counted(left, "locked item"), if left == 1 { "stays" } else { "stay" }) } else { String::new() };
                Ok((Edit::Delete { ids }, format!("Deletes {}{left}", names.collect::<Vec<_>>().join(", "))))
            }
            Kind::Layers => {
                let to: BTreeMap<String, String> = self.fields.iter().filter_map(|f| Some((f.name.clone(), self.chosen(&f.name)?.to_owned()))).collect();
                if to.is_empty() {
                    return Err("Choose where a layer goes".into());
                }
                let moved = |l: &Line| !matches!(l.class, Class::Through | Class::Footprint)
                    // The mask over an exposed track goes where its copper does.
                    && l.layers.iter().any(|y| to.contains_key(y) && (l.class != Class::Track || y.ends_with(".Cu")));
                let n = self.lines.iter().filter(|l| moved(l)).count();
                if n == 0 {
                    return Err("Nothing is on these layers".into());
                }
                let mut twice = to.clone();
                twice.retain(|_, t| !to.contains_key(t));
                let onto: Vec<&str> = twice.values().map(String::as_str).collect();
                let onto = if onto.is_empty() { String::new() } else { format!(". What is on {} stays there too", onto.join(", ")) };
                Ok((Edit::SwapLayers { to }, format!("{} on these layers{onto}", counted(n, "item"))))
            }
            Kind::CleanUp => self.tidy_edit(),
            Kind::Drops => self.drops_edit(),
            Kind::Pad => self.pad_edit(),
            Kind::Own => self.own_edit(),
            Kind::Neaten => self.neat_edit(),
            Kind::Outset => self.outset_edit(),
            Kind::Convert => self.convert_edit(),
            Kind::Stack => self.stack_edit(),
            Kind::Options | Kind::Renew | Kind::Exchange | Kind::RenewParts | Kind::ExchangeParts => Err("These are not one edit".into()),
            _ => self.place(),
        }
    }

    /// What of the open list goes with what was typed.
    fn found(&self) -> Vec<usize> {
        let Some((open, field)) = self.open.as_ref().zip(self.fields.get(self.active)) else { return vec![] };
        let Value::One(all, _) = &field.value else { return vec![] };
        let words = field.said(&open.typed).to_lowercase();
        let fits = (0..all.len()).filter(|&i| field.said(&all[i]).to_lowercase().contains(words.trim()));
        fits.chain(self.new_net().map(|_| all.len())).collect()
    }
    /// The net that was typed for copper, when there is none of that name yet. It comes after the others in the list.
    fn new_net(&self) -> Option<String> {
        let (open, field) = self.open.as_ref().zip(self.fields.get(self.active))?;
        let Value::One(all, _) = &field.value else { return None };
        let name = open.typed.trim();
        let there = || all.iter().any(|n| field.said(n) == field.said(name));
        let takes = self.kind == Kind::Pad || self.takes_new_net();
        (takes && field.name == pad::NET && !name.is_empty() && !there()).then(|| name.to_owned())
    }
    fn press(&mut self, i: usize) {
        self.active = i;
        let was = self.open.take();
        match &mut self.fields[i].value {
            Value::Tick(on) => *on = !*on,
            Value::Text(text) => *text = TextBox::line(std::mem::take(&mut text.text)),
            Value::One(_, at) if was.is_none() => self.open = Some(Open { typed: String::new(), at: *at }),
            _ => {}
        }
    }
    fn step(&mut self, back: bool) {
        self.open = None;
        let n = self.fields.len();
        for _ in 0..n {
            self.active = (self.active + if back { n - 1 } else { 1 }) % n;
            if self.shows(self.active) && !matches!(self.fields[self.active].value, Value::Head) {
                break;
            }
        }
        if let Value::Text(text) = &mut self.fields[self.active].value {
            *text = TextBox::line(std::mem::take(&mut text.text));
        }
        self.scroll.scroll_to_item(self.active);
    }
    fn turn(&mut self, back: bool) {
        if let Value::One(all, at) = &mut self.fields[self.active].value {
            *at = (*at + if back { all.len() - 1 } else { 1 }) % all.len();
        }
    }
    fn pick(&mut self, to: usize) {
        let new = self.new_net();
        if let Value::One(all, at) = &mut self.fields[self.active].value {
            if to == all.len() {
                all.extend(new);
            }
            *at = to.min(all.len() - 1);
        }
        self.open = None;
    }
    /// What a key does. `Some` for what the whole form has to do.
    fn key(&mut self, key: &str, shift: bool, typed: Option<&str>) -> Option<Action> {
        let found = self.found();
        if let Some(open) = &mut self.open {
            match key {
                "escape" => self.open = None,
                "enter" | "tab" => match found.get(open.at) {
                    Some(&to) => self.pick(to),
                    None => self.open = None,
                },
                "down" => open.at = (open.at + 1).min(found.len().saturating_sub(1)),
                "up" => open.at = open.at.saturating_sub(1),
                "backspace" => {
                    open.typed.pop();
                    open.at = 0;
                }
                _ => if let Some(text) = typed {
                    open.typed.push_str(text);
                    open.at = 0;
                },
            }
            return None;
        }
        match key {
            "escape" => return Some(Action::Cancel),
            "enter" => return Some(Action::Apply),
            "tab" | "down" => self.step(key == "tab" && shift),
            "up" => self.step(true),
            "space" => self.press(self.active),
            "left" | "right" => self.turn(key == "left"),
            _ => if let (Some(text), Value::One(..)) = (typed, &self.fields[self.active].value) {
                self.open = Some(Open { typed: text.into(), at: 0 });
            },
        }
        None
    }
}

const VIAS: [(Class, &str); 4] =
    [(Class::Through, "Through vias"), (Class::Micro, "Microvias"), (Class::Blind, "Blind vias"), (Class::Buried, "Buried vias")];

const ALL: &str = "Everything on the board";
const DEFAULT_LOCK: &str = "Default";
const LOCK_FILTERS: [&str; 5] = [DEFAULT_LOCK, "Drawing locks", "Track locks", "Via locks", "Footprint locks"];

fn lock_filter(class: Class) -> &'static str {
    match class {
        Class::Shape => "Drawing locks",
        Class::Track => "Track locks",
        Class::Footprint => "Footprint locks",
        via if via.via() => "Via locks",
        _ => DEFAULT_LOCK,
    }
}

type Sort = (&'static str, fn(&Line) -> bool);
/// What can be deleted, in KiCad's sorts. Drawings on copper are only in "everything".
const SORTS: [Sort; 8] = [
    ("Zones", |l| l.class == Class::Zone),
    ("Teardrops", |l| l.class == Class::Teardrop),
    ("Drawings", |l| l.class == Class::Shape && l.layers.iter().any(|y| !y.ends_with(".Cu") && y != "Edge.Cuts")),
    ("Board outline", |l| l.class == Class::Shape && l.on("Edge.Cuts")),
    ("Texts", |l| l.class == Class::Text),
    ("Footprints", |l| l.class == Class::Footprint),
    ("Tracks", |l| l.class == Class::Track),
    ("Vias", |l| l.class.via()),
];
/// One of each sort.
const ONE: [&str; SORTS.len()] = ["zone", "teardrop", "drawing", "outline drawing", "text", "footprint", "track", "via"];

impl KicadBloodPane {
    pub(super) fn open_bulk(&mut self, kind: Kind) -> Result<(), String> {
        match kind {
            Kind::Ink => return self.open_ink(),
            Kind::Renew | Kind::Exchange => return self.open_symbols(None),
            Kind::RenewParts | Kind::ExchangeParts => return self.open_parts(None),
            Kind::Import => return self.open_import(),
            Kind::Pad => return self.open_pad(),
            Kind::Own if self.mode() == EditorMode::Pcb && !self.sheet()?.tools.busy() && self.open_stack_at()? => return Ok(()),
            Kind::Own => return self.open_own(),
            Kind::Outset => return self.open_outset(),
            Kind::Convert => return self.open_convert(),
            Kind::Stack => return self.open_stack(None, vec![]),
            Kind::Options => return self.open_options(),
            _ => {}
        }
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        // As in KiCad what is under the cursor, when nothing is selected.
        if kind.places() && self.sheet()?.tools.selection.is_empty() && !self.sheet()?.tools.busy() {
            let (sheet, filter) = self.picked()?;
            let (tools, mut pick) = sheet.picking(filter);
            tools.asked(&mut pick);
        }
        if matches!(kind, Kind::Move | Kind::Relative) {
            self.leave_locked()?;
        }
        let sheet = self.sheet()?;
        if sheet.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        let path = sheet.doc.path().to_owned();
        let mut ground = arrange::Ground::default();
        if kind.places() {
            let chosen: Vec<u64> = sheet.tools.selection.iter().copied().collect();
            if kind == Kind::Relative && !chosen.iter().any(|id| !crate::engine::is_piece(*id) && sheet.doc.kind(*id).is_ok_and(|k| k.0 == "footprint")) {
                let pads: Vec<u64> = chosen.into_iter().filter(|id| crate::engine::is_pad(*id)).collect();
                ground.pads = sheet.doc.spots(&pads, false)?;
                for pad in &mut ground.pads {
                    let own = sheet.doc.properties(pad.id)?;
                    let of = |key: &str| own.iter().find(|p| p.0 == key).map_or("", |p| p.1.as_str());
                    pad.reference = Some(format!("Pad {} of {}", of("Number"), of("Footprint")));
                }
            }
            sheet.for_pads_their_parts()?;
            let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
            if ids.is_empty() {
                return Err("Select something first".into());
            }
            if matches!(kind, Kind::Array | Kind::Ring) && ids.iter().any(|id| crate::engine::is_piece(*id)) {
                return Err("A text of a footprint cannot be copied into an array".into());
            }
            ground.held = sheet.doc.spots(&ids, false)?;
            arrange::by_number(&mut ground.held);
            if ground.held.len() < ids.len() {
                return Err("Some of these items have no position of their own".into());
            }
            if kind == Kind::Relative {
                ground.parts = sheet.doc.spots(&[], true)?;
                arrange::by_number(&mut ground.parts);
            }
            if let Some([x, y, r, b]) = sheet.scene.selection_bounds() {
                ground.middle = [(x + r) / 2., (y + b) / 2.];
            }
            let setup = sheet.doc.section("setup")?;
            ground.origins.push(("the page's corner".into(), [0.; 2]));
            for (key, name) in [("aux_axis_origin", "the drill origin"), ("grid_origin", "the grid origin")] {
                ground.origins.push((name.into(), setup.xy(key).unwrap_or_default()));
            }
            ground.origins.push(("the origin set with Space".into(), sheet.view.origin));
        }
        // Only the changes to many look at the whole board.
        let lines = if kind.places() { vec![] } else { sheet.doc.lines()? };
        let drops = if kind == Kind::Drops { drops::Drops::read(&mut sheet.doc)? } else { Default::default() };
        let nets: BTreeSet<String> = drops.nets().chain(lines.iter().filter(|l| l.class == Class::Track || l.class.via()).map(|l| l.net.clone())).collect();
        let classes = if matches!(kind, Kind::Tracks | Kind::CleanUp | Kind::Drops) { sheet.doc.net_sizes(nets)? } else { HashMap::new() };
        // Front to back, as the layers panel has them.
        let mut layers: Vec<_> = sheet.layers.iter().collect();
        layers.sort_by_key(|l| (!l.copper, l.copper && l.name == BACK, l.copper && l.name != FRONT));
        let layers: Vec<(String, bool)> = layers.into_iter().map(|l| (l.name.clone(), l.copper)).collect();
        let tidy = if kind == Kind::CleanUp { cleanup::Tidy::read(&mut sheet.doc)? } else { Default::default() };
        let neat = if kind == Kind::Neaten { cleanup_drawings::Neat::read(&mut sheet.doc)? } else { Default::default() };
        let revision = sheet.doc.revision();
        let mut form = Form {
            lines,
            selected: sheet.tools.selection.clone(),
            classes,
            widths: board_setup::sizes(&path, "Track width").into_iter().map(|s| s[0]).collect(),
            vias: board_setup::sizes(&path, "Via size").into_iter().map(|s| (s[0], s[1])).collect(),
            ground,
            drops,
            tidy,
            neat,
            ..Form::new(kind, path, revision)
        };
        form.lay_out(&layers);
        form.settle();
        self.bulk = Some(form);
        Ok(())
    }
    pub(super) fn bulk_key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>, cx: &mut Context<Self>) {
        let Some(form) = self.bulk.as_mut() else { return };
        form.error.clear();
        let own = matches!(key, "escape" | "enter" | "tab" | "up" | "down");
        if let (false, Value::Text(text)) = (own, &mut form.fields[form.active].value) {
            match text.key(key, cmd, shift, typed) {
                Some(Clip::Copy(text)) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Some(Clip::Paste) => if let Some(new) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    text.insert(new.trim());
                },
                None => {}
            }
        } else if let Some(action) = form.key(key, shift, typed) {
            self.bulk_action(action, cx);
        }
        self.settle_bulk();
        cx.notify();
    }
    fn bulk_action(&mut self, action: Action, cx: &mut Context<Self>) {
        cx.notify();
        let Some(form) = self.bulk.as_mut() else { return };
        form.error.clear();
        match action {
            Action::Press(i) => {
                form.press(i);
                self.settle_bulk();
            }
            Action::Pick(to) => {
                form.pick(to);
                self.settle_bulk();
            }
            Action::Cancel => {
                self.bulk = None;
                self.refocus = true;
            }
            Action::Apply => {
                if let Err(e) = self.bulk_apply() {
                    if let Some(form) = self.bulk.as_mut() {
                        form.error = e;
                    }
                    return;
                }
                let fill = self.bulk.take().is_some_and(|f| f.kind == Kind::Drops);
                self.refocus = true;
                self.sync();
                if fill {
                    self.fill_zones(None, None, 0, cx);
                }
            }
        }
    }
    fn bulk_apply(&mut self) -> Result<(), String> {
        let Some(form) = self.bulk.as_ref() else { return Ok(()) };
        if form.kind == Kind::Ink {
            let what = form.outcome()?;
            self.apply_ink()?;
            self.message = Some(what.replace("will change", "changed"));
            return Ok(());
        }
        if matches!(form.kind, Kind::Renew | Kind::Exchange) {
            return self.apply_symbols();
        }
        if matches!(form.kind, Kind::RenewParts | Kind::ExchangeParts) {
            return self.apply_parts();
        }
        if form.kind == Kind::Import {
            return self.apply_import();
        }
        if form.kind == Kind::Options {
            return self.keep_options();
        }
        if let Some(stack) = form.stack_to_place() {
            return self.stack_in_hand(stack?);
        }
        let (kind, revision, path) = (form.kind, form.revision, form.path.clone());
        let zones = form.kind == Kind::Layers && form.lines.iter().any(|l| l.class == Class::Zone);
        let (edit, what) = form.edit()?;
        let sheet = self.sheet()?;
        if sheet.doc.path() != path || sheet.doc.revision() != revision || sheet.doc.behind()? {
            return Err("The document changed meanwhile. Close this and open it again".into());
        }
        if let Edit::Delete { ids } | Edit::CleanUp { gone: ids, .. } | Edit::TidyDrawings { ids, .. } = &edit {
            sheet.tools.selection.retain(|id| !ids.contains(id));
        }
        if kind == Kind::Drops {
            self.bulk.as_ref().map_or(Ok(()), |f| f.keep_drops(&path))?;
        }
        if !matches!(&edit, Edit::Teardrops { sites, .. } if sites.is_empty()) {
            self.apply(std::slice::from_ref(&edit))?;
        }
        let net_kept = self.net_kept(std::slice::from_ref(&edit));
        self.message = Some(match kind {
            Kind::Tracks => format!("{}. Run DRC", what.replace("will change", "changed")),
            Kind::Delete => what.replacen("Deletes", "Deleted", 1),
            Kind::CleanUp => format!("{}. Run DRC", cleanup::done(&what)),
            Kind::Neaten => cleanup_drawings::done(&what),
            Kind::Outset => self.outset_done(&what),
            Kind::Convert => self.convert_done(&what),
            Kind::Stack => format!("{}. Run DRC", what.replacen("Changes", "Changed", 1)),
            Kind::Drops | Kind::Options => what,
            // With nothing else to change, nothing did.
            Kind::Own if net_kept.is_some() && what.starts_with("Changes Net") && !what.contains(',') => net_kept.unwrap_or_default(),
            Kind::Pad | Kind::Own => {
                let done = what.replacen("Changes", "Changed", 1);
                if let Some(kept) = net_kept { format!("{done}. {kept}") } else { done }
            }
            Kind::Layers if zones => "Layers swapped. B fills the zones that moved".into(),
            Kind::Layers => "Layers swapped".into(),
            Kind::Move => what.replacen("Moves", "Moved", 1),
            Kind::Relative => what.replacen("goes", "went", 1),
            Kind::Ink | Kind::Import | Kind::Renew | Kind::Exchange | Kind::RenewParts | Kind::ExchangeParts => what,
            Kind::Array | Kind::Ring => what.replacen("Adds", "Added", 1).replacen("Puts", "Put", 1),
        });
        Ok(())
    }
}

pub(super) fn render(form: &Form, t: &Theme, cx: &mut Context<KicadBloodPane>) -> impl IntoElement + use<> {
    let preview = (form.kind == Kind::Import).then(|| form.import_preview(t, cx)).flatten();
    let click = |action| cx.listener(move |this, _: &MouseDownEvent, _, cx| {
        cx.stop_propagation();
        this.bulk_action(action, cx)
    });
    let (title, picture, verb) = form.kind.title();
    let mut rows = div().id("bulk-fields").track_scroll(&form.scroll).flex_1().min_h_0().overflow_y_scroll().px_3().py_1();
    for (i, field) in form.fields.iter().enumerate() {
        if !form.shows(i) {
            continue;
        }
        let active = form.active == i;
        let label = |d: Div| d.child(div().w(px(170.)).flex_shrink_0().text_color(t.dim()).child(field.name.clone()));
        let row = match &field.value {
            Value::Head => div().pt_2().pb_1().text_size(px(11.)).text_color(t.accent()).child(field.name.clone()),
            Value::Tick(on) => div().child(
                div()
                    .id(("bulk-tick", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(24.))
                    .px_1()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover()))
                    .when(active, |d| d.bg(t.active()))
                    .on_mouse_down(MouseButton::Left, click(Action::Press(i)))
                    .child(
                        div()
                            .size(px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(if *on { t.accent() } else { t.bg() })
                            .border_1()
                            .border_color(if *on { t.accent() } else { t.rule() })
                            .when(*on, |d| d.child(icon(Icon::Check).size(px(11.)).text_color(t.on_accent()))),
                    )
                    .child(field.name.clone()),
            ),
            Value::Text(text) => {
                let caret = active && text.selected().is_empty();
                let shown = if caret { format!("{}│{}", &text.text[..text.caret], &text.text[text.caret..]) } else { text.text.clone() };
                let line = div()
                    .id(("bulk-text", i))
                    .flex_1()
                    .min_w_0()
                    .h(px(24.))
                    .px_2()
                    .flex()
                    .items_center()
                    .cursor_text()
                    .bg(if active && !caret { t.active() } else { t.bg() })
                    .border_1()
                    .border_color(if active { t.accent() } else { t.line() })
                    .on_mouse_down(MouseButton::Left, click(Action::Press(i)))
                    .child(div().truncate().child(shown));
                label(div().flex().items_center().gap_2().h(px(29.)).px_1()).child(line)
            }
            Value::One(all, at) => {
                let open = form.open.as_ref().filter(|_| active);
                let shown = match open {
                    Some(o) => format!("{}│", o.typed),
                    None => field.said(&all[*at]),
                };
                let head = div()
                    .id(("bulk-one", i))
                    .flex_1()
                    .min_w_0()
                    .h(px(24.))
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .bg(t.bg())
                    .border_1()
                    .border_color(if active { t.accent() } else { t.line() })
                    .hover(|s| s.bg(t.hover()))
                    .on_mouse_down(MouseButton::Left, click(Action::Press(i)))
                    .child(div().truncate().text_color(if *at > 0 || open.is_some() { t.text() } else { t.dim() }).child(shown))
                    .child(icon(Icon::ChevronDown).size(px(13.)).text_color(t.dim()));
                let mut col = div().flex().flex_col().child(label(div().flex().items_center().gap_2().h(px(29.)).px_1()).child(head));
                if let Some(o) = open {
                    let found = form.found();
                    let mut list = div().id("bulk-list").ml(px(180.)).mb_1().max_h(px(168.)).overflow_y_scroll().bg(t.raise()).border_1().border_color(t.accent());
                    if found.is_empty() {
                        list = list.child(div().px_2().py_1().text_color(t.dim()).child("Nothing like that"));
                    }
                    // The keys stay in view without the whole list being drawn anew each time.
                    let from = o.at.saturating_sub(60);
                    for (n, &to) in found.iter().enumerate().skip(from).take(200) {
                        list = list.child(
                            div()
                                .id(("bulk-pick", to))
                                .px_2()
                                .h(px(21.))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .when(n == o.at, |d| d.bg(t.active()))
                                .hover(|s| s.bg(t.hover()))
                                .on_mouse_down(MouseButton::Left, click(Action::Pick(to)))
                                .child(div().truncate().child(match all.get(to) {
                                    Some(choice) => field.said(choice),
                                    None => format!("Create net: {}", o.typed.trim()),
                                })),
                        );
                    }
                    col = col.child(list);
                }
                col
            }
        };
        rows = rows.child(row);
    }
    let edit = form.outcome();
    let ready = edit.is_ok();
    let (say, colour) = match (&edit, form.error.is_empty()) {
        (_, false) => (form.error.clone(), t.warn()),
        (Ok(what), _) => (what.clone(), t.text()),
        (Err(e), _) => (e.clone(), t.dim()),
    };
    let button = |name: &'static str, action, primary: bool| {
        let fg = if primary && ready { t.on_accent() } else { t.text() };
        div()
            .id(name)
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .py_1()
            .bg(if primary && ready { t.accent() } else { t.raise() })
            .text_color(fg)
            .when(primary && !ready, |d| d.opacity(0.5))
            .on_mouse_down(MouseButton::Left, click(action))
            .child(icon(if primary { Icon::Check } else { Icon::Close }).size(px(13.)).text_color(fg))
            .child(name)
    };
    div().absolute().inset_0().flex().items_center().justify_center().occlude().bg(t.overlay_backdrop()).child(
        div()
            .w(px(520.))
            .max_w(relative(0.96))
            .h(px(600.))
            .max_h(relative(0.94))
            .flex()
            .flex_col()
            .bg(t.panel())
            .border_1()
            .border_color(t.rule())
            .text_size(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .bg(t.raise())
                    .child(icon(picture).size(px(16.)).text_color(t.accent()))
                    .child(title)
                    .child(div().min_w_0().truncate().text_color(t.dim()).child(form.path.file_name().unwrap_or_default().to_string_lossy().into_owned())),
            )
            .children(preview)
            .child(rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(t.line())
                    .child(div().flex_1().min_w_0().px_1().text_color(colour).child(say))
                    .child(button("Cancel", Action::Cancel, false))
                    .child(button(verb, Action::Apply, true)),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::{Class, Edit, Form, HashMap, Kind, Line, NetSizes, PathBuf, TextBox, Value, via_sizes};

    fn line(id: u64, class: Class, net: &str, layers: &[&str], size: f64, locked: bool) -> Line {
        Line { id, class, net: net.into(), layers: layers.iter().map(|l| l.to_string()).collect(), size, drill: if class.via() { size / 2. } else { 0. }, locked }
    }
    fn form(kind: Kind) -> Form {
        let lines = vec![
            line(1, Class::Track, "GND", &["F.Cu"], 0.2, false),
            line(2, Class::Track, "GND", &["B.Cu"], 0.5, true),
            line(3, Class::Track, "SIG", &["F.Cu"], 0.2, false),
            line(4, Class::Through, "GND", &["F.Cu", "B.Cu"], 0.6, false),
            line(5, Class::Zone, "GND", &["B.Cu"], 0., false),
            line(6, Class::Shape, "", &["Edge.Cuts"], 0., false),
            line(7, Class::Shape, "", &["F.SilkS"], 0., true),
            line(8, Class::Footprint, "", &["F.Cu"], 0., false),
        ];
        let sizes = |class: &str, width| NetSizes { class: class.into(), width: Some(width), via: Some((0.8, 0.4)), micro: None };
        let mut f = Form {
            lines, selected: [1].into(),
            classes: HashMap::from([("GND".into(), sizes("Power", 0.5)), ("SIG".into(), sizes("Default", 0.2))]),
            widths: vec![0.2, 0.3], vias: vec![(0.5, 0.25)], ..blank(kind)
        };
        f.lay_out(&[("F.Cu".into(), true), ("B.Cu".into(), true), ("F.SilkS".into(), false), ("Edge.Cuts".into(), false)]);
        f
    }
    pub(super) fn blank(kind: Kind) -> Form {
        Form::new(kind, PathBuf::new(), 0)
    }
    pub(super) fn set(f: &mut Form, name: &str, to: &str) {
        let field = f.fields.iter_mut().find(|x| x.name == name).unwrap();
        match &mut field.value {
            Value::Tick(on) => *on = to == "yes",
            Value::One(all, at) => *at = all.iter().position(|a| a == to).unwrap(),
            Value::Text(text) => *text = TextBox::line(to.into()),
            Value::Head => panic!(),
        }
    }
    fn changes(f: &Form) -> Vec<(u64, String)> {
        let Edit::SetProperties { changes } = f.edit().unwrap().0 else { panic!() };
        changes.into_iter().map(|(id, key, value)| (id, format!("{key} {value}"))).collect()
    }

    #[test]
    fn only_what_the_filters_let_through_changes() {
        let mut f = form(Kind::Tracks);
        assert!(f.edit().is_err());
        set(&mut f, "Track width", "as the net class has it");
        // 2 has its class's width already, and so has 3.
        assert_eq!(changes(&f), [(1, "Width 0.5 mm".into())]);
        set(&mut f, "Track width", "0.3 mm");
        assert_eq!(changes(&f).len(), 3);
        set(&mut f, "In net class", "Default");
        assert_eq!(changes(&f), [(3, "Width 0.3 mm".into())]);
        set(&mut f, "In net class", "any");
        set(&mut f, "With track width", "0.5 mm");
        set(&mut f, "Track layer", "F.Cu");
        assert_eq!(changes(&f), [(2, "Width 0.3 mm".into()), (2, "Layer F.Cu".into())]);
        set(&mut f, "Tracks", "no");
        set(&mut f, "Via size / drill", "0.5 mm / 0.25 mm");
        assert_eq!(f.edit().unwrap().1, "1 via will change");
        // Never a drill as wide as the via on the way.
        assert_eq!(via_sizes(4, 0.5, 0.4, 0.2)[0].1, "Drill");
        assert_eq!(via_sizes(4, 0.3, 0.9, 0.5)[0].1, "Size");
    }
    #[test]
    fn edit_tracks_and_vias_sets_annular_rings_and_protection() {
        let mut f = form(Kind::Tracks);
        set(&mut f, "Copper on", "connected layers only");
        set(&mut f, "Front tented", "yes");
        set(&mut f, "Filled", "yes");
        assert_eq!(
            changes(&f),
            [
                (4, "Copper on connected layers only".into()),
                (4, "Front tented yes".into()),
                (4, "Filled yes".into()),
            ]
        );
        assert_eq!(f.edit().unwrap().1, "1 via will change");
        set(&mut f, "On net", "SIG");
        assert!(f.edit().is_err());
    }
    #[test]
    fn deleting_leaves_what_is_locked() {
        let mut f = form(Kind::Delete);
        assert!(f.edit().is_err());
        let ids = |f: &Form| match f.edit().unwrap().0 { Edit::Delete { ids } => ids, _ => panic!() };
        set(&mut f, "Tracks", "yes");
        assert_eq!(ids(&f), [1, 3]);
        assert_eq!(f.edit().unwrap().1, "Deletes 2 tracks. 1 locked item stays");
        set(&mut f, "Default", "both");
        set(&mut f, "On layer", "B.Cu");
        set(&mut f, "Vias", "yes");
        assert_eq!(ids(&f), [2, 4]);
        set(&mut f, "Default", "locked only");
        assert_eq!(ids(&f), [2]);
        set(&mut f, "Default", "both");
        set(&mut f, "Everything on the board", "yes");
        assert_eq!(ids(&f).len(), 8);
        assert_eq!(f.edit().unwrap().1, "Deletes 1 zone, 1 drawing, 1 outline drawing, 1 footprint, 3 tracks, 1 via");
    }
    #[test]
    fn global_deletion_filters_each_lock_category_independently() {
        let mut f = form(Kind::Delete);
        f.lines.push(line(9, Class::Micro, "", &["F.Cu", "In1.Cu"], 0.2, true));
        f.lines.push(line(10, Class::Footprint, "", &["F.Cu"], 0., true));
        let ids = |f: &Form| match f.edit().unwrap().0 { Edit::Delete { ids } => ids, _ => panic!() };
        for category in ["Tracks", "Vias", "Footprints", "Drawings", "Board outline"] {
            set(&mut f, category, "yes");
        }
        set(&mut f, "Track locks", "locked only");
        set(&mut f, "Via locks", "unlocked only");
        set(&mut f, "Drawing locks", "both");
        set(&mut f, "Footprint locks", "locked only");
        assert_eq!(ids(&f), [2, 4, 6, 7, 10]);
        set(&mut f, "On layer", "F.Cu");
        assert_eq!(ids(&f), [4, 10]);
        set(&mut f, "Default", "locked only");
        assert_eq!(ids(&f), [4, 10]);
        set(&mut f, "Via locks", "use default");
        assert_eq!(ids(&f), [9, 10]);
        set(&mut f, "Everything on the board", "yes");
        assert_eq!(ids(&f), [2, 6, 7, 9, 10]);
    }
    #[test]
    fn a_list_is_searched_by_typing() {
        let mut f = form(Kind::Tracks);
        f.active = f.fields.iter().position(|x| x.name == "On net").unwrap();
        for key in ["s", "i"] {
            assert!(f.key(key, false, Some(key)).is_none());
        }
        f.key("enter", false, None);
        assert_eq!(f.chosen("On net"), Some("SIG"));
        f.key("left", false, None);
        assert_eq!(f.chosen("On net"), Some("GND"));
        // A net is found as it is read, and stays what it is in the file.
        let i = f.active;
        f.fields[i].value = Value::One(["any", "/VPP{slash}MCLR", "GND"].map(String::from).to_vec(), 2);
        for typed in ["vpp/m", "P{slash}M"] {
            f.press(i);
            assert!(f.key(typed, false, Some(typed)).is_none());
            f.key("enter", false, None);
            assert_eq!(f.chosen("On net"), Some("/VPP{slash}MCLR"), "{typed}");
            f.turn(false);
        }
        assert_eq!(f.fields[i].said("/VPP{slash}MCLR"), "/VPP/MCLR");
        let mut f = form(Kind::Layers);
        set(&mut f, "F.Cu", "B.Cu");
        assert_eq!(f.edit().unwrap().1, "2 items on these layers. What is on B.Cu stays there too");
        set(&mut f, "B.Cu", "F.Cu");
        assert_eq!(f.edit().unwrap().1, "4 items on these layers");
    }
}
