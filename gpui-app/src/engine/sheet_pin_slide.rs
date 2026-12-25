//! Pins of a sheet go along its edges, by the rules of KiCad's `SCH_SHEET_PIN` and
//! `SCH_MOVE_TOOL::spreadMovingSheetPinGroups`: each to the edge that is nearest, and pins that set
//! off from the same edge together, around the corners.
use super::board_edits::{self, Batch};
use super::sheet_drag::{Pulled, plus, same};
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num};
use crate::editors::tools::{Edit, Mirror};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}
use Side::*;

impl Side {
    /// The angle that the file has for it.
    pub fn angle(self) -> f64 {
        match self {
            Right => 0.,
            Top => 90.,
            Left => 180.,
            Bottom => 270.,
        }
    }
    fn of(angle: f64) -> Self {
        match angle.rem_euclid(360.).round() as i64 {
            90 => Top,
            180 => Left,
            270 => Bottom,
            _ => Right,
        }
    }
    /// Its pins are upright.
    pub fn flat(self) -> bool {
        matches!(self, Top | Bottom)
    }
}

/// A sheet by its corner and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Frame {
    pub at: XY,
    pub size: XY,
}
impl Frame {
    pub fn of(sheet: &Sexpr) -> Option<Self> {
        Some(Self { at: sheet.xy("at")?, size: sheet.xy("size")? })
    }
    fn far(&self) -> XY {
        plus(self.at, self.size)
    }
    fn middle(&self) -> XY {
        [0, 1].map(|k| self.at[k] + self.size[k] / 2.)
    }
    fn on(&self, side: Side, p: XY) -> XY {
        let far = self.far();
        let q = [0, 1].map(|k| p[k].min(far[k]).max(self.at[k]));
        match side {
            Top => [q[0], self.at[1]],
            Right => [far[0], q[1]],
            Bottom => [q[0], far[1]],
            Left => [self.at[0], q[1]],
        }
    }
    /// The nearest place on an edge. Of edges that are as near the first counts, from the top on clockwise.
    pub fn nearest(&self, p: XY) -> (XY, Side) {
        // KiCad compares whole units of a sheet.
        let off = |side: &Side| {
            let q = self.on(*side, p);
            ((q[0] - p[0]).hypot(q[1] - p[1]) * 1e4).round() as i64
        };
        let side = [Top, Right, Bottom, Left].into_iter().min_by_key(off).expect("four edges");
        (self.on(side, p), side)
    }
    /// How far it is along the border, clockwise from the top left corner.
    fn border(&self, side: Side, p: XY) -> f64 {
        let ([x, y], far, [w, h]) = (self.at, self.far(), self.size);
        match side {
            Top => p[0] - x,
            Right => w + p[1] - y,
            Bottom => w + h + far[0] - p[0],
            Left => 2. * w + h + far[1] - p[1],
        }
    }
    fn at_border(&self, long: f64) -> (XY, Side) {
        let ([x, y], far, [w, h]) = (self.at, self.far(), self.size);
        let units = |v: f64| (v * 1e4).round() as i64;
        let (w4, h4) = (units(w), units(h));
        if w4 + h4 <= 0 {
            return (self.at, Top);
        }
        let v = units(long).rem_euclid(2 * (w4 + h4));
        let mm = |v: i64| v as f64 / 1e4;
        match () {
            _ if v <= w4 => ([x + mm(v), y], Top),
            _ if v <= w4 + h4 => ([far[0], y + mm(v - w4)], Right),
            _ if v <= 2 * w4 + h4 => ([far[0] - mm(v - w4 - h4), far[1]], Bottom),
            _ => ([x, far[1] - mm(v - 2 * w4 - h4)], Left),
        }
    }
}

