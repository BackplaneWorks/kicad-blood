//! One pad of a footprint on the board as `KiCad`'s Pad Properties has it, and putting its settings
//! on the pads like it. Only what changed is written, in the place where `KiCad` writes it.
use super::board_edits::{self, Batch};
use super::padstack::{all as stack_of, all_mut as stack, put_offset, set_mode};
pub use super::padstack::{FINISHES, Finish, INNER, MODES, Machining};
pub(crate) use super::padstack::choices as via_choices;
use super::teardrops::Style;
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use serde::{Deserialize, Serialize};

pub use super::pad_pieces::rows::choices as pad_choices;

/// The word in the file, what a person reads, whether it has a hole, and whether it joins a net.
pub const KINDS: [(&str, &str, bool, bool); 6] = [
    ("thru_hole", "Through hole", true, true),
    ("smd", "SMD", false, true),
    ("connect", "Edge connector", false, true),
    ("np_thru_hole", "Mechanical hole, not plated", true, false),
    ("smd", "SMD aperture, without copper", false, false),
    ("non_component", "Not of a component", false, true),
];
pub const THROUGH: usize = 0;
pub const SMD: usize = 1;
pub const EDGE: usize = 2;
pub const HOLE: usize = 3;
pub const APERTURE: usize = 4;
pub const FREE: usize = 5;

pub const SHAPES: [&str; 9] = ["circle", "oval", "rectangle", "trapezoid", "rounded rectangle", "chamfered rectangle", "chamfered and rounded", "custom, round base",
    "custom, rectangular base"];
const SHAPE_WORDS: [&str; 9] = ["circle", "oval", "rect", "trapezoid", "roundrect", "roundrect", "roundrect", "custom", "custom"];
pub const CIRCLE: usize = 0;
pub const OVAL: usize = 1;
pub const RECT: usize = 2;
pub const TRAPEZOID: usize = 3;
pub const ROUNDED: usize = 4;
pub const CHAMFERED: usize = 5;
pub const MIXED: usize = 6;
/// What is drawn in the footprint editor joins a base, which is a circle here and a rectangle in the next.
pub const CUSTOM: usize = 7;
pub const CUSTOM_RECT: usize = 8;
/// As wide as it is high.
pub fn round(shape: usize) -> bool {
    matches!(shape, CIRCLE | CUSTOM)
}
pub fn custom(shape: usize) -> bool {
    shape >= CUSTOM
}
/// `PADSTACK::DefaultThermalSpokeAngleForShape`.
pub fn usual_spoke_angle(shape: usize) -> f64 {
    if round(shape) { 45. } else { 90. }
}

pub const CORNERS: [&str; 4] = ["top_left", "top_right", "bottom_left", "bottom_right"];
pub const PROPERTIES: [(&str, &str); 9] = [
    ("", "none"),
    ("pad_prop_bga", "BGA pad"),
    ("pad_prop_fiducial_loc", "fiducial, of the footprint"),
    ("pad_prop_fiducial_glob", "fiducial, of the board"),
    ("pad_prop_testpoint", "test point"),
    ("pad_prop_heatsink", "heat sink"),
    ("pad_prop_castellated", "castellated"),
    ("pad_prop_mechanical", "mechanical"),
    ("pad_prop_pressfit", "press fit"),
];
pub const SIMULATED: [&str; 3] = ["none", "source", "sink"];
/// What it may lie on besides copper, in the order in which `KiCad` numbers them.
pub const OTHERS: [&str; 11] =
    ["F.Mask", "B.Mask", "F.SilkS", "B.SilkS", "F.Adhes", "B.Adhes", "F.Paste", "B.Paste", "Dwgs.User", "Eco1.User", "Eco2.User"];
/// How it joins a zone, by the number in the file.
pub const JOINS: [&str; 4] = ["not at all", "thermal spokes", "solid", "thermal spokes for holes only"];

pub const ALL: &str = "all copper layers";
pub const ENDS: &str = "front, back and connected layers";
pub const USED: &str = "connected layers only";
pub const NONE: &str = "none";
pub const BOTH: &str = "F.Cu and B.Cu";

/// Everything in mm and degrees; shares are from 0 to 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub number: String,
    pub net: String,
    pub kind: usize,
    pub shape: usize,
    /// On the board.
    pub at: XY,
    /// Beside the footprint's.
    pub angle: f64,
    pub size: XY,
    /// The copper from the hole.
    pub offset: XY,
    pub delta: XY,
    pub radius: f64,
    pub chamfer: f64,
    pub corners: [bool; 4],
    /// Something is drawn on the base of a custom one.
    #[serde(default)]
    pub drawn: bool,
    pub slot: bool,
    pub hole: XY,
    pub die: f64,
    /// In ps.
    pub delay: f64,
    pub property: usize,
    pub simulated: usize,
    /// One of `coppers`, or the names as they are when none of these fits.
    pub copper: String,
    pub others: [bool; 11],
    pub clearance: Option<f64>,
    pub mask: Option<f64>,
    pub paste: Option<f64>,
    pub paste_share: Option<f64>,
    pub join: Option<usize>,
    pub gap: Option<f64>,
    pub spoke: Option<f64>,
    pub spoke_angle: f64,
    /// Zones keep away from the hull of a custom shape, not from its outline.
    pub hull: bool,
    pub drops: Style,
    /// One of `MODES`, and then the copper of the other layers. Its own is that of the front.
    pub stack: usize,
    pub layers: Vec<(String, Face)>,
    pub machining: Machining,
}

