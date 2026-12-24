//! Pad Properties: everything of one pad of a part on the board, and the pads like it when asked.
use super::*;
use crate::engine::{length, pads::{self, Look, Push}, teardrops::share};

#[derive(Default)]
pub(super) struct Pads {
    id: u64,
    /// The part's reference.
    part: String,
    back: bool,
    looks: Vec<Look>,
    nets: Vec<String>,
    copper: Vec<String>,
    /// What the rows were made for: the pad, its type, its shape and whether its hole is a slot.
    shown: [usize; 4],
}

const PAD: &str = "Pad";
const NUMBER: &str = "Number";
const NET: &str = "Net";
const TYPE: &str = "Type";
const SHAPE: &str = "Shape";
const AT: [&str; 2] = ["X", "Y"];
const ANGLE: &str = "Angle in the footprint";
const SIZE: [&str; 2] = ["Width", "Height"];
const ACROSS: &str = "Diameter";
const OFFSET: [&str; 2] = ["Copper off the hole, X", "Copper off the hole, Y"];
const DELTA: [&str; 2] = ["Slant along Y", "Slant along X"];
const RADIUS: &str = "Corner radius, %";
const CHAMFER: &str = "Chamfer, %";
const CORNERS: [&str; 4] = ["Cut top left", "Cut top right", "Cut bottom left", "Cut bottom right"];
const BORE: &str = "Hole";
const HOLE: [&str; 2] = ["Hole width", "Hole height"];
const BORED: &str = "Hole diameter";
const USE: &str = "Used as";
const SIMULATED: &str = "In simulations";
const DIE: &str = "Length in the package";
const DELAY: &str = "Delay in the package, ps";
const COPPER: &str = "Copper";
const LOCAL: [&str; 6] = ["Clearance", "Mask expansion", "Paste expansion", "Paste expansion, %", "Thermal gap", "Thermal spoke width"];
const JOIN: &str = "Joins zones by";
const SPOKES: &str = "Thermal spoke angle";
const HULL: &str = "Zones keep off its hull, not its outline";
const DROPS: &str = "Has teardrops";
const FIGURES: [&str; 5] = ["Teardrop best length, %", "Teardrop maximum length", "Teardrop best width, %", "Teardrop maximum width", "Teardrop track width limit, %"];
const FLAGS: [&str; 3] = ["Teardrops have curved edges", "Teardrops span two tracks", "Prefer the zone to a teardrop"];
const WHO: &str = "Apply to";
const WHOM: [&str; 3] = ["this pad", "pads like it in this footprint", "pads like it in all footprints of this kind"];
const LIKE: [&str; 5] = ["Same shape", "Same size", "Same angle", "Same layers", "Same type"];

fn text(v: f64) -> String {
    crate::editors::sexpr::num(v).text()
}
/// A share as a percentage, without what the division adds.
fn percent(v: f64) -> String {
    text((v * 1e8).round() / 1e6)
}
fn number(value: &str) -> Result<f64, String> {
    value.trim().trim_end_matches('°').trim_end().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("{value} is not a number"))
}
/// Unlike those of a teardrop it may be below zero.
fn signed_share(value: &str) -> Result<f64, String> {
    number(value.trim().trim_end_matches('%')).map(|v| (v * 1e6).round() / 1e8)
}

