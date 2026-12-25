//! Multi-board schematic (`.kicad_mbsch`) and 3D assembly (`.kicad_mbasm`) model,
//! S-expression reader/writer, interactive editor state, 2D/3D geometry helpers,
//! and `blood-kicad-cli multiboard` integration (ERC, ECO, netlist, BOM, STEP/collisions).
//!
//! File format matches KiCad's `common/multiboard/mb_types.cpp` and Blood's
//! `pkg/pcbnew/src/mb_files.blood` byte-for-byte.

use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

pub const MB_VERSION: i64 = 20261208;
pub const MB_GENERATOR: &str = "backplane_kicad";

// ---- data model

#[derive(Clone, Debug, PartialEq)]
pub struct MbPin {
    pub number: String,
    pub name: String,
    pub net: String,
    /// passive, power_in, power_out, ground, input, output, bidirectional, or unconnected
    pub kind: String,
    pub x: f64,
    pub y: f64,
}

impl Default for MbPin {
    fn default() -> Self {
        Self {
            number: String::new(),
            name: String::new(),
            net: String::new(),
            kind: "passive".into(),
            x: 0.0,
            y: 0.0,
        }
    }
}

/// A connector entry on a board module (millimetres and degrees on the child PCB).
#[derive(Clone, Debug, PartialEq)]
pub struct MbEntry {
    pub reference: String,
    pub value: String,
    pub footprint: String,
    pub side: String,
    pub x: f64,
    pub y: f64,
    pub deg: f64,
    pub height: f64,
    pub pins: Vec<MbPin>,
}

impl Default for MbEntry {
    fn default() -> Self {
        Self {
            reference: String::new(),
            value: String::new(),
            footprint: String::new(),
            side: "top".into(),
            x: 0.0,
            y: 0.0,
            deg: 0.0,
            height: 6.0,
            pins: Vec::new(),
        }
    }
}

/// A child PCB/schematic module placed on a multi-board schematic.
#[derive(Clone, Debug, PartialEq)]
pub struct MbModule {
    pub id: String,
    pub title: String,
    pub project: String,
    pub schematic: String,
    pub pcb: String,
    pub source_hash: String,
    /// Schematic canvas position in mm.
    pub at: [f64; 2],
    /// Schematic block size in mm.
    pub size: [f64; 2],
    /// Physical board width, height, and thickness in mm.
    pub board: [f64; 3],
    pub entries: Vec<MbEntry>,
}

impl Default for MbModule {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            project: String::new(),
            schematic: String::new(),
            pcb: String::new(),
            source_hash: String::new(),
            at: [20.0, 20.0],
            size: [70.0, 50.0],
            board: [80.0, 50.0, 1.6],
            entries: Vec::new(),
        }
    }
}