/// The copper on one layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub shape: usize,
    pub size: XY,
    pub offset: XY,
    pub delta: XY,
    pub radius: f64,
    pub chamfer: f64,
    pub corners: [bool; 4],
    #[serde(default)]
    pub drawn: bool,
}
impl Face {
    /// `n` is a pad or a layer of its stack.
    fn read(n: &Sexpr) -> Self {
        let of = |key: &str| n.get(key).and_then(|v| v.num(0));
        let pad = n.key() == "pad";
        let word = if pad { n.arg(2) } else { n.get("shape").map_or(String::new(), |s| s.arg(0)) };
        let corners = n.get("chamfer").map(|c| CORNERS.map(|k| c.items()[1..].iter().any(|i| i.text() == k))).unwrap_or_default();
        let radius = of("roundrect_rratio").unwrap_or(0.25);
        Self {
            shape: match SHAPE_WORDS.iter().position(|s| *s == word).unwrap_or(CUSTOM) {
                ROUNDED if n.get("chamfer").is_some() => if radius > 0. { MIXED } else { CHAMFERED },
                CUSTOM if n.at(&["options", "anchor"]).is_some_and(|a| a.arg(0) == "rect") => CUSTOM_RECT,
                s => s,
            },
            size: n.xy("size").unwrap_or_default(),
            offset: if pad { n.get("drill").and_then(|d| d.xy("offset")) } else { n.xy("offset") }.unwrap_or_default(),
            delta: n.xy("rect_delta").unwrap_or_default(),
            radius,
            chamfer: of("chamfer_ratio").unwrap_or(0.2),
            corners,
            drawn: n.get("primitives").is_some_and(|p| p.items().len() > 1),
        }
    }
    /// Without what its shape does not have.
    fn tidied(&self) -> Self {
        let mut new = self.clone();
        if round(new.shape) {
            new.size[1] = new.size[0];
        }
        if new.shape == CHAMFERED {
            new.radius = 0.;
        }
        if new.shape != TRAPEZOID {
            new.delta = [0.; 2];
        }
        new.drawn &= custom(new.shape);
        new
    }
    /// Changes `n`, which was `was`, into this.
    fn write(&self, was: &Self, n: &mut Sexpr, place: &Place, rel_angle: f64) {
        let now = self;
        let pad = n.key() == "pad";
        let order: &[&str] = if pad { &ORDER } else { &IN_LAYER };
        if now.shape != was.shape {
            let word = atom(SHAPE_WORDS[now.shape]);
            if pad { n.items_mut()[3] = word } else { put(n, order, "shape", Some(list("shape", [word]))) }
            if !custom(now.shape) {
                put(n, order, "options", None);
                put(n, order, "primitives", None);
            } else if n.get("primitives").is_none() {
                put(n, order, "primitives", Some(list("primitives", [])));
            }
        }
        if now.size != was.size || place.size_scale(now.shape, rel_angle) != place.size_scale(was.shape, rel_angle) {
            let size = Place::unscale_xy(now.size, place.size_scale(now.shape, rel_angle));
            put(n, order, "size", Some(list("size", size.map(num))));
        }
        let some = |key: &str, v: XY| (v != [0.; 2]).then(|| list(key, v.map(num)));
        if now.delta != was.delta {
            put(n, order, "rect_delta", some("rect_delta", now.delta));
        }
        if now.offset != was.offset {
            let offset = Place::unscale_xy(now.offset, place.child_scale(rel_angle));
            let new = some("offset", offset);
            if pad { put_offset(n, new) } else { put(n, order, "offset", new) }
        }
        if (now.shape, now.radius, now.chamfer, now.corners) != (was.shape, was.radius, was.chamfer, was.corners) {
            let cut = matches!(now.shape, CHAMFERED | MIXED);
            put(n, order, "roundrect_rratio", (cut || now.shape == ROUNDED).then(|| list("roundrect_rratio", [num(now.radius)])));
            put(n, order, "chamfer_ratio", cut.then(|| list("chamfer_ratio", [num(now.chamfer)])));
            put(n, order, "chamfer", cut.then(|| list("chamfer", CORNERS.iter().zip(now.corners).filter(|c| c.1).map(|c| atom(c.0)))));
        }
    }
    fn check(&self) -> R<()> {
        let [w, h] = self.size;
        for x in [w, h, self.offset[0], self.offset[1]] {
            units(x)?;
        }
        let wrong = |is: bool, what: &str| if is { Err(what.to_owned()) } else { Ok(()) };
        wrong(!self.drawn && (w <= 0. || h <= 0.), "The pad must have a size")?;
        wrong(matches!(self.shape, ROUNDED | MIXED) && !(0. ..=0.5).contains(&self.radius), "The corner radius is from 0 to 50 % of the shorter side")?;
        wrong(matches!(self.shape, CHAMFERED | MIXED) && !(0. ..=0.5).contains(&self.chamfer), "The chamfer is from 0 to 50 % of the shorter side")?;
        wrong(self.delta[0].abs() > h || self.delta[1].abs() > w, "The trapezoid is too slanted for its size")?;
        wrong(self.delta[0] != 0. && self.delta[1] != 0., "A trapezoid slants one way only")
    }
}

/// Where the copper of a pad lies, in mm and degrees of the board, or of the footprint in a library.
#[derive(Clone, Debug, PartialEq)]
pub struct Copper {
    pub at: XY,
    pub angle: f64,
    /// Each that differs, with the layer it is seen on. Without copper that is the paste or mask.
    pub faces: Vec<(String, Face)>,
}
impl Copper {
    fn read(n: &Sexpr, place: &Place, copper: &[String]) -> Self {
        let look = Look::read(n, place, copper);
        let on = names(n);
        let first = copper.iter().find(|l| covers(&on, l)).cloned().or_else(|| Some(on.first()?.replacen("*.", "F.", 1).replacen("F&B.", "F.", 1)));
        let mut faces = vec![(first.unwrap_or_default(), look.face(0))];
        for (name, face) in &look.layers {
            let name = if name == INNER { copper.get(1).filter(|_| copper.len() > 2) } else { Some(name) };
            faces.extend(name.map(|l| (l.clone(), face.clone())));
        }
        Self { at: look.at, angle: look.angle + place.turn, faces }
    }
}
/// Of a pad in a footprint file.
pub fn copper_in_library(n: &Sexpr) -> Copper {
    Copper::read(n, &Place { at: [0.; 2], turn: 0., scale: [1.; 2] }, &["F.Cu", "B.Cu"].map(str::to_owned))
}

