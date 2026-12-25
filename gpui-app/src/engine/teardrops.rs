//! The teardrop settings of pads, vias and the board, as KiCad has them, and changing those of many
//! at once. The copper itself is made by a refill, see `fill.rs`.
use super::board_edits::{self, Batch};
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// `TEARDROP_PARAMETERS`. Lengths are in mm, the shares are of the pad's smaller side, a via's
/// diameter or a track's width.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub on: bool,
    pub length: f64,
    /// None longer than this; 0 for any.
    pub longest: f64,
    pub width: f64,
    pub widest: f64,
    /// The widest track that gets one.
    pub limit: f64,
    pub curved: bool,
    pub two_tracks: bool,
    pub prefer_zone: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self { on: false, length: 0.5, longest: 1., width: 1., widest: 2., limit: 0.9, curved: false, two_tracks: true, prefer_zone: true }
    }
}

/// What the board has settings for, by KiCad's names in the project.
pub const TARGETS: [(&str, &str); 4] =
    [("td_round_shape", "Round pads and vias"), ("td_rect_shape", "Other pads"), ("td_track_end", "Track to track"), ("td_t_junction", "T-junctions")];
pub const TRACK: usize = 2;
pub const JUNCTION: usize = 3;
const LIST: &str = "/board/design_settings/teardrop_parameters";

impl Style {
    /// Those of a pad or via.
    pub(super) fn read(n: &Sexpr) -> Self {
        let Some(t) = n.get("teardrops") else { return Self::default() };
        // Older files have true and false, or the bare word, which is no for the last of these.
        let flag_or = |key: &str, bare: bool| t.items()[1..].iter().find(|c| if c.items().is_empty() { c.text() == key } else { c.key() == key })
            .is_some_and(|f| match f.items() { [] | [_] => bare, _ => matches!(f.arg(0).as_str(), "yes" | "true") });
        let flag = |key: &str| flag_or(key, true);
        let of = |key: &str, or: f64| t.get(key).and_then(|v| v.num(0)).unwrap_or(or);
        let d = Self::default();
        Self {
            on: flag("enabled"),
            length: of("best_length_ratio", d.length),
            longest: of("max_length", d.longest),
            width: of("best_width_ratio", d.width),
            widest: of("max_width", d.widest),
            limit: of("filter_ratio", d.limit),
            // The number of points, before it was yes or no.
            curved: flag("curved_edges") || of("curve_points", 0.) > 0.,
            two_tracks: flag("allow_two_segments"),
            prefer_zone: flag_or("prefer_zone_connections", false),
        }
    }
    /// Where KiCad writes them, and only when they are not the usual ones.
    pub(super) fn write(&self, n: &mut Sexpr) {
        n.items_mut().retain(|c| c.key() != "teardrops");
        if *self == Self::default() {
            return;
        }
        let yes = |key, on| list(key, [atom(if on { "yes" } else { "no" })]);
        let of = |key, v| list(key, [num(v)]);
        let made = list("teardrops", [
            of("best_length_ratio", self.length),
            of("max_length", self.longest),
            of("best_width_ratio", self.width),
            of("max_width", self.widest),
            yes("curved_edges", self.curved),
            of("filter_ratio", self.limit),
            yes("enabled", self.on),
            yes("allow_two_segments", self.two_tracks),
            yes("prefer_zone_connections", self.prefer_zone),
        ]);
        if n.key() == "via" {
            pads::put(n, &padstack::VIA, "teardrops", Some(made));
            return;
        }
        const AFTER: [&str; 9] = ["tenting", "covering", "plugging", "filling", "capping", "uuid", "tstamp", "padstack", "backdrill"];
        let at = n.items().iter().position(|c| AFTER.contains(&c.key()));
        let at = at.unwrap_or(n.items().len());
        n.items_mut().insert(at, made);
    }

