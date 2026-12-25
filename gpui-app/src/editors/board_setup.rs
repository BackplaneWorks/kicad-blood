//! Board Setup: the stackup in the board, the limits, net classes, sizes and severities in the
//! project, and the custom rules beside them. Nothing is written before Save.
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::sexpr::{self, Sexpr, atom, list, quote};
use crate::engine::{Document, dimensions, persist, teardrops};

pub(crate) mod offsets;
mod text_box;
mod view;
pub use text_box::{Clip, TextBox};
pub use view::{SetupCallback, render};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Stackup,
    Layers,
    Limits,
    Classes,
    Sizes,
    Stacks,
    Dimensions,
    Teardrops,
    Zones,
    Severity,
    Rules,
}
impl Tab {
    pub const ALL: [Self; 11] = [Self::Stackup, Self::Layers, Self::Limits, Self::Classes, Self::Sizes, Self::Stacks, Self::Dimensions, Self::Teardrops, Self::Zones, Self::Severity, Self::Rules];
    pub fn label(self) -> &'static str {
        ["Stackup", "Layers", "Constraints", "Net Classes", "Tracks & Vias", "Microvia Stacks", "Dimensions", "Teardrops", "Zone Patterns", "Violation Severity", "Custom Rules"][self as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Table {
    Layer,
    Board,
    Limit,
    Dimension,
    Class,
    Pattern,
    Track,
    Via,
    Pair,
    /// Presets of microvia stacks.
    Stack,
    Drc,
    Erc,
    /// The layers themselves, with their names.
    Name,
    /// Teardrops of each kind.
    Drop,
    /// Where the pattern of a fill starts on each copper layer.
    Offset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cell(pub Table, pub usize, pub usize);

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Close,
    Save,
    Show(Tab),
    Edit(Cell),
    Add(Table),
    Remove(Table, usize),
    /// Towards the first, which wins.
    Raise(usize),
    Lower(usize),
    /// Two more inner layers, or two fewer.
    Copper(bool),
    MakeStackup,
    /// Put the caret here; `keep` the other end of the selection.
    Caret { at: usize, keep: bool, word: bool },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// A length above zero.
    Size,
    /// A length that may be zero.
    Length,
    /// A length to either side.
    Shift,
    Count,
    Number,
    /// A share, stored as a part of one.
    Percent,
    Text,
    /// A click takes the next of these.
    Choice(&'static [&'static str]),
}
use Kind::*;

pub struct Column {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
}
const fn col(key: &'static str, label: &'static str, kind: Kind) -> Column {
    Column { key, label, kind }
}
const YES: Kind = Choice(&["no", "yes"]);
const LEVEL: Kind = Choice(&["error", "warning", "ignore"]);

const LAYER: &[Column] = &[
    col("", "Layer", Text),
    col("type", "Type", Choice(&["core", "prepreg"])),
    col("material", "Material", Text),
    col("thickness", "Thickness", Size),
    col("color", "Color", Text),
    col("epsilon_r", "Epsilon r", Number),
    col("loss_tangent", "Loss tan", Number),
];
const NAME: &[Column] = &[
    col("", "Layer", Text),
    col("type", "Type", Choice(&["signal", "power", "mixed", "jumper"])),
    col("name", "Your name for it", Text),
];
const CLASS: &[Column] = &[
    col("name", "Net class", Text),
    col("clearance", "Clearance", Length),
    col("track_width", "Track", Size),
    col("via_diameter", "Via size", Size),
    col("via_drill", "Via hole", Size),
    col("microvia_diameter", "uVia size", Size),
    col("microvia_drill", "uVia hole", Size),
    col("diff_pair_width", "Pair width", Size),
    col("diff_pair_gap", "Pair gap", Size),
];
const DROP: &[Column] = &[
    col("", "For", Text),
    col("length", "Best length", Percent),
    col("longest", "Max. length", Length),
    col("width", "Best width", Percent),
    col("widest", "Max. width", Length),
    col("limit", "Track limit", Percent),
    col("two_tracks", "Two tracks", YES),
    col("prefer_zone", "Prefer zone", YES),
    col("curved", "Curved", YES),
];
const OFFSET: &[Column] = &[col("", "Copper layer", Text), col("x", "Offset X", Shift), col("y", "Offset Y", Shift)];
const PATTERN: &[Column] = &[col("pattern", "Nets named", Text), col("netclass", "Net class", Text)];
const TRACK: &[Column] = &[col("", "Track width", Size)];
const VIA: &[Column] = &[col("diameter", "Via size", Size), col("drill", "Via hole", Size)];
const PAIR: &[Column] = &[col("width", "Width", Size), col("gap", "Gap", Size), col("via_gap", "Via gap", Length)];
const STACK: &[Column] = &[
    col("name", "Name", Text),
    col("start_layer", "From layer", Text),
    col("end_layer", "To layer", Text),
    col("staggered", "Staggered", YES),
    col("pitch", "Distance", Length),
    col("use_netclass", "Class sizes", YES),
    col("via_size", "Via size", Length),
    col("via_drill", "Via hole", Length),
    col("filled", "Filled", YES),
    col("capped", "Capped", YES),
];
/// One row each, under `rules` unless the key starts with a slash.
const DIMENSION: &[Column] = &[
    col("dimension_units", "Units", Choice(&dimensions::UNITS)),
    col("dimensions/units_format", "Show unit", Choice(&dimensions::UNIT_STYLES)),
    col("dimension_precision", "Precision", Choice(&dimensions::PRECISIONS)),
    col("dimensions/suppress_zeroes", "Suppress trailing zeroes", YES),
    col("dimensions/text_position", "Text position", Choice(&dimensions::PLACES)),
    col("dimensions/keep_text_aligned", "Align text with dimension", YES),
    col("dimensions/arrow_length", "Arrow length", Length),
    col("dimensions/extension_offset", "Extension line offset", Length),
];

const LIMIT: &[Column] = &[
    col("min_clearance", "Minimum clearance", Length),
    col("min_track_width", "Minimum track width", Length),
    col("min_connection", "Minimum connection width", Length),
    col("min_via_annular_width", "Minimum annular width", Length),
    col("min_via_diameter", "Minimum via size", Length),
    col("min_hole_clearance", "Copper to hole clearance", Length),
    col("min_copper_edge_clearance", "Copper to edge clearance", Length),
    col("min_groove_width", "Minimum groove width", Length),
    col("min_through_hole_diameter", "Minimum through hole", Length),
    col("min_hole_to_hole", "Hole to hole clearance", Length),
    col("min_microvia_diameter", "Minimum uVia size", Length),
    col("min_microvia_drill", "Minimum uVia hole", Length),
    col("min_silk_clearance", "Silkscreen clearance", Length),
    col("min_text_height", "Minimum text height", Length),
    col("min_silk_line_width", "Minimum silkscreen line width", Length),
    col("solder_mask_to_copper_clearance", "Solder mask to copper clearance", Length),
    col("min_resolved_spokes", "Minimum thermal relief spokes", Count),
    col("max_error", "Arcs drawn as segments: largest error", Size),
    col("/zones_allow_external_fillets", "Zone fillets may go outside the outline", YES),
    col("use_height_for_length_calcs", "Count the stackup height in track lengths", YES),
];
/// One row each, in the board's stackup.
const BOARD: &[Column] = &[
    col("copper_finish", "Copper finish", Text),
    col("dielectric_constraints", "Impedance controlled", YES),
    col("edge_connector", "Edge connector", Choice(&["no", "yes", "bevelled"])),
    col("edge_plating", "Plated board edge", YES),
];

/// What KiCad takes for a length among the limits, in mm.
fn range_of(limit: &str) -> [f64; 2] {
    match limit {
        "min_connection" | "min_hole_clearance" | "min_text_height" => [0., 100.],
        "min_microvia_diameter" | "min_microvia_drill" | "min_hole_to_hole" => [0., 10.],
        "min_silk_clearance" => [-10., 100.],
        "min_copper_edge_clearance" => [-0.01, 25.],
        "max_error" => [0.001, 0.1],
        _ => [0., 25.],
    }
}
/// Names that KiCad 10.99 changed with version 4 of these settings: the new one, and the old.
const RENAMED: [(&str, &str); 2] = [("min_silk_line_width", "min_text_thickness"), ("line_width", "text_thickness")];

impl Table {
    /// Each row holds these; for `is_list` tables each row is one of them.
    pub fn columns(self) -> &'static [Column] {
        match self {
            Self::Layer => LAYER,
            Self::Board => BOARD,
            Self::Dimension => DIMENSION,
            Self::Limit => LIMIT,
            Self::Class => CLASS,
            Self::Pattern => PATTERN,
            Self::Track => TRACK,
            Self::Via => VIA,
            Self::Pair => PAIR,
            Self::Stack => STACK,
            Self::Name => NAME,
            Self::Drop => DROP,
            Self::Offset => OFFSET,
            Self::Drc | Self::Erc => &[],
        }
    }
    pub fn is_list(self) -> bool {
        matches!(self, Self::Board | Self::Limit | Self::Dimension)
    }
    fn path(self) -> &'static str {
        match self {
            Self::Class => "/net_settings/classes",
            Self::Pattern => "/net_settings/netclass_patterns",
            Self::Track => "/board/design_settings/track_widths",
            Self::Via => "/board/design_settings/via_dimensions",
            Self::Pair => "/board/design_settings/diff_pair_dimensions",
            Self::Stack => super::via_stacks::PRESETS,
            Self::Drc => "/board/design_settings/rule_severities",
            Self::Erc => "/erc/rule_severities",
            Self::Dimension => "/board/design_settings/defaults",
            Self::Limit => "/board/design_settings/rules",
            Self::Layer | Self::Board | Self::Name | Self::Drop | Self::Offset => "",
        }
    }
    /// The first entry of the size lists stands for "from the net class" and is not shown.
    fn skip(self) -> usize {
        matches!(self, Self::Track | Self::Via | Self::Pair) as usize
    }
}
fn kind_of(cell: Cell) -> Kind {
    match cell.0 {
        Table::Drc | Table::Erc => LEVEL,
        t if t.is_list() => t.columns()[cell.1].kind,
        t => t.columns()[cell.2].kind,
    }
}