/// Which pads get the settings too: those of all footprints of the kind or of this one, that were
/// like this pad in what is ticked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Push {
    pub everywhere: bool,
    pub shape: bool,
    pub size: bool,
    pub angle: bool,
    pub layers: bool,
    pub kind: bool,
}

/// The copper that a pad of this kind can have.
pub fn coppers(kind: usize, copper: &[String]) -> Vec<String> {
    let all: &[&str] = match kind {
        THROUGH => &[ALL, ENDS, USED, NONE],
        SMD | EDGE => &["F.Cu", "B.Cu"],
        HOLE => &[BOTH, "F.Cu", "B.Cu", NONE],
        APERTURE => &[NONE],
        _ => return copper.to_vec(),
    };
    all.iter().map(|s| s.to_string()).collect()
}

/// In a file, in this order.
pub(super) const ORDER: [&str; 36] = [
    "at", "size", "rect_delta", "drill", "backdrill", "tertiary_drill", "front_post_machining", "back_post_machining", "property",
    "sim_electrical_type", "layers", "remove_unused_layers", "keep_end_layers", "zone_layer_connections", "roundrect_rratio", "chamfer_ratio",
    "chamfer", "net", "pinfunction", "pintype", "die_length", "die_delay", "solder_mask_margin", "solder_paste_margin",
    "solder_paste_margin_ratio", "clearance", "zone_connect", "thermal_bridge_width", "thermal_bridge_angle", "thermal_gap", "options",
    "primitives", "teardrops", "tenting", "uuid", "padstack",
];
/// And of one layer of a stack.
pub(super) const IN_LAYER: [&str; 14] = [
    "shape", "size", "rect_delta", "offset", "roundrect_rratio", "chamfer_ratio", "chamfer", "options", "primitives", "thermal_bridge_angle",
    "thermal_gap", "thermal_bridge_width", "clearance", "zone_connect",
];
/// What stays the pad's own when it takes the settings of another.
const OWN: [&str; 10] =
    ["net", "pinfunction", "pintype", "die_length", "die_delay", "uuid", "tstamp", "sim_electrical_type", "zone_layer_connections", "at"];

/// `None` takes it away.
pub(super) fn put(n: &mut Sexpr, order: &[&str], key: &str, new: Option<Sexpr>) {
    let Some(new) = new else {
        n.items_mut().retain(|c| c.key() != key);
        return;
    };
    if let Some(old) = n.get_mut(key) {
        *old = new;
        return;
    }
    let rank = |k: &str| order.iter().position(|o| *o == k);
    let own = rank(key);
    let after = n.items().iter().skip(1).position(|c| !c.key().is_empty() && (rank(c.key()) > own || c.key() == "tstamp"));
    let at = after.map_or(n.items().len(), |i| i + 1);
    n.items_mut().insert(at, new);
}

fn names(n: &Sexpr) -> Vec<String> {
    n.get("layers").map_or(vec![], |l| l.items()[1..].iter().map(Sexpr::text).collect())
}
/// Whether these names, some for several, stand for this layer.
fn covers(names: &[String], layer: &str) -> bool {
    names.iter().any(|n| n == layer || n.split_once('.').is_some_and(|(side, kind)| {
        layer.split_once('.').is_some_and(|(on, k)| k == kind && (side == "*" || side == "F&B" && matches!(on, "F" | "B")))
    }))
}
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 5e-7
}
fn rounded(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}
pub(super) fn turned(a: f64) -> f64 {
    let a = rounded(a).rem_euclid(360.);
    if a > 180. { a - 360. } else { a }
}

/// As `KiCad` writes that of a pad.
fn whole(a: f64) -> f64 {
    let a = rounded(rounded(a).rem_euclid(360.));
    if a >= 360. { 0. } else { a }
}

/// Where a footprint lies.
pub(super) struct Place {
    at: XY,
    pub(super) turn: f64,
    scale: XY,
}
impl Place {
    pub(super) fn of(fp: &Sexpr) -> R<Self> {
        let new = fp.get("transform");
        let scale = new.and_then(|t| t.xy("scale")).unwrap_or([1.; 2]);
        if scale[0].abs() < 1e-9 || scale[1].abs() < 1e-9 {
            return Err("This footprint has a zero scale".into());
        }
        Ok(Self {
            at: new.and_then(|t| t.xy("translate")).or_else(|| fp.xy("at")).unwrap_or_default(),
            turn: new.map_or_else(|| fp.get("at")?.num(2), |t| t.get("rotate")?.num(0)).unwrap_or(0.),
            scale,
        })
    }
    fn is_unit(&self) -> bool {
        same(self.scale[0], 1.) && same(self.scale[1], 1.)
    }
    pub(super) fn out(&self, [x, y]: XY) -> XY {
        let [x, y] = [x * self.scale[0], y * self.scale[1]];
        let (s, c) = self.turn.to_radians().sin_cos();
        [self.at[0] + x * c + y * s, self.at[1] - x * s + y * c].map(rounded)
    }
    pub(super) fn into(&self, p: XY) -> XY {
        let (s, c) = self.turn.to_radians().sin_cos();
        let [x, y] = [p[0] - self.at[0], p[1] - self.at[1]];
        [(x * c - y * s) / self.scale[0], (x * s + y * c) / self.scale[1]].map(rounded)
    }
    /// KiCad `scaleInChildFrame`: conjugates the footprint scale by the pad's relative orientation.
    fn child_scale(&self, rel_angle: f64) -> XY {
        if self.is_unit() {
            return [1.; 2];
        }
        let (s, c) = rel_angle.to_radians().sin_cos();
        let (sx, sy) = (self.scale[0].abs(), self.scale[1].abs());
        [sx * c * c + sy * s * s, sx * s * s + sy * c * c]
    }
    /// KiCad `derivePadBoardSize`: circular pads use the uniform mean of `|sx|` and `|sy|`.
    fn size_scale(&self, shape: usize, rel_angle: f64) -> XY {
        if self.is_unit() {
            return [1.; 2];
        }
        if shape == CIRCLE {
            [(self.scale[0].abs() + self.scale[1].abs()) * 0.5; 2]
        } else {
            self.child_scale(rel_angle)
        }
    }
    /// KiCad `derivePadBoardDrill`: circular drills use the uniform mean; oval drills use the pad frame.
    fn drill_scale(&self, slot: bool, rel_angle: f64) -> XY {
        if self.is_unit() {
            return [1.; 2];
        }
        if !slot {
            [(self.scale[0].abs() + self.scale[1].abs()) * 0.5; 2]
        } else {
            self.child_scale(rel_angle)
        }
    }
    fn scale_xy(v: XY, k: XY) -> XY {
        if k == [1.; 2] { v } else { [rounded(v[0] * k[0]), rounded(v[1] * k[1])] }
    }
    fn unscale_xy(v: XY, k: XY) -> XY {
        if k == [1.; 2] { v } else { [rounded(v[0] / k[0]), rounded(v[1] / k[1])] }
    }
    fn board_face(&self, f: Face, rel_angle: f64) -> Face {
        if self.is_unit() {
            return f;
        }
        let ks = self.size_scale(f.shape, rel_angle);
        let ko = self.child_scale(rel_angle);
        Face { size: Self::scale_xy(f.size, ks), offset: Self::scale_xy(f.offset, ko), ..f }
    }
}

