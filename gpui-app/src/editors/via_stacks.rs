//! Microvia stacks as KiCad has them: one micro via for each step between two copper layers, right
//! above one another or each beside the last. What a stack is, its presets in the project, and how
//! it stands in a board (`pcb_via_stack.cpp`, `via_stack_preset.cpp`).
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::sexpr::{Sexpr, atom, list, num, quote};
use crate::canvas::XY;

/// What the generated item is called in a board.
pub const TYPE: &str = "via_stack";
/// Where the project keeps the presets.
pub const PRESETS: &str = "/board/design_settings/via_stack_presets";
/// The most that KiCad takes for the distance between two steps, in mm.
pub const FARTHEST: f64 = 25.;
/// The longest that KiCad counts, in mm.
const LONGEST: f64 = i32::MAX as f64 / 1e6;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stack {
    /// From the first copper layer to the last. It is placed in this order.
    pub ends: [String; 2],
    #[serde(default)]
    pub staggered: bool,
    /// The size of a micro via of the net's class instead of its own.
    #[serde(default)]
    pub by_class: bool,
    pub size: f64,
    pub drill: f64,
    #[serde(default)]
    pub filled: bool,
    #[serde(default)]
    pub capped: bool,
    /// From one via to the next, when they are staggered.
    #[serde(default)]
    pub pitch: f64,
    /// The name of the preset it came from.
    #[serde(default)]
    pub preset: String,
    /// Where the vias are, from the first layer on. Those that are missing go on as the last did.
    pub hops: Vec<XY>,
}

fn away(a: XY, b: XY) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn is_copper(layer: &str) -> bool {
    let inner = || layer.strip_prefix("In")?.strip_suffix(".Cu")?.parse::<u8>().ok();
    layer == "F.Cu" || layer == "B.Cu" || inner().is_some_and(|n| (1..=30).contains(&n) && layer == format!("In{n}.Cu"))
}
fn nm(p: XY) -> XY {
    p.map(|v| (v * 1e6).round() / 1e6)
}

impl Default for Stack {
    /// As a new preset is in KiCad.
    fn default() -> Self {
        Self {
            ends: ["F.Cu".into(), "In1.Cu".into()],
            staggered: false,
            by_class: false,
            size: 0.,
            drill: 0.,
            filled: true,
            capped: false,
            pitch: 0.,
            preset: String::new(),
            hops: vec![],
        }
    }
}