impl Form {
    fn write(&mut self, name: &str, value: String) {
        self.fields.push(Field::new(name, Value::Text(TextBox::line(value))));
    }
    /// A list with this one chosen.
    fn pick_of(&mut self, name: &str, all: Vec<String>, at: usize) {
        self.fields.push(Field::new(name, Value::One(all, at)));
    }
    fn index_of(&self, name: &str) -> Option<usize> {
        self.fields.iter().find_map(|f| match f.value {
            Value::One(_, i) if f.name == name => Some(i),
            _ => None,
        })
    }
    pub(super) fn lay_out_pad(&mut self) {
        let at = self.pads.shown[0];
        if let Some(look) = self.pads.looks.get(at).cloned() {
            self.rows_of(&look, 0, [true; 5]);
        }
        // The number, or the pad when there is a choice.
        self.active = 0;
    }
    fn rows_of(&mut self, v: &Look, who: usize, like: [bool; 5]) {
        self.fields.clear();
        let names: Vec<String> = self.pads.looks.iter().enumerate().map(|(i, l)| {
            let name = if l.number.is_empty() { format!("{} without a number", i + 1) } else { l.number.clone() };
            if l.net.is_empty() { name } else { format!("{name} · {}", l.net) }
        }).collect();
        let (hole, joined) = (pads::KINDS[v.kind].2, pads::KINDS[v.kind].3);
        if names.len() > 1 {
            self.pick_of(PAD, names, self.pads.shown[0]);
        }
        if v.kind != pads::HOLE {
            self.write(NUMBER, v.number.clone());
        }
        if joined {
            let mut nets = vec!["no net".to_owned()];
            nets.extend(self.pads.nets.iter().cloned());
            if !v.net.is_empty() && !nets.contains(&v.net) {
                nets.push(v.net.clone());
            }
            let now = if v.net.is_empty() { 0 } else { nets.iter().skip(1).position(|n| *n == v.net).map_or(0, |i| i + 1) };
            self.pick_of(NET, nets, now);
        }
        self.pick_of(TYPE, pads::KINDS.iter().map(|k| k.1.to_owned()).collect(), v.kind);
        // One is drawn in the footprint editor.
        let shapes = if v.shape == pads::CUSTOM { 8 } else { 7 };
        self.pick_of(SHAPE, pads::SHAPES[..shapes].iter().map(|s| s.to_string()).collect(), v.shape);
        for i in 0..2 {
            self.write(AT[i], text(v.at[i]));
        }
        self.write(ANGLE, text(v.angle));
        if v.shape == pads::CIRCLE {
            self.write(ACROSS, text(v.size[0]));
        } else {
            for i in 0..2 {
                self.write(SIZE[i], text(v.size[i]));
            }
        }
        if v.shape == pads::TRAPEZOID {
            for i in 0..2 {
                self.write(DELTA[i], text(v.delta[i]));
            }
        }
        if matches!(v.shape, pads::ROUNDED | pads::MIXED) {
            self.write(RADIUS, percent(v.radius));
        }
        if matches!(v.shape, pads::CHAMFERED | pads::MIXED) {
            self.write(CHAMFER, percent(v.chamfer));
            for (name, on) in CORNERS.iter().zip(v.corners) {
                self.tick(*name, on);
            }
        }
        if hole {
            self.pick_of(BORE, vec!["round".into(), "slot".into()], usize::from(v.slot));
            self.write(if v.slot { HOLE[0] } else { BORED }, text(v.hole[0]));
            if v.slot {
                self.write(HOLE[1], text(v.hole[1]));
            }
        }
        for i in 0..2 {
            self.write(OFFSET[i], text(v.offset[i]));
        }
        self.pick_of(USE, pads::PROPERTIES.iter().map(|p| p.1.to_owned()).collect(), v.property);
        if joined {
            self.write(DIE, text(v.die));
            self.write(DELAY, text(v.delay));
            self.pick_of(SIMULATED, pads::SIMULATED.iter().map(|s| s.to_string()).collect(), v.simulated);
        }
        self.head("Layers");
        let mut coppers = pads::coppers(v.kind, &self.pads.copper);
        let now = coppers.iter().position(|c| *c == v.copper).unwrap_or_else(|| {
            coppers.push(v.copper.clone());
            coppers.len() - 1
        });
        self.pick_of(COPPER, coppers, now);
        for (name, on) in pads::OTHERS.iter().zip(v.others) {
            self.tick(*name, on);
        }
        self.head("Its own rules. Empty ones are as the footprint or the board has them");
        let own = |v: Option<f64>| v.map_or(String::new(), text);
        for (name, value) in LOCAL.iter().zip([own(v.clearance), own(v.mask), own(v.paste), v.paste_share.map_or(String::new(), percent), own(v.gap), own(v.spoke)]) {
            self.write(name, value);
        }
        self.pick_of(JOIN, ["as the footprint or the zone has it"].iter().chain(&pads::JOINS).map(|s| s.to_string()).collect(), v.join.map_or(0, |j| j + 1));
        self.write(SPOKES, text(v.spoke_angle));
        if v.shape == pads::CUSTOM {
            self.tick(HULL, v.hull);
        }
        if joined || v.kind == pads::HOLE {
            self.head("Teardrops, in % of its shorter side");
            self.tick(DROPS, v.drops.on);
            let d = v.drops;
            for (name, value) in FIGURES.iter().zip([percent(d.length), text(d.longest), percent(d.width), text(d.widest), percent(d.limit)]) {
                self.write(name, value);
            }
            for (name, on) in FLAGS.iter().zip([d.curved, d.two_tracks, d.prefer_zone]) {
                self.tick(*name, on);
            }
        }
        self.head("Who gets this");
        self.pick_of(WHO, WHOM.iter().map(|w| w.to_string()).collect(), who);
        for (name, on) in LIKE.iter().zip(like) {
            self.tick(*name, on);
        }
        self.pads.shown = [self.pads.shown[0], v.kind, v.shape, usize::from(v.slot)];
    }