impl Look {
    pub(super) fn read(n: &Sexpr, place: &Place, copper: &[String]) -> Self {
        let of = |key: &str| n.get(key).and_then(|v| v.num(0));
        let layers = names(n);
        let outer = ["F.Cu", "B.Cu"].map(|l| covers(&layers, l));
        let metal: Vec<String> = copper.iter().filter(|l| covers(&layers, l)).cloned().collect();
        let kind = match n.arg(1).as_str() {
            "smd" | "connect" if metal.is_empty() => APERTURE,
            word => KINDS.iter().position(|k| k.0 == word).unwrap_or(SMD),
        };
        let angle = turned(n.get("at").and_then(|a| a.num(2)).unwrap_or(0.) - place.turn);
        let Face { shape, size, offset, delta, radius, chamfer, corners, drawn } = place.board_face(Face::read(n), angle);
        let drill = n.get("drill");
        let slot = drill.is_some_and(|d| d.arg(0) == "oval");
        let bore = |i: usize| drill.and_then(|d| d.num(i + usize::from(slot)));
        let unused = n.flag("remove_unused_layers");
        let named = match kind {
            _ if metal.is_empty() => NONE.to_owned(),
            THROUGH if metal.len() < copper.len() => metal.join(" "),
            THROUGH if !unused => ALL.into(),
            THROUGH => if n.flag("keep_end_layers") { ENDS } else { USED }.into(),
            HOLE if outer == [true; 2] => BOTH.into(),
            _ => metal.join(" "),
        };
        Self {
            number: n.arg(0),
            net: n.get("net").and_then(|n| n.items().get(1..)?.last().map(Sexpr::text)).unwrap_or_default(),
            kind,
            shape,
            at: place.out(n.xy("at").unwrap_or_default()),
            angle,
            size,
            offset,
            delta,
            radius,
            chamfer,
            corners,
            drawn,
            slot,
            hole: bore(0).map_or([0.; 2], |x| Place::scale_xy([x, bore(1).unwrap_or(x)], place.drill_scale(slot, angle))),
            die: of("die_length").unwrap_or(0.),
            delay: of("die_delay").unwrap_or(0.),
            property: n.get("property").and_then(|p| PROPERTIES.iter().position(|k| k.0 == p.arg(0))).unwrap_or(0),
            simulated: n.get("sim_electrical_type").and_then(|p| SIMULATED.iter().position(|k| *k == p.arg(0))).unwrap_or(0),
            copper: named,
            others: OTHERS.map(|l| covers(&layers, l)),
            clearance: of("clearance"),
            mask: of("solder_mask_margin"),
            paste: of("solder_paste_margin"),
            paste_share: of("solder_paste_margin_ratio"),
            join: of("zone_connect").map(|v| v as usize).filter(|v| *v < JOINS.len()),
            gap: of("thermal_gap"),
            spoke: of("thermal_bridge_width"),
            spoke_angle: of("thermal_bridge_angle").unwrap_or_else(|| usual_spoke_angle(shape)),
            hull: n.at(&["options", "clearance"]).is_some_and(|c| c.arg(0) == "convexhull"),
            drops: Style::read(n),
            stack: super::padstack::mode(n),
            layers: stack_of(n).filter(|l| l.arg(0) != "F.Cu").map(|l| (l.arg(0), place.board_face(Face::read(l), angle))).collect(),
            machining: Machining::read(n),
        }
    }

    /// The copper of the front, or of the layer of its stack before this place.
    pub fn face(&self, at: usize) -> Face {
        match at.checked_sub(1).and_then(|i| self.layers.get(i)) {
            Some(l) => l.1.clone(),
            None => Face {
                shape: self.shape, size: self.size, offset: self.offset, delta: self.delta, radius: self.radius, chamfer: self.chamfer, corners: self.corners,
                drawn: self.drawn,
            },
        }
    }
    pub fn set_face(&mut self, at: usize, f: Face) {
        match at.checked_sub(1).and_then(|i| self.layers.get_mut(i)) {
            Some(l) => l.1 = f,
            None => Face {
                shape: self.shape, size: self.size, offset: self.offset, delta: self.delta, radius: self.radius, chamfer: self.chamfer, corners: self.corners,
                drawn: self.drawn,
            } = f,
        }
    }
    /// With another mode of stack. A new layer is like the inner ones were, or else like the front.
    pub fn stacked(&self, mode: usize, copper: &[String]) -> Self {
        let old = |w: &str| self.layers.iter().find(|l| l.0 == w).map(|l| l.1.clone());
        let new = |name: String| {
            let face = old(&name).or_else(|| old(INNER)).unwrap_or_else(|| self.face(0));
            (name, face)
        };
        Self { stack: mode, layers: super::padstack::layers(mode, copper).into_iter().map(new).collect(), ..self.clone() }
    }