/// A file as it was read, to notice when someone else wrote it since.
#[derive(Debug, Default)]
struct Source {
    path: PathBuf,
    read: Option<Vec<u8>>,
}
impl Source {
    fn open(path: PathBuf) -> Result<Self, String> {
        let read = match std::fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("{}: {e}", name(&path))),
        };
        Ok(Self { path, read })
    }
    fn unmoved(&self) -> Result<(), String> {
        if Self::open(self.path.clone())?.read == self.read {
            return Ok(());
        }
        Err(format!("{} was changed by another program. Close Board Setup and open it again", name(&self.path)))
    }
    fn write(&mut self, text: String) -> Result<(), String> {
        persist(&self.path, text.as_bytes()).map_err(|e| format!("{}: {e}", name(&self.path)))?;
        self.read = Some(text.into_bytes());
        Ok(())
    }
}
fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[derive(Default)]
pub struct BoardSetup {
    pub is_open: bool,
    pub tab: Tab,
    pub mils: bool,
    pub field: Option<(Cell, TextBox)>,
    pub rules: TextBox,
    pub error: Option<String>,
    /// Closing was asked for with changes not saved.
    pub leaving: bool,
    project: Value,
    project_was: Value,
    project_file: Source,
    rules_was: String,
    rules_file: Source,
    /// That of the board's file.
    version: Option<i64>,
    /// `general`, `layers` and `setup`.
    board: Vec<Sexpr>,
    board_was: Vec<Sexpr>,
    /// The severities by name, in the file's order.
    checks: [Vec<String>; 2],
    sight: view::Sight,
}

const SECTIONS: [&str; 3] = ["general", "layers", "setup"];

