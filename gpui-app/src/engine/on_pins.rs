//! KiCad's Pin Helpers: a wire, a cross or a label on each of the pins chosen.
use super::back_nets::Pin;
use super::*;
use crate::editors::{sexpr::{Sexpr, list}, tools::{LabelKind, PutOn}};
use serde::{Deserialize, Serialize};

/// An end to put something on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PinSpot {
    pub at: XY,
    /// Which way a wire leaves it, one long.
    pub away: XY,
    /// What a label here says, and its direction.
    pub name: String,
    pub shape: String,
}
impl PinSpot {
    /// Which way a label points: 0 right, 90 up.
    pub fn turn(&self) -> f64 {
        (-self.away[1]).atan2(self.away[0]).to_degrees().rem_euclid(360.).round()
    }
}

/// The direction of a label on a pin of this kind.
fn shape(kind: &str) -> &'static str {
    match kind {
        "bidirectional" => "bidirectional",
        "output" => "output",
        "tri_state" => "tri_state",
        "unspecified" => "passive",
        _ => "input",
    }
}
/// `reference` without the letter of the unit.
pub(super) fn of_symbol(pin: &Pin, reference: &str) -> PinSpot {
    let name = if pin.shown.is_empty() { format!("{reference}_{}", pin.number) } else { pin.shown.clone() };
    PinSpot { at: pin.at, away: pin.away.map(f64::round), name, shape: shape(&pin.kind).into() }
}
/// A pin of a sheet, whose name the person sees as `shown`.
pub(super) fn of_sheet(pin: &Sexpr, shown: String) -> Option<PinSpot> {
    let turn = pin.get("at")?.num(2).unwrap_or(0.).to_radians();
    // Its text runs into the sheet, and it is turned to the side it is on.
    let away = [turn.cos().round(), -turn.sin().round()];
    Some(PinSpot { at: pin.xy("at")?, away, name: shown, shape: shape(&pin.arg(1)).into() })
}

/// A wire from each end, one step of the grid long, whose other ends all moved by `delta`. Each begins straight on.
/// They turn one step after another, so that none lies on another.
pub fn leads(spots: &[PinSpot], delta: XY, step: f64) -> Vec<Vec<XY>> {
    let step = if step > 0. { step } else { 1.27 };
    spots.iter().map(|s| {
        let end = [0, 1].map(|i| s.at[i] + s.away[i] * step + delta[i]);
        // Along the way of the pin, and across it.
        let (k, c) = if s.away[0] != 0. { (0, 1) } else { (1, 0) };
        if delta[c].abs() < 1e-6 {
            return if (end[k] - s.at[k]).abs() < 1e-6 { vec![] } else { vec![s.at, end] };
        }
        // Those on the same side that the way across comes to first turn later, or it would run into them.
        let ahead = |o: &&PinSpot| o.away == s.away && (o.at[c] - s.at[c]) * delta[c].signum() < -1e-6;
        let place = 1 + spots.iter().filter(ahead).count();
        let knee = end[k] - s.away[k] * step * place as f64;
        // Not back into the symbol while there is room to turn right at the pin.
        let knee = if (knee - s.at[k]) * s.away[k] < 0. { s.at[k] } else { knee };
        let mut turn = [s.at; 2];
        (turn[0][k], turn[1][k], turn[1][c]) = (knee, knee, end[c]);
        let mut out = vec![s.at];
        for p in [turn[0], turn[1], end] {
            if (0..2).any(|i| (p[i] - out[out.len() - 1][i]).abs() > 1e-6) {
                out.push(p);
            }
        }
        out
    }).collect()
}