    /// The board's own for one of `TARGETS`.
    pub fn of_project(project: &Value, target: usize) -> Self {
        let usual = match target {
            JUNCTION => Self { length: 1., longest: 2., width: 3., widest: 6., limit: 1., curved: true, ..Self::default() },
            _ => Self::default(),
        };
        let all = project.pointer(LIST).and_then(Value::as_array);
        let Some(e) = all.and_then(|a| a.iter().rev().find(|e| e["td_target_name"] == TARGETS[target].0)) else { return usual };
        let of = |key: &str, or: f64| e[key].as_f64().unwrap_or(or);
        let flag = |key: &str, or: bool| e[key].as_bool().unwrap_or(or);
        Self {
            on: flag("td_enabled", usual.on),
            length: of("td_length_ratio", usual.length),
            longest: of("td_maxlen", usual.longest),
            width: of("td_height_ratio", usual.width),
            widest: of("td_maxheight", usual.widest),
            limit: of("td_width_to_size_filter_ratio", usual.limit),
            curved: e["td_curve_segcount"].as_f64().map_or(usual.curved, |v| v > 0.),
            two_tracks: flag("td_allow_use_two_tracks", usual.two_tracks),
            prefer_zone: !flag("td_on_pad_in_zone", !usual.prefer_zone),
        }
    }
    pub fn put_in_project(&self, project: &mut Value, target: usize) {
        let all = array(project, "teardrop_parameters");
        let name = TARGETS[target].0;
        let at = all.iter().rposition(|e| e["td_target_name"] == name).unwrap_or_else(|| {
            all.push(serde_json::json!({ "td_target_name": name }));
            all.len() - 1
        });
        let e = &mut all[at];
        e["td_enabled"] = self.on.into();
        e["td_length_ratio"] = self.length.into();
        e["td_maxlen"] = self.longest.into();
        e["td_height_ratio"] = self.width.into();
        e["td_maxheight"] = self.widest.into();
        e["td_width_to_size_filter_ratio"] = self.limit.into();
        e["td_curve_segcount"] = i32::from(self.curved).into();
        e["td_allow_use_two_tracks"] = self.two_tracks.into();
        e["td_on_pad_in_zone"] = (!self.prefer_zone).into();
    }
}

/// What the Edit Teardrops window was last used for: vias, plated pads, SMD pads, track ends, T-junctions.
const TICKS: [&str; 5] = ["td_onvia", "td_onpthpad", "td_onsmdpad", "td_ontrackend", "td_ontjunction"];
pub fn ticks(project: &Value) -> [bool; 5] {
    let e = project.pointer("/board/design_settings/teardrop_options/0").unwrap_or(&Value::Null);
    std::array::from_fn(|i| e[TICKS[i]].as_bool().unwrap_or(i < 3))
}
pub fn put_ticks(project: &mut Value, on: [bool; 5], round_only: bool) {
    let all = array(project, "teardrop_options");
    if !all.first().is_some_and(Value::is_object) {
        *all = vec![serde_json::json!({})];
    }
    for (key, on) in TICKS.iter().zip(on) {
        all[0][*key] = on.into();
    }
    all[0]["td_onroundshapesonly"] = round_only.into();
}
fn array<'a>(project: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    let mut at = project;
    for key in ["board", "design_settings"] {
        if !at[key].is_object() {
            at[key] = serde_json::json!({});
        }
        at = &mut at[key];
    }
    if !at[key].is_array() {
        at[key] = serde_json::json!([]);
    }
    at[key].as_array_mut().expect("just made")
}

/// What becomes of the teardrops of pads and vias.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Off,
    /// By the shape: that of round ones first.
    Usual(Box<[Style; 2]>),
    Some(Box<Values>),
}
/// Only what is given changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Values {
    /// They are switched on too.
    pub on: bool,
    pub length: Option<f64>,
    pub longest: Option<f64>,
    pub width: Option<f64>,
    pub widest: Option<f64>,
    pub limit: Option<f64>,
    pub curved: Option<bool>,
    pub two_tracks: Option<bool>,
    pub prefer_zone: Option<bool>,
}
impl Change {
    fn put(&self, was: Style, round: bool) -> Style {
        match self {
            Self::Off => Style { on: false, ..was },
            Self::Usual(both) => Style { on: true, ..both[usize::from(!round)] },
            Self::Some(v) => Style {
                on: was.on || v.on,
                length: v.length.unwrap_or(was.length),
                longest: v.longest.unwrap_or(was.longest),
                width: v.width.unwrap_or(was.width),
                widest: v.widest.unwrap_or(was.widest),
                limit: v.limit.unwrap_or(was.limit),
                curved: v.curved.unwrap_or(was.curved),
                two_tracks: v.two_tracks.unwrap_or(was.two_tracks),
                prefer_zone: v.prefer_zone.unwrap_or(was.prefer_zone),
            },
        }
    }
}

/// A pad or via that can have teardrops.
#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    /// The via, or the footprint, and which of its pads.
    pub id: u64,
    pub pad: Option<usize>,
    pub plated: bool,
    pub net: String,
    /// The layer it counts by, as in KiCad: the first of its copper.
    pub layer: String,
    pub round: bool,
    pub on: bool,
}