    /// With another kind, and what `KiCad` gives a pad of that kind. `back` for a part on the back.
    pub fn of_kind(&self, kind: usize, back: bool) -> Self {
        let mut new = Self { kind, ..self.clone() };
        let on: &[&str] = match kind {
            THROUGH | HOLE => &["F.Mask", "B.Mask"],
            SMD => &["F.Mask", "F.Paste"],
            EDGE => &["F.Mask"],
            APERTURE => &["F.Paste"],
            _ => &[],
        };
        let side = |l: &str| if back { l.replacen("F.", "B.", 1) } else { l.to_owned() };
        let paired = matches!(kind, THROUGH | HOLE);
        new.others = OTHERS.map(|l| on.iter().any(|o| if paired { *o == l } else { side(o) == l }));
        new.copper = match kind {
            THROUGH => ALL.into(),
            HOLE => BOTH.into(),
            APERTURE => NONE.into(),
            _ => side("F.Cu"),
        };
        if !KINDS[kind].2 {
            (new.hole, new.slot) = ([0.; 2], false);
            new.machining = Machining::default();
        } else if new.hole[0] <= 0. {
            new.hole = [0.8; 2];
        }
        if kind != THROUGH {
            (new.stack, new.layers) = (0, vec![]);
            new.machining.drills = [None, None];
        }
        if !KINDS[kind].3 {
            (new.number, new.net, new.die, new.delay) = (String::new(), String::new(), 0., 0.);
        }
        new
    }

    /// As it is written: without what its kind and shape do not have.
    fn tidied(&self) -> Self {
        let mut new = self.clone();
        for i in 0..=new.layers.len() {
            new.set_face(i, new.face(i).tidied());
        }
        // Each custom layer has it in the file, but KiCad reads only that of the front.
        new.hull &= custom(new.shape);
        if !new.slot {
            new.hole[1] = new.hole[0];
        }
        if new.kind == HOLE {
            (new.number, new.net) = (String::new(), String::new());
        }
        new
    }

    /// `PAD_UTILS::CheckPad`: what is wrong with it is an error, what is only odd is told.
    pub fn check(&self) -> R<Vec<&'static str>> {
        let v = self.tidied();
        let [w, h] = v.size;
        let metal = v.copper != NONE;
        let holed = v.hole[0] > 0.;
        let outer = v.kind != FREE || v.copper.split(' ').any(|l| matches!(l, "F.Cu" | "B.Cu"));
        let limits = [v.at[0], v.at[1], v.hole[0], v.hole[1], v.die];
        for x in limits.into_iter().chain([v.clearance, v.mask, v.paste, v.gap, v.spoke].into_iter().flatten()) {
            units(x)?;
        }
        let wrong = |is: bool, what: &str| if is { Err(what.to_owned()) } else { Ok(()) };
        v.face(0).check()?;
        for (name, f) in &v.layers {
            f.check().map_err(|e| format!("{}: {e}", if name == INNER { "Inner layers" } else { name }))?;
        }
        wrong(KINDS[v.kind].2 && (v.hole[0] <= 0. || v.hole[1] <= 0.), "A pad of this type needs a hole")?;
        wrong(!KINDS[v.kind].2 && holed, "A pad of this type has no hole")?;
        wrong([v.gap, v.spoke].into_iter().flatten().any(|x| x < 0.), "The gap and the spokes of a thermal cannot be below zero")?;
        wrong(v.die < 0. || v.delay < 0., "The length in the package cannot be below zero")?;
        wrong(v.kind == FREE && !metal, "A pad of this type needs a copper layer")?;
        wrong(v.kind == FREE && !outer && ["F.Mask", "B.Mask", "F.Paste", "B.Paste"].iter().any(|l| v.on(l)), "A pad on an inner layer has no mask or paste")?;