/// A pin that can go along the edges of its sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Slider {
    pub id: u64,
    pub at: XY,
    pub side: Side,
    sheet: u64,
    frame: Frame,
}
impl Slider {
    /// A quarter turn against the clock about `middle`, with KiCad's way out where that ends on the same edge
    /// or on the one across.
    fn turned(&self, middle: XY, back: bool) -> (XY, Side) {
        let d = [self.at[0] - middle[0], self.at[1] - middle[1]];
        let to = if back { [middle[0] - d[1], middle[1] + d[0]] } else { [middle[0] + d[1], middle[1] - d[0]] };
        let (mut p, side) = self.frame.nearest(to);
        let k = usize::from(!side.flat());
        if side == self.side {
            p[k] = middle[k] - d[k];
        } else if side.flat() == self.side.flat() {
            p[k] = middle[k] + d[k];
        }
        (p, side)
    }
    fn mirrored(&self, middle: XY, mirror: Mirror) -> (XY, Side) {
        let k = usize::from(mirror == Mirror::Vertical);
        let mut p = self.at;
        p[k] = 2. * middle[k] - p[k];
        let side = match (self.side, k) {
            (Left, 0) => Right,
            (Right, 0) => Left,
            (Top, 1) => Bottom,
            (Bottom, 1) => Top,
            (side, _) => side,
        };
        (self.frame.on(side, p), side)
    }
}

/// Where these come to when they are pulled by `delta`.
pub(super) fn slid(pins: &[Slider], delta: XY) -> Vec<(XY, Side)> {
    let mut out: Vec<(XY, Side)> = pins.iter().map(|p| p.frame.nearest(plus(p.at, delta))).collect();
    for (i, first) in pins.iter().enumerate().filter(|(i, p)| !pins[..*i].iter().any(|o| o.sheet == p.sheet)) {
        let all: Vec<usize> = (0..pins.len()).filter(|&k| pins[k].sheet == first.sheet).collect();
        let was = |k: usize| pins[k].frame.border(pins[k].side, pins[k].at);
        let from = |k: usize| first.frame.at_border(was(k)).1;
        if all.len() < 2 || all.iter().any(|&k| from(k) != from(i)) {
            continue;
        }
        let far = first.frame.border(out[i].1, out[i].0) - was(i);
        for k in all {
            out[k] = first.frame.at_border(was(k) + far);
        }
    }
    out.into_iter().map(|(p, side)| (p.map(|v| (v * 1e4).round() / 1e4), side)).collect()
}

/// Whether two of these that were apart come to one place, which would join their nets.
fn collide(pins: &[Slider], to: &[(XY, Side)]) -> bool {
    (0..pins.len()).any(|i| (0..i).any(|k| same(to[i].0, to[k].0) && !same(pins[i].at, pins[k].at)))
}

/// A pin of a sheet put at `at` on this side.
fn put(pin: &mut Sexpr, at: XY, side: Side) {
    let turned = pin.get("at").and_then(|a| a.num(2)).map(Side::of) != Some(side);
    pin.set(list("at", [num(at[0]), num(at[1]), num(side.angle())]));
    if !turned {
        return;
    }
    let word = if matches!(side, Top | Right) { "right" } else { "left" };
    let Some(effects) = pin.get_mut("effects") else { return };
    let mut words: Vec<Sexpr> = effects.get("justify").map(|j| j.items()[1..].to_vec()).unwrap_or_default();
    words.retain(|w| !matches!(w.text().as_str(), "left" | "right"));
    words.insert(0, atom(word));
    effects.set(list("justify", words));
}

/// What comes along with pins of sheets: when they all go the same way they are one selection, else
/// each goes by itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Sliders {
    pub pins: Vec<Slider>,
    together: Pulled,
    alone: Vec<Pulled>,
}
impl Sliders {
    pub fn slid(&self, delta: XY) -> Vec<(XY, Side)> {
        slid(&self.pins, delta)
    }
    /// What is pulled and how far.
    pub(super) fn parts(&self, delta: XY) -> Vec<(&Pulled, XY)> {
        let by: Vec<XY> = self.pins.iter().zip(self.slid(delta)).map(|(p, to)| [to.0[0] - p.at[0], to.0[1] - p.at[1]]).collect();
        let all = if by.windows(2).all(|w| same(w[0], w[1])) { vec![(&self.together, by.first().copied().unwrap_or_default())] } else { self.alone.iter().zip(by).collect() };
        all.into_iter().filter(|p| !same(p.1, [0.; 2])).collect()
    }
}