impl Doc {
    /// What is put on these ends, in one step.
    pub(super) fn put_on(&self, spots: &[PinSpot], what: PutOn) -> R<board_edits::Batch> {
        let mut batch = board_edits::Batch::default();
        match what {
            PutOn::Wires { delta, step } => for path in leads(spots, delta, step) {
                batch.put.extend(placement::wire(&path, false)?);
            },
            PutOn::NoConnects => for s in spots {
                batch.put.push(list("no_connect", [list("at", s.at.map(crate::editors::sexpr::num)), placement::fresh()]));
            },
            PutOn::Labels(kind) => for s in spots {
                // A local label has no direction.
                let shape = if kind == LabelKind::Local { "" } else { &s.shape };
                batch.put.push(self.new_label(kind, &s.name, s.at, s.turn(), shape));
            },
        }
        if batch.put.is_empty() { Err("Select the pins first".into()) } else { Ok(batch) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr;

    fn spot(at: XY, away: XY) -> PinSpot {
        PinSpot { at, away, name: String::new(), shape: String::new() }
    }
    #[test]
    fn a_label_says_what_the_pin_does() {
        let font = "(effects (font (size 1.27 1.27)))";
        let library = format!(r#"(symbol "T:M" (symbol "M_1_1"
            (pin input line (at -5.08 0 0) (length 2.54) (name "GPIO" {font}) (number "7" {font}) (alternate "TX" output line))
            (pin passive line (at 5.08 0 180) (length 2.54) (name "~" {font}) (number "8" {font}))
            (pin unspecified line (at 0 5.08 270) (length 2.54) (name "~{{RST}}" {font}) (number "9" {font}))))"#);
        let symbol = |more: &str| format!(r#"(symbol (lib_id "T:M") (at 100 50 0) (unit 1) {more})"#);
        let of = |more: &str| -> Vec<PinSpot> {
            let (l, s) = (sexpr::parse(&library).unwrap(), sexpr::parse(&symbol(more)).unwrap());
            back_nets::pins(&l, &s, 1).iter().map(|p| of_symbol(p, "U3")).collect()
        };
        let say = |s: &PinSpot| (s.name.clone(), s.shape.clone(), s.turn());
        let all = of("");
        assert_eq!(all.iter().map(say).collect::<Vec<_>>(), [("GPIO".into(), "input".into(), 180.), ("U3_8".into(), "input".into(), 0.), ("~{RST}".into(), "passive".into(), 90.)]);
        assert_eq!(say(&of(r#"(pin "7" (uuid "x") (alternate "TX"))"#)[0]), ("TX".into(), "output".into(), 180.));
    }
    #[test]
    fn sheet_pins_lead_out_of_their_sheet() {
        let of = |turn: u32| of_sheet(&sexpr::parse(&format!(r#"(pin "CLK" output (at 50 60 {turn}))"#)).unwrap(), "CLK".into()).unwrap();
        // 0 is on the right side, 180 on the left, 90 on top.
        assert_eq!([0, 90, 180, 270].map(|t| of(t).away.map(|v| v + 0.)), [[1., 0.], [0., -1.], [-1., 0.], [0., 1.]]);
        assert_eq!((of(0).shape.as_str(), of(180).turn()), ("output", 180.));
    }
    #[test]
    fn wires_from_several_pins_keep_apart() {
        let step = 1.27;
        // Straight on they only get longer.
        let two = [spot([0., 0.], [1., 0.]), spot([0., 2.54], [1., 0.])];
        assert_eq!(leads(&two, [0.; 2], step), [vec![[0., 0.], [1.27, 0.]], vec![[0., 2.54], [1.27, 2.54]]]);
        assert_eq!(leads(&two, [-1.27, 0.], step), [vec![], Vec::<XY>::new()], "back on the pin there is no wire");
        // Moved across, up or down and to every side, no two touch.
        let on = |p: XY, [a, b]: [XY; 2]| (0..2).all(|i| p[i] > a[i].min(b[i]) - 1e-6 && p[i] < a[i].max(b[i]) + 1e-6);
        let meet = |a: [XY; 2], b: [XY; 2]| {
            // Level and upright runs only: they meet where their boxes do.
            (0..2).all(|i| a[0][i].min(a[1][i]) <= b[0][i].max(b[1][i]) + 1e-6 && b[0][i].min(b[1][i]) <= a[0][i].max(a[1][i]) + 1e-6)
        };
        for away in [[1., 0.], [-1., 0.], [0., 1.], [0., -1.]] {
            let spots: Vec<PinSpot> = [2, 0, 3, 1].map(|i| spot([away[1] * 2.54 * i as f64, away[0] * 2.54 * i as f64], away)).into();
            for across in [-10.16, -2.54, 1.27, 5.08] {
                let delta = [away[0] * 12.7 + away[1] * across, away[1] * 12.7 + away[0] * across];
                let all = leads(&spots, delta, step);
                for (i, a) in all.iter().enumerate() {
                    assert_eq!((a[0], a.len()), (spots[i].at, 4));
                    assert!(on(a[0], [a[0], a[1]]) && a.windows(2).all(|w| w[0][0] == w[1][0] || w[0][1] == w[1][1]), "{a:?}");
                    for b in &all[..i] {
                        assert!(!a.windows(2).any(|x| b.windows(2).any(|y| meet([x[0], x[1]], [y[0], y[1]]))), "{away:?} {across}: {a:?} {b:?}");
                    }
                }
            }
        }
    }
}