        let mut odd = vec![];
        let mut say = |is: bool, what| if is { odd.push(what) };
        let least = w.min(h);
        // What is drawn on a base may be anywhere.
        if holed && metal && !v.drawn {
            // Exact for a round one; the corners of others may still be cut.
            let over = |i: usize| v.offset[i].abs() + v.hole[i] / 2. > v.size[i] / 2. + 1e-9;
            let gone = v.kind == THROUGH && v.hole[0] >= w && v.hole[1] >= h;
            say(gone, "the hole leaves no copper");
            say(v.kind == THROUGH && !gone && (over(0) || over(1)), "the hole reaches out of the copper");
        }
        say(v.kind == THROUGH && !metal, "a plated hole usually has copper on an outer layer");
        say(v.clearance.is_some_and(|c| c < 0.), "a clearance below zero does nothing");
        say(!v.drawn && v.mask.is_some_and(|m| m < 0. && -m > least), "the mask expansion closes the mask");
        let paste = v.paste.unwrap_or(0.);
        say(!v.drawn && [w, h].iter().any(|s| s + paste + s * v.paste_share.unwrap_or(0.) <= 0.), "no paste is left");
        if matches!(v.kind, SMD | EDGE | FREE) {
            let cross = |what: [&str; 2]| v.copper == "F.Cu" && v.on(what[1]) || v.copper == "B.Cu" && v.on(what[0]);
            say(cross(["F.Mask", "B.Mask"]), "its mask is on the other side");
            say(cross(["F.Paste", "B.Paste"]), "its paste is on the other side");
        }
        say(v.kind == EDGE && (v.on("F.Paste") || v.on("B.Paste")), "a connector's edge usually has no paste");
        let plated = v.kind != HOLE;
        match PROPERTIES[v.property].0 {
            "pad_prop_bga" => say(v.kind != SMD, "BGA pads are SMD"),
            "pad_prop_castellated" => say(v.kind != THROUGH, "castellated pads are usually plated holes"),
            "pad_prop_mechanical" => say(v.kind != THROUGH, "mechanical pads are usually plated holes"),
            "pad_prop_pressfit" => say(v.kind != THROUGH || v.slot && !same(v.hole[0], v.hole[1]), "press-fit pads are usually plated round holes"),
            "" => {}
            _ => say(!plated, "pads with this use are usually plated"),
        }
        Ok(odd)
    }
    pub fn on(&self, layer: &str) -> bool {
        OTHERS.iter().position(|l| *l == layer).is_some_and(|i| self.others[i])
    }

    /// The names in the file, in `KiCad`'s order. Layers that the form does not show stay.
    fn layers(&self, n: &Sexpr, copper: &[String]) -> Sexpr {
        let before = names(n);
        let mut metal: Vec<String> = match self.copper.as_str() {
            ALL | ENDS | USED => copper.to_vec(),
            BOTH => vec!["F.Cu".into(), "B.Cu".into()],
            NONE => vec![],
            some => some.split(' ').map(str::to_owned).collect(),
        };
        let mut out: Vec<String> = vec![];
        // So it writes both outer layers of a pad, too.
        if metal.len() == copper.len() || metal == ["F.Cu", "B.Cu"] {
            out.push("*.Cu".into());
            metal.clear();
        }
        let kept: Vec<String> = before.iter().filter(|l| !l.ends_with(".Cu")).filter(|l| {
            let (side, kind) = l.split_once('.').unwrap_or(("", l));
            !OTHERS.contains(&l.as_str()) && !(matches!(side, "*" | "F&B") && OTHERS.contains(&format!("F.{kind}").as_str()))
        }).cloned().collect();
        for kind in ["Adhes", "Paste", "SilkS", "Mask"] {
            if self.on(&format!("F.{kind}")) && self.on(&format!("B.{kind}")) {
                out.push(format!("*.{kind}"));
            }
        }
        out.extend(kept.iter().filter(|l| l.starts_with('*')).cloned());
        let single = |l: &str| match l.split_once('.') {
            Some((side @ ("F" | "B"), kind)) => !self.on(&format!("{}.{kind}", if side == "F" { "B" } else { "F" })),
            _ => true,
        };
        // As it numbers them: copper on even numbers from the front, the others between.
        let mut rest: Vec<(usize, String)> = metal.into_iter().map(|l| (match l.as_str() { "F.Cu" => 0, "B.Cu" => 2, _ => 2 + 2 * board_edits::depth(&l) }, l)).collect();
        const NUMBERS: [usize; 11] = [1, 3, 5, 7, 9, 11, 13, 15, 17, 21, 23];
        rest.extend(OTHERS.iter().zip(NUMBERS).zip(self.others).filter(|((l, _), on)| *on && single(l)).map(|((l, i), _)| (i, l.to_string())));
        rest.sort();
        out.extend(rest.into_iter().map(|r| r.1));
        out.extend(kept.into_iter().filter(|l| !l.starts_with('*')));
        list("layers", out.iter().map(|l| quote(l)))
    }

    /// The base of a custom pad or of a layer of its stack, and what zones keep away from.
    fn base(&self, was: &Self, n: &mut Sexpr, order: &[&str]) {
        let at = if n.key() == "pad" { Some(0) } else { self.layers.iter().position(|l| l.0 == n.arg(0)).map(|i| i + 1) };
        let Some(shape) = at.map(|i| self.face(i).shape).filter(|s| custom(*s)) else { return };
        if n.get("options").is_some() && Face::read(n).shape == shape && self.hull == was.hull {
            return;
        }
        let one = |key: &str, word: &str| list(key, [atom(word)]);
        let clearance = one("clearance", if self.hull { "convexhull" } else { "outline" });
        put(n, order, "options", Some(list("options", [clearance, one("anchor", if round(shape) { "circle" } else { "rect" })])));
    }

    /// Changes `n`, which was `was`, into this.
    fn write(&self, was: &Self, n: &mut Sexpr, place: &Place, copper: &[String]) {
        let now = self.tidied();
        let one = |key: &str, v: Option<f64>| v.map(|v| list(key, [num(v)]));
        let nonzero = |v: f64| Some(v).filter(|v| *v != 0.);
        // The front is the pad's own. Some files have it in the stack too, where it would win.
        if now != *was {
            if let Some(s) = n.get_mut("padstack") {
                s.items_mut().retain(|l| l.key() != "layer" || l.arg(0) != "F.Cu");
            }
        }
        if now.number != was.number {
            n.items_mut()[1] = quote(&now.number);
        }
        if now.kind != was.kind {
            n.items_mut()[2] = atom(KINDS[now.kind].0);
        }
        // First the stack, as its new layers begin with the copper there was.
        if now.stack != was.stack {
            set_mode(n, now.stack, copper);
        }
        for l in stack(n) {
            if let Some((_, f)) = now.layers.iter().find(|f| f.0 == l.arg(0)) {
                let old = place.board_face(Face::read(l), was.angle);
                f.write(&old, l, place, now.angle);
                if f.shape != old.shape {
                    let usual = usual_spoke_angle(f.shape);
                    put(l, &IN_LAYER, "thermal_bridge_angle", one("thermal_bridge_angle", Some(now.spoke_angle).filter(|a| !same(*a, usual))));
                }
            }
        }
        now.face(0).write(&was.face(0), n, place, now.angle);
        for l in stack(n) {
            now.base(was, l, &IN_LAYER);
        }
        now.base(was, n, &ORDER);
        if now.at != was.at || now.angle != was.angle {
            // The board's place of an unmoved pad has been rounded.
            let at = if now.at == was.at { n.xy("at").unwrap_or_default() } else { place.into(now.at) };
            let angle = whole(now.angle + place.turn);
            put(n, &ORDER, "at", Some(list("at", [Some(at[0]), Some(at[1]), nonzero(angle)].into_iter().flatten().map(num))));
        }
        if (now.hole, now.slot) != (was.hole, was.slot) {
            let hole = Place::unscale_xy(now.hole, place.drill_scale(now.slot, now.angle));
            let offset = if now.offset == was.offset {
                n.get("drill").and_then(|d| d.xy("offset")).unwrap_or_default()
            } else {
                Place::unscale_xy(now.offset, place.child_scale(now.angle))
            };
            let holed = hole[0] > 0.;
            let mut d = vec![];
            if now.slot {
                d.push(atom("oval"));
            }
            if holed {
                d.push(num(hole[0]));
                if !same(hole[0], hole[1]) {
                    d.push(num(hole[1]));
                }
            }
            if offset != [0.; 2] {
                d.push(list("offset", offset.map(num)));
            }
            put(n, &ORDER, "drill", (holed || offset != [0.; 2]).then(|| list("drill", d)));
        }
        now.machining.write(&was.machining, n);
        if now.property != was.property {
            put(n, &ORDER, "property", (now.property > 0).then(|| list("property", [atom(PROPERTIES[now.property].0)])));
        }
        if now.simulated != was.simulated {
            put(n, &ORDER, "sim_electrical_type", (now.simulated > 0).then(|| list("sim_electrical_type", [atom(SIMULATED[now.simulated])])));
        }
        if now.copper != was.copper || now.others != was.others {
            let layers = now.layers(n, copper);
            put(n, &ORDER, "layers", Some(layers));
        }
        if now.kind != was.kind || now.copper != was.copper {
            let yes = |key: &str, on: bool| list(key, [atom(if on { "yes" } else { "no" })]);
            let less = matches!(now.copper.as_str(), ENDS | USED);
            put(n, &ORDER, "remove_unused_layers", (now.kind == THROUGH).then(|| yes("remove_unused_layers", less)));
            put(n, &ORDER, "keep_end_layers", less.then(|| yes("keep_end_layers", now.copper == ENDS)));
            let forced = n.get("zone_layer_connections").cloned().unwrap_or_else(|| list("zone_layer_connections", []));
            put(n, &ORDER, "zone_layer_connections", less.then_some(forced));
        }
        if now.net != was.net {
            put(n, &ORDER, "net", (!now.net.is_empty()).then(|| list("net", [quote(&now.net)])));
        }
        for (key, new, old) in [
            ("die_length", nonzero(now.die), nonzero(was.die)),
            ("die_delay", nonzero(now.delay), nonzero(was.delay)),
            ("solder_mask_margin", now.mask, was.mask),
            ("solder_paste_margin", now.paste, was.paste),
            ("solder_paste_margin_ratio", now.paste_share, was.paste_share),
            ("clearance", now.clearance, was.clearance),
        ] {
            if new != old {
                put(n, &ORDER, key, one(key, new));
            }
        }
        // A stack has one of these for each layer, and KiCad sets them alike.
        let join = |l: &Self| l.join.map(|j| j as f64);
        for (key, new, old) in [("zone_connect", join(&now), join(was)), ("thermal_bridge_width", now.spoke, was.spoke), ("thermal_gap", now.gap, was.gap)] {
            if new != old {
                put(n, &ORDER, key, one(key, new));
                for l in stack(n) {
                    put(l, &IN_LAYER, key, one(key, new));
                }
            }
        }
        if now.shape != was.shape || !same(now.spoke_angle, was.spoke_angle) {
            let usual = usual_spoke_angle(now.shape);
            put(n, &ORDER, "thermal_bridge_angle", one("thermal_bridge_angle", Some(now.spoke_angle).filter(|a| !same(*a, usual))));
            if !same(now.spoke_angle, was.spoke_angle) {
                for l in stack(n) {
                    let usual = usual_spoke_angle(Face::read(l).shape);
                    put(l, &IN_LAYER, "thermal_bridge_angle", one("thermal_bridge_angle", Some(now.spoke_angle).filter(|a| !same(*a, usual))));
                }
            }
        }
        if now.drops != was.drops {
            now.drops.write(n);
        }
    }
}
pub(super) fn on_back(fp: &Sexpr) -> bool {
    fp.get("layer").is_some_and(|l| l.arg(0) == "B.Cu")
}