/// Round on every layer.
fn round(pad: &Sexpr) -> bool {
    let one = |shape: &str, n: &Sexpr| shape == "circle" || shape == "oval" && n.get("size").is_some_and(|s| s.num(0) == s.num(1).or(s.num(0)));
    let shape = pad.arg(2);
    one(&shape, pad) && pad.get("padstack").is_none_or(|p| p.all("layer").all(|l| one(&l.get("shape").map_or(shape.clone(), |s| s.arg(0)), l)))
}
fn first_copper(n: &Sexpr) -> String {
    let names: Vec<String> = n.get("layers").map_or(vec![], |l| l.items()[1..].iter().map(Sexpr::text).collect());
    if names.iter().any(|l| l == "*.Cu" || l == "F&B.Cu") {
        return "F.Cu".into();
    }
    names.into_iter().filter(|l| l.ends_with(".Cu")).min_by_key(|l| drills::ordinal(l)).unwrap_or_default()
}

const OLD: &str = "KiCad 7 or older made this board's teardrops. Open and save the board in KiCad first";

impl Doc {
    pub(super) fn drop_sites(&mut self) -> R<Vec<Site>> {
        if self.kind != KB_DOC_BOARD {
            return Err("This works on a board".into());
        }
        let mut seen = HashSet::new();
        let mut out = vec![];
        for id in self.ids.iter().copied().filter(|id| seen.insert(*id)) {
            let t = self.get(id)?;
            if t.parent != KB_NONE || !matches!(t.kind, KB_ITEM_VIA | KB_ITEM_FOOTPRINT) || t.uuid_hi == 0 && t.uuid_lo == 0 {
                continue;
            }
            let n = self.expression(t)?;
            if t.kind == KB_ITEM_VIA {
                let net = if t.net_len > 0 { self.text_at(t.net_off, t.net_len)?.to_owned() } else { String::new() };
                out.push(Site { id, pad: None, plated: true, net, layer: first_copper(&n), round: true, on: Style::read(&n).on });
                continue;
            }
            for (i, p) in n.all("pad").enumerate() {
                let kind = p.arg(1);
                if !matches!(kind.as_str(), "thru_hole" | "smd" | "connect") {
                    continue;
                }
                let net = p.get("net").map(|n| if n.items().len() > 2 { n.arg(1) } else { n.arg(0) }).unwrap_or_default();
                out.push(Site { id, pad: Some(i), plated: kind == "thru_hole", net, layer: first_copper(p), round: round(p), on: Style::read(p).on });
            }
        }
        Ok(out)
    }