impl MbModule {
    pub fn entry_index(&self, reference: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.reference == reference)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MbMapping {
    pub from_pin: String,
    pub to_pin: String,
    pub from_net: String,
    pub to_net: String,
    pub system_net: String,
    pub swapped: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MbConnection {
    pub id: String,
    pub label: String,
    /// direct, wire, cable, or harness
    pub kind: String,
    pub from_module: String,
    pub from_entry: String,
    pub to_module: String,
    pub to_entry: String,
    pub cable_length: f64,
    pub wire_gauge: String,
    pub pins: Vec<MbMapping>,
}

impl Default for MbConnection {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            kind: "direct".into(),
            from_module: String::new(),
            from_entry: String::new(),
            to_module: String::new(),
            to_entry: String::new(),
            cable_length: 0.0,
            wire_gauge: String::new(),
            pins: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MbSchematic {
    pub version: i64,
    pub generator: String,
    pub title: String,
    pub assembly: String,
    /// Directory that module/assembly relative paths resolve against (not serialized).
    pub base: PathBuf,
    pub modules: Vec<MbModule>,
    pub connections: Vec<MbConnection>,
}

impl Default for MbSchematic {
    fn default() -> Self {
        Self {
            version: MB_VERSION,
            generator: MB_GENERATOR.into(),
            title: String::new(),
            assembly: String::new(),
            base: PathBuf::new(),
            modules: Vec::new(),
            connections: Vec::new(),
        }
    }
}

impl MbSchematic {
    pub fn module_index(&self, id: &str) -> Option<usize> {
        self.modules.iter().position(|m| m.id == id)
    }

    pub fn connection_index(&self, id: &str) -> Option<usize> {
        self.connections.iter().position(|c| c.id == id)
    }

    pub fn to_sexpr_text(&self) -> String {
        let mut out = format!(
            "(kicad_mbsch\n  (version {})\n  (generator {})\n",
            self.version,
            quoted(&self.generator)
        );
        push_line(&mut out, "  ", "title", &self.title);
        push_line(&mut out, "  ", "assembly", &self.assembly);
        for m in &self.modules {
            out.push_str(&format!("\n  (module {}\n", quoted(&m.id)));
            push_line(&mut out, "    ", "title", &m.title);
            push_line(&mut out, "    ", "project", &m.project);
            push_line(&mut out, "    ", "schematic", &m.schematic);
            push_line(&mut out, "    ", "pcb", &m.pcb);
            push_line(&mut out, "    ", "source_hash", &m.source_hash);
            out.push_str(&format!("    (at {} {})\n", fmt_mm(m.at[0]), fmt_mm(m.at[1])));
            out.push_str(&format!("    (size {} {})\n", fmt_mm(m.size[0]), fmt_mm(m.size[1])));
            out.push_str(&format!(
                "    (board_size {} {} {})\n",
                fmt_mm(m.board[0]),
                fmt_mm(m.board[1]),
                fmt_mm(m.board[2])
            ));
            for e in &m.entries {
                out.push_str(&format!("    (entry {}\n", quoted(&e.reference)));
                push_line(&mut out, "      ", "value", &e.value);
                push_line(&mut out, "      ", "footprint", &e.footprint);
                out.push_str(&format!("      (side {})\n", quoted(&e.side)));
                out.push_str(&format!(
                    "      (pcb_at {} {} {} {})\n",
                    fmt_mm(e.x),
                    fmt_mm(e.y),
                    fmt_mm(e.deg),
                    fmt_mm(e.height)
                ));
                for p in &e.pins {
                    out.push_str(&format!(
                        "      (pin {} {} {} {} {} {})\n",
                        quoted(&p.number),
                        quoted(&p.name),
                        quoted(&p.net),
                        p.kind,
                        fmt_mm(p.x),
                        fmt_mm(p.y)
                    ));
                }
                out.push_str("    )\n");
            }
            out.push_str("  )\n");
        }
        for c in &self.connections {
            out.push_str(&format!("\n  (connection {}\n", quoted(&c.id)));
            push_line(&mut out, "    ", "label", &c.label);
            out.push_str(&format!("    (type {})\n", c.kind));
            out.push_str(&format!(
                "    (from {} {})\n",
                quoted(&c.from_module),
                quoted(&c.from_entry)
            ));
            out.push_str(&format!(
                "    (to {} {})\n",
                quoted(&c.to_module),
                quoted(&c.to_entry)
            ));
            if c.cable_length > 0.0 {
                out.push_str(&format!("    (cable_length {})\n", fmt_mm(c.cable_length)));
            }
            push_line(&mut out, "    ", "wire_gauge", &c.wire_gauge);
            for p in &c.pins {
                out.push_str(&format!(
                    "    (pin_map {} {} (from_net {}) (to_net {}) (system_net {}) (swapped {}))\n",
                    quoted(&p.from_pin),
                    quoted(&p.to_pin),
                    quoted(&p.from_net),
                    quoted(&p.to_net),
                    quoted(&p.system_net),
                    if p.swapped { "yes" } else { "no" }
                ));
            }
            out.push_str("  )\n");
        }
        out.push_str(")\n");
        out
    }
}

/// A placed PCB instance in 3D space (translation in mm, XYZ Euler rotation in degrees).
#[derive(Clone, Debug, PartialEq)]
pub struct MbInstance {
    pub id: String,
    pub module: String,
    pub pcb: String,
    pub fixed: bool,
    pub at: [f64; 3],
    pub deg: [f64; 3],
}

impl Default for MbInstance {
    fn default() -> Self {
        Self {
            id: String::new(),
            module: String::new(),
            pcb: String::new(),
            fixed: false,
            at: [0.0, 0.0, 0.0],
            deg: [0.0, 0.0, 0.0],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MbMate {
    pub id: String,
    pub from_instance: String,
    pub from_connector: String,
    pub to_instance: String,
    pub to_connector: String,
    pub standoff: f64,
    pub offset: [f64; 2],
    pub flip: bool,
    pub deg: f64,
}

impl Default for MbMate {
    fn default() -> Self {
        Self {
            id: String::new(),
            from_instance: String::new(),
            from_connector: String::new(),
            to_instance: String::new(),
            to_connector: String::new(),
            standoff: 8.0,
            offset: [0.0, 0.0],
            flip: true,
            deg: 0.0,
        }
    }
}

/// A number of an assembly that a person can set, by the id of its board or mate and its axis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MbValue {
    At(String, usize),
    Deg(String, usize),
    Standoff(String),
    Offset(String, usize),
    Turn(String),
}
impl MbValue {
    pub fn is_angle(&self) -> bool {
        matches!(self, Self::Deg(..) | Self::Turn(_))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MbAssembly {
    pub version: i64,
    pub generator: String,
    pub name: String,
    pub schematic: String,
    /// Directory that PCB/schematic relative paths resolve against (not serialized).
    pub base: PathBuf,
    pub instances: Vec<MbInstance>,
    pub mates: Vec<MbMate>,
}

impl Default for MbAssembly {
    fn default() -> Self {
        Self {
            version: MB_VERSION,
            generator: MB_GENERATOR.into(),
            name: String::new(),
            schematic: String::new(),
            base: PathBuf::new(),
            instances: Vec::new(),
            mates: Vec::new(),
        }
    }
}

impl MbAssembly {
    pub fn instance_index(&self, id: &str) -> Option<usize> {
        self.instances.iter().position(|x| x.id == id)
    }

    pub fn mate_index(&self, id: &str) -> Option<usize> {
        self.mates.iter().position(|x| x.id == id)
    }

    pub fn to_sexpr_text(&self) -> String {
        let mut out = format!(
            "(kicad_mbasm\n  (version {})\n  (generator {})\n",
            self.version,
            quoted(&self.generator)
        );
        push_line(&mut out, "  ", "name", &self.name);
        push_line(&mut out, "  ", "schematic", &self.schematic);
        for x in &self.instances {
            out.push_str(&format!("\n  (board_instance {}\n", quoted(&x.id)));
            push_line(&mut out, "    ", "module", &x.module);
            out.push_str(&format!("    (pcb {})\n", quoted(&x.pcb)));
            out.push_str(&format!("    (fixed {})\n", if x.fixed { "yes" } else { "no" }));
            out.push_str(&format!(
                "    (translation {} {} {})\n",
                fmt_mm(x.at[0]),
                fmt_mm(x.at[1]),
                fmt_mm(x.at[2])
            ));
            out.push_str(&format!(
                "    (rotation {} {} {})\n",
                fmt_mm(x.deg[0]),
                fmt_mm(x.deg[1]),
                fmt_mm(x.deg[2])
            ));
            out.push_str("  )\n");
        }
        for x in &self.mates {
            out.push_str(&format!("\n  (connector_mate {}\n", quoted(&x.id)));
            out.push_str(&format!(
                "    (from {} {})\n",
                quoted(&x.from_instance),
                quoted(&x.from_connector)
            ));
            out.push_str(&format!(
                "    (to {} {})\n",
                quoted(&x.to_instance),
                quoted(&x.to_connector)
            ));
            out.push_str(&format!("    (standoff {})\n", fmt_mm(x.standoff)));
            out.push_str(&format!(
                "    (offset {} {})\n",
                fmt_mm(x.offset[0]),
                fmt_mm(x.offset[1])
            ));
            out.push_str(&format!("    (flip {})\n", if x.flip { "yes" } else { "no" }));
            out.push_str(&format!("    (rotate {})\n", fmt_mm(x.deg)));
            out.push_str("  )\n");
        }
        out.push_str(")\n");
        out
    }
}

// ---- forgiving S-expression parser matching `mb_files.blood`

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    List,
    Bare,
    Quoted,
}

#[derive(Clone, Copy)]
struct Node {
    sort: Sort,
    from: usize,
    to: usize,
    next: usize,
}

struct Tree<'a> {
    text: &'a str,
    nodes: Vec<Node>,
}

fn is_blank(b: u8) -> bool {
    b == b' ' || (9..=13).contains(&b)
}

fn parse_tree(text: &str) -> Result<Tree<'_>, String> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut nodes: Vec<Node> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut i = 0;

    loop {
        while i < n {
            let c = bytes[i];
            if is_blank(c) {
                i += 1;
            } else if c == b'#' || c == b';' {
                while i < n && bytes[i] != b'\n' {
                    i += 1;
                }
            } else {
                break;
            }
        }
        if nodes.is_empty() && (i >= n || bytes[i] != b'(') {
            return Err("Expected '(' at start of S-expression".into());
        }
        if i >= n {
            return Err("Unterminated S-expression list".into());
        }
        let c = bytes[i];
        if c == b'(' {
            open.push(nodes.len());
            nodes.push(Node { sort: Sort::List, from: i, to: i, next: 0 });
            i += 1;
        } else if c == b')' {
            i += 1;
            let at = open.pop().ok_or("Unexpected ')' in S-expression")?;
            nodes[at].to = i;
            nodes[at].next = nodes.len();
            if open.is_empty() {
                break;
            }
        } else if c == b'"' {
            i += 1;
            let from = i;
            while i < n && bytes[i] != b'"' {
                i += if bytes[i] == b'\\' && i + 1 < n { 2 } else { 1 };
            }
            if i >= n {
                return Err("Unterminated quoted string in S-expression".into());
            }
            let next = nodes.len() + 1;
            nodes.push(Node { sort: Sort::Quoted, from, to: i, next });
            i += 1;
        } else {
            let from = i;
            while i < n && !is_blank(bytes[i]) && bytes[i] != b'(' && bytes[i] != b')' {
                i += 1;
            }
            let next = nodes.len() + 1;
            nodes.push(Node { sort: Sort::Bare, from, to: i, next });
        }
    }
    Ok(Tree { text, nodes })
}

impl<'a> Tree<'a> {
    fn word(&self, i: usize) -> String {
        let n = self.nodes[i];
        let raw = &self.text[n.from..n.to];
        if n.sort != Sort::Quoted || !raw.contains('\\') {
            return raw.to_owned();
        }
        let mut out = String::with_capacity(raw.len());
        let mut chars = raw.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    fn lists(&self, i: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut k = i + 1;
        while k < self.nodes[i].next {
            if self.nodes[k].sort == Sort::List {
                out.push(k);
            }
            k = self.nodes[k].next;
        }
        out
    }

    fn is_tag(&self, i: usize, name: &str) -> bool {
        let n = self.nodes[i];
        if n.sort != Sort::List || n.next <= i + 1 {
            return false;
        }
        let first = self.nodes[i + 1];
        first.sort != Sort::List && &self.text[first.from..first.to] == name
    }

    fn find(&self, i: usize, name: &str) -> Option<usize> {
        let mut k = i + 1;
        while k < self.nodes[i].next {
            if self.is_tag(k, name) {
                return Some(k);
            }
            k = self.nodes[k].next;
        }
        None
    }

    fn arg(&self, i: usize, at: usize) -> Option<String> {
        let mut k = i + 1;
        let mut n = 0;
        while k < self.nodes[i].next {
            if n == at {
                return (self.nodes[k].sort != Sort::List).then(|| self.word(k));
            }
            k = self.nodes[k].next;
            n += 1;
        }
        None
    }

    fn str_at(&self, i: usize, at: usize) -> String {
        self.arg(i, at).unwrap_or_default()
    }

    fn num_at(&self, i: usize, at: usize, default: f64) -> f64 {
        self.arg(i, at).and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(default)
    }

    fn text_of(&self, i: usize, name: &str) -> String {
        self.find(i, name).map(|k| self.str_at(k, 1)).unwrap_or_default()
    }

    fn flag(&self, i: usize, name: &str, default: bool) -> bool {
        let Some(k) = self.find(i, name) else { return default };
        match self.str_at(k, 1).as_str() {
            "yes" | "true" | "1" => true,
            "no" | "false" | "0" => false,
            _ => default,
        }
    }
}

pub fn normalize_pin_kind(s: &str) -> &'static str {
    match s.to_ascii_uppercase().as_str() {
        "POWER_IN" | "PWR_IN" => "power_in",
        "POWER_OUT" | "PWR_OUT" => "power_out",
        "GROUND" | "GND" => "ground",
        "INPUT" | "SIGNAL_IN" => "input",
        "OUTPUT" | "SIGNAL_OUT" => "output",
        "BIDIRECTIONAL" | "BIDI" => "bidirectional",
        "UNCONNECTED" | "NC" => "unconnected",
        _ => "passive",
    }
}

pub fn normalize_link_kind(s: &str) -> &'static str {
    match s.to_ascii_uppercase().as_str() {
        "WIRE" => "wire",
        "CABLE" => "cable",
        "HARNESS" => "harness",
        _ => "direct",
    }
}

pub fn read_schematic(text: &str) -> Result<MbSchematic, String> {
    let t = parse_tree(text)?;
    if t.str_at(0, 0) != "kicad_mbsch" {
        return Err("Not a valid kicad_mbsch S-expression".into());
    }
    let mut s = MbSchematic {
        title: t.text_of(0, "title"),
        assembly: t.text_of(0, "assembly"),
        ..MbSchematic::default()
    };
    if let Some(k) = t.find(0, "version") {
        if let Ok(v) = t.str_at(k, 1).trim().parse::<i64>() {
            s.version = v;
        }
    }
    if let Some(k) = t.find(0, "generator") {
        if let Some(g) = t.arg(k, 1) {
            s.generator = g;
        }
    }
    for c in t.lists(0) {
        match t.str_at(c, 0).as_str() {
            "module" => s.modules.push(read_module(&t, c)),
            "connection" => s.connections.push(read_connection(&t, c)),
            _ => {}
        }
    }
    Ok(s)
}

fn read_module(t: &Tree<'_>, c: usize) -> MbModule {
    let mut m = MbModule {
        id: t.str_at(c, 1),
        title: t.text_of(c, "title"),
        project: t.text_of(c, "project"),
        schematic: t.text_of(c, "schematic"),
        pcb: t.text_of(c, "pcb"),
        source_hash: t.text_of(c, "source_hash"),
        ..MbModule::default()
    };
    if let Some(k) = t.find(c, "at") {
        m.at = [t.num_at(k, 1, 20.0), t.num_at(k, 2, 20.0)];
    }
    if let Some(k) = t.find(c, "size") {
        m.size = [t.num_at(k, 1, 70.0), t.num_at(k, 2, 50.0)];
    }
    if let Some(k) = t.find(c, "board_size") {
        m.board = [t.num_at(k, 1, 80.0), t.num_at(k, 2, 50.0), t.num_at(k, 3, 1.6)];
    }
    for x in t.lists(c) {
        if t.str_at(x, 0) != "entry" {
            continue;
        }
        let mut e = MbEntry {
            reference: t.str_at(x, 1),
            value: t.text_of(x, "value"),
            footprint: t.text_of(x, "footprint"),
            ..MbEntry::default()
        };
        if let Some(k) = t.find(x, "side") {
            if let Some(side) = t.arg(k, 1) {
                e.side = side;
            }
        }
        if let Some(k) = t.find(x, "pcb_at") {
            e.x = t.num_at(k, 1, 0.0);
            e.y = t.num_at(k, 2, 0.0);
            e.deg = t.num_at(k, 3, 0.0);
            e.height = t.num_at(k, 4, 6.0);
        }
        for p in t.lists(x) {
            if t.str_at(p, 0) != "pin" {
                continue;
            }
            e.pins.push(MbPin {
                number: t.str_at(p, 1),
                name: t.str_at(p, 2),
                net: t.str_at(p, 3),
                kind: normalize_pin_kind(&t.str_at(p, 4)).into(),
                x: t.num_at(p, 5, 0.0),
                y: t.num_at(p, 6, 0.0),
            });
        }
        m.entries.push(e);
    }
    m
}

fn read_connection(t: &Tree<'_>, c: usize) -> MbConnection {
    let mut x = MbConnection {
        id: t.str_at(c, 1),
        label: t.text_of(c, "label"),
        kind: normalize_link_kind(&t.text_of(c, "type")).into(),
        wire_gauge: t.text_of(c, "wire_gauge"),
        ..MbConnection::default()
    };
    if let Some(k) = t.find(c, "from") {
        x.from_module = t.str_at(k, 1);
        x.from_entry = t.str_at(k, 2);
    }
    if let Some(k) = t.find(c, "to") {
        x.to_module = t.str_at(k, 1);
        x.to_entry = t.str_at(k, 2);
    }
    if let Some(k) = t.find(c, "cable_length") {
        x.cable_length = t.num_at(k, 1, 0.0);
    }
    for p in t.lists(c) {
        if t.str_at(p, 0) != "pin_map" {
            continue;
        }
        x.pins.push(MbMapping {
            from_pin: t.str_at(p, 1),
            to_pin: t.str_at(p, 2),
            from_net: t.text_of(p, "from_net"),
            to_net: t.text_of(p, "to_net"),
            system_net: t.text_of(p, "system_net"),
            swapped: t.flag(p, "swapped", false),
        });
    }
    x
}

pub fn read_assembly(text: &str) -> Result<MbAssembly, String> {
    let t = parse_tree(text)?;
    if t.str_at(0, 0) != "kicad_mbasm" {
        return Err("Not a valid kicad_mbasm S-expression".into());
    }
    let mut a = MbAssembly {
        name: t.text_of(0, "name"),
        schematic: t.text_of(0, "schematic"),
        ..MbAssembly::default()
    };
    if let Some(k) = t.find(0, "version") {
        if let Ok(v) = t.str_at(k, 1).trim().parse::<i64>() {
            a.version = v;
        }
    }
    if let Some(k) = t.find(0, "generator") {
        if let Some(g) = t.arg(k, 1) {
            a.generator = g;
        }
    }
    for c in t.lists(0) {
        match t.str_at(c, 0).as_str() {
            "board_instance" => {
                let mut x = MbInstance {
                    id: t.str_at(c, 1),
                    module: t.text_of(c, "module"),
                    pcb: t.text_of(c, "pcb"),
                    fixed: t.flag(c, "fixed", false),
                    ..MbInstance::default()
                };
                if let Some(k) = t.find(c, "translation") {
                    x.at = [t.num_at(k, 1, 0.0), t.num_at(k, 2, 0.0), t.num_at(k, 3, 0.0)];
                }
                if let Some(k) = t.find(c, "rotation") {
                    x.deg = [t.num_at(k, 1, 0.0), t.num_at(k, 2, 0.0), t.num_at(k, 3, 0.0)];
                }
                a.instances.push(x);
            }
            "connector_mate" => {
                let mut x = MbMate {
                    id: t.str_at(c, 1),
                    flip: t.flag(c, "flip", true),
                    ..MbMate::default()
                };
                if let Some(k) = t.find(c, "from") {
                    x.from_instance = t.str_at(k, 1);
                    x.from_connector = t.str_at(k, 2);
                }
                if let Some(k) = t.find(c, "to") {
                    x.to_instance = t.str_at(k, 1);
                    x.to_connector = t.str_at(k, 2);
                }
                if let Some(k) = t.find(c, "standoff") {
                    x.standoff = t.num_at(k, 1, 8.0);
                }
                if let Some(k) = t.find(c, "offset") {
                    x.offset = [t.num_at(k, 1, 0.0), t.num_at(k, 2, 0.0)];
                }
                if let Some(k) = t.find(c, "rotate") {
                    x.deg = t.num_at(k, 1, 0.0);
                }
                a.mates.push(x);
            }
            _ => {}
        }
    }
    Ok(a)
}

fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn fmt_mm(x: f64) -> String {
    let v = if x.abs() < 1.0e-9 { 0.0 } else { x };
    let mut s = format!("{v:.4}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

fn push_line(out: &mut String, deep: &str, name: &str, value: &str) {
    if !value.is_empty() {
        out.push_str(&format!("{deep}({name} {})\n", quoted(value)));
    }
}

// ---- file I/O & path helpers

pub fn is_multiboard_schematic(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "kicad_mbsch")
}

pub fn is_multiboard_assembly(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "kicad_mbasm")
}

pub fn resolve_rel(base: &Path, rel: &str) -> PathBuf {
    let trimmed = rel.trim();
    if trimmed.is_empty() {
        return PathBuf::new();
    }
    let normalized = if cfg!(windows) {
        trimmed.to_owned()
    } else {
        trimmed.replace('\\', "/")
    };
    let p = PathBuf::from(normalized);
    if p.is_absolute() || base.as_os_str().is_empty() {
        p
    } else {
        base.join(p)
    }
}

pub fn load_schematic(path: &Path) -> Result<MbSchematic, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let mut s = read_schematic(&text)?;
    s.base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    Ok(s)
}

pub fn save_schematic(path: &Path, s: &MbSchematic) -> Result<(), String> {
    let text = s.to_sexpr_text();
    std::fs::write(path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

pub fn load_assembly(path: &Path) -> Result<MbAssembly, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let mut a = read_assembly(&text)?;
    a.base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    Ok(a)
}

pub fn save_assembly(path: &Path, a: &MbAssembly) -> Result<(), String> {
    let text = a.to_sexpr_text();
    std::fs::write(path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

// ---- 2D schematic canvas layout & hit-testing helpers

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MbHit {
    Entry { module: String, entry: String },
    Module(String),
    Connection(String),
}

/// Anchor point of a connector entry on the left/right edge of its module block.
pub fn entry_anchor(m: &MbModule, entry_ref: &str) -> Option<[f64; 2]> {
    let idx = m.entry_index(entry_ref)?;
    let n = m.entries.len().max(1);
    let left_count = n.div_ceil(2);
    let (on_left, slot, slots) = if idx < left_count {
        (true, idx, left_count)
    } else {
        (false, idx - left_count, (n - left_count).max(1))
    };
    let x = if on_left { m.at[0] } else { m.at[0] + m.size[0] };
    let header = 10.0_f64.min(m.size[1] * 0.25);
    let usable = (m.size[1] - header).max(1.0);
    let y = m.at[1] + header + usable * ((slot as f64 + 0.5) / slots as f64);
    Some([x, y])
}

/// Orthogonal Manhattan polyline connecting two module entries on the 2D multi-board schematic.
pub fn connection_polyline(s: &MbSchematic, c: &MbConnection) -> Option<Vec<[f64; 2]>> {
    let m1 = s.modules.get(s.module_index(&c.from_module)?)?;
    let m2 = s.modules.get(s.module_index(&c.to_module)?)?;
    let a = entry_anchor(m1, &c.from_entry)?;
    let b = entry_anchor(m2, &c.to_entry)?;
    let mid_x = 0.5 * (a[0] + b[0]);
    Some(vec![a, [mid_x, a[1]], [mid_x, b[1]], b])
}

fn point_to_segment_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len2 = dx * dx + dy * dy;
    let t = if len2 < 1.0e-12 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    let qx = a[0] + t * dx;
    let qy = a[1] + t * dy;
    ((p[0] - qx).powi(2) + (p[1] - qy).powi(2)).sqrt()
}

/// Hit-tests connector entries first, then module blocks, then connection wires.
pub fn hit_test_schematic(s: &MbSchematic, x: f64, y: f64, tol: f64) -> Option<MbHit> {
    let tol = tol.max(0.5);
    for m in s.modules.iter().rev() {
        for e in &m.entries {
            if let Some([ex, ey]) = entry_anchor(m, &e.reference) {
                if ((x - ex).powi(2) + (y - ey).powi(2)).sqrt() <= tol * 1.5 {
                    return Some(MbHit::Entry {
                        module: m.id.clone(),
                        entry: e.reference.clone(),
                    });
                }
            }
        }
    }
    for m in s.modules.iter().rev() {
        if x >= m.at[0] && x <= m.at[0] + m.size[0] && y >= m.at[1] && y <= m.at[1] + m.size[1] {
            return Some(MbHit::Module(m.id.clone()));
        }
    }
    for c in s.connections.iter().rev() {
        if let Some(pts) = connection_polyline(s, c) {
            if pts.windows(2).any(|w| point_to_segment_dist([x, y], w[0], w[1]) <= tol) {
                return Some(MbHit::Connection(c.id.clone()));
            }
        }
    }
    None
}

/// Bounding box `[min_x, min_y, max_x, max_y]` of all modules on the multi-board schematic.
pub fn schematic_bounds(s: &MbSchematic) -> Option<[f64; 4]> {
    let first = s.modules.first()?;
    let mut b = [
        first.at[0],
        first.at[1],
        first.at[0] + first.size[0],
        first.at[1] + first.size[1],
    ];
    for m in &s.modules[1..] {
        b[0] = b[0].min(m.at[0]);
        b[1] = b[1].min(m.at[1]);
        b[2] = b[2].max(m.at[0] + m.size[0]);
        b[3] = b[3].max(m.at[1] + m.size[1]);
    }
    Some(b)
}

// ---- 3D assembly transform helper (matches `pkg/pcbnew/src/assembly.blood` `rotate_vec`: Rz * Ry * Rx)

/// Row-major 4×4 rigid transform (mm) for placing a board instance in SexyRendr.
pub fn world_transform_rows(inst: &MbInstance) -> [[f64; 4]; 4] {
    let rx = inst.deg[0].to_radians();
    let ry = inst.deg[1].to_radians();
    let rz = inst.deg[2].to_radians();
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();

    // R = Rz(rz) * Ry(ry) * Rx(rx)
    let r00 = cz * cy;
    let r01 = cz * sy * sx - sz * cx;
    let r02 = cz * sy * cx + sz * sx;

    let r10 = sz * cy;
    let r11 = sz * sy * sx + cz * cx;
    let r12 = sz * sy * cx - cz * sx;

    let r20 = -sy;
    let r21 = cy * sx;
    let r22 = cy * cx;

    [
        [r00, r01, r02, inst.at[0]],
        [r10, r11, r12, inst.at[1]],
        [r20, r21, r22, inst.at[2]],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn rotate_vec3(v: [f64; 3], deg: [f64; 3]) -> [f64; 3] {
    let (sx, cx) = deg[0].to_radians().sin_cos();
    let y1 = v[1] * cx - v[2] * sx;
    let z1 = v[1] * sx + v[2] * cx;
    let (sy, cy) = deg[1].to_radians().sin_cos();
    let x2 = v[0] * cy + z1 * sy;
    let z2 = -v[0] * sy + z1 * cy;
    let (sz, cz) = deg[2].to_radians().sin_cos();
    [x2 * cz - y1 * sz, x2 * sz + y1 * cz, z2]
}

fn euler_from_basis(ex: [f64; 3], ey: [f64; 3], ez: [f64; 3]) -> [f64; 3] {
    let cy = (ex[0] * ex[0] + ex[1] * ex[1]).sqrt();
    let ry = (-ex[2]).atan2(cy);
    if cy >= 1e-10 {
        let rx = ey[2].atan2(ez[2]);
        let rz = ex[1].atan2(ex[0]);
        [rx.to_degrees(), ry.to_degrees(), rz.to_degrees()]
    } else {
        let rx = (-ez[1]).atan2(ey[1]);
        [rx.to_degrees(), ry.to_degrees(), 0.0]
    }
}

fn compose_rot(parent: [f64; 3], child: [f64; 3]) -> [f64; 3] {
    let ex = rotate_vec3(rotate_vec3([1.0, 0.0, 0.0], child), parent);
    let ey = rotate_vec3(rotate_vec3([0.0, 1.0, 0.0], child), parent);
    let ez = rotate_vec3(rotate_vec3([0.0, 0.0, 1.0], child), parent);
    euler_from_basis(ex, ey, ez)
}

#[derive(Clone, Debug)]
struct PcbConnector {
    side_bottom: bool,
    x: f64,
    y: f64,
    deg: f64,
}

#[derive(Clone, Debug)]
struct PcbConnectors {
    thickness: f64,
    parts: BTreeMap<String, PcbConnector>,
}

fn is_pcb_connector(reference: &str, value: &str, footprint: &str, marked: bool) -> bool {
    if marked {
        return true;
    }
    let r = reference.to_ascii_uppercase();
    let rb = r.as_bytes();
    if rb.len() >= 2
        && matches!(rb[0], b'J' | b'P' | b'X')
        && rb[1].is_ascii_digit()
    {
        return true;
    }
    if r.starts_with("CN") || r.starts_with("CON") {
        return true;
    }
    let f = footprint.to_ascii_uppercase();
    let v = value.to_ascii_uppercase();
    ["CONNECTOR", "PINHEADER", "PINSOCKET", "HEADER", "MEZZ", "CONN_"]
        .iter()
        .any(|w| f.contains(w) || v.contains(w))
}

fn read_pcb_connectors(pcb_path: &Path) -> Result<PcbConnectors, String> {
    let text = std::fs::read_to_string(pcb_path)
        .map_err(|e| format!("Cannot read {}: {e}", pcb_path.display()))?;
    let root = super::sexpr::parse(&text)
        .map_err(|e| format!("Cannot parse {}: {e}", pcb_path.display()))?;
    let thickness = root
        .get("general")
        .and_then(|g| g.get("thickness"))
        .and_then(|t| t.num(0))
        .unwrap_or(1.6);
    let mut parts = BTreeMap::new();
    for fp in root.all("footprint").chain(root.all("module")) {
        let footprint_id = fp.arg(0);
        let mut reference = String::new();
        let mut value = String::new();
        let mut marked = false;
        for p in fp.all("property") {
            match p.arg(0).as_str() {
                "Reference" => reference = p.arg(1),
                "Value" => value = p.arg(1),
                "MB_CONNECTOR" if matches!(p.arg(1).as_str(), "1" | "yes" | "true") => {
                    marked = true;
                }
                _ => {}
            }
        }
        for ft in fp.all("fp_text") {
            match ft.arg(0).as_str() {
                "reference" if reference.is_empty() => reference = ft.arg(1),
                "value" if value.is_empty() => value = ft.arg(1),
                _ => {}
            }
        }
        if reference.is_empty() || !is_pcb_connector(&reference, &value, &footprint_id, marked) {
            continue;
        }
        let side_bottom = fp
            .get("layer")
            .is_some_and(|l| l.arg(0).starts_with("B."));
        let (x, y, deg) = fp
            .get("at")
            .map(|a| {
                (
                    a.num(0).unwrap_or(0.0),
                    a.num(1).unwrap_or(0.0),
                    a.num(2).unwrap_or(0.0),
                )
            })
            .unwrap_or((0.0, 0.0, 0.0));
        parts.insert(reference, PcbConnector { side_bottom, x, y, deg });
    }
    Ok(PcbConnectors { thickness, parts })
}

/// The connectors of each board of the assembly, by their references. It reads the boards.
pub fn mate_connectors(a: &MbAssembly) -> Result<Vec<(String, Vec<String>)>, String> {
    let of = |i: &MbInstance| Ok((i.id.clone(), read_pcb_connectors(&resolve_rel(&a.base, &i.pcb))?.parts.into_keys().collect()));
    a.instances.iter().filter(|i| !i.pcb.is_empty()).map(of).collect()
}

/// A new mate between two connectors, each a board and a reference. The first board stays and the second goes
/// to it; the other way round where only that works. Connectors on the same side of their boards meet face to
/// face. It reads the boards.
pub fn new_mate(a: &MbAssembly, one: &(String, String), two: &(String, String)) -> Result<MbMate, String> {
    let bottom = |(id, part): &(String, String)| {
        let i = a.instance_index(id).ok_or_else(|| format!("{id} is not in the assembly"))?;
        let board = read_pcb_connectors(&resolve_rel(&a.base, &a.instances[i].pcb))?;
        board.parts.get(part).map(|c| c.side_bottom).ok_or_else(|| format!("{id} has no connector {part}"))
    };
    let flip = bottom(one)? == bottom(two)?;
    let ways = [(one, two), (two, one)].map(|(from, to)| {
        if from.0 == to.0 {
            return Err("Choose connectors of two boards".into());
        }
        if let Some(m) = a.mates.iter().find(|m| m.to_instance == to.0) {
            return Err(format!("{} already goes where its mate {} puts it", to.0, m.id));
        }
        if a.instances.iter().any(|i| i.id == to.0 && i.fixed) {
            return Err(format!("{} is fixed", to.0));
        }
        let name = format!("MATE_{}_{}", from.1, to.1);
        let id = (1..).map(|n| if n == 1 { name.clone() } else { format!("{name}_{n}") }).find(|id| a.mate_index(id).is_none());
        let mate = MbMate {
            id: id.unwrap_or_default(),
            from_instance: from.0.clone(),
            from_connector: from.1.clone(),
            to_instance: to.0.clone(),
            to_connector: to.1.clone(),
            flip,
            ..MbMate::default()
        };
        let mut with = a.clone();
        with.mates.push(mate.clone());
        // What was wrong before is not this mate's fault.
        match resolve_assembly_poses(&with) {
            Err(e) if resolve_assembly_poses(a).is_ok() => Err(e),
            _ => Ok(mate),
        }
    });
    match ways {
        [Err(_), Ok(mate)] | [Ok(mate), _] => Ok(mate),
        [Err(why), Err(other)] if why == other => Err(why),
        [Err(why), Err(other)] => Err(format!("{why}, and {other}")),
    }
}

/// Resolves connector-mated board poses from fixed anchor instances outward, matching
/// `pkg/pcbnew/src/mb_mates.blood:20–62`. Returns the resolved assembly or an error listing
/// any unresolved mates (missing PCB/connector, cycle, or disconnected anchor).
pub fn resolve_assembly_poses(a: &MbAssembly) -> Result<MbAssembly, String> {
    let mut out = a.clone();
    let mut boards: BTreeMap<String, PcbConnectors> = BTreeMap::new();
    for inst in &out.instances {
        if inst.pcb.is_empty() {
            continue;
        }
        let path = resolve_rel(&out.base, &inst.pcb);
        if path.is_file() {
            boards.insert(inst.id.clone(), read_pcb_connectors(&path)?);
        }
    }
    let mut known: BTreeSet<String> = out
        .instances
        .iter()
        .filter(|x| x.fixed)
        .map(|x| x.id.clone())
        .collect();
    if known.is_empty() {
        if let Some(first) = out.instances.first() {
            known.insert(first.id.clone());
        }
    }
    let mut done = vec![false; out.mates.len()];
    let mut errors = Vec::new();
    let mut progress = true;
    while progress {
        progress = false;
        for i in 0..out.mates.len() {
            if done[i] {
                continue;
            }
            let m = out.mates[i].clone();
            let (Some(from_idx), Some(to_idx)) = (
                out.instance_index(&m.from_instance),
                out.instance_index(&m.to_instance),
            ) else {
                errors.push(format!("Mate '{}' references unknown board instance.", m.id));
                done[i] = true;
                continue;
            };
            if !known.contains(&m.from_instance) {
                continue;
            }
            done[i] = true;
            let Some(fb) = boards.get(&m.from_instance) else {
                errors.push(format!(
                    "Mate '{}' could not load board PCB for '{}'.",
                    m.id, m.from_instance
                ));
                continue;
            };
            let Some(tb) = boards.get(&m.to_instance) else {
                errors.push(format!(
                    "Mate '{}' could not load board PCB for '{}'.",
                    m.id, m.to_instance
                ));
                continue;
            };
            let (Some(f), Some(t)) = (fb.parts.get(&m.from_connector), tb.parts.get(&m.to_connector))
            else {
                errors.push(format!(
                    "Mate '{}' could not find connectors {}:{} / {}:{}.",
                    m.id, m.from_instance, m.from_connector, m.to_instance, m.to_connector
                ));
                continue;
            };
            let parent_at = out.instances[from_idx].at;
            let parent_rot = out.instances[from_idx].deg;
            let z = if f.side_bottom {
                -m.standoff
            } else {
                fb.thickness + m.standoff
            };
            let d = rotate_vec3([f.x + m.offset[0], -f.y + m.offset[1], z], parent_rot);
            let goal = [parent_at[0] + d[0], parent_at[1] + d[1], parent_at[2] + d[2]];
            let turn = [0.0, if m.flip { 180.0 } else { 0.0 }, f.deg - t.deg + m.deg];
            let rot = compose_rot(parent_rot, turn);
            let own = rotate_vec3(
                [t.x, -t.y, if t.side_bottom { 0.0 } else { tb.thickness }],
                rot,
            );
            out.instances[to_idx].deg = rot;
            out.instances[to_idx].at = [goal[0] - own[0], goal[1] - own[1], goal[2] - own[2]];
            known.insert(m.to_instance.clone());
            progress = true;
        }
    }
    for (i, finished) in done.iter().enumerate() {
        if !finished {
            errors.push(format!(
                "Mate '{}' could not be resolved (cyclic or disconnected anchor).",
                out.mates[i].id
            ));
        }
    }
    if !errors.is_empty() {
        return Err(errors.join(" "));
    }
    Ok(out)
}

// ---- interactive editor state (`.kicad_mbsch`)

#[derive(Clone, Debug)]
pub struct MbSchematicEditor {
    pub path: PathBuf,
    pub schematic: MbSchematic,
    pub dirty: bool,
    pub selected_module: Option<String>,
    pub selected_connection: Option<String>,
    pub erc_report: Option<MbErcReport>,
    pub eco_preview: Option<MbEcoReport>,
    disk_bytes: Option<Vec<u8>>,
    undo: Vec<MbSchematic>,
    redo: Vec<MbSchematic>,
}

impl MbSchematicEditor {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let raw = std::fs::read(&path)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let text = String::from_utf8(raw.clone())
            .map_err(|e| format!("{} is not valid UTF-8: {e}", path.display()))?;
        let mut schematic = read_schematic(&text)?;
        schematic.base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        Ok(Self {
            path,
            schematic,
            dirty: false,
            selected_module: None,
            selected_connection: None,
            erc_report: None,
            eco_preview: None,
            disk_bytes: Some(raw),
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    pub fn new_empty(path: PathBuf, title: impl Into<String>) -> Self {
        let base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        Self {
            path,
            schematic: MbSchematic {
                title: title.into(),
                base,
                ..MbSchematic::default()
            },
            dirty: true,
            selected_module: None,
            selected_connection: None,
            erc_report: None,
            eco_preview: None,
            disk_bytes: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.schematic.clone());
        self.redo.clear();
        self.dirty = true;
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else { return false };
        let cur = std::mem::replace(&mut self.schematic, prev);
        self.redo.push(cur);
        self.dirty = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        let cur = std::mem::replace(&mut self.schematic, next);
        self.undo.push(cur);
        self.dirty = true;
        true
    }

    pub fn save(&mut self) -> Result<(), String> {
        let next = self.schematic.to_sexpr_text().into_bytes();
        if let Some(original) = &self.disk_bytes {
            crate::engine::replace_unchanged(&self.path, original, &next)
                .map_err(|e| format!("Cannot save {}: {e}", self.path.display()))?;
        } else {
            crate::engine::persist(&self.path, &next)
                .map_err(|e| format!("Cannot save {}: {e}", self.path.display()))?;
        }
        self.disk_bytes = Some(next);
        self.dirty = false;
        Ok(())
    }

    pub fn reload(&mut self) -> Result<(), String> {
        let raw = std::fs::read(&self.path)
            .map_err(|e| format!("Cannot read {}: {e}", self.path.display()))?;
        let text = String::from_utf8(raw.clone())
            .map_err(|e| format!("{} is not valid UTF-8: {e}", self.path.display()))?;
        let mut schematic = read_schematic(&text)?;
        schematic.base = self.path.parent().unwrap_or(Path::new(".")).to_path_buf();
        self.schematic = schematic;
        self.disk_bytes = Some(raw);
        self.dirty = false;
        self.undo.clear();
        self.redo.clear();
        Ok(())
    }

    pub fn add_module(&mut self, module: MbModule) -> Result<(), String> {
        if module.id.trim().is_empty() {
            return Err("Module id cannot be empty".into());
        }
        if self.schematic.module_index(&module.id).is_some() {
            return Err(format!("Module '{}' already exists", module.id));
        }
        self.checkpoint();
        self.selected_module = Some(module.id.clone());
        self.schematic.modules.push(module);
        Ok(())
    }

    pub fn remove_module(&mut self, id: &str) -> bool {
        let Some(idx) = self.schematic.module_index(id) else { return false };
        self.checkpoint();
        self.schematic.modules.remove(idx);
        self.schematic
            .connections
            .retain(|c| c.from_module != id && c.to_module != id);
        if self.selected_module.as_deref() == Some(id) {
            self.selected_module = None;
        }
        true
    }

    pub fn move_module(&mut self, id: &str, x: f64, y: f64) -> bool {
        let Some(idx) = self.schematic.module_index(id) else { return false };
        self.checkpoint();
        self.schematic.modules[idx].at = [x, y];
        true
    }

    pub fn resize_module(&mut self, id: &str, w: f64, h: f64) -> bool {
        let Some(idx) = self.schematic.module_index(id) else { return false };
        self.checkpoint();
        self.schematic.modules[idx].size = [w.max(20.0), h.max(15.0)];
        true
    }

    /// Adds a board-to-board connection and auto-maps matching pin numbers when both entries define pins.
    pub fn add_connection(
        &mut self,
        from_module: &str,
        from_entry: &str,
        to_module: &str,
        to_entry: &str,
        kind: &str,
        label: &str,
    ) -> Result<String, String> {
        let m1_idx = self
            .schematic
            .module_index(from_module)
            .ok_or_else(|| format!("Unknown source module '{from_module}'"))?;
        let m2_idx = self
            .schematic
            .module_index(to_module)
            .ok_or_else(|| format!("Unknown target module '{to_module}'"))?;
        let e1_idx = self.schematic.modules[m1_idx]
            .entry_index(from_entry)
            .ok_or_else(|| format!("Unknown connector '{from_entry}' on module '{from_module}'"))?;
        let e2_idx = self.schematic.modules[m2_idx]
            .entry_index(to_entry)
            .ok_or_else(|| format!("Unknown connector '{to_entry}' on module '{to_module}'"))?;

        let existing: BTreeSet<&str> = self.schematic.connections.iter().map(|c| c.id.as_str()).collect();
        let mut n = self.schematic.connections.len() + 1;
        let id = loop {
            let candidate = format!("conn_{n}");
            if !existing.contains(candidate.as_str()) {
                break candidate;
            }
            n += 1;
        };

        let e1 = &self.schematic.modules[m1_idx].entries[e1_idx];
        let e2 = &self.schematic.modules[m2_idx].entries[e2_idx];
        let mut pins = Vec::new();
        for p1 in &e1.pins {
            if let Some(p2) = e2.pins.iter().find(|p| p.number == p1.number) {
                let sys = if !p1.net.is_empty() {
                    p1.net.clone()
                } else {
                    p2.net.clone()
                };
                pins.push(MbMapping {
                    from_pin: p1.number.clone(),
                    to_pin: p2.number.clone(),
                    from_net: p1.net.clone(),
                    to_net: p2.net.clone(),
                    system_net: sys,
                    swapped: false,
                });
            }
        }

        self.checkpoint();
        self.schematic.connections.push(MbConnection {
            id: id.clone(),
            label: label.into(),
            kind: normalize_link_kind(kind).into(),
            from_module: from_module.into(),
            from_entry: from_entry.into(),
            to_module: to_module.into(),
            to_entry: to_entry.into(),
            cable_length: 0.0,
            wire_gauge: String::new(),
            pins,
        });
        self.selected_connection = Some(id.clone());
        Ok(id)
    }

    pub fn remove_connection(&mut self, id: &str) -> bool {
        let Some(idx) = self.schematic.connection_index(id) else { return false };
        self.checkpoint();
        self.schematic.connections.remove(idx);
        if self.selected_connection.as_deref() == Some(id) {
            self.selected_connection = None;
        }
        true
    }

    pub fn toggle_pin_swap(&mut self, conn_id: &str, pin_idx: usize) -> bool {
        let Some(cidx) = self.schematic.connection_index(conn_id) else { return false };
        if pin_idx >= self.schematic.connections[cidx].pins.len() {
            return false;
        }
        self.checkpoint();
        let m = &mut self.schematic.connections[cidx].pins[pin_idx];
        m.swapped = !m.swapped;
        true
    }

    pub fn module_schematic_path(&self, module_id: &str) -> Option<PathBuf> {
        let m = self.schematic.modules.get(self.schematic.module_index(module_id)?)?;
        (!m.schematic.is_empty()).then(|| resolve_rel(&self.schematic.base, &m.schematic))
    }

    pub fn module_pcb_path(&self, module_id: &str) -> Option<PathBuf> {
        let m = self.schematic.modules.get(self.schematic.module_index(module_id)?)?;
        (!m.pcb.is_empty()).then(|| resolve_rel(&self.schematic.base, &m.pcb))
    }

    pub fn module_project_path(&self, module_id: &str) -> Option<PathBuf> {
        let m = self.schematic.modules.get(self.schematic.module_index(module_id)?)?;
        (!m.project.is_empty()).then(|| resolve_rel(&self.schematic.base, &m.project))
    }

    pub fn assembly_path(&self) -> Option<PathBuf> {
        (!self.schematic.assembly.is_empty())
            .then(|| resolve_rel(&self.schematic.base, &self.schematic.assembly))
    }
}

// ---- interactive editor state (`.kicad_mbasm`)

#[derive(Clone, Debug)]
pub struct MbAssemblyEditor {
    pub path: PathBuf,
    pub assembly: MbAssembly,
    pub dirty: bool,
    pub selected_instance: Option<String>,
    pub selected_mate: Option<String>,
    pub collisions: Option<MbCollisionReport>,
    disk_bytes: Option<Vec<u8>>,
    /// The assembly as the file has it.
    saved: MbAssembly,
    undo: Vec<MbAssembly>,
    redo: Vec<MbAssembly>,
}

impl MbAssemblyEditor {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let raw = std::fs::read(&path)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let text = String::from_utf8(raw.clone())
            .map_err(|e| format!("{} is not valid UTF-8: {e}", path.display()))?;
        let mut assembly = read_assembly(&text)?;
        assembly.base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        Ok(Self {
            path,
            saved: assembly.clone(),
            assembly,
            dirty: false,
            selected_instance: None,
            selected_mate: None,
            collisions: None,
            disk_bytes: Some(raw),
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.assembly.clone());
        self.redo.clear();
        self.dirty = true;
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else { return false };
        let cur = std::mem::replace(&mut self.assembly, prev);
        self.redo.push(cur);
        self.dirty = self.assembly != self.saved;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        let cur = std::mem::replace(&mut self.assembly, next);
        self.undo.push(cur);
        self.dirty = self.assembly != self.saved;
        true
    }

    pub fn save(&mut self) -> Result<(), String> {
        let next = self.assembly.to_sexpr_text().into_bytes();
        if let Some(original) = &self.disk_bytes {
            crate::engine::replace_unchanged(&self.path, original, &next)
                .map_err(|e| format!("Cannot save {}: {e}", self.path.display()))?;
        } else {
            crate::engine::persist(&self.path, &next)
                .map_err(|e| format!("Cannot save {}: {e}", self.path.display()))?;
        }
        self.disk_bytes = Some(next);
        self.saved = self.assembly.clone();
        self.dirty = false;
        Ok(())
    }

    /// Whether somebody else has written the file since it was read or saved here.
    pub fn changed_on_disk(&self) -> bool {
        std::fs::read(&self.path).is_ok_and(|now| Some(&now) != self.disk_bytes.as_ref())
    }

    /// Takes the file as it is on disk. What was here before is one step to undo.
    pub fn reload(&mut self) -> Result<(), String> {
        let raw = std::fs::read(&self.path)
            .map_err(|e| format!("Cannot read {}: {e}", self.path.display()))?;
        let text = String::from_utf8(raw.clone())
            .map_err(|e| format!("{} is not valid UTF-8: {e}", self.path.display()))?;
        let mut assembly = read_assembly(&text)?;
        assembly.base = self.path.parent().unwrap_or(Path::new(".")).to_path_buf();
        if assembly != self.assembly {
            self.checkpoint();
        }
        self.saved = assembly.clone();
        self.assembly = assembly;
        self.disk_bytes = Some(raw);
        self.dirty = false;
        Ok(())
    }

    pub fn add_instance(&mut self, inst: MbInstance) -> Result<(), String> {
        if inst.id.trim().is_empty() {
            return Err("Board instance id cannot be empty".into());
        }
        if self.assembly.instance_index(&inst.id).is_some() {
            return Err(format!("Board instance '{}' already exists", inst.id));
        }
        self.checkpoint();
        self.selected_instance = Some(inst.id.clone());
        self.assembly.instances.push(inst);
        Ok(())
    }

    pub fn remove_instance(&mut self, id: &str) -> bool {
        let Some(idx) = self.assembly.instance_index(id) else { return false };
        self.checkpoint();
        self.assembly.instances.remove(idx);
        self.assembly
            .mates
            .retain(|m| m.from_instance != id && m.to_instance != id);
        if self.selected_instance.as_deref() == Some(id) {
            self.selected_instance = None;
        }
        true
    }

    pub fn move_instance(&mut self, id: &str, at: [f64; 3]) -> Result<(), String> {
        let idx = self
            .assembly
            .instance_index(id)
            .ok_or_else(|| format!("Unknown board instance '{id}'"))?;
        if self.assembly.instances[idx].fixed {
            return Err(format!("Board instance '{id}' is fixed"));
        }
        self.checkpoint();
        self.assembly.instances[idx].at = at;
        Ok(())
    }

    pub fn rotate_instance(&mut self, id: &str, deg: [f64; 3]) -> Result<(), String> {
        let idx = self
            .assembly
            .instance_index(id)
            .ok_or_else(|| format!("Unknown board instance '{id}'"))?;
        if self.assembly.instances[idx].fixed {
            return Err(format!("Board instance '{id}' is fixed"));
        }
        self.checkpoint();
        self.assembly.instances[idx].deg = deg;
        Ok(())
    }

    pub fn set_instance_fixed(&mut self, id: &str, fixed: bool) -> bool {
        let Some(idx) = self.assembly.instance_index(id) else { return false };
        self.checkpoint();
        self.assembly.instances[idx].fixed = fixed;
        true
    }

    pub fn add_mate(&mut self, mate: MbMate) -> Result<(), String> {
        if mate.id.trim().is_empty() {
            return Err("Connector mate id cannot be empty".into());
        }
        if self.assembly.mate_index(&mate.id).is_some() {
            return Err(format!("Connector mate '{}' already exists", mate.id));
        }
        if self.assembly.instance_index(&mate.from_instance).is_none() {
            return Err(format!("Unknown source instance '{}'", mate.from_instance));
        }
        if self.assembly.instance_index(&mate.to_instance).is_none() {
            return Err(format!("Unknown target instance '{}'", mate.to_instance));
        }
        self.checkpoint();
        self.selected_mate = Some(mate.id.clone());
        self.assembly.mates.push(mate);
        Ok(())
    }

    pub fn remove_mate(&mut self, id: &str) -> bool {
        let Some(idx) = self.assembly.mate_index(id) else { return false };
        self.checkpoint();
        self.assembly.mates.remove(idx);
        if self.selected_mate.as_deref() == Some(id) {
            self.selected_mate = None;
        }
        true
    }

    pub fn set_mate_standoff(&mut self, id: &str, standoff: f64) -> bool {
        let Some(idx) = self.assembly.mate_index(id) else { return false };
        self.checkpoint();
        self.assembly.mates[idx].standoff = standoff;
        true
    }

    pub fn set_mate_flip(&mut self, id: &str, flip: bool) -> bool {
        let Some(idx) = self.assembly.mate_index(id) else { return false };
        self.checkpoint();
        self.assembly.mates[idx].flip = flip;
        true
    }

    pub fn set_mate_offset(&mut self, id: &str, offset: [f64; 2]) -> bool {
        let Some(idx) = self.assembly.mate_index(id) else { return false };
        self.checkpoint();
        self.assembly.mates[idx].offset = offset;
        true
    }

    pub fn set_mate_rotate(&mut self, id: &str, deg: f64) -> bool {
        let Some(idx) = self.assembly.mate_index(id) else { return false };
        self.checkpoint();
        self.assembly.mates[idx].deg = deg % 360.0;
        true
    }

    /// Returns the connector mate that drives `instance_id`'s solved pose (`mate.to_instance == instance_id`), if any.
    pub fn driving_mate(&self, instance_id: &str) -> Option<&MbMate> {
        self.assembly.mates.iter().find(|m| m.to_instance == instance_id)
    }

    /// Removes all incoming mates (`mate.to_instance == instance_id`) in a single undo step,
    /// optionally freezing the solved `(translation, rotation)` pose onto the instance before
    /// detaching so it does not snap back to a stale stored pose. Returns the number of mates removed.
    pub fn detach_instance(
        &mut self,
        instance_id: &str,
        solved_pose: Option<([f64; 3], [f64; 3])>,
    ) -> usize {
        let removed = self
            .assembly
            .mates
            .iter()
            .filter(|m| m.to_instance == instance_id)
            .count();
        if removed == 0 {
            return 0;
        }
        self.checkpoint();
        if let Some((at, deg)) = solved_pose {
            if let Some(idx) = self.assembly.instance_index(instance_id) {
                self.assembly.instances[idx].at = at;
                self.assembly.instances[idx].deg = deg;
            }
        }
        let selected_removed = self.selected_mate.as_deref().is_some_and(|sel| {
            self.assembly
                .mates
                .iter()
                .any(|m| m.id == sel && m.to_instance == instance_id)
        });
        self.assembly.mates.retain(|m| m.to_instance != instance_id);
        if selected_removed {
            self.selected_mate = None;
        }
        removed
    }

    /// Resolves the current unsaved assembly poses first, validates that removing `instance_id`'s
    /// incoming mates leaves the remaining mate graph anchored, freezes `instance_id`'s solved pose,
    /// and removes all incoming mates in one undo step. Refuses without mutating if the current
    /// pose cannot be resolved or if detaching would disconnect downstream mated boards.
    pub fn detach_instance_resolved(&mut self, instance_id: &str) -> Result<usize, String> {
        let solved = resolve_assembly_poses(&self.assembly)?;
        let idx = solved
            .instance_index(instance_id)
            .ok_or_else(|| format!("Unknown board instance '{instance_id}'"))?;
        let pose = (solved.instances[idx].at, solved.instances[idx].deg);

        let mut candidate = self.assembly.clone();
        candidate.instances[idx].at = pose.0;
        candidate.instances[idx].deg = pose.1;
        candidate.mates.retain(|m| m.to_instance != instance_id);
        if let Err(why) = resolve_assembly_poses(&candidate) {
            return Err(format!(
                "Detaching '{instance_id}' would disconnect downstream mated boards ({why}); anchor '{instance_id}' as Fixed or detach downstream mates first"
            ));
        }

        Ok(self.detach_instance(instance_id, Some(pose)))
    }

    /// The first board and mate where the selected ones are gone.
    pub fn select_what_is_there(&mut self) {
        let a = &self.assembly;
        if self.selected_instance.as_deref().is_none_or(|i| a.instance_index(i).is_none()) {
            self.selected_instance = a.instances.first().map(|i| i.id.clone());
        }
        if self.selected_mate.as_deref().is_none_or(|m| a.mate_index(m).is_none()) {
            self.selected_mate = a.mates.first().map(|m| m.id.clone());
        }
    }

    pub fn value(&self, of: &MbValue) -> Option<f64> {
        let instance = |id: &str| self.assembly.instances.iter().find(|i| i.id == id);
        let mate = |id: &str| self.assembly.mates.iter().find(|m| m.id == id);
        match of {
            MbValue::At(id, axis) => instance(id)?.at.get(*axis).copied(),
            MbValue::Deg(id, axis) => instance(id)?.deg.get(*axis).copied(),
            MbValue::Standoff(id) => Some(mate(id)?.standoff),
            MbValue::Offset(id, axis) => mate(id)?.offset.get(*axis).copied(),
            MbValue::Turn(id) => Some(mate(id)?.deg),
        }
    }

    /// One step to undo, and false when the value is that already. As in KiCad, a fixed board can be given
    /// another place: the mates start from it there.
    pub fn set(&mut self, of: &MbValue, v: f64) -> Result<bool, String> {
        let now = self.value(of).ok_or("That is no longer in the assembly")?;
        if let MbValue::At(id, _) | MbValue::Deg(id, _) = of
            && let Some(mate) = self.driving_mate(id)
        {
            return Err(format!("{id} stands where its mate {} puts it. Detach it first", mate.id));
        }
        let v = if of.is_angle() { v % 360. } else { v };
        // As many decimals as the file keeps.
        let v = (v * 10_000.).round() / 10_000. + 0.;
        if !v.is_finite() || v.abs() > 10_000. {
            return Err("That is too far".into());
        }
        if v == now {
            return Ok(false);
        }
        self.checkpoint();
        let (boards, mates) = (&mut self.assembly.instances, &mut self.assembly.mates);
        let slot = match of {
            MbValue::At(id, axis) => boards.iter_mut().find(|i| i.id == *id).map(|i| &mut i.at[*axis]),
            MbValue::Deg(id, axis) => boards.iter_mut().find(|i| i.id == *id).map(|i| &mut i.deg[*axis]),
            MbValue::Standoff(id) => mates.iter_mut().find(|m| m.id == *id).map(|m| &mut m.standoff),
            MbValue::Offset(id, axis) => mates.iter_mut().find(|m| m.id == *id).map(|m| &mut m.offset[*axis]),
            MbValue::Turn(id) => mates.iter_mut().find(|m| m.id == *id).map(|m| &mut m.deg),
        };
        if let Some(slot) = slot {
            *slot = v;
        }
        Ok(true)
    }

    /// Like [`Self::set`], but a fixed board does not move by a click that may have missed.
    pub fn nudge(&mut self, of: &MbValue, by: f64) -> Result<bool, String> {
        if let MbValue::At(id, _) | MbValue::Deg(id, _) = of
            && self.assembly.instances.iter().any(|i| i.id == *id && i.fixed)
        {
            return Err(format!("{id} is fixed. Click its value to type another, or let it move first"));
        }
        let now = self.value(of).ok_or("That is no longer in the assembly")?;
        self.set(of, now + by)
    }

    pub fn resolve_pcb_path(&self, instance_id: &str) -> Option<PathBuf> {
        let inst = self.assembly.instances.get(self.assembly.instance_index(instance_id)?)?;
        (!inst.pcb.is_empty()).then(|| resolve_rel(&self.assembly.base, &inst.pcb))
    }

    pub fn schematic_path(&self) -> Option<PathBuf> {
        (!self.assembly.schematic.is_empty())
            .then(|| resolve_rel(&self.assembly.base, &self.assembly.schematic))
    }
}

// ---- `blood-kicad-cli multiboard` reports & bridge

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct MbErcViolation {
    pub severity: String,
    pub code: String,
    pub connection: String,
    pub from_module: String,
    pub from_entry: String,
    pub from_pin: String,
    pub to_module: String,
    pub to_entry: String,
    pub to_pin: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct MbErcReport {
    pub schema: String,
    pub title: String,
    pub modules: usize,
    pub connections: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub violations: Vec<MbErcViolation>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct MbEcoAction {
    pub id: String,
    pub enabled: bool,
    pub direction: String,
    pub category: String,
    pub module: String,
    pub target: String,
    pub old_value: String,
    pub new_value: String,
    pub description: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct MbEcoReport {
    pub schema: String,
    pub action_count: usize,
    pub actions: Vec<MbEcoAction>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct MbNetEndpoint {
    pub module: String,
    pub entry: String,
    pub pin: String,
    pub local_net: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct MbSystemNet {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub endpoints: Vec<MbNetEndpoint>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct MbNetlistReport {
    pub schema: String,
    pub title: String,
    pub net_count: usize,
    pub nets: Vec<MbSystemNet>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct MbBomItem {
    pub module: String,
    pub reference: String,
    pub value: String,
    pub footprint: String,
    pub category: String,
    pub quantity: usize,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct MbBomReport {
    pub schema: String,
    pub items: Vec<MbBomItem>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MbCollisionPair {
    pub first_instance: String,
    pub first_component: String,
    pub second_instance: String,
    pub second_component: String,
    pub clearance_mm: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MbCollisionReport {
    pub collisions: Vec<MbCollisionPair>,
    pub aligned_pins: usize,
    pub total_pins: usize,
    pub max_lateral_error_mm: f64,
    pub solid_interferences: Vec<String>,
    /// Those of them that are only the two halves of a mated connector touching.
    pub mated_contacts: Vec<String>,
    pub mated_engaged: bool,
    pub has_violations: bool,
    pub raw_stdout: String,
    pub raw_stderr: String,
}

/// Parses the textual output of `blood-kicad-cli multiboard export-step --check-collisions`.
pub fn parse_collision_output(stdout: &str, stderr: &str, exit_code: i32) -> MbCollisionReport {
    parse_collision_output_for_mates(stdout, stderr, exit_code, &[])
}

/// Parses collision output while preserving violations for any `Assembly collision: A / C`
/// pair that is not explicitly mated in `mates`, even when `MATED` is reported for another pair.
pub fn parse_collision_output_for_mates(
    stdout: &str,
    stderr: &str,
    exit_code: i32,
    mates: &[MbMate],
) -> MbCollisionReport {
    let mut report = MbCollisionReport {
        has_violations: exit_code == 5,
        raw_stdout: stdout.to_owned(),
        raw_stderr: stderr.to_owned(),
        ..MbCollisionReport::default()
    };
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("COLLISION:") {
            if let Some((pair, tail)) = rest.split_once("(clearance=") {
                if let Some((a, b)) = pair.split_once("<->") {
                    let (a_inst, a_comp) = a.trim().split_once(':').unwrap_or((a.trim(), ""));
                    let (b_inst, b_comp) = b.trim().split_once(':').unwrap_or((b.trim(), ""));
                    let clearance = tail
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    report.collisions.push(MbCollisionPair {
                        first_instance: a_inst.to_owned(),
                        first_component: a_comp.to_owned(),
                        second_instance: b_inst.to_owned(),
                        second_component: b_comp.to_owned(),
                        clearance_mm: clearance,
                    });
                }
            }
        } else if let Some(rest) = trimmed.strip_prefix("3D Mated Pin Alignment:") {
            if let Some(ratio) = rest.split_whitespace().next() {
                if let Some((good, total)) = ratio.split_once('/') {
                    report.aligned_pins = good.parse().unwrap_or(0);
                    report.total_pins = total.parse().unwrap_or(0);
                }
            }
            if let Some((_, err_part)) = rest.split_once("max lateral error=") {
                if let Some(num) = err_part.split_whitespace().next() {
                    report.max_lateral_error_mm = num.parse().unwrap_or(0.0);
                }
            }
        } else if trimmed.starts_with("OCCT Solid Check:") && trimmed.contains("MATED") {
            report.mated_engaged = true;
        }
    }
    let is_mated_pair = |line: &str| -> bool {
        let Some(rest) = line.strip_prefix("Assembly collision:") else { return false };
        let pair = rest.split('(').next().unwrap_or(rest);
        let Some((a, b)) = pair.split_once('/') else { return false };
        let (a, b) = (a.trim(), b.trim());
        mates.iter().any(|m| {
            (m.from_instance == a && m.to_instance == b)
                || (m.from_instance == b && m.to_instance == a)
        })
    };
    let mut has_unmated_solid = false;
    for line in stderr.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Assembly collision:") {
            if !mates.is_empty() && !is_mated_pair(trimmed) {
                has_unmated_solid = true;
            } else if report.mated_engaged && !mates.is_empty() {
                report.mated_contacts.push(trimmed.to_owned());
            }
            report.solid_interferences.push(trimmed.to_owned());
        }
    }
    if !report.collisions.is_empty()
        || (report.total_pins > 0 && report.aligned_pins < report.total_pins)
        || has_unmated_solid
        || (!report.solid_interferences.is_empty() && !report.mated_engaged)
    {
        report.has_violations = true;
    }
    report
}

/// Locates `blood-kicad-cli` from `KICAD_BLOOD_CLI` or beside the running executable.
pub fn find_blood_cli() -> Option<PathBuf> {
    let suffix = std::env::consts::EXE_SUFFIX;
    if let Some(env_path) = std::env::var_os("KICAD_BLOOD_CLI").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let name = format!("blood-kicad-cli{suffix}");
    for candidate in [dir.join(&name), dir.join("bin").join(&name)] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(parent) = dir.parent() {
        let candidate = parent.join("bin").join(&name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Why a command that needs the shapes of parts failed. The CLI says only that it cannot do it when its mesher
/// is missing.
fn step_failure(stderr: &[u8], mesher: bool) -> String {
    let said = String::from_utf8_lossy(stderr).trim().to_owned();
    if !mesher && said.contains("unsupported command or options") {
        return "backplane-step2glb is not beside the editor (or set BACKPLANE_STEP2GLB)".into();
    }
    said
}

fn spawn_cli(cli: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    spawn_with(cli, args, None)
}

fn spawn_with(cli: &Path, args: &[&str], mesher: Option<&Path>) -> Result<std::process::Output, String> {
    let mut cmd = Command::new(cli);
    cmd.args(args);
    if let Some(mesher) = mesher {
        cmd.env("BACKPLANE_STEP2GLB", mesher);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output()
        .map_err(|e| format!("Failed to run {}: {e}", cli.display()))
}

pub fn run_mb_erc(cli: &Path, mbsch: &Path) -> Result<MbErcReport, String> {
    let input = mbsch.to_string_lossy();
    let out = spawn_cli(cli, &["multiboard", "erc", "--format", "json", &input])?;
    let code = out.status.code().unwrap_or(-1);
    if code != 0 && code != 5 {
        return Err(format!(
            "Multi-board ERC failed (exit {code}): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("Invalid multi-board ERC JSON: {e}"))
}

pub fn run_mb_eco(cli: &Path, mbsch: &Path, push: bool, apply: bool) -> Result<MbEcoReport, String> {
    let input = mbsch.to_string_lossy();
    let dir = if push { "push" } else { "import" };
    let mut args = vec!["multiboard", "eco", "--direction", dir];
    if apply {
        args.push("--apply");
    }
    args.push(&input);
    let out = spawn_cli(cli, &args)?;
    if !out.status.success() {
        return Err(format!(
            "Multi-board ECO failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("Invalid multi-board ECO JSON: {e}"))
}

pub fn run_mb_netlist(cli: &Path, mbsch: &Path) -> Result<MbNetlistReport, String> {
    let input = mbsch.to_string_lossy();
    let out = spawn_cli(cli, &["multiboard", "export-netlist", &input])?;
    if !out.status.success() {
        return Err(format!(
            "Multi-board netlist export failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("Invalid multi-board netlist JSON: {e}"))
}

pub fn run_mb_bom(cli: &Path, mbsch: &Path) -> Result<MbBomReport, String> {
    let input = mbsch.to_string_lossy();
    let out = spawn_cli(cli, &["multiboard", "export-bom", "--format", "json", &input])?;
    if !out.status.success() {
        return Err(format!(
            "Multi-board BOM export failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("Invalid multi-board BOM JSON: {e}"))
}

pub fn run_mb_collisions(cli: &Path, mbasm: &Path) -> Result<MbCollisionReport, String> {
    run_mb_collisions_for_mates(cli, mbasm, &[])
}

pub fn run_mb_collisions_for_mates(
    cli: &Path,
    mbasm: &Path,
    mates: &[MbMate],
) -> Result<MbCollisionReport, String> {
    let input = mbasm.to_string_lossy();
    let mesher = crate::viewer3d::bridge::mesher_for(cli);
    let out = spawn_with(cli, &["multiboard", "export-step", "--check-collisions", &input], mesher.as_deref())?;
    let code = out.status.code().unwrap_or(-1);
    if code != 0 && code != 5 {
        return Err(format!(
            "Multi-board collision check failed (exit {code}): {}",
            step_failure(&out.stderr, mesher.is_some())
        ));
    }
    Ok(parse_collision_output_for_mates(
        &String::from_utf8_lossy(&out.stdout),
        &String::from_utf8_lossy(&out.stderr),
        code,
        mates,
    ))
}

pub fn export_mb_step(
    cli: &Path,
    mbasm: &Path,
    out_step: &Path,
    check_collisions: bool,
) -> Result<MbCollisionReport, String> {
    let input = mbasm.to_string_lossy();
    let output = out_step.to_string_lossy();
    let mut args = vec!["multiboard", "export-step", "-o", &output];
    if check_collisions {
        args.push("--check-collisions");
    }
    args.push(&input);
    let mesher = crate::viewer3d::bridge::mesher_for(cli);
    let out = spawn_with(cli, &args, mesher.as_deref())?;
    let code = out.status.code().unwrap_or(-1);
    if code != 0 && code != 5 {
        return Err(format!(
            "Multi-board STEP export failed (exit {code}): {}",
            step_failure(&out.stderr, mesher.is_some())
        ));
    }
    Ok(parse_collision_output(
        &String::from_utf8_lossy(&out.stdout),
        &String::from_utf8_lossy(&out.stderr),
        code,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_MBSCH: &str = r#"; comment line
# another comment
(kicad_mbsch
  (version 20261208)
  (generator "backplane_kicad")
  (title "Dual Board System")
  (assembly "system.kicad_mbasm")

  (module "main"
    (title "Main Controller")
    (project "boards/main/main.kicad_pro")
    (schematic "boards/main/main.kicad_sch")
    (pcb "boards/main/main.kicad_pcb")
    (at 20 30)
    (size 80 60)
    (board_size 100 60 1.6)
    (entry "J1"
      (value "Conn_01x02")
      (footprint "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical")
      (side "top")
      (pcb_at 10 15 90 8.5)
      (pin "1" "VCC" "+3V3" power_out 0 0)
      (pin "2" "GND" "GND" ground 0 2.54)
    )
  )

  (module "sensor"
    (title "Sensor Daughter")
    (schematic "boards/sensor/sensor.kicad_sch")
    (pcb "boards/sensor/sensor.kicad_pcb")
    (at 140 30)
    (size 70 50)
    (board_size 40 30 1.6)
    (entry "J1"
      (value "Conn_01x02")
      (side "bottom")
      (pcb_at 5 5 0 6)
      (pin "1" "VDD" "+3V3" power_in 0 0)
      (pin "2" "GND" "GND" ground 0 2.54)
    )
  )

  (connection "c1"
    (label "Power Bus")
    (type cable)
    (from "main" "J1")
    (to "sensor" "J1")
    (cable_length 45.5)
    (wire_gauge "24AWG")
    (pin_map "1" "1" (from_net "+3V3") (to_net "+3V3") (system_net "+3V3_SYS") (swapped no))
    (pin_map "2" "2" (from_net "GND") (to_net "GND") (system_net "GND") (swapped yes))
  )
)
"#;

    const SAMPLE_MBASM: &str = r#"(kicad_mbasm
  (version 20261208)
  (generator "backplane_kicad")
  (name "Dual Stack")
  (schematic "system.kicad_mbsch")

  (board_instance "main_1"
    (module "main")
    (pcb "boards/main/main.kicad_pcb")
    (fixed yes)
    (translation 0 0 0)
    (rotation 0 0 0)
  )

  (board_instance "sensor_1"
    (module "sensor")
    (pcb "boards/sensor/sensor.kicad_pcb")
    (fixed no)
    (translation 10 20 12.5)
    (rotation 0 0 90)
  )

  (connector_mate "m1"
    (from "main_1" "J1")
    (to "sensor_1" "J1")
    (standoff 10.5)
    (offset 0.25 -0.5)
    (flip yes)
    (rotate 180)
  )
)
"#;

    #[test]
    fn mbsch_round_trip_matches_mb_files_format() {
        let s = read_schematic(SAMPLE_MBSCH).unwrap();
        assert_eq!(s.version, 20261208);
        assert_eq!(s.title, "Dual Board System");
        assert_eq!(s.assembly, "system.kicad_mbasm");
        assert_eq!(s.modules.len(), 2);
        assert_eq!(s.modules[0].entries[0].pins.len(), 2);
        assert_eq!(s.connections.len(), 1);
        assert_eq!(s.connections[0].cable_length, 45.5);
        assert!(s.connections[0].pins[1].swapped);

        let written = s.to_sexpr_text();
        let reparsed = read_schematic(&written).unwrap();
        assert_eq!(reparsed, s);
        assert_eq!(reparsed.to_sexpr_text(), written);
    }

    #[test]
    fn mbasm_round_trip_matches_mb_files_format() {
        let a = read_assembly(SAMPLE_MBASM).unwrap();
        assert_eq!(a.name, "Dual Stack");
        assert_eq!(a.instances.len(), 2);
        assert!(a.instances[0].fixed);
        assert!(!a.instances[1].fixed);
        assert_eq!(a.instances[1].at, [10.0, 20.0, 12.5]);
        assert_eq!(a.instances[1].deg, [0.0, 0.0, 90.0]);
        assert_eq!(a.mates.len(), 1);
        assert_eq!(a.mates[0].standoff, 10.5);
        assert_eq!(a.mates[0].offset, [0.25, -0.5]);

        let written = a.to_sexpr_text();
        let reparsed = read_assembly(&written).unwrap();
        assert_eq!(reparsed, a);
        assert_eq!(reparsed.to_sexpr_text(), written);
    }

    #[test]
    fn an_assembly_knows_what_is_saved_and_a_reload_can_be_undone() {
        let dir = std::env::temp_dir().join(format!("kb-mbasm-saved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.kicad_mbasm");
        let mut a = MbAssembly { name: "a".into(), ..MbAssembly::default() };
        a.instances.push(MbInstance { id: "x".into(), ..MbInstance::default() });
        a.instances[0].fixed = false;
        std::fs::write(&path, a.to_sexpr_text()).unwrap();

        let mut ed = MbAssemblyEditor::open(path.clone()).unwrap();
        ed.move_instance("x", [1., 0., 0.]).unwrap();
        assert!(ed.dirty && ed.undo() && !ed.dirty && ed.redo() && ed.dirty);
        ed.save().unwrap();
        assert!(!ed.dirty && !ed.changed_on_disk());
        assert!(ed.undo() && ed.dirty && ed.redo() && !ed.dirty);

        // Somebody else writes the file while there is a change here.
        ed.move_instance("x", [2., 0., 0.]).unwrap();
        a.instances[0].at = [9., 0., 0.];
        std::fs::write(&path, a.to_sexpr_text()).unwrap();
        assert!(ed.changed_on_disk() && ed.save().is_err());
        ed.reload().unwrap();
        assert_eq!(ed.assembly.instances[0].at, [9., 0., 0.]);
        assert!(!ed.dirty && !ed.changed_on_disk());
        assert!(ed.undo() && ed.dirty);
        assert_eq!(ed.assembly.instances[0].at, [2., 0., 0.]);
        ed.save().unwrap();
        assert_eq!(MbAssemblyEditor::open(path).unwrap().assembly.instances[0].at, [2., 0., 0.]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mated_connector_that_touches_is_no_collision() {
        let mates = [MbMate { from_instance: "a".into(), to_instance: "b".into(), ..MbMate::default() }];
        let said = "3D Mated Pin Alignment: 0/8 pins aligned (max lateral error=1 mm)\nOCCT Solid Check: mated connector pair engaged (MATED, 0 unintended interferences)\n";
        let r = parse_collision_output_for_mates(said, "Assembly collision: a / b (0.000000 mm)\nAssembly collision: a / c (0.000000 mm)\n", 5, &mates);
        assert_eq!((r.solid_interferences.len(), r.mated_contacts.len()), (2, 1));
        assert!(r.mated_contacts[0].contains("a / b"));
    }

    #[test]
    fn schematic_editor_ops_undo_redo_and_hit_testing() {
        let dir = std::env::temp_dir().join(format!("kb-mb-ed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sys.kicad_mbsch");
        std::fs::write(&path, SAMPLE_MBSCH).unwrap();

        let mut ed = MbSchematicEditor::open(path.clone()).unwrap();
        assert!(!ed.dirty);
        assert_eq!(
            ed.module_schematic_path("main"),
            Some(dir.join("boards/main/main.kicad_sch"))
        );
        assert_eq!(
            ed.module_pcb_path("sensor"),
            Some(dir.join("boards/sensor/sensor.kicad_pcb"))
        );
        assert_eq!(ed.assembly_path(), Some(dir.join("system.kicad_mbasm")));

        // Hit-test module, entry, and connection wire.
        assert_eq!(
            hit_test_schematic(&ed.schematic, 50.0, 50.0, 2.0),
            Some(MbHit::Module("main".into()))
        );
        let j1 = entry_anchor(&ed.schematic.modules[0], "J1").unwrap();
        assert_eq!(
            hit_test_schematic(&ed.schematic, j1[0], j1[1], 2.0),
            Some(MbHit::Entry { module: "main".into(), entry: "J1".into() })
        );
        let poly = connection_polyline(&ed.schematic, &ed.schematic.connections[0]).unwrap();
        assert_eq!(poly.len(), 4);
        assert_eq!(schematic_bounds(&ed.schematic), Some([20.0, 30.0, 210.0, 90.0]));

        // Move, add connection, toggle swap, undo/redo, save.
        assert!(ed.move_module("sensor", 160.0, 40.0));
        assert_eq!(ed.schematic.modules[1].at, [160.0, 40.0]);
        let cid = ed
            .add_connection("main", "J1", "sensor", "J1", "direct", "Link 2")
            .unwrap();
        assert_eq!(ed.schematic.connections.len(), 2);
        assert_eq!(ed.schematic.connections[1].pins.len(), 2);
        assert!(ed.toggle_pin_swap(&cid, 0));
        assert!(ed.schematic.connections[1].pins[0].swapped);

        assert!(ed.undo());
        assert!(!ed.schematic.connections[1].pins[0].swapped);
        assert!(ed.redo());
        assert!(ed.schematic.connections[1].pins[0].swapped);

        ed.save().unwrap();
        assert!(!ed.dirty);
        let reloaded = load_schematic(&path).unwrap();
        assert_eq!(reloaded.connections.len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn assembly_editor_guards_fixed_instances_and_computes_transform() {
        let dir = std::env::temp_dir().join(format!("kb-mb-asm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sys.kicad_mbasm");
        std::fs::write(&path, SAMPLE_MBASM).unwrap();

        let mut ed = MbAssemblyEditor::open(path).unwrap();
        assert!(ed.move_instance("main_1", [5.0, 0.0, 0.0]).is_err());
        assert!(ed.rotate_instance("main_1", [0.0, 0.0, 45.0]).is_err());
        assert!(ed.move_instance("sensor_1", [15.0, 25.0, 14.0]).is_ok());
        assert_eq!(ed.assembly.instances[1].at, [15.0, 25.0, 14.0]);
        assert!(ed.undo());
        assert_eq!(ed.assembly.instances[1].at, [10.0, 20.0, 12.5]);

        // Single-checkpoint mate flip: one Undo restores original flip without dropping the mate.
        assert!(ed.assembly.mates[0].flip);
        assert!(ed.set_mate_flip("m1", false));
        assert!(!ed.assembly.mates[0].flip);
        assert!(ed.undo());
        assert_eq!(ed.assembly.mates.len(), 1);
        assert!(ed.assembly.mates[0].flip);

        // Mate-driven target instance routes X/Y/Z/RZ nudges to the driving mate, and detaching restores free placement.
        assert_eq!(ed.driving_mate("sensor_1").map(|m| m.id.as_str()), Some("m1"));
        assert!(ed.set(&MbValue::At("sensor_1".into(), 0), 3.).unwrap_err().contains("m1"));
        ed.nudge(&MbValue::Offset("m1".into(), 0), 1.5).unwrap();
        ed.nudge(&MbValue::Standoff("m1".into()), 2.0).unwrap();
        ed.nudge(&MbValue::Turn("m1".into()), 90.0).unwrap();
        assert!((ed.assembly.mates[0].offset[0] - 1.75).abs() < 1e-9);
        assert!((ed.assembly.mates[0].standoff - 12.5).abs() < 1e-9);
        assert!((ed.assembly.mates[0].deg - 270.0).abs() < 1e-9);
        assert!(ed.nudge(&MbValue::Deg("sensor_1".into(), 0), 15.0).is_err());

        assert!(ed.remove_mate("m1"));
        assert!(ed.driving_mate("sensor_1").is_none());
        ed.nudge(&MbValue::At("sensor_1".into(), 0), 5.0).unwrap();
        assert!((ed.assembly.instances[1].at[0] - 15.0).abs() < 1e-9);
        assert!(ed.undo());
        assert!(ed.undo());
        assert_eq!(ed.driving_mate("sensor_1").map(|m| m.id.as_str()), Some("m1"));

        // Multi-mate detach removes all incoming mates and freezes the solved pose in one undo step.
        ed.add_mate(MbMate {
            id: "m2".into(),
            from_instance: "main_1".into(),
            from_connector: "J2".into(),
            to_instance: "sensor_1".into(),
            to_connector: "J2".into(),
            ..MbMate::default()
        })
        .unwrap();
        let orig_at = ed.assembly.instances[1].at;
        let orig_deg = ed.assembly.instances[1].deg;
        let detached = ed.detach_instance("sensor_1", Some(([15.0, -10.0, 13.6], [0.0, 0.0, 45.0])));
        assert_eq!(detached, 2);
        assert!(ed.driving_mate("sensor_1").is_none());
        assert_eq!(ed.assembly.instances[1].at, [15.0, -10.0, 13.6]);
        assert_eq!(ed.assembly.instances[1].deg, [0.0, 0.0, 45.0]);
        assert!(ed.undo());
        assert_eq!(ed.assembly.mates.len(), 2);
        assert_eq!(ed.assembly.instances[1].at, orig_at);
        assert_eq!(ed.assembly.instances[1].deg, orig_deg);

        // 90 deg around Z maps (1, 0, 0) -> (0, 1, 0) plus translation (10, 20, 12.5).
        let m = world_transform_rows(&ed.assembly.instances[1]);
        let px = m[0][0] * 1.0 + m[0][1] * 0.0 + m[0][2] * 0.0 + m[0][3];
        let py = m[1][0] * 1.0 + m[1][1] * 0.0 + m[1][2] * 0.0 + m[1][3];
        let pz = m[2][0] * 1.0 + m[2][1] * 0.0 + m[2][2] * 0.0 + m[2][3];
        assert!((px - 10.0).abs() < 1e-9);
        assert!((py - 21.0).abs() < 1e-9);
        assert!((pz - 12.5).abs() < 1e-9);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn detach_chain_refuses_disconnecting_downstream_and_filters_non_connectors() {
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../examples/multiboard_sample/system.kicad_mbasm");
        if !sample.is_file() {
            return;
        }
        let mut ed = MbAssemblyEditor::open(sample).unwrap();
        // Fixed carrier -> movable daughter -> movable daughter_2.
        ed.add_instance(MbInstance {
            id: "daughter_2".into(),
            module: "daughter".into(),
            pcb: "daughter/daughter.kicad_pcb".into(),
            fixed: false,
            ..MbInstance::default()
        })
        .unwrap();
        ed.add_mate(MbMate {
            id: "MATE_J2".into(),
            from_instance: "daughter".into(),
            from_connector: "J1".into(),
            to_instance: "daughter_2".into(),
            to_connector: "J1".into(),
            standoff: 8.0,
            flip: false,
            ..MbMate::default()
        })
        .unwrap();

        // Pre-detach solve succeeds, but detaching intermediate movable 'daughter' would
        // leave daughter -> daughter_2 unanchored, so it must be refused without mutating.
        assert!(resolve_assembly_poses(&ed.assembly).is_ok());
        assert!(ed.detach_instance_resolved("daughter").is_err());
        assert_eq!(ed.assembly.mates.len(), 2);

        // Detaching the leaf 'daughter_2' succeeds cleanly.
        assert_eq!(ed.detach_instance_resolved("daughter_2").unwrap(), 1);
        assert_eq!(ed.assembly.mates.len(), 1);

        // Non-connector part (R1) is filtered out by read_pcb_connectors, matching mb_checks.blood.
        let mut bad = ed.assembly.clone();
        bad.mates[0].from_connector = "R1".into();
        assert!(resolve_assembly_poses(&bad).is_err());
    }

    #[test]
    fn parses_erc_eco_and_collision_reports() {
        let erc_json = r#"{
          "schema": "kicad_multiboard_erc_v1",
          "title": "Dual Board System",
          "modules": 2,
          "connections": 1,
          "error_count": 1,
          "warning_count": 0,
          "violations": [{
            "severity": "error",
            "code": "MB_ERC_PIN_TYPE_CONFLICT",
            "connection": "c1",
            "from_module": "main",
            "from_entry": "J1",
            "from_pin": "1",
            "to_module": "sensor",
            "to_entry": "J1",
            "to_pin": "1",
            "message": "power_out drives power_out"
          }]
        }"#;
        let erc: MbErcReport = serde_json::from_str(erc_json).unwrap();
        assert_eq!(erc.error_count, 1);
        assert_eq!(erc.violations[0].code, "MB_ERC_PIN_TYPE_CONFLICT");

        let eco_json = r#"{
          "schema": "kicad_multiboard_eco_v1",
          "action_count": 1,
          "actions": [{
            "id": "eco_1",
            "enabled": true,
            "direction": "import_from_child",
            "category": "connector_added",
            "module": "main",
            "target": "J2",
            "old_value": "",
            "new_value": "Conn_01x04",
            "description": "Add connector J2"
          }]
        }"#;
        let eco: MbEcoReport = serde_json::from_str(eco_json).unwrap();
        assert_eq!(eco.action_count, 1);
        assert_eq!(eco.actions[0].target, "J2");

        let col = parse_collision_output(
            "3D Interference Check (Stack): 1 component collision(s)\n  COLLISION: main_1:U1 <-> sensor_1:J1 (clearance=-0.42 mm)\n3D Mated Pin Alignment: 3/4 pins aligned (max lateral error=0.31 mm)\n",
            "Assembly collision: main_1 / sensor_1 (0.000000 mm)\n",
            5,
        );
        assert!(col.has_violations);
        assert_eq!(col.collisions.len(), 1);
        assert_eq!(col.collisions[0].first_component, "U1");
        assert!((col.collisions[0].clearance_mm + 0.42).abs() < 1e-9);
        assert_eq!((col.aligned_pins, col.total_pins), (3, 4));
        assert!((col.max_lateral_error_mm - 0.31).abs() < 1e-9);
        assert_eq!(col.solid_interferences.len(), 1);

        // Unmated A/C solid interference remains a violation even when A/B is reported MATED.
        let mates = vec![MbMate {
            id: "m1".into(),
            from_instance: "A".into(),
            from_connector: "J1".into(),
            to_instance: "B".into(),
            to_connector: "J1".into(),
            ..MbMate::default()
        }];
        let mixed = parse_collision_output_for_mates(
            "OCCT Solid Check: mated connector pair engaged (MATED, 0 unintended interferences)\n",
            "Assembly collision: A / B (0.000000 mm)\nAssembly collision: A / C (0.000000 mm)\n",
            0,
            &mates,
        );
        assert!(mixed.has_violations);
        assert_eq!(mixed.solid_interferences.len(), 2);
    }

    #[test]
    fn a_missing_mesher_is_named() {
        let said = b"error: multiboard: unsupported command or options\n";
        assert!(step_failure(said, false).contains("backplane-step2glb"));
        // With it, and for other failures, the CLI's own words stay.
        assert_eq!(step_failure(said, true), "error: multiboard: unsupported command or options");
        assert_eq!(step_failure(b"error: no such file", false), "error: no such file");
    }

    #[test]
    fn checked_save_refuses_stale_overwrite_and_external_deletion() {
        let dir = std::env::temp_dir().join(format!("kb-mb-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // .kicad_mbsch: open twice, save A, attempt B -> refused, A's bytes survive, B stays dirty.
        let sch_path = dir.join("sys.kicad_mbsch");
        std::fs::write(&sch_path, SAMPLE_MBSCH).unwrap();
        let mut sch_a = MbSchematicEditor::open(sch_path.clone()).unwrap();
        let mut sch_b = MbSchematicEditor::open(sch_path.clone()).unwrap();
        assert!(sch_a.move_module("main", 55.0, 65.0));
        sch_a.save().unwrap();
        let saved_a = std::fs::read(&sch_path).unwrap();

        assert!(sch_b.move_module("main", 99.0, 99.0));
        assert!(sch_b.save().is_err());
        assert!(sch_b.dirty);
        assert_eq!(std::fs::read(&sch_path).unwrap(), saved_a);

        // External deletion refuses save and does not silently recreate the file.
        std::fs::remove_file(&sch_path).unwrap();
        assert!(sch_a.move_module("main", 10.0, 10.0));
        assert!(sch_a.save().is_err());
        assert!(!sch_path.exists());

        // .kicad_mbasm: open twice, save A, attempt B -> refused, A's bytes survive, B stays dirty.
        let asm_path = dir.join("sys.kicad_mbasm");
        std::fs::write(&asm_path, SAMPLE_MBASM).unwrap();
        let mut asm_a = MbAssemblyEditor::open(asm_path.clone()).unwrap();
        let mut asm_b = MbAssemblyEditor::open(asm_path.clone()).unwrap();
        asm_a.move_instance("sensor_1", [25.0, 30.0, 15.0]).unwrap();
        asm_a.save().unwrap();
        let saved_asm_a = std::fs::read(&asm_path).unwrap();

        asm_b.move_instance("sensor_1", [99.0, 99.0, 99.0]).unwrap();
        assert!(asm_b.save().is_err());
        assert!(asm_b.dirty);
        assert_eq!(std::fs::read(&asm_path).unwrap(), saved_asm_a);

        std::fs::remove_file(&asm_path).unwrap();
        asm_a.move_instance("sensor_1", [1.0, 2.0, 3.0]).unwrap();
        assert!(asm_a.save().is_err());
        assert!(!asm_path.exists());

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