/// `PAD::ImportSettingsFrom`: `to` becomes like `from`, but keeps its number, net and place.
/// `flip` when their footprints are on different sides, which `KiCad` leaves out.
fn like(from: &Sexpr, to: &Sexpr, turn: f64, flip: Option<usize>) -> Sexpr {
    let mut new = from.clone();
    if let Some(copper) = flip {
        board_edits::flip_pad(&mut new);
        board_edits::flip_layers(&mut new, copper);
    }
    let angle = |n: &Sexpr| n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
    // Seen from below it turns the other way.
    let angle = whole(if flip.is_some() { turn - angle(from) } else { angle(from) + turn });
    let numbered = KINDS.iter().any(|k| k.0 == from.arg(1) && k.3) && names(from).iter().any(|l| l.ends_with(".Cu"));
    new.items_mut()[1] = if numbered { to.items()[1].clone() } else { quote("") };
    for key in OWN {
        put(&mut new, &ORDER, key, to.get(key).cloned());
    }
    if new.get("remove_unused_layers").is_none_or(|r| r.arg(0) != "yes") {
        put(&mut new, &ORDER, "zone_layer_connections", None);
    } else if new.get("zone_layer_connections").is_none() {
        put(&mut new, &ORDER, "zone_layer_connections", Some(list("zone_layer_connections", [])));
    }
    let at = to.xy("at").unwrap_or_default();
    put(&mut new, &ORDER, "at", Some(list("at", [Some(at[0]), Some(at[1]), Some(angle).filter(|a| *a != 0.)].into_iter().flatten().map(num))));
    new
}