    /// What the rows say. Rows that are not there leave it as it was.
    fn look(&self) -> Result<Look, String> {
        let mut v = self.pads.looks.get(self.pads.shown[0]).ok_or("The footprint has no pads")?.clone();
        // What the type and shape before left behind.
        let [_, kind, shape, slot] = self.pads.shown;
        if kind != v.kind {
            v = v.of_kind(kind, self.pads.back);
        }
        (v.shape, v.slot) = (shape, slot == 1);
        let has = |name: &str| self.fields.iter().any(|f| f.name == name);
        let read = |name: &str, into: &mut f64, by: fn(&str) -> Result<f64, String>| -> Result<(), String> {
            if has(name) {
                *into = by(self.typed(name)?).map_err(|e| format!("{name}: {e}"))?;
            }
            Ok(())
        };
        if has(NUMBER) {
            v.number = self.typed(NUMBER)?.to_owned();
        }
        if let Some(i) = self.index_of(NET) {
            v.net = if i == 0 { String::new() } else { self.chosen(NET).unwrap_or_default().to_owned() };
        }
        for i in 0..2 {
            read(AT[i], &mut v.at[i], length)?;
            read(SIZE[i], &mut v.size[i], length)?;
            read(DELTA[i], &mut v.delta[i], length)?;
            read(HOLE[i], &mut v.hole[i], length)?;
            read(OFFSET[i], &mut v.offset[i], length)?;
        }
        read(ACROSS, &mut v.size[0], length)?;
        read(BORED, &mut v.hole[0], length)?;
        read(ANGLE, &mut v.angle, number)?;
        read(RADIUS, &mut v.radius, signed_share)?;
        read(CHAMFER, &mut v.chamfer, signed_share)?;
        read(DIE, &mut v.die, length)?;
        read(DELAY, &mut v.delay, number)?;
        read(SPOKES, &mut v.spoke_angle, number)?;
        if has(CORNERS[0]) {
            v.corners = CORNERS.map(|c| self.is(c));
        }
        v.property = self.index_of(USE).unwrap_or(v.property);
        v.simulated = self.index_of(SIMULATED).unwrap_or(v.simulated);
        if let Some(Value::One(all, i)) = self.fields.iter().find(|f| f.name == COPPER).map(|f| &f.value) {
            v.copper = all[*i].clone();
        }
        v.others = pads::OTHERS.map(|l| self.is(l));
        for (i, slot) in [&mut v.clearance, &mut v.mask, &mut v.paste, &mut v.paste_share, &mut v.gap, &mut v.spoke].into_iter().enumerate() {
            let typed = self.typed(LOCAL[i])?;
            let by: fn(&str) -> Result<f64, String> = if i == 3 { signed_share } else { length };
            *slot = if typed.is_empty() { None } else { Some(by(typed).map_err(|e| format!("{}: {e}", LOCAL[i]))?) };
        }
        v.join = self.index_of(JOIN).and_then(|i| i.checked_sub(1));
        if has(HULL) {
            v.hull = self.is(HULL);
        }
        if has(DROPS) {
            let d = &mut v.drops;
            d.on = self.is(DROPS);
            for (i, slot) in [&mut d.length, &mut d.longest, &mut d.width, &mut d.widest, &mut d.limit].into_iter().enumerate() {
                read(FIGURES[i], slot, if i % 2 == 0 { share } else { length })?;
            }
            if d.longest < 0. || d.widest < 0. {
                return Err("The size of a teardrop cannot be below zero".into());
            }
            [d.curved, d.two_tracks, d.prefer_zone] = FLAGS.map(|f| self.is(f));
        }
        Ok(v)
    }
    fn like(&self) -> [bool; 5] {
        LIKE.map(|l| self.is(l))
    }
    /// Other rows for another pad, type or shape. What was typed stays where it still fits.
    pub(super) fn settle_pad(&mut self) {
        let now = [
            self.index_of(PAD).unwrap_or(self.pads.shown[0]),
            self.index_of(TYPE).unwrap_or(0),
            self.index_of(SHAPE).unwrap_or(0),
            self.index_of(BORE).unwrap_or(self.pads.shown[3]),
        ];
        let was = self.pads.shown;
        if now == was {
            return;
        }
        let name = self.fields[self.active].name.clone();
        let (who, like) = (self.index_of(WHO).unwrap_or(0), self.like());
        let new = if now[0] != was[0] {
            self.pads.looks[now[0]].clone()
        } else {
            let mut v = match self.look() {
                Ok(v) => v,
                Err(e) => {
                    // A row that cannot be read would lose what was typed in it.
                    self.error = e;
                    for (row, i) in [(TYPE, was[1]), (SHAPE, was[2]), (BORE, was[3])] {
                        if let Some(Field { value: Value::One(_, at), .. }) = self.fields.iter_mut().find(|f| f.name == row) {
                            *at = i;
                        }
                    }
                    return;
                }
            };
            if now[1] != was[1] {
                v = v.of_kind(now[1], self.pads.back);
            }
            if now[2] != was[2] {
                let usual = |shape| if shape == pads::CIRCLE { 45. } else { 90. };
                if v.spoke_angle == usual(was[2]) {
                    v.spoke_angle = usual(now[2]);
                }
                if matches!(now[2], pads::ROUNDED | pads::MIXED) && v.radius <= 0. {
                    v.radius = 0.25;
                }
                if matches!(now[2], pads::CHAMFERED | pads::MIXED) && v.corners == [false; 4] {
                    v.corners = [true; 4];
                }
            }
            if was[2] == pads::CIRCLE {
                v.size[1] = v.size[0];
            }
            if was[3] == 0 {
                v.hole[1] = v.hole[0];
            }
            // Of these the type has a say, too.
            (v.shape, v.slot) = (now[2], now[3] == 1 && pads::KINDS[v.kind].2);
            v
        };
        self.pads.shown = [now[0], new.kind, new.shape, usize::from(new.slot)];
        self.rows_of(&new, who, like);
        self.active = self.fields.iter().position(|f| f.name == name).unwrap_or(0);
    }