impl BoardSetup {
    pub fn open(doc: &Document, mils: bool) -> Result<Self, String> {
        let project_file = Source::open(doc.path().with_extension("kicad_pro"))?;
        let project = match &project_file.read {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|e| format!("{}: {e}", name(&project_file.path)))?,
            None => json!({}),
        };
        let rules_file = Source::open(doc.path().with_extension("kicad_dru"))?;
        let rules = match &rules_file.read {
            Some(bytes) => String::from_utf8(bytes.clone()).map_err(|_| format!("{} is not UTF-8 text", name(&rules_file.path)))?,
            None => String::new(),
        };
        let board = SECTIONS.iter().map(|s| doc.section(s)).collect::<Result<Vec<_>, _>>()?;
        let mut setup = Self {
            is_open: true,
            mils,
            project_was: project.clone(),
            project,
            project_file,
            rules: TextBox::lines(rules.clone()),
            rules_was: rules,
            rules_file,
            version: version_of(doc.path()),
            board_was: board.clone(),
            board,
            ..Self::default()
        };
        setup.checks = [Table::Drc, Table::Erc].map(|t| {
            let all = setup.project.pointer(t.path()).and_then(Value::as_object);
            let mut names: Vec<String> = all.map_or(vec![], |m| m.keys().cloned().collect());
            if let (Table::Drc, Some((new, old))) = (t, RENAMED.iter().find(|r| names.iter().any(|n| n == r.1))) {
                // By its new name, once. From version 4 on, KiCad does not read the old one.
                if setup.before_version_4() && !names.iter().any(|n| n == new) {
                    names.iter_mut().filter(|n| n == old).for_each(|n| *n = new.to_string());
                }
                names.retain(|n| n != old);
            }
            names
        });
        Ok(setup)
    }

    pub fn changed(&self) -> bool {
        self.project != self.project_was || self.rules.text != self.rules_was || self.board != self.board_was
    }

    /// Whether KiCad still renames settings when it reads them. It does not when there is no version.
    fn before_version_4(&self) -> bool {
        self.project.pointer("/board/design_settings/meta/version").and_then(Value::as_i64).is_some_and(|v| (0..4).contains(&v))
    }
    /// The name a setting has in this file. In an older one it is the old name, unless the new one
    /// is there too, which wins.
    fn stored<'a>(&self, parent: &str, key: &'a str) -> &'a str {
        let there = |k: &str| self.project.pointer(parent).is_some_and(|p| p.get(k).is_some());
        RENAMED.iter().find(|r| r.0 == key && self.before_version_4() && !there(key)).map_or(key, |r| r.1)
    }

    // ---- tables

    fn entries(&self, table: Table) -> &[Value] {
        self.project.pointer(table.path()).and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }
    /// The value at `path`, made with the objects around it when it is missing.
    fn place(&mut self, path: &str, empty: Value) -> &mut Value {
        let mut at = &mut self.project;
        let mut keys = path.split('/').skip(1).peekable();
        while let Some(key) = keys.next() {
            if !at.is_object() {
                *at = json!({});
            }
            let blank = if keys.peek().is_none() { empty.clone() } else { json!({}) };
            at = at.as_object_mut().expect("just made").entry(key).or_insert(blank);
        }
        if std::mem::discriminant(&*at) != std::mem::discriminant(&empty) {
            *at = empty;
        }
        at
    }
    fn entries_mut(&mut self, table: Table) -> &mut Vec<Value> {
        self.place(table.path(), json!([])).as_array_mut().expect("asked for a list")
    }
    pub fn rows(&self, table: Table) -> usize {
        match table {
            Table::Layer => self.parts().len(),
            Table::Board => if self.has_stackup() { BOARD.len() } else { 0 },
            Table::Name => self.part("layers").items().len() - 1,
            Table::Limit => LIMIT.len(),
            Table::Drop => teardrops::TARGETS.len(),
            Table::Offset => self.copper().len(),
            Table::Dimension => DIMENSION.len(),
            Table::Drc => self.checks[0].len(),
            Table::Erc => self.checks[1].len(),
            t => self.entries(t).len().saturating_sub(t.skip()),
        }
    }
    pub fn check_name(&self, table: Table, row: usize) -> &str {
        &self.checks[(table == Table::Erc) as usize][row]
    }
    fn limit_path(&self, key: &str) -> String {
        match key.strip_prefix('/') {
            Some(key) => format!("/board/design_settings/{key}"),
            None => format!("{}/{}", Table::Limit.path(), self.stored(Table::Limit.path(), key)),
        }
    }
    fn json_at(&self, Cell(table, row, column): Cell) -> Option<&Value> {
        match table {
            Table::Layer | Table::Board | Table::Name | Table::Drop | Table::Offset => None,
            Table::Limit => self.project.pointer(&self.limit_path(LIMIT[row].key)),
            Table::Drc => self.project.pointer(table.path())?.get(self.stored(table.path(), self.check_name(table, row))),
            Table::Erc => self.project.pointer(table.path())?.get(self.check_name(table, row)),
            Table::Track => self.entries(table).get(row + 1),
            t => self.entries(t).get(row + t.skip())?.get(t.columns()[column].key),
        }
    }
    /// The stored figure or word: lengths in mm. `None` when the file says nothing.
    fn raw(&self, cell: Cell) -> Option<String> {
        if cell.0 == Table::Dimension {
            let defaults = self.project.pointer(cell.0.path()).unwrap_or(&Value::Null);
            let style = dimensions::Style::read(defaults);
            let flag = |b| if b { "yes" } else { "no" };
            return Some(match DIMENSION[cell.1].key {
                "dimension_units" => dimensions::UNITS[style.units as usize].into(),
                "dimensions/units_format" => dimensions::UNIT_STYLES[style.unit_style as usize].into(),
                "dimension_precision" => dimensions::PRECISIONS[style.precision as usize].into(),
                "dimensions/suppress_zeroes" => flag(style.short).into(),
                "dimensions/text_position" => dimensions::PLACES[style.place as usize].into(),
                "dimensions/keep_text_aligned" => flag(style.turns).into(),
                "dimensions/arrow_length" => plain(style.arrow),
                "dimensions/extension_offset" => plain(style.gap),
                _ => return None,
            });
        }
        if let Table::Drop = cell.0 {
            if cell.2 > 0 && !self.open_to(cell) {
                return None;
            }
            let style = teardrops::Style::of_project(&self.project, cell.1);
            let flag = |on| if on { "yes" } else { "no" }.to_owned();
            let share = |v: f64| plain((v * 1e8).round() / 1e6);
            return Some(match DROP[cell.2].key {
                "length" => share(style.length),
                "longest" => plain(style.longest),
                "width" => share(style.width),
                "widest" => plain(style.widest),
                "limit" => share(style.limit),
                "two_tracks" => flag(style.two_tracks),
                "prefer_zone" => flag(style.prefer_zone),
                "curved" => flag(style.curved),
                _ => teardrops::TARGETS[cell.1].1.into(),
            });
        }
        if let Table::Offset = cell.0 {
            let layer = self.copper().get(cell.1)?.clone();
            let by = self.part("setup").get("zone_defaults").and_then(|d| offsets::of(d, &layer));
            return Some(if cell.2 == 0 { layer } else { by.and_then(|xy| xy.num(cell.2 - 1)).map_or("0".into(), plain) });
        }
        if let Table::Name = cell.0 {
            // `(0 "F.Cu" signal "Top")`
            return self.part("layers").items().get(cell.1 + 1)?.items().get(cell.2 + 1).map(Sexpr::text);
        }
        if let Table::Layer | Table::Board = cell.0 {
            return self.layer_value(cell);
        }
        match self.json_at(cell)? {
            Value::String(s) => Some(s.clone()),
            Value::Bool(b) => Some(if *b { "yes" } else { "no" }.into()),
            v => v.as_f64().map(plain),
        }
    }
    /// What the cell shows.
    pub fn text(&self, cell: Cell) -> String {
        let raw = self.raw(cell).unwrap_or_default();
        match (kind_of(cell), raw.parse::<f64>()) {
            (Size | Length | Shift, Ok(v)) if self.mils => trim(format!("{:.3}", v / 0.0254)),
            _ => raw,
        }
    }
    /// Whether there is anything to edit here.
    pub fn open_to(&self, cell: Cell) -> bool {
        match cell {
            // KiCad finds the default class by its name.
            Cell(Table::Class, row, 0) => !self.is_default(row),
            Cell(Table::Layer, ..) => self.layer_has(cell),
            Cell(Table::Offset, _, 0) => false,
            // A track's have no zone to prefer, and a fillet has one stem.
            Cell(Table::Drop, row, column) => !matches!((row, DROP[column].key), (_, "") | (teardrops::TRACK.., "prefer_zone") | (teardrops::JUNCTION, "two_tracks")),
            Cell(Table::Name, row, column) => column == 2 || column == 1 && self.text(Cell(Table::Name, row, 0)).ends_with(".Cu"),
            _ => true,
        }
    }
    pub fn is_default(&self, row: usize) -> bool {
        self.raw(Cell(Table::Class, row, 0)).as_deref() == Some("Default")
    }
    /// What an empty cell of a class falls back to.
    pub fn inherited(&self, cell: Cell) -> Option<String> {
        let row = (0..self.rows(Table::Class)).find(|r| self.is_default(*r))?;
        (cell.0 == Table::Class && cell.2 > 0 && cell.1 != row).then(|| self.text(Cell(Table::Class, row, cell.2)))
    }

    fn set(&mut self, cell: Cell, typed: &str) -> Result<(), String> {
        let typed = typed.trim();
        if typed == self.text(cell) {
            return Ok(());
        }
        let Cell(table, row, column) = cell;
        let optional = table == Table::Class && column > 0 && !self.is_default(row)
            || matches!(cell, Cell(Table::Layer, _, 2 | 4) | Cell(Table::Name, _, 2) | Cell(Table::Board, 0, _));
        let value = match (typed, kind_of(cell)) {
            ("", _) if optional => None,
            ("", _) => return Err("A value is needed here".into()),
            (_, Text | Choice(_)) => Some(typed.to_owned()),
            (_, kind @ (Size | Length)) if table == Table::Limit => {
                let [least, most] = range_of(LIMIT[row].key);
                let v = self.figure(typed, kind)?;
                if !(least..=most).contains(&v) {
                    let shown = |v: f64| if self.mils { format!("{} mil", trim(format!("{:.3}", v / 0.0254))) } else { format!("{} mm", plain(v)) };
                    return Err(format!("This is from {} to {}", shown(least), shown(most)));
                }
                Some(plain((v * 1e6).round() / 1e6))
            }
            (_, kind) => Some(plain(self.number(typed, kind)?)),
        };
        if table == Table::Name {
            return self.name_layer(row, column, value);
        }
        if table == Table::Offset {
            return self.set_offset(row, column - 1, value.and_then(|v| v.parse().ok()).unwrap_or(0.));
        }
        if table == Table::Drop {
            return self.set_teardrop(row, DROP[column].key, &value.unwrap_or_default());
        }
        if matches!(table, Table::Layer | Table::Board) {
            return self.set_layer_value(cell, value);
        }
        match (table, column) {
            (Table::Class, 0) => return self.rename(row, typed),
            (Table::Pattern, 1) => {
                let class = self.class_named(typed)?;
                self.entries_mut(table)[row]["netclass"] = json!(class);
                return Ok(());
            }
            _ => {}
        }
        if table == Table::Dimension {
            let field = &DIMENSION[row];
            let new = match field.kind {
                Choice(&["no", "yes"]) => json!(typed == "yes"),
                Choice(labels) => json!(labels.iter().position(|&s| s == typed).ok_or("Unknown setting")?),
                // KiCad stores these two lengths in integer nanometres.
                Length => json!((self.number(typed, Length)? * 1e6).round() as i64),
                _ => return Err("Unknown dimension setting".into()),
            };
            let slot = self.place(&format!("{}/{}", table.path(), field.key), new.clone());
            *slot = new;
            return Ok(());
        }
        let value = if table == Table::Stack { Some(self.stack_value(row, STACK[column].key, value.unwrap_or_default())?) } else { value };
        let new = value.map(|v| match kind_of(cell) {
            Choice(&["no", "yes"]) => json!(v == "yes"),
            Choice(_) | Text => json!(v),
            Count => json!(v.parse::<u32>().unwrap_or(0)),
            _ => json!(v.parse::<f64>().unwrap_or(0.)),
        });
        match (table, new) {
            (Table::Limit, Some(new)) => {
                let place = self.place(&self.limit_path(LIMIT[row].key), new.clone());
                *place = new;
            }
            (Table::Drc | Table::Erc, Some(new)) => {
                let name = self.check_name(table, row);
                let name = if table == Table::Drc { self.stored(table.path(), name) } else { name }.to_owned();
                self.place(table.path(), json!({}))[name] = new;
            }
            (Table::Track, Some(new)) => self.entries_mut(table)[row + 1] = new,
            (t, new) => {
                let entry = &mut self.entries_mut(t)[row + t.skip()];
                let key = t.columns()[column].key;
                match new {
                    Some(new) => entry[key] = new,
                    // Without the key KiCad takes the default class's value.
                    None => drop(entry.as_object_mut().and_then(|e| e.shift_remove(key))),
                }
            }
        }
        Ok(())
    }
    /// A preset of microvia stacks has a name of its own and joins two copper layers.
    fn stack_value(&self, row: usize, key: &str, value: String) -> Result<String, String> {
        let of = |r: usize, k: &str| self.entries(Table::Stack).get(r).and_then(|e| e[k].as_str()).unwrap_or_default().to_owned();
        match key {
            "name" if (0..self.rows(Table::Stack)).any(|r| r != row && of(r, "name").to_lowercase() == value.to_lowercase()) => Err(format!("There already is a stack \"{value}\"")),
            "start_layer" | "end_layer" => {
                let layer = self.copper_names().into_iter().find(|l| l.eq_ignore_ascii_case(&value)).ok_or_else(|| format!("{value} is not a copper layer of this board"))?;
                let other = of(row, if key == "start_layer" { "end_layer" } else { "start_layer" });
                if layer == other { Err("A stack joins two different layers".into()) } else { Ok(layer) }
            }
            "pitch" if value.parse::<f64>().is_ok_and(|v| v > super::via_stacks::FARTHEST) => Err(format!("This is up to {} mm", super::via_stacks::FARTHEST)),
            _ => Ok(value),
        }
    }
    fn copper_names(&self) -> Vec<String> {
        self.part("layers").items()[1..].iter().map(|l| l.arg(0)).filter(|l| l.ends_with(".Cu")).collect()
    }
    fn set_teardrop(&mut self, target: usize, key: &str, value: &str) -> Result<(), String> {
        let mut style = teardrops::Style::of_project(&self.project, target);
        let figure = value.parse::<f64>().unwrap_or(0.);
        // KiCad's own limits for these fields.
        let share = |least: f64, most: f64| {
            if (least..=most).contains(&figure) { Ok((figure * 1e6).round() / 1e8) } else { Err(format!("This is from {least} to {most} %")) }
        };
        let junction = target == teardrops::JUNCTION;
        match key {
            "length" => style.length = if junction { share(10., 500.) } else { share(20., 100.) }?,
            "longest" => style.longest = figure,
            "width" => style.width = if junction { share(100., 1000.) } else { share(60., 100.) }?,
            "widest" => style.widest = figure,
            "limit" => style.limit = if junction { share(10., 200.) } else { share(0., 100.) }?,
            "two_tracks" => style.two_tracks = value == "yes",
            "prefer_zone" => style.prefer_zone = value == "yes",
            "curved" => style.curved = value == "yes",
            _ => return Err("This cannot be changed".into()),
        }
        style.put_in_project(&mut self.project, target);
        Ok(())
    }
    fn set_offset(&mut self, row: usize, axis: usize, v: f64) -> Result<(), String> {
        if self.version.is_some_and(|v| v < offsets::SINCE) {
            return Err(offsets::OLDER.into());
        }
        let layer = self.copper()[row].clone();
        let setup = self.part_mut("setup");
        let mut all = setup.get("zone_defaults").cloned().unwrap_or_else(|| list("zone_defaults", []));
        let mut by = [0, 1].map(|i| offsets::of(&all, &layer).and_then(|xy| xy.num(i)).unwrap_or(0.));
        by[axis] = v;
        offsets::set(&mut all, &layer, (by != [0.; 2]).then_some(by), <[Sexpr]>::len);
        put_defaults(setup, all);
        Ok(())
    }
    /// In mm for lengths. A unit may be written behind the figure.
    fn number(&self, typed: &str, kind: Kind) -> Result<f64, String> {
        let length = matches!(kind, Size | Length | Shift);
        let v = self.figure(typed, kind)?;
        match kind {
            Shift if v.abs() > 1000. => Err("That is more than a metre".into()),
            _ if v < 0. && kind != Shift => Err("This cannot be below zero".into()),
            Size if v < 1e-6 => Err("This must be above zero".into()),
            _ if length && v > 1000. => Err("That is more than a metre".into()),
            Count if v.fract() != 0. || v > 1000. => Err("This is a whole number".into()),
            _ => Ok((v * 1e6).round() / 1e6),
        }
    }
    fn figure(&self, typed: &str, kind: Kind) -> Result<f64, String> {
        let length = matches!(kind, Size | Length | Shift);
        let lower = typed.to_lowercase();
        let units = [("mils", 0.0254), ("mil", 0.0254), ("um", 1e-3), ("µm", 1e-3), ("mm", 1.), ("in", 25.4), ("\"", 25.4)];
        let unit = units.iter().find_map(|(u, k)| lower.strip_suffix(u).map(|n| (n.trim_end(), *k)));
        let (figure, scale) = match unit {
            Some(found) if length => found,
            _ if kind == Percent => (lower.trim_end_matches('%').trim_end(), 1.),
            _ => (lower.as_str(), if length && self.mils { 0.0254 } else { 1. }),
        };
        // A decimal comma.
        let figure = if figure.contains('.') { figure.to_owned() } else { figure.replace(',', ".") };
        let v = figure.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("\"{typed}\" is not a number"))?;
        Ok(v * scale)
    }

    fn class_name(&self, row: usize) -> String {
        self.raw(Cell(Table::Class, row, 0)).unwrap_or_default()
    }
    /// The class meant by its name, or by the beginning of it.
    fn class_named(&self, typed: &str) -> Result<String, String> {
        let names: Vec<String> = (0..self.rows(Table::Class)).map(|r| self.class_name(r)).collect();
        let begins = |n: &&String| n.to_lowercase().starts_with(&typed.to_lowercase());
        if let Some(n) = names.iter().find(|n| *n == typed) {
            return Ok(n.clone());
        }
        let found: Vec<_> = names.iter().filter(begins).collect();
        match found[..] {
            [one] => Ok(one.clone()),
            [] => Err(format!("There is no net class \"{typed}\"")),
            _ => Err(format!("Several net classes begin with \"{typed}\"")),
        }
    }
    fn rename(&mut self, row: usize, new: &str) -> Result<(), String> {
        if (0..self.rows(Table::Class)).any(|r| r != row && self.class_name(r) == new) {
            return Err(format!("There already is a net class \"{new}\""));
        }
        let old = self.class_name(row);
        self.entries_mut(Table::Class)[row]["name"] = json!(new);
        self.reassign(&old, Some(new));
        Ok(())
    }
    /// Nets of one class go to another, or lose it.
    fn reassign(&mut self, old: &str, new: Option<&str>) {
        if !self.entries(Table::Pattern).is_empty() {
            self.entries_mut(Table::Pattern).retain_mut(|p| {
                let its = p["netclass"] == old;
                if let (true, Some(new)) = (its, new) {
                    p["netclass"] = json!(new);
                }
                !its || new.is_some()
            });
        }
        let Some(nets) = self.project.pointer_mut("/net_settings/netclass_assignments").and_then(Value::as_object_mut) else { return };
        nets.retain(|_, classes| {
            match (classes, new) {
                (Value::String(c), Some(new)) if c == old => *c = new.into(),
                (Value::String(c), None) => return c != old,
                (Value::Array(all), Some(new)) => all.iter_mut().filter(|c| **c == old).for_each(|c| *c = json!(new)),
                (Value::Array(all), None) => {
                    all.retain(|c| *c != old);
                    return !all.is_empty();
                }
                _ => {}
            }
            true
        });
    }

    fn add(&mut self, table: Table) {
        let row = self.rows(table);
        let new = match table {
            Table::Class => {
                let name = (1..).map(|n| if n == 1 { "New class".into() } else { format!("New class {n}") });
                let name = name.into_iter().find(|n: &String| (0..row).all(|r| self.class_name(r) != *n)).expect("endless");
                let clear = "rgba(0, 0, 0, 0.000)";
                json!({ "name": name, "pcb_color": clear, "priority": 0, "schematic_color": clear, "tuning_profile": "" })
            }
            Table::Pattern => json!({ "netclass": "Default", "pattern": "" }),
            Table::Track => json!(0.2),
            Table::Via => json!({ "diameter": 0.6, "drill": 0.3 }),
            Table::Stack => {
                let taken = |n: &String| self.entries(table).iter().any(|e| e["name"].as_str().is_some_and(|k| k.eq_ignore_ascii_case(n)));
                let name = (1..).map(|n| format!("Stack {n}")).find(|n| !taken(n)).expect("endless");
                json!({ "capped": false, "end_layer": if self.copper_names().iter().any(|l| l == "In1.Cu") { "In1.Cu" } else { "B.Cu" }, "filled": true, "name": name, "pitch": 0.0, "staggered": false, "start_layer": "F.Cu", "use_netclass": false, "via_drill": 0.1, "via_size": 0.3 })
            }
            Table::Pair => json!({ "gap": 0.2, "via_gap": 0.25, "width": 0.2 }),
            _ => return,
        };
        let all = self.entries_mut(table);
        if table.skip() == 1 && all.is_empty() {
            all.push(match table {
                Table::Track => json!(0.0),
                Table::Via => json!({ "diameter": 0.0, "drill": 0.0 }),
                _ => json!({ "gap": 0.0, "via_gap": 0.0, "width": 0.0 }),
            });
        }
        all.push(new);
        if table == Table::Class {
            self.number_classes();
        }
        self.begin(Cell(table, row, 0));
    }
    fn remove(&mut self, table: Table, row: usize) {
        if table == Table::Class {
            if self.is_default(row) {
                return;
            }
            let name = self.class_name(row);
            self.reassign(&name, None);
        }
        self.entries_mut(table).remove(row + table.skip());
        if table == Table::Class {
            self.number_classes();
        }
    }
    /// The classes besides the default one, the winning one first.
    pub fn class_order(&self) -> Vec<usize> {
        // Equal ones by name, as in KiCad.
        let priority = |r: &usize| (self.entries(Table::Class)[*r]["priority"].as_i64().unwrap_or(0), self.class_name(*r));
        let mut rows: Vec<usize> = (0..self.rows(Table::Class)).filter(|r| !self.is_default(*r)).collect();
        rows.sort_by_cached_key(priority);
        rows
    }
    fn number_classes(&mut self) {
        let order = self.class_order();
        for (n, row) in order.into_iter().enumerate() {
            self.entries_mut(Table::Class)[row]["priority"] = json!(n);
        }
    }
    fn shift(&mut self, row: usize, up: bool) {
        self.number_classes();
        let order = self.class_order();
        let Some(at) = order.iter().position(|r| *r == row) else { return };
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        if let Some(other) = to.and_then(|to| order.get(to)) {
            let all = self.entries_mut(Table::Class);
            let (a, b) = (all[row]["priority"].clone(), all[*other]["priority"].clone());
            (all[row]["priority"], all[*other]["priority"]) = (b, a);
        }
    }

    // ---- the board

    fn part(&self, name: &str) -> &Sexpr {
        &self.board[SECTIONS.iter().position(|s| *s == name).expect("one of the sections")]
    }
    fn part_mut(&mut self, name: &str) -> &mut Sexpr {
        &mut self.board[SECTIONS.iter().position(|s| *s == name).expect("one of the sections")]
    }
    fn stackup(&self) -> Option<&Sexpr> {
        self.part("setup").get("stackup")
    }
    pub fn has_stackup(&self) -> bool {
        self.stackup().is_some()
    }
    /// Every row of the stackup: where its layer stands, and which of that layer's items are its
    /// own. A dielectric may be made of several sheets, parted by `addsublayer`.
    fn parts(&self) -> Vec<(usize, std::ops::Range<usize>)> {
        let mut out = vec![];
        for (i, layer) in self.stackup().map_or(&[][..], Sexpr::items).iter().enumerate() {
            if layer.key() != "layer" {
                continue;
            }
            let mut from = 2;
            for (k, n) in layer.items().iter().enumerate() {
                if *n == atom("addsublayer") {
                    out.push((i, from..k));
                    from = k + 1;
                }
            }
            out.push((i, from..layer.items().len()));
        }
        out
    }
    fn layer(&self, row: usize) -> Option<(&Sexpr, &[Sexpr])> {
        let (i, range) = self.parts().get(row)?.clone();
        let layer = &self.stackup()?.items()[i];
        Some((layer, &layer.items()[range]))
    }
    fn layer_value(&self, Cell(table, row, column): Cell) -> Option<String> {
        if table == Table::Board {
            return match (BOARD[row].key, self.stackup()?.get(BOARD[row].key)) {
                (_, Some(n)) => Some(n.arg(0)),
                ("copper_finish", None) => None,
                _ => Some("no".into()),
            };
        }
        let (layer, own) = self.layer(row)?;
        match LAYER[column].key {
            "" => Some(layer.arg(0)),
            // Later sheets of a dielectric do not repeat it.
            "type" => layer.get("type").map(|n| n.arg(0)),
            key => own.iter().find(|n| n.key() == key).map(|n| n.arg(0)),
        }
    }
    fn layer_has(&self, Cell(_, row, column): Cell) -> bool {
        let Some((layer, own)) = self.layer(row) else { return false };
        let kind = layer.get("type").map_or(String::new(), |n| n.arg(0).to_lowercase());
        let (dielectric, mask, silk) = (matches!(&*kind, "core" | "prepreg"), kind.contains("mask"), kind.contains("silk"));
        match LAYER[column].key {
            "type" => dielectric && own.iter().any(|n| n.key() == "type"),
            "material" => dielectric || mask || silk,
            "thickness" => dielectric || mask || kind == "copper",
            "color" => dielectric || mask || silk,
            "epsilon_r" | "loss_tangent" => dielectric || mask,
            _ => false,
        }
    }
    fn set_layer_value(&mut self, cell: Cell, value: Option<String>) -> Result<(), String> {
        let Cell(table, row, column) = cell;
        let column = if table == Table::Board { &BOARD[row] } else { &LAYER[column] };
        let parts = self.parts();
        let stackup = self.part_mut("setup").get_mut("stackup").ok_or("This board has no stackup")?;
        let written = |v: &str| match column.kind {
            Text if column.key != "type" => quote(v),
            _ if column.key == "type" => quote(v),
            _ => atom(v),
        };
        if table == Table::Board {
            match value.filter(|v| column.key == "copper_finish" || column.key == "dielectric_constraints" || v != "no") {
                Some(v) => stackup.set(list(column.key, [written(&v)])),
                None => stackup.items_mut().retain(|n| n.key() != column.key),
            }
            return Ok(());
        }
        let (i, range) = parts[row].clone();
        let layer = stackup.items_mut()[i].items_mut();
        let found = layer[range.clone()].iter().position(|n| n.key() == column.key).map(|k| range.start + k);
        match (found, value) {
            // `(thickness 0.2 locked)` stays locked.
            (Some(k), Some(v)) => layer[k].items_mut()[1] = written(&v),
            (Some(k), None) => drop(layer.remove(k)),
            (None, Some(v)) => {
                const ORDER: [&str; 6] = ["type", "color", "thickness", "material", "epsilon_r", "loss_tangent"];
                let place = |key: &str| ORDER.iter().position(|o| *o == key).unwrap_or(ORDER.len());
                let k = layer[range.clone()].iter().position(|n| place(n.key()) > place(column.key)).unwrap_or(range.len());
                layer.insert(range.start + k, list(column.key, [written(&v)]));
            }
            (None, None) => {}
        }
        self.measure();
        Ok(())
    }
    /// The sum of the stackup.
    pub fn thickness(&self) -> f64 {
        let own = |(i, range): (usize, std::ops::Range<usize>)| {
            let layer = &self.stackup()?.items()[i];
            layer.items()[range].iter().find(|n| n.key() == "thickness")?.num(0)
        };
        self.parts().into_iter().filter_map(own).sum()
    }
    /// KiCad keeps the board's own thickness equal to the stackup's.
    fn measure(&mut self) {
        let total = self.thickness();
        self.part_mut("general").set(list("thickness", [sexpr::num(total)]));
    }
    pub fn copper(&self) -> Vec<String> {
        let layers = self.part("layers").items().iter();
        layers.filter(|n| !n.items().is_empty()).map(|n| n.arg(0)).filter(|n| n.ends_with(".Cu")).collect()
    }
    fn name_layer(&mut self, row: usize, column: usize, value: Option<String>) -> Result<(), String> {
        let layers = self.part_mut("layers").items_mut();
        if let (2, Some(new)) = (column, &value) {
            if let Some(c) = new.chars().find(|c| "%$\"<>|*?:/\\".contains(*c)) {
                return Err(format!("A layer's name cannot have {c} in it"));
            }
            let taken = |(i, n): (usize, &Sexpr)| i != row + 1 && n.items().iter().skip(1).any(|w| w.text().eq_ignore_ascii_case(new));
            if layers.iter().enumerate().any(taken) {
                return Err(format!("There already is a layer \"{new}\""));
            }
        }
        let words = layers[row + 1].items_mut();
        match (column, value) {
            (1, Some(kind)) => words[2] = atom(&kind),
            (_, value) => {
                words.truncate(3);
                words.extend(value.map(|v| quote(&v)));
            }
        }
        Ok(())
    }
    fn make_stackup(&mut self) {
        let copper = self.copper();
        let gaps = copper.len().saturating_sub(1).max(1) as f64;
        let board = self.part("general").get("thickness").and_then(|n| n.num(0)).unwrap_or(1.6);
        let sheet = ((board - 0.02 - 0.035 * copper.len() as f64) / gaps).max(0.05);
        let layer = |name: &str, own: Vec<Sexpr>| Sexpr::List([vec![atom("layer"), quote(name)], own].concat());
        let word = |k: &str, v: &str| list(k, [quote(v)]);
        let side = |s: &str, side: &str| {
            let mask = vec![word("type", &format!("{side} Solder Mask")), list("thickness", [atom("0.01")])];
            [
                layer(&format!("{s}.SilkS"), vec![word("type", &format!("{side} Silk Screen"))]),
                layer(&format!("{s}.Paste"), vec![word("type", &format!("{side} Solder Paste"))]),
                layer(&format!("{s}.Mask"), mask),
            ]
        };
        let mut all = side("F", "Top").to_vec();
        for (n, name) in copper.iter().enumerate() {
            all.push(copper_row(name));
            if n + 1 < copper.len() {
                all.push(dielectric(n + 1, sheet, copper.len() > 2 && n % 2 == 0));
            }
        }
        all.extend(side("B", "Bottom").into_iter().rev());
        all.push(word("copper_finish", "None"));
        all.push(list("dielectric_constraints", [atom("no")]));
        // KiCad writes it before everything else in `setup`.
        self.part_mut("setup").items_mut().insert(1, list("stackup", all));
        self.measure();
    }
    /// Two inner layers more or fewer, above the bottom one.
    fn set_copper(&mut self, more: bool, doc: &mut Document) -> Result<(), String> {
        let copper = self.copper();
        let inner = copper.len() - 2;
        if more && copper.len() >= 32 || !more && inner < 2 {
            return Err(if more { "KiCad boards have at most 32 copper layers" } else { "There are no inner layers to take away" }.into());
        }
        let gone: Vec<String> = if more { vec![] } else { copper[copper.len() - 3..copper.len() - 1].to_vec() };
        if !more {
            let text = doc.text()?;
            for name in &gone {
                let quoted = format!("\"{name}\"");
                let count = |s: &str| s.matches(&*quoted).count();
                let own: usize = SECTIONS.iter().filter_map(|s| doc.section(s).ok()).map(|n| count(&n.compact())).sum();
                if count(&text) > own {
                    return Err(format!("{name} is in use. Move or delete what is on it first"));
                }
            }
        }
        let layers = self.part_mut("layers").items_mut();
        let bottom = layers.iter().position(|n| n.arg(0) == "B.Cu").ok_or("The board has no bottom copper layer")?;
        // Files before KiCad 9 numbered the layers in another way.
        let old = layers[bottom].key() == "31";
        if more {
            for n in [inner + 2, inner + 1] {
                let id = if old { n } else { 2 * n + 2 };
                layers.insert(bottom, Sexpr::List(vec![atom(&id.to_string()), quote(&format!("In{n}.Cu")), atom("signal")]));
            }
        } else {
            layers.retain(|n| !gone.contains(&n.arg(0)));
        }
        if let Some(mut all) = self.part("setup").get("zone_defaults").cloned() {
            gone.iter().for_each(|l| offsets::set(&mut all, l, None, <[Sexpr]>::len));
            put_defaults(self.part_mut("setup"), all);
        }
        let Some(stackup) = self.part_mut("setup").get_mut("stackup") else { return Ok(()) };
        let rows = stackup.items_mut();
        if more {
            let at = rows.iter().position(|n| n.key() == "layer" && n.arg(0) == "B.Cu").ok_or("The stackup has no bottom copper layer")?;
            let core = |n: usize| dielectric(0, 0.2, n % 2 == 0);
            let new = [copper_row(&format!("In{}.Cu", inner + 1)), core(inner + 1), copper_row(&format!("In{}.Cu", inner + 2)), core(inner + 2)];
            rows.splice(at..at, new);
        } else {
            for name in &gone {
                if let Some(at) = rows.iter().position(|n| n.key() == "layer" && n.arg(0) == *name) {
                    rows.remove(at);
                    // Its insulation goes with it.
                    if rows.get(at).is_some_and(|n| n.arg(0).starts_with("dielectric")) {
                        rows.remove(at);
                    }
                }
            }
        }
        let sheets = rows.iter_mut().filter(|n| n.key() == "layer" && n.arg(0).starts_with("dielectric"));
        for (n, sheet) in sheets.enumerate() {
            sheet.items_mut()[1] = quote(&format!("dielectric {}", n + 1));
        }
        self.measure();
        Ok(())
    }

    // ---- the dialog

    pub fn begin(&mut self, cell: Cell) {
        self.field = Some((cell, TextBox::line(self.text(cell))));
    }
    /// Take in what is being typed. The field stays, with the reason, when it is refused.
    fn commit(&mut self) -> Result<(), String> {
        let Some((cell, field)) = self.field.take() else { return Ok(()) };
        self.set(cell, &field.text).inspect_err(|_| self.field = Some((cell, field)))
    }
    /// The next field to type in, in reading order.
    fn next(&self, Cell(table, row, column): Cell, back: bool) -> Option<Cell> {
        let width = if table.is_list() { 1 } else { table.columns().len() };
        let rows: Vec<usize> = if table == Table::Class { self.class_rows() } else { (0..self.rows(table)).collect() };
        let at = rows.iter().position(|r| *r == row)? * width + column;
        let cells: Vec<Cell> = rows.iter().flat_map(|r| (0..width).map(|c| Cell(table, *r, c))).collect();
        let typed = |c: &&Cell| self.open_to(**c) && !matches!(kind_of(**c), Choice(_));
        if back { cells[..at].iter().rev().find(typed).copied() } else { cells[at + 1..].iter().find(typed).copied() }
    }
    /// The order classes are shown in.
    pub fn class_rows(&self) -> Vec<usize> {
        let mut rows = self.class_order();
        rows.extend((0..self.rows(Table::Class)).filter(|r| self.is_default(*r)));
        rows
    }

    /// `true` when something outside the dialog changed and has to be drawn again.
    pub fn act(&mut self, action: Action, doc: &mut Document) -> bool {
        self.error = None;
        let leaving = std::mem::take(&mut self.leaving);
        if action == Action::Close {
            if self.changed() && !leaving {
                self.leaving = true;
            } else {
                self.is_open = false;
            }
            return false;
        }
        if let Action::Caret { at, keep, word } = action {
            let field = self.typing();
            if let Some(field) = field.filter(|f| f.text.is_char_boundary(at)) {
                if word { field.select_word(at) } else { field.go(at, keep) }
            }
            return false;
        }
        if let Err(why) = self.commit() {
            self.error = Some(why);
            return false;
        }
        let result = match action {
            Action::Save => match self.save(doc) {
                Ok(board) => {
                    self.is_open = false;
                    return board;
                }
                Err(why) => Err(why),
            },
            Action::Show(tab) => { self.tab = tab; Ok(()) }
            Action::Edit(cell) => match kind_of(cell) {
                Choice(all) => {
                    let now = self.raw(cell).unwrap_or_default();
                    let i = all.iter().position(|c| *c == now).map_or(0, |i| (i + 1) % all.len());
                    self.set(cell, all[i])
                }
                _ => { self.begin(cell); Ok(()) }
            },
            Action::Add(table) => { self.add(table); Ok(()) }
            Action::Remove(table, row) => { self.remove(table, row); Ok(()) }
            Action::Raise(row) => { self.shift(row, true); Ok(()) }
            Action::Lower(row) => { self.shift(row, false); Ok(()) }
            Action::Copper(more) => self.set_copper(more, doc),
            Action::MakeStackup => { self.make_stackup(); Ok(()) }
            Action::Close | Action::Caret { .. } => unreachable!("handled above"),
        };
        self.error = result.err();
        false
    }
    fn typing(&mut self) -> Option<&mut TextBox> {
        match (&mut self.field, self.tab) {
            (Some((_, field)), _) => Some(field),
            (None, Tab::Rules) => Some(&mut self.rules),
            _ => None,
        }
    }
    /// A key for the dialog. The action is still to be done.
    pub fn key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>) -> (Option<Action>, Option<Clip>) {
        self.error = None;
        match (key, &self.field) {
            ("s", _) if cmd => return (Some(Action::Save), None),
            ("escape", Some(_)) => self.field = None,
            ("escape", None) => return (Some(Action::Close), None),
            ("enter" | "tab", Some((cell, _))) => {
                let cell = *cell;
                match self.commit() {
                    Err(why) => self.error = Some(why),
                    Ok(()) if key == "enter" => {}
                    Ok(()) => if let Some(next) = self.next(cell, shift) { self.begin(next) },
                }
            }
            _ => {
                self.leaving = false;
                let clip = self.typing().and_then(|f| f.key(key, cmd, shift, typed));
                self.sight.follow(&self.rules);
                return (None, clip);
            }
        }
        (None, None)
    }
    pub fn paste(&mut self, text: &str) {
        if let Some(field) = self.typing() {
            field.insert(text);
        }
        self.sight.follow(&self.rules);
    }

    // ---- saving

    /// What KiCad or a fab would stumble over, in what was changed; for the rules also the line.
    fn wrong(&self) -> Option<(Tab, String, usize)> {
        let num = |cell| self.raw(cell).and_then(|v| v.parse::<f64>().ok());
        if self.project != self.project_was {
            for (table, size, tab) in [(Table::Class, 3, Tab::Classes), (Table::Class, 5, Tab::Classes), (Table::Via, 0, Tab::Sizes)] {
                let default = (0..self.rows(table)).find(|r| table == Table::Class && self.is_default(*r));
                let of = |row, c| num(Cell(table, row, c)).or_else(|| num(Cell(table, default?, c)));
                for row in 0..self.rows(table) {
                    if let (Some(size), Some(hole)) = (of(row, size), of(row, size + 1)) && hole >= size {
                        let whose = if table == Table::Class { format!("{}: the", self.class_name(row)) } else { "A".into() };
                        return Some((tab, format!("{whose} via hole of {hole} mm does not fit in a {size} mm via"), 0));
                    }
                }
            }
            // One without a size of its own takes the next via's when it is placed, and is looked at then.
            for stack in self.entries(Table::Stack).iter().filter(|s| s["use_netclass"] != true) {
                let of = |k: &str| stack[k].as_f64().filter(|v| *v > 0.);
                if let (Some(size), Some(hole)) = (of("via_size"), of("via_drill")) && hole >= size {
                    let name = stack["name"].as_str().unwrap_or_default();
                    return Some((Tab::Stacks, format!("{name}: the via hole of {hole} mm does not fit in a {size} mm via"), 0));
                }
            }
            if self.entries(Table::Pattern).iter().any(|p| p["pattern"] == "") {
                return Some((Tab::Classes, "A row under \"Nets by name\" has no name to look for".into(), 0));
            }
        }
        if self.rules.text != self.rules_was
            && let Err((line, why)) = check_rules(&self.rules.text) {
            return Some((Tab::Rules, format!("Line {line}: {why}"), line));
        }
        None
    }
    /// `true` when the board changed.
    fn save(&mut self, doc: &mut Document) -> Result<bool, String> {
        if let Some((tab, why, line)) = self.wrong() {
            self.tab = tab;
            if tab == Tab::Rules {
                let at = self.rules.text.split_inclusive('\n').take(line - 1).map(str::len).sum();
                self.rules.go(at, false);
                self.sight.follow(&self.rules);
            }
            return Err(why);
        }
        let (project, rules) = (self.project != self.project_was, self.rules.text != self.rules_was);
        let changed: Vec<Sexpr> = self.board.iter().zip(&self.board_was).filter(|(a, b)| a != b).map(|(a, _)| a.clone()).collect();
        // Look at everything first, so that a refusal leaves nothing half done.
        if project {
            self.project_file.unmoved()?;
        }
        if rules {
            self.rules_file.unmoved()?;
        }
        if !changed.is_empty() {
            for (name, was) in SECTIONS.iter().zip(&self.board_was) {
                if doc.section(name)? != *was {
                    return Err("The board's setup was changed meanwhile. Close Board Setup and open it again".into());
                }
            }
            doc.put_sections("Board setup", &changed)?;
            self.board_was = self.board.clone();
        }
        if project {
            self.project_file.write(project_text(&self.project)?)?;
            self.project_was = self.project.clone();
        }
        if rules {
            let mut text = self.rules.text.clone();
            if !text.ends_with('\n') {
                text.push('\n');
            }
            self.rules_file.write(text)?;
            self.rules_was = self.rules.text.clone();
        }
        Ok(!changed.is_empty())
    }
}