impl Doc {
    /// These, when they are all pins of sheets.
    pub(super) fn are_sheet_pins(&self, ids: &[u64]) -> bool {
        self.kind == KB_DOC_SCHEMATIC && !ids.is_empty() && ids.iter().all(|id| pieces::is_piece(*id) && self.raw(*id).is_ok_and(|t| t.kind == KB_ITEM_SHEET_PIN))
    }
    fn sheet_with(&self, id: u64) -> R<(u64, Sexpr)> {
        let sheet = self.owner(id)?;
        Ok((sheet, self.expression(self.get(sheet)?)?))
    }
    /// The middle of the sheet that this pin is on.
    pub(super) fn middle_of_sheet(&self, id: u64) -> R<XY> {
        Ok(Frame::of(&self.sheet_with(id)?.1).ok_or("The sheet has no place")?.middle())
    }
    fn pin_in(&self, sheet: &Sexpr, id: u64) -> R<usize> {
        let t = self.raw(id)?;
        let own = |n: &Sexpr| n.key() == "pin" && n.get("uuid").and_then(|u| uuid_words(&u.arg(0))) == Some((t.uuid_hi, t.uuid_lo));
        sheet.items().iter().position(own).ok_or_else(|| "This pin has no id in the file".into())
    }
    fn sliders(&self, ids: &[u64]) -> R<Vec<Slider>> {
        ids.iter().map(|&id| {
            let (sheet, n) = self.sheet_with(id)?;
            let pin = &n.items()[self.pin_in(&n, id)?];
            let (frame, at) = Frame::of(&n).zip(pin.xy("at")).ok_or("The sheet has no place")?;
            Ok(Slider { id, at, side: Side::of(pin.get("at").and_then(|a| a.num(2)).unwrap_or(0.)), sheet, frame })
        }).collect()
    }
    /// The sheets with these pins at their new places.
    fn with_pins_at(&self, pins: &[Slider], to: &[(XY, Side)]) -> R<Vec<Sexpr>> {
        if collide(pins, to) {
            return Err("Two of these pins would come to one place. Move them one after the other".into());
        }
        let mut sheets: Vec<(u64, Sexpr)> = vec![];
        for (pin, (at, side)) in pins.iter().zip(to) {
            if !sheets.iter().any(|s| s.0 == pin.sheet) {
                sheets.push(self.sheet_with(pin.id)?);
            }
            let sheet = &mut sheets.iter_mut().find(|s| s.0 == pin.sheet).expect("just put there").1;
            let i = self.pin_in(sheet, pin.id)?;
            put(&mut sheet.items_mut()[i], *at, *side);
        }
        Ok(sheets.into_iter().map(|s| s.1).collect())
    }
    pub(super) fn pulled_pins(&self, ids: &[u64]) -> R<Pulled> {
        let pins = self.sliders(ids)?;
        let parts = self.parts(ids)?;
        let together = sheet_drag::pulled(&parts, ids);
        let alone = if ids.len() > 1 { ids.iter().map(|id| sheet_drag::pulled(&parts, &[*id])).collect() } else { vec![together.clone()] };
        Ok(Pulled::of_pins(ids, Sliders { pins, together, alone }))
    }
    /// These pins pulled by `delta` with their wires.
    pub(super) fn drag_pins(&self, ids: &[u64], delta: XY) -> R<Batch> {
        let pulled = self.pulled_pins(ids)?;
        let all = pulled.pins.as_ref().expect("made just now");
        let mut batch = Batch::default();
        let to = all.slid(delta);
        batch.put = self.with_pins_at(&all.pins, &to)?;
        let parts = all.parts(delta);
        for (i, (part, _)) in parts.iter().enumerate() {
            if parts[..i].iter().any(|(o, _)| o.shares(part)) {
                return Err("One wire joins two of these pins. Drag them one after the other".into());
            }
        }
        let paths: Vec<Vec<(bool, Vec<XY>)>> = if parts.len() > 1 { parts.iter().map(|(p, d)| p.wires(*d)).collect() } else { vec![] };
        for (i, a) in paths.iter().enumerate() {
            if paths.iter().enumerate().any(|(k, b)| k != i && sheet_drag::meet(a, b)) {
                return Err("The wires of these pins would touch there. Drag them one after the other".into());
            }
        }
        for (part, by) in parts {
            let more = self.dragged_on_sheet(part, &[], by)?;
            batch.put.extend(more.put);
            batch.gone.extend(more.gone);
        }
        Ok(batch)
    }
    /// What moving, turning or mirroring these pins by themselves makes of their sheets. A no-connect on
    /// a pin that turns goes with it.
    pub(super) fn staged_pins(&self, ids: &[u64], edit: &Edit) -> R<Vec<Sexpr>> {
        let pins = self.sliders(ids)?;
        // KiCad turns one pin, and mirrors, about the middle of the sheet with its fields, so that the pin comes to
        // stand off the grid by half the width of a text. Here it is the middle of the sheet, as KiCad has it for
        // several pins that turn.
        let to: Vec<(XY, Side)> = match edit {
            Edit::Move { delta, .. } => return self.with_pins_at(&pins, &slid(&pins, *delta)),
            Edit::Rotate { degrees, .. } => {
                let quarters = (degrees / 90.).round().rem_euclid(4.) as usize;
                if (degrees / 90. - (degrees / 90.).round()).abs() > 1e-6 {
                    return Err("Pins of a sheet turn by quarters".into());
                }
                pins.iter().map(|p| {
                    let (times, back) = if quarters == 3 { (1, true) } else { (quarters, false) };
                    let mut now = p.clone();
                    (0..times).for_each(|_| (now.at, now.side) = now.turned(p.frame.middle(), back));
                    (now.at, now.side)
                }).collect()
            }
            Edit::Flip { mirror, .. } => pins.iter().map(|p| p.mirrored(p.frame.middle(), *mirror)).collect(),
            _ => return Err(pieces::PIN.into()),
        };
        let mut out = self.with_pins_at(&pins, &to)?;
        for t in self.items.iter().filter(|t| t.kind == KB_ITEM_NO_CONNECT) {
            let mut n = self.expression(*t)?;
            let Some(at) = n.xy("at") else { continue };
            if let Some((p, new)) = pins.iter().zip(&to).find(|(p, _)| same(p.at, at)) {
                board_edits::shift(&mut n, [new.0[0] - p.at[0], new.0[1] - p.at[1]]);
                out.push(n);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::pin_swaps::tests::{label, sheet, wire};
    use super::*;
    use core::prelude::v1::test;

    /// On a sheet from (0, 0) to (40, 10).
    fn pin(id: u64, at: XY, side: Side) -> Slider {
        Slider { id, at, side, sheet: 1, frame: Frame { at: [0.; 2], size: [40., 10.] } }
    }
    #[test]
    fn a_pin_goes_to_the_nearest_edge() {
        let to = |p: XY| slid(&[pin(1, [0.; 2], Left)], p)[0];
        assert_eq!(to([-3., 4.]), ([0., 4.], Left));
        assert_eq!(to([12., 2.]), ([12., 0.], Top));
        assert_eq!(to([12., 7.]), ([12., 10.], Bottom));
        assert_eq!(to([50., 5.]), ([40., 5.], Right));
        // Past a corner both edges are as near, and the first from the top on counts.
        assert_eq!(to([41., -7.]), ([40., 0.], Top));
        assert_eq!(to([41., 17.]), ([40., 10.], Right));
        assert_eq!(to([-1., 17.]), ([0., 10.], Bottom));
    }
    #[test]
    fn pins_from_one_edge_keep_their_distance_around_the_corners() {
        let two = [pin(1, [35., 0.], Top), pin(2, [30., 0.], Top)];
        assert_eq!(slid(&two, [3., 1.]), [([38., 0.], Top), ([33., 0.], Top)]);
        // The first turns the corner by 4, and the other follows by as much along the border.
        assert_eq!(slid(&two, [6., 4.]), [([40., 4.], Right), ([39., 0.], Top)]);
        // To the left past zero.
        assert_eq!(slid(&[pin(1, [2., 0.], Top), pin(2, [9., 0.], Top)], [-4., 3.]), [([0., 3.], Left), ([4., 0.], Top)]);
        // From two edges each goes by itself.
        assert_eq!(slid(&[pin(1, [35., 0.], Top), pin(2, [35., 10.], Bottom)], [2., 0.]), [([37., 0.], Top), ([37., 10.], Bottom)]);
        // In a corner a pin is on the edge that the border has there.
        assert_eq!(slid(&[pin(1, [40., 0.], Right), pin(2, [30., 0.], Top)], [-2., 0.]), [([38., 0.], Top), ([28., 0.], Top)]);
    }
    #[test]
    fn pins_from_two_edges_do_not_meet_in_the_corner() {
        let two = [pin(1, [2., 0.], Top), pin(2, [0., 2.], Left)];
        assert_eq!(slid(&two, [-3., -3.]), [([0., 0.], Top); 2]);
        assert!(collide(&two, &slid(&two, [-3., -3.])) && !collide(&two, &slid(&two, [1., 1.])));
        // One that is there already and stays.
        let one = [pin(1, [0., 0.], Top), pin(2, [0., 2.], Left)];
        assert!(collide(&one, &slid(&one, [0., -3.])));
        // What lay on one another may stay so.
        let on = [pin(1, [5., 0.], Top), pin(2, [5., 0.], Top)];
        assert!(!collide(&on, &slid(&on, [3., 0.])));
    }
    #[test]
    fn turned_and_mirrored_in_its_sheet() {
        let middle = [20., 5.];
        assert_eq!(pin(1, [30., 0.], Top).turned(middle, false), ([10., 0.], Top), "back on its edge it is mirrored");
        assert_eq!(pin(1, [10., 0.], Top).turned(middle, false), ([10., 10.], Bottom), "across it keeps its place");
        assert_eq!(pin(1, [0., 3.], Left).turned(middle, false), ([18., 10.], Bottom));
        assert_eq!(pin(1, [0., 3.], Left).mirrored(middle, Mirror::Horizontal), ([40., 3.], Right));
        assert_eq!(pin(1, [0., 3.], Left).mirrored(middle, Mirror::Vertical), ([0., 7.], Left));
        assert_eq!(pin(1, [30., 0.], Top).mirrored([20., 2.], Mirror::Vertical), ([30., 10.], Bottom));
    }

    #[test]
    #[ignore = "needs the engine"]
    fn pins_move_with_their_wires_and_turn_with_their_crosses() {
        let folder = std::env::temp_dir().join(format!("kb-slide-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("swap.kicad_sch");
        let id = |n: u32| format!("40000000-0000-4000-8000-{n:012}");
        let pin = |n: u32, name: &str, at: &str| format!(r#"(pin "{name}" input (at {at}) (uuid "{}") (effects (font (size 1.27 1.27)) (justify left)))"#, id(n));
        let sub = format!(r#"(sheet (at 150 40) (size 20 20) (stroke (width 0) (type default)) (fill (color 0 0 0 0)) (uuid "{}") (property "Sheetname" "S" (at 150 39 0) (effects (font (size 1.27 1.27)))) (property "Sheetfile" "s.kicad_sch" (at 150 61 0) (effects (font (size 1.27 1.27)))) {} {} {})"#,
            id(70), pin(71, "A", "150 45 180"), pin(72, "B", "150 50 180"), pin(73, "C", "150 55 180"));
        let cross = format!(r#"(no_connect (at 150 55) (uuid "{}"))"#, id(74));
        std::fs::write(&path, sheet(&(sub + &wire(41, [130., 150.], [45.; 2]) + &label(30, "label", "A", 130., 45.) + &wire(42, [130., 150.], [50.; 2]) + &label(31, "label", "B", 130., 50.) + &cross))).unwrap();
        let mut doc = open_doc(&path).unwrap();
        let was = doc.render().unwrap();
        let pins: Vec<u64> = [71, 72, 73].map(|n| doc.items.iter().zip(&doc.pieces.of).find(|(t, _)| (t.uuid_hi, t.uuid_lo) == uuid_words(&id(n)).unwrap()).map(|p| *p.1).unwrap()).to_vec();
        let read = |doc: &mut Doc| crate::editors::sexpr::parse(&String::from_utf8(doc.render().unwrap()).unwrap()).unwrap();
        let places = |n: &Sexpr| n.get("sheet").unwrap().all("pin").map(|p| p.get("at").unwrap().compact()).collect::<Vec<_>>();
        let ends = |n: &Sexpr| n.all("wire").flat_map(|w| w.get("pts").unwrap().all("xy").map(|p| [p.num(0).unwrap(), p.num(1).unwrap()]).collect::<Vec<_>>()).collect::<Vec<XY>>();
        let undone = |doc: &mut Doc| { doc.undo("").unwrap(); assert!(doc.render().unwrap() == was, "one step takes back all") };
        assert_eq!((doc.pivot(&pins[..1], true).unwrap(), doc.pivot(&pins, false).unwrap()), (pivots::Pivot::At([160., 50.]), pivots::Pivot::At([160., 50.])));
        // A move leaves the wire, a drag brings it.
        doc.apply("", &Edit::Move { ids: vec![pins[0]], delta: [1., 2.] }).unwrap();
        let n = read(&mut doc);
        assert_eq!((places(&n)[0].as_str(), ends(&n).contains(&[150., 47.]), ends(&n).contains(&[150., 45.])), ("(at 150 47 180)", false, true));
        undone(&mut doc);
        doc.apply("", &Edit::Drag { ids: pins[..2].to_vec(), delta: [-1., -2.54] }).unwrap();
        let n = read(&mut doc);
        assert_eq!(places(&n), ["(at 150 42.46 180)", "(at 150 47.46 180)", "(at 150 55 180)"]);
        assert!([[150., 42.46], [150., 47.46], [130., 45.], [130., 50.]].iter().all(|p| ends(&n).contains(p)), "{:?}", ends(&n));
        undone(&mut doc);
        // To another edge the text turns too.
        doc.apply("", &Edit::Drag { ids: vec![pins[0]], delta: [12., -9.] }).unwrap();
        let n = read(&mut doc);
        assert_eq!(places(&n)[0], "(at 162 40 90)");
        assert!(n.get("sheet").unwrap().all("pin").next().unwrap().compact().contains("(justify right)") && ends(&n).contains(&[162., 40.]));
        undone(&mut doc);
        // A no-connect goes along where wires do, and when it is turned.
        for (edit, pin, at) in [(Edit::Drag { ids: vec![pins[2]], delta: [0., 2.] }, "(at 150 57 180)", [150., 57.]), (Edit::Flip { ids: vec![pins[2]], center: [1., 2.], mirror: Mirror::Horizontal }, "(at 170 55 0)", [170., 55.]), (Edit::Rotate { ids: vec![pins[2]], center: [1., 2.], degrees: 90. }, "(at 165 60 270)", [165., 60.])] {
            doc.apply("", &edit).unwrap();
            let n = read(&mut doc);
            assert_eq!((places(&n)[2].as_str(), n.get("no_connect").unwrap().xy("at").unwrap()), (pin, at), "{edit:?}");
            undone(&mut doc);
        }
        assert!(doc.apply("", &Edit::Delete { ids: vec![pins[0]] }).unwrap_err().contains("one of its pins"));
    }
}