    pub(super) fn pad_edit(&self) -> Result<(Edit, String), String> {
        let to = self.look()?;
        let odd = to.check()?;
        let at = self.pads.shown[0];
        let who = self.index_of(WHO).unwrap_or(0);
        if who == 0 && to == self.pads.looks[at] {
            return Err("Nothing is changed yet".into());
        }
        let push = (who > 0).then(|| {
            let [shape, size, angle, layers, kind] = self.like();
            Push { everywhere: who == 2, shape, size, angle, layers, kind }
        });
        let name = if to.number.is_empty() { "a pad without a number".to_owned() } else { format!("pad {}", to.number) };
        let whom = [String::new(), " and the pads like it there".into(), " and the pads like it in all footprints of its kind".into()][who].clone();
        let odd = if odd.is_empty() { String::new() } else { format!(". Mind that {}", odd.join(", and that ")) };
        Ok((Edit::Pad { id: self.pads.id, pad: at, to: Box::new(to), push }, format!("Changes {name} of {}{whom}{odd}", self.pads.part)))
    }
}

impl KicadBloodPane {
    pub(super) fn open_pad(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("Only a board has pads".into());
        }
        let sheet = self.sheet()?;
        if sheet.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        let layer = sheet.tools.layer.clone();
        let under = match sheet.view.cursor {
            Some(at) => sheet.doc.pad_at(at, 3. / sheet.view.px_per_mm(), &layer)?,
            None => None,
        };
        // What is selected comes first, and the pad under the pointer when it is one of its own.
        let one = sheet.tools.selection.first().copied().filter(|_| sheet.tools.selection.len() == 1);
        let part = match one {
            Some(id) => sheet.doc.kind(id)?.0 == "footprint",
            None => false,
        };
        let (id, pad) = match (one.filter(|_| part), under) {
            (Some(id), Some((of, pad))) if of == id => (id, pad),
            (Some(id), _) => (id, 0),
            (None, Some(found)) => found,
            _ => return Err("Point at a pad, or select one footprint".into()),
        };
        let (looks, back) = sheet.doc.looks(id)?;
        if looks.is_empty() {
            return Err("This footprint has no pads".into());
        }
        let mut nets: Vec<String> = sheet.doc.nets()?.into_iter().map(|n| n.0).filter(|n| !n.is_empty()).collect();
        nets.sort();
        let mut copper: Vec<String> = sheet.layers.iter().filter(|l| l.copper).map(|l| l.name.clone()).collect();
        copper.sort_by_key(|l| if l == FRONT { 0 } else { l.trim_start_matches("In").trim_end_matches(".Cu").parse().unwrap_or(usize::MAX) });
        let own = sheet.doc.properties(id)?;
        let part = own.into_iter().find(|p| p.0 == "Reference").map(|p| p.1).unwrap_or_default();
        let mut form = Form::new(Kind::Pad, sheet.doc.path().to_owned(), sheet.doc.revision());
        sheet.tools.selection = [id].into();
        form.pads = Pads { id, part, back, looks, nets, copper, shown: [pad, 0, 0, 0] };
        form.lay_out_pad();
        self.bulk = Some(form);
        Ok(())
    }
}

#[cfg(test)]
#[path = "pad_tests.rs"]
mod tests;