impl Doc {
    pub(super) fn pad_part(&self, id: u64) -> R<(Raw, Sexpr)> {
        let t = self.get(id)?;
        if self.kind != KB_DOC_BOARD || t.kind != KB_ITEM_FOOTPRINT {
            return Err("Only a footprint on a board has pads".into());
        }
        Ok((t, self.expression(t)?))
    }
    /// Of each pad of a footprint, with its number.
    pub(super) fn coppers(&self, id: u64) -> R<Vec<(String, Copper)>> {
        let (_, fp) = self.pad_part(id)?;
        let (place, copper) = (Place::of(&fp)?, self.copper_names());
        Ok(fp.all("pad").map(|p| (p.arg(0), Copper::read(p, &place, &copper))).collect())
    }
    pub(super) fn copper_names(&self) -> Vec<String> {
        let mut out: Vec<String> = self.layers.iter().filter(|l| l.copper).map(|l| l.name.clone()).collect();
        out.sort_by_key(|l| board_edits::depth(l));
        out
    }
    /// The pads of a footprint, in the order of the file, and whether it is on the back.
    pub(super) fn looks(&mut self, id: u64) -> R<(Vec<Look>, bool)> {
        let (_, fp) = self.pad_part(id)?;
        let (place, copper) = (Place::of(&fp)?, self.copper_names());
        Ok((fp.all("pad").map(|p| Look::read(p, &place, &copper)).collect(), on_back(&fp)))
    }
    /// The pad here, by its footprint and place in it. One on `layer` comes before the others.
    pub(super) fn pad_at(&mut self, at: XY, t: f64, layer: &str) -> R<Option<(u64, usize)>> {
        let mut first = None;
        for i in self.hits(at, t)? {
            if self.items.get(i as usize).is_none_or(|r| r.kind != KB_ITEM_PAD || r.parent == KB_NONE) {
                continue;
            }
            let (id, place, fp) = self.pad_in_file(i as usize)?;
            if fp.all("pad").nth(place).is_some_and(|p| covers(&names(p), layer)) {
                return Ok(Some((id, place)));
            }
            first = first.or(Some((id, place)));
        }
        Ok(first)
    }

    /// The pad `source`, which was `was`, as `to`.
    pub(super) fn remade(&self, source: &Sexpr, was: &Look, to: &Look, place: &Place, copper: &[String]) -> R<Sexpr> {
        if to.net != was.net {
            self.named_nets()?;
            if source.get("net").is_some_and(|n| n.items().len() > 2) {
                return Err("This board is in an older format. Save it once in KiCad 10 to change nets here".into());
            }
        }
        if to.copper != was.copper {
            for l in to.copper.split(' ').filter(|l| l.ends_with(".Cu") && *l != "and") {
                self.known_layer(l)?;
            }
        }
        let mut new = source.clone();
        to.write(was, &mut new, place, copper);
        if to.machining != was.machining || to.hole != was.hole {
            to.machining.check(to.hole[0].max(to.hole[1]), copper)?;
        }
        Ok(new)
    }
    /// One pad becomes `to`, and what `push` means becomes like it, all in one step.
    pub(super) fn set_pad(&mut self, actor: &str, id: u64, pad: usize, to: &Look, push: Option<Push>) -> R<Vec<u64>> {
        to.check()?;
        let copper = self.copper_names();
        let (_, mut fp) = self.pad_part(id)?;
        let place = Place::of(&fp)?;
        let source = fp.all("pad").nth(pad).ok_or("The footprint has no such pad")?.clone();
        let was = Look::read(&source, &place, &copper);
        let new = self.remade(&source, &was, to, &place, &copper)?;
        let mut batch = Batch::default();
        if new != source {
            let slot = fp.items_mut().iter_mut().filter(|c| c.key() == "pad").nth(pad);
            *slot.ok_or("The footprint has no such pad")? = new.clone();
        }
        let Some(push) = push else {
            if new == source {
                return Ok(vec![]);
            }
            batch.put.push(fp);
            return self.commit_batch(actor, "Edit pad", batch);
        };
        let (name, side) = (fp.arg(0), on_back(&fp));
        // From the front, so that both sides compare.
        let seen = |p: &Sexpr, back: bool| {
            let mut p = p.clone();
            if back {
                board_edits::flip_layers(&mut p, copper.len());
            }
            let mut l: Vec<bool> = copper.iter().map(String::as_str).chain(OTHERS).map(|l| covers(&names(&p), l)).collect();
            l.push(p.flag("remove_unused_layers"));
            l
        };
        let shapes = |p: &Sexpr| [p.arg(2), p.get("chamfer").map_or(String::new(), |_| "cut".into())].into_iter()
            .chain(p.get("padstack").into_iter().flat_map(|s| s.all("layer")).map(|l| l.get("shape").map_or(String::new(), |s| s.arg(0)))).collect::<Vec<_>>();
        let sizes = |p: &Sexpr| [p.xy("size")].into_iter()
            .chain(p.get("padstack").into_iter().flat_map(|s| s.all("layer")).map(|l| l.xy("size"))).collect::<Vec<_>>();
        let mut seen_ids = std::collections::HashSet::new();
        let ids: Vec<u64> = if push.everywhere { self.ids.iter().copied().filter(|i| seen_ids.insert(*i)).collect() } else { vec![id] };
        for other in ids {
            let t = self.get(other)?;
            if t.kind != KB_ITEM_FOOTPRINT {
                continue;
            }
            let mut n = if other == id { fp.clone() } else { self.expression(t)? };
            if n.arg(0) != name {
                continue;
            }
            let before = if other == id { self.expression(t)? } else { n.clone() };
            let (there, turned_over) = (Place::of(&n)?, on_back(&n) != side);
            let turn = if turned_over { there.turn + place.turn } else { there.turn - place.turn };
            let mut at = 0;
            for p in n.items_mut().iter_mut().filter(|c| c.key() == "pad") {
                at += 1;
                if other == id && at == pad + 1 {
                    continue;
                }
                let look = Look::read(p, &there, &copper);
                let angle = if turned_over { -look.angle } else { look.angle };
                let meant = (!push.shape || shapes(p) == shapes(&source))
                    && (!push.size || sizes(p) == sizes(&source))
                    && (!push.angle || same(turned(angle), was.angle))
                    && (!push.layers || seen(p, on_back(&before)) == seen(&source, side))
                    && (!push.kind || look.kind == was.kind);
                if meant {
                    *p = like(&new, p, turn, turned_over.then_some(copper.len()));
                }
            }
            if n != before {
                batch.put.push(n);
            }
        }
        if batch.put.is_empty() {
            return Ok(vec![]);
        }
        self.commit_batch(actor, "Edit pads", batch)
    }
}

#[cfg(test)]
#[path = "pads_tests.rs"]
mod tests;