impl Stack {
    /// As KiCad takes an entry: what is missing or no use is as in a new preset.
    fn of_preset(v: &Value) -> Option<Self> {
        let new = Self::default();
        let copper = |k: &str, other: &str| v[k].as_str().filter(|l| is_copper(l)).unwrap_or(other).to_owned();
        let yes = |k: &str, other: bool| v[k].as_bool().unwrap_or(other);
        let size = |k: &str| v[k].as_f64().filter(|v| (0. ..=LONGEST).contains(v)).unwrap_or(0.);
        Some(Self {
            preset: v["name"].as_str().filter(|n| !n.is_empty())?.to_owned(),
            ends: [copper("start_layer", &new.ends[0]), copper("end_layer", &new.ends[1])],
            staggered: yes("staggered", new.staggered),
            by_class: yes("use_netclass", new.by_class),
            size: size("via_size"),
            drill: size("via_drill"),
            filled: yes("filled", new.filled),
            capped: yes("capped", new.capped),
            pitch: v["pitch"].as_f64().unwrap_or(0.).clamp(0., FARTHEST),
            hops: vec![],
        })
    }
    /// Of several with one name only the first counts, however it is written.
    fn of_presets(all: &[Value]) -> Vec<Self> {
        let mut out: Vec<Self> = vec![];
        for s in all.iter().filter_map(Self::of_preset) {
            if !out.iter().any(|o| o.named(&s.preset)) {
                out.push(s);
            }
        }
        out
    }
    /// Whether this is the preset of that name. Capitals make no difference, as in KiCad.
    pub fn named(&self, name: &str) -> bool {
        self.preset.to_lowercase() == name.to_lowercase()
    }
    /// The presets in the project of this board.
    pub fn presets(board: &std::path::Path) -> Vec<Self> {
        let project = std::fs::read(board.with_extension("kicad_pro")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        project.as_ref().and_then(|p| p.pointer(PRESETS)).and_then(Value::as_array).map_or(vec![], |all| Self::of_presets(all))
    }
    /// The same with a size of its own where it has none, and room between its steps.
    #[must_use]
    pub fn sized(mut self, size: f64, drill: f64) -> Self {
        self.size = if self.size > 0. { self.size } else { size };
        self.drill = if self.drill > 0. { self.drill } else { drill };
        if self.staggered && self.pitch <= 0. {
            self.pitch = self.size * 2.;
        }
        self
    }
    /// The same from the other end.
    #[must_use]
    pub fn turned(mut self) -> Self {
        self.ends.reverse();
        self.hops.reverse();
        self
    }
    /// Where the via of step `i` is.
    pub fn hop(&self, i: usize) -> XY {
        let first = self.hops.first().copied().unwrap_or_default();
        if !self.staggered {
            return first;
        }
        if let Some(at) = self.hops.get(i) {
            return *at;
        }
        if let [.., a, b] = self.hops[..] {
            let long = away(a, b);
            if long > 1e-6 {
                let k = self.pitch / long * (i + 1 - self.hops.len()) as f64;
                return nm([b[0] + (b[0] - a[0]) * k, b[1] + (b[1] - a[1]) * k]);
            }
        }
        nm([first[0] + self.pitch * i as f64, first[1]])
    }
    /// Where a staggered stack goes on to with the pointer at `to`: one step from its last via, in one
    /// of eight directions or in any.
    pub fn onward(&self, to: XY, free: bool) -> XY {
        let last = self.hops.last().copied().unwrap_or(to);
        let mut turn = if away(last, to) > 1e-9 { (to[1] - last[1]).atan2(to[0] - last[0]) } else { 0. };
        if !free {
            let eighth = std::f64::consts::FRAC_PI_4;
            turn = (turn / eighth).round() * eighth;
        }
        nm([last[0] + self.pitch * turn.cos(), last[1] + self.pitch * turn.sin()])
    }
    /// The one via that a stack without steps aside is to the router.
    pub fn span(&self) -> super::tools::Span {
        super::tools::Span { ends: self.ends.clone(), micro: true, size: self.size, drill: self.drill, stack: Some(Box::new(Self { hops: vec![], ..self.clone() })) }
    }
    /// What is wrong with it, before a board is asked.
    pub fn check(&self) -> Result<(), String> {
        if self.ends[0] == self.ends[1] {
            return Err("A microvia stack needs two different copper layers".into());
        }
        if !self.by_class && !(self.drill > 0. && self.drill < self.size) {
            return Err("The hole of a via is smaller than the via".into());
        }
        if self.staggered && !(self.pitch > 0. && self.pitch <= FARTHEST) {
            return Err(format!("The vias of a staggered stack are above 0 and up to {FARTHEST} mm apart"));
        }
        Ok(())
    }

    /// From a `generated` item. Nothing for one of another sort.
    pub fn read(n: &Sexpr) -> Option<Self> {
        if n.key() != "generated" || n.get("type")?.arg(0) != TYPE {
            return None;
        }
        let word = |k: &str| n.get(k).map(|v| v.arg(0)).unwrap_or_default();
        let size = |k: &str| n.get(k).and_then(|v| v.num(0)).unwrap_or(0.);
        let point = |p: &Sexpr| Some([p.num(0)?, p.num(1)?]);
        let hops: Vec<XY> = n.at(&["hops", "pts"]).into_iter().flat_map(|p| p.all("xy")).filter_map(point).collect();
        let first = n.at(&["origin", "xy"]).and_then(point);
        Some(Self {
            ends: [word("start_layer"), word("end_layer")],
            staggered: word("style") == "staggered",
            by_class: word("use_netclass") == "yes",
            size: size("via_size"),
            drill: size("via_drill"),
            filled: word("filled") == "yes",
            capped: word("capped") == "yes",
            pitch: size("pitch"),
            preset: word("preset"),
            hops: if hops.is_empty() { first.into_iter().collect() } else { hops },
        })
    }
    /// The `generated` item, as KiCad writes it.
    pub fn node(&self, uuid: &str, members: &[String], locked: bool) -> Sexpr {
        let yes = |k: &str, on: bool| list(k, [atom(if on { "yes" } else { "no" })]);
        let xy = |p: &XY| list("xy", p.map(num));
        let mut n = vec![list("uuid", [quote(uuid)]), list("type", [atom(TYPE)]), list("name", [quote("Microvia Stack")]), list("layer", [quote(&self.ends[0])])];
        if locked {
            n.push(yes("locked", true));
        }
        n.extend([yes("capped", self.capped), list("end_layer", [quote(&self.ends[1])]), yes("filled", self.filled)]);
        if self.staggered {
            n.push(list("hops", [list("pts", self.hops.iter().map(xy))]));
        }
        n.extend([
            list("origin", [xy(&self.hop(0))]),
            list("pitch", [num(self.pitch)]),
            list("preset", [quote(&self.preset)]),
            list("start_layer", [quote(&self.ends[0])]),
            list("style", [quote(if self.staggered { "staggered" } else { "stacked" })]),
            yes("use_netclass", self.by_class),
            list("via_drill", [num(self.drill)]),
            list("via_size", [num(self.size)]),
            list("members", members.iter().map(|m| quote(m))),
        ]);
        list("generated", n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr;
    use core::prelude::v1::test;

    #[test]
    fn a_stack_reads_as_it_was_written() {
        let stacked = Stack { ends: ["F.Cu".into(), "In2.Cu".into()], size: 0.25, drill: 0.1, capped: true, preset: "HDI 1+N+1".into(), hops: vec![[20., 20.]], ..Stack::default() };
        let staggered = Stack { ends: ["In3.Cu".into(), "In1.Cu".into()], staggered: true, by_class: true, filled: false, pitch: 0.45, hops: vec![[40., 20.], [40.45, 20.]], ..stacked.clone() };
        for (s, locked) in [(&stacked, false), (&staggered, true)] {
            let n = s.node("u", &["a".into(), "b".into()], locked);
            assert_eq!(Stack::read(&sexpr::parse(&n.compact()).unwrap()).as_ref(), Some(s));
            assert_eq!((n.get("locked").is_some(), n.get("members").unwrap().items().len()), (locked, 3));
        }
        assert!(Stack::read(&sexpr::parse("(generated (type tuning_pattern))").unwrap()).is_none());
    }
    #[test]
    fn steps_go_on_as_the_last_one_did() {
        let mut s = Stack { staggered: true, pitch: 0.5, hops: vec![[1., 1.]], ..Stack::default() };
        assert_eq!([s.hop(0), s.hop(2)], [[1., 1.], [2., 1.]]);
        assert_eq!(s.onward([1.1, 5.], false), [1., 1.5]);
        assert_eq!(s.onward([3., 3.2], false), [1.353553, 1.353553]);
        assert_eq!(s.onward([4., 5.], true), [1.3, 1.4]);
        s.hops.push([1., 1.5]);
        assert_eq!(s.hop(3), [1., 2.5]);
        s.staggered = false;
        assert_eq!(s.hop(3), [1., 1.]);
        // Without a size it is that of the next via, and the steps are two of them.
        let s = Stack { staggered: true, ..Stack::default() }.sized(0.3, 0.1);
        assert_eq!((s.size, s.drill, s.pitch), (0.3, 0.1, 0.6));
        assert!(s.check().is_ok() && Stack { pitch: 26., ..s.clone() }.check().is_err() && Stack { drill: 0.3, ..s }.check().is_err());
    }
    #[test]
    fn presets_are_taken_as_kicad_takes_them() {
        let all = serde_json::json!([
            {"name": "HDI", "start_layer": "F.Cu", "end_layer": "In2.Cu", "pitch": 0.4, "via_size": 0.3, "via_drill": 0.1},
            {"name": "hdi", "start_layer": "F.Cu", "end_layer": "In3.Cu", "pitch": 0.9},
            {"name": "No end", "start_layer": "B.Cu", "pitch": 99, "via_size": -1, "via_drill": 1e9, "filled": "?"},
            {"name": "Odd", "start_layer": "F.SilkS", "end_layer": "In31.Cu", "pitch": -3, "filled": false},
            {"start_layer": "F.Cu"}, 7,
        ]);
        let got = Stack::of_presets(all.as_array().unwrap());
        assert_eq!(got.iter().map(|s| (s.preset.as_str(), [s.ends[0].as_str(), s.ends[1].as_str()], s.pitch, s.filled)).collect::<Vec<_>>(), [
            ("HDI", ["F.Cu", "In2.Cu"], 0.4, true),
            ("No end", ["B.Cu", "In1.Cu"], FARTHEST, true),
            ("Odd", ["F.Cu", "In1.Cu"], 0., false),
        ]);
        assert_eq!([got[1].size, got[1].drill], [0., 0.]);
        assert!(got[0].named("hDi") && !got[0].named("HDI 2"));
    }
}