/// The project beside a board as it is, or an empty one.
pub(super) fn project_of(board: &Path) -> Result<Value, String> {
    let file = Source::open(board.with_extension("kicad_pro"))?;
    file.read.as_ref().map_or(Ok(json!({})), |b| serde_json::from_slice(b).map_err(|e| format!("{}: {e}", name(&file.path))))
}
/// Changes the project beside a board. A file that would stay the same is left alone.
pub(super) fn change_project(board: &Path, change: impl FnOnce(&mut Value)) -> Result<(), String> {
    let was = project_of(board)?;
    let mut new = was.clone();
    change(&mut new);
    if new == was { Ok(()) } else { Source::open(board.with_extension("kicad_pro"))?.write(project_text(&new)?) }
}

/// The sizes the board offers for a setting of the routing tools: a width, a via with its hole, a
/// pair with its gap.
pub fn sizes(board: &Path, setting: &str) -> Vec<Vec<f64>> {
    let table = match setting {
        "Track width" => Table::Track,
        "Via size" => Table::Via,
        "Pair width" => Table::Pair,
        _ => return vec![],
    };
    let project = std::fs::read(board.with_extension("kicad_pro")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let Some(all) = project.as_ref().and_then(|p| p.pointer(table.path())).and_then(Value::as_array) else { return vec![] };
    let of = |v: &Value| match table {
        Table::Track => v.as_f64().map(|w| vec![w]),
        t => t.columns()[..2].iter().map(|c| v[c.key].as_f64()).collect(),
    };
    all.iter().filter_map(of).filter(|s| s.iter().all(|v| *v > 0.)).collect()
}

fn version_of(board: &Path) -> Option<i64> {
    use std::io::Read;
    let mut head = vec![];
    std::fs::File::open(board).ok()?.take(1000).read_to_end(&mut head).ok()?;
    String::from_utf8_lossy(&head).split_once("(version")?.1.split(')').next()?.trim().parse().ok()
}
/// Puts these where KiCad has them in `setup`, or nothing when they say nothing.
fn put_defaults(setup: &mut Sexpr, all: Sexpr) {
    let items = setup.items_mut();
    let was = items.iter().position(|n| n.key() == "zone_defaults");
    if let Some(at) = was {
        items.remove(at);
    }
    if all.items().len() > 1 {
        let after = |n: &Sexpr| matches!(n.key(), "aux_axis_origin" | "grid_origin" | "pcbplotparams");
        let at = was.or_else(|| items.iter().position(after)).unwrap_or(items.len());
        items.insert(at, all);
    }
}
fn copper_row(name: &str) -> Sexpr {
    Sexpr::List(vec![atom("layer"), quote(name), list("type", [quote("copper")]), list("thickness", [atom("0.035")])])
}
fn dielectric(n: usize, mm: f64, prepreg: bool) -> Sexpr {
    Sexpr::List(vec![
        atom("layer"),
        quote(&format!("dielectric {n}")),
        list("type", [quote(if prepreg { "prepreg" } else { "core" })]),
        list("thickness", [sexpr::num(mm)]),
        list("material", [quote("FR4")]),
        list("epsilon_r", [atom("4.5")]),
        list("loss_tangent", [atom("0.02")]),
    ])
}

fn trim(s: String) -> String {
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    s.to_owned()
}
fn plain(v: f64) -> String {
    trim(format!("{v:.6}"))
}

/// A project as KiCad writes it: keys in order, two spaces.
pub(super) fn project_text(project: &Value) -> Result<String, String> {
    fn sorted(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let mut all: Vec<_> = m.iter().collect();
                all.sort_by_key(|e| e.0.as_str());
                Value::Object(all.into_iter().map(|(k, v)| (k.clone(), sorted(v))).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
            v => v.clone(),
        }
    }
    serde_json::to_string_pretty(&sorted(project)).map(|s| s + "\n").map_err(|e| e.to_string())
}

/// The first thing wrong with the rules' layout, and its line.
fn check_rules(text: &str) -> Result<(), (usize, String)> {
    let mut open: Vec<usize> = vec![];
    // Comments become blanks, so what follows keeps its place.
    let mut bare = String::with_capacity(text.len());
    for (n, line) in text.split_inclusive('\n').enumerate() {
        if line.trim_start().starts_with('#') {
            bare.extend(line.chars().map(|c| if c == '\n' { '\n' } else { ' ' }));
            continue;
        }
        bare.push_str(line);
        let mut quoted = false;
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' if quoted => drop(chars.next()),
                '"' => quoted = !quoted,
                '(' if !quoted => open.push(n + 1),
                ')' if !quoted && open.pop().is_none() => return Err((n + 1, "this ) closes nothing".into())),
                c if open.is_empty() && !c.is_whitespace() && c != ')' => return Err((n + 1, "only (rule ...) belongs here".into())),
                _ => {}
            }
        }
        if quoted {
            return Err((n + 1, "a \" is missing".into()));
        }
    }
    if let Some(line) = open.last() {
        return Err((*line, "this ( is never closed".into()));
    }
    if bare.trim().is_empty() {
        return Ok(());
    }
    let whole = sexpr::parse(&format!("({bare})")).map_err(|e| (bare[..e.offset.min(bare.len())].matches('\n').count() + 1, e.message.to_owned()))?;
    // Where the n-th list of the file begins.
    let line_of = |wanted: usize| {
        let (mut depth, mut seen, mut quoted) = (0, 0, false);
        for (i, c) in bare.char_indices() {
            match c {
                '"' => quoted = !quoted,
                '(' if !quoted => {
                    if depth == 0 && seen == wanted {
                        return bare[..i].matches('\n').count() + 1;
                    }
                    depth += 1;
                }
                ')' if !quoted => {
                    depth -= 1;
                    seen += (depth == 0) as usize;
                }
                _ => {}
            }
        }
        1
    };
    if whole.items()[0].key() != "version" {
        return Err((line_of(0), "the first line must be (version 1)".into()));
    }
    let mut names = std::collections::HashSet::new();
    for (i, n) in whole.items().iter().enumerate() {
        let fault = match n.key() {
            "version" if i == 0 => continue,
            "rule" if n.arg(0).is_empty() => "this rule has no name".to_owned(),
            "rule" if !names.insert(n.arg(0)) => format!("there already is a rule \"{}\"", n.arg(0)),
            "rule" if n.get("constraint").is_none() => format!("rule \"{}\" has no constraint", n.arg(0)),
            "rule" | "assign_component_class" => continue,
            "" => "only (rule ...) belongs here".to_owned(),
            other => format!("({other} ...) is not known here, only (rule ...)"),
        };
        return Err((line_of(i), fault));
    }
    Ok(())
}

#[cfg(test)]
#[path = "board_setup/tests.rs"]
mod tests;