    /// New settings for these, in one step. `KiCad` keeps the teardrops of its version 7 apart until
    /// one asks for new ones.
    pub(super) fn set_teardrops(&mut self, actor: &str, sites: &[(u64, Option<usize>)], change: &Change) -> R<Vec<u64>> {
        if self.kind != KB_DOC_BOARD {
            return Err("This works on a board".into());
        }
        if let Change::Some(v) = change {
            check(v)?;
        }
        let version = self.file_version()?;
        if version < 20230517 && self.old_drops()? {
            return Err(OLD.into());
        }
        let mut by: BTreeMap<u64, Vec<Option<usize>>> = BTreeMap::new();
        for (id, pad) in sites {
            by.entry(*id).or_default().push(*pad);
        }
        let mut batch = Batch::default();
        let mut keys = vec![];
        for (id, pads) in by {
            let t = self.get(id)?;
            let mut n = self.expression(t)?;
            let was = n.clone();
            if n.key() == "via" {
                change.put(Style::read(&n), true).write(&mut n);
            } else {
                let mut at = 0;
                for p in n.items_mut().iter_mut().filter(|c| c.key() == "pad") {
                    if pads.contains(&Some(at)) {
                        let round = round(p);
                        change.put(Style::read(p), round).write(p);
                    }
                    at += 1;
                }
            }
            if n != was {
                keys.push((t.uuid_hi, t.uuid_lo));
                batch.put.push(n);
            }
        }
        let mut general = self.section("general")?;
        if general.get("legacy_teardrops").is_some_and(|l| l.arg(0) != "no") {
            general.set(list("legacy_teardrops", [atom("no")]));
            keys.push(sections::section_id("general")?);
            batch.put.push(general);
        }
        if batch.put.is_empty() {
            return Ok(vec![]);
        }
        self.commit_keyed(actor, "Edit teardrops", batch, keys, sections::board_item)
    }
    fn old_drops(&self) -> R<bool> {
        for t in self.items.iter().filter(|t| t.kind == KB_ITEM_ZONE && t.parent == KB_NONE && t.uuid_hi | t.uuid_lo != 0) {
            if is_drop(&self.expression(*t)?) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Those without a name, which a fill has made, by the ids they have now.
    pub(super) fn made_drops(&mut self) -> R<Vec<(u64, Sexpr)>> {
        let bare = |t: &Raw| t.kind == KB_ITEM_ZONE && t.parent == KB_NONE && t.uuid_hi | t.uuid_lo == 0;
        let ids: Vec<u64> = self.items.iter().zip(&self.ids).filter(|(t, _)| bare(t)).map(|(_, id)| *id).collect();
        if ids.is_empty() || self.kind != KB_DOC_BOARD {
            return Ok(vec![]);
        }
        // The engine gives an item by its name only, so these are read from the whole, in its order.
        let text = self.render()?;
        let mut zones = vec![];
        for part in children(&text).filter(|p| p.starts_with(b"(zone")) {
            let n = sexpr::parse(std::str::from_utf8(part).map_err(|e| e.to_string())?).map_err(|e| format!("Zone: {e}"))?;
            if board_edits::identity(&n).is_none() {
                zones.push(n);
            }
        }
        if zones.len() != ids.len() {
            return Err("The teardrops are not those of the file".into());
        }
        Ok(ids.into_iter().zip(zones).filter(|(_, n)| is_drop(n)).collect())
    }
    /// One step, with these for all teardrops there are.
    pub(super) fn commit_with_drops(&mut self, actor: &str, label: &str, mut batch: Batch, drops: Option<Vec<Sexpr>>) -> R<Vec<u64>> {
        let Some(drops) = drops else { return self.commit_batch(actor, label, batch) };
        let key = |n: &Sexpr| board_edits::identity(n).and_then(|i| uuid_words(&i.arg(0))).ok_or("The item has no UUID");
        let mut keys = batch.put.iter().map(key).collect::<Result<Vec<_>, _>>()?;
        keys.push(sections::section_id("teardrops")?);
        batch.put.push(list("teardrops", drops));
        self.commit_keyed(actor, label, batch, keys, sections::board_item)
    }
    /// Takes away these, of which some are teardrops without a name.
    pub(super) fn delete_drops(&mut self, actor: &str, ids: &[u64]) -> R<Vec<u64>> {
        let all: HashSet<u64> = ids.iter().copied().collect();
        let (gone, stay): (Vec<_>, Vec<_>) = self.made_drops()?.into_iter().partition(|d| all.contains(&d.0));
        let named: Vec<u64> = ids.iter().copied().filter(|id| !gone.iter().any(|d| d.0 == *id)).collect();
        let mut batch = Batch::default();
        for id in self.groups.deletion(&named) {
            batch.gone.push(self.get(id)?);
        }
        self.commit_with_drops(actor, "Delete", batch, Some(stay.into_iter().map(|d| d.1).collect()))
    }

    /// Before a board's transaction is committed: those teardrops that its edits reach are made again in it,
    /// as KiCad does with every edit, and the rest stay. An engine that cannot leaves them to the next fill.
    pub(super) fn stage_drops(&mut self, tx: u64) -> R<()> {
        if self.kind != KB_DOC_BOARD {
            return Ok(());
        }
        let beside = |e: &str| std::fs::read_to_string(self.folder.join(format!("{}.{e}", self.project))).unwrap_or_default();
        let question = serde_json::json!({ "tx": tx, "base_seq": self.rev, "project": beside("kicad_pro"), "dru": beside("kicad_dru") });
        let (op, bytes) = ("StageTeardrops", serde_json::to_vec(&question).map_err(|e| e.to_string())?);
        let mut unknown = false;
        let reply = read(256, |p, n, r| {
            let code = unsafe { api().kb_doc_engine_dispatch(self.h, op.as_ptr(), op.len(), bytes.as_ptr(), bytes.len(), p, n, r) };
            unknown = code == KB_E_NOT_FOUND;
            code
        });
        if unknown { Ok(()) } else { reply.map(|_| ()).map_err(|e| format!("Teardrops: {e}")) }
    }

    /// Puts the teardrops of a refill, `made`, into the batch in place of all there are.
    pub(super) fn put_drops(&mut self, made: &[String], batch: &mut Batch, keys: &mut Vec<(u64, u64)>) -> R<()> {
        for t in self.items.iter().filter(|t| t.kind == KB_ITEM_ZONE && t.parent == KB_NONE && t.uuid_hi | t.uuid_lo != 0) {
            if is_drop(&self.expression(*t)?) {
                batch.gone.push(*t);
            }
        }
        let mut drops = made.iter().map(|s| sexpr::parse(s).map_err(|e| format!("Teardrop: {e}"))).collect::<R<Vec<_>>>()?;
        self.prepare_zones(&mut drops)?;
        let all = list("teardrops", drops);
        // The file's own have no names to compare by, so the first refill always writes them.
        if self.section("teardrops").is_ok_and(|now| now == all) {
            return Ok(());
        }
        keys.push(sections::section_id("teardrops")?);
        batch.put.push(all);
        Ok(())
    }
}
/// The lists in the one list that a file is.
fn children(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let (mut at, mut depth, mut start) = (0, 0, 0);
    std::iter::from_fn(move || {
        while let Some(&c) = text.get(at) {
            at += 1;
            match c {
                b'"' => while let Some(&c) = text.get(at) {
                    at += if c == b'\\' { 2 } else { 1 };
                    if c == b'"' {
                        break;
                    }
                },
                b'(' => {
                    depth += 1;
                    if depth == 2 {
                        start = at - 1;
                    }
                }
                b')' => {
                    depth -= 1;
                    if depth == 1 {
                        return Some(&text[start..at]);
                    }
                }
                _ => {}
            }
        }
        None
    })
}
fn is_drop(n: &Sexpr) -> bool {
    n.key() == "zone" && n.get("attr").is_some_and(|a| a.get("teardrop").is_some())
}
fn check(v: &Values) -> R<()> {
    if [v.length, v.width, v.limit].into_iter().flatten().any(|s| !(0. ..=1.).contains(&s)) {
        return Err("These shares are from 0 to 100 %".into());
    }
    if [v.longest, v.widest].into_iter().flatten().any(|l| !(0. ..=1000.).contains(&l)) {
        return Err("These lengths are from 0 to 1000 mm".into());
    }
    Ok(())
}

const NAMES: [&str; 8] = [
    "Teardrops", "Teardrop best length", "Teardrop maximum length", "Teardrop best width", "Teardrop maximum width",
    "Teardrop track width limit", "Teardrop curved edges", "Teardrop spans two tracks",
];
/// Those of a via or a pad, for the inspector.
pub(super) fn properties(n: &Sexpr) -> Vec<(String, String)> {
    if !matches!(n.key(), "via" | "pad") {
        return vec![];
    }
    let s = Style::read(n);
    let flag = |on| if on { "yes" } else { "no" }.to_owned();
    let share = |v: f64| format!("{} %", num(v * 100.).text());
    let long = |v: f64| num(v).text();
    let all = [flag(s.on), share(s.length), long(s.longest), share(s.width), long(s.widest), share(s.limit), flag(s.curved), flag(s.two_tracks)];
    NAMES.iter().map(|n| n.to_string()).zip(all).take(if s.on { NAMES.len() } else { 1 }).collect()
}
pub(super) fn set(n: &mut Sexpr, key: &str, value: &str) -> R<bool> {
    let Some(at) = NAMES.iter().position(|k| *k == key).filter(|_| matches!(n.key(), "via" | "pad")) else { return Ok(false) };
    let mut s = Style::read(n);
    match at {
        0 => s.on = board_edits::yes(value)?,
        1 => s.length = share(value)?,
        2 => s.longest = board_edits::length(value)?,
        3 => s.width = share(value)?,
        4 => s.widest = board_edits::length(value)?,
        5 => s.limit = share(value)?,
        6 => s.curved = board_edits::yes(value)?,
        _ => s.two_tracks = board_edits::yes(value)?,
    }
    if s.longest < 0. || s.widest < 0. {
        return Err("It cannot be below zero".into());
    }
    s.write(n);
    Ok(true)
}
/// A percentage as a share.
pub fn share(text: &str) -> R<f64> {
    let figure = text.trim().trim_end_matches('%').trim_end();
    let v = figure.replace(',', ".").parse::<f64>().ok().filter(|v| (0. ..=100.).contains(v));
    v.map(|v| (v * 1e6).round() / 1e8).ok_or_else(|| format!("{text} is not from 0 to 100 %"))
}

#[cfg(test)]
#[path = "teardrops_tests.rs"]
mod tests;
