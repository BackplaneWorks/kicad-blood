//! The ends on a sheet that nothing is connected to yet, by KiCad's rules: a click on one starts a wire there.
use super::pin_swaps::{At, drawn, nm};
use super::update_pcb::word;
use super::*;
use crate::editors::sexpr::Sexpr;
use crate::editors::tools::Starts;

/// An end that is free, and what a click on it begins.
#[derive(Clone, Debug, PartialEq)]
pub struct LooseEnd {
    /// What has to be under the pointer: the item, or the symbol of a pin.
    pub owner: u64,
    pub at: XY,
    pub starts: Starts,
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    /// Of the symbol at this place in the sheet.
    Pin(usize),
    Label,
    Wire,
    Bus,
    Entry,
    Dot,
    Cross,
}

/// How far a point is from a line, in nanometres.
fn away(p: At, [a, b]: [At; 2]) -> f64 {
    let ([vx, vy], [wx, wy]) = ([b.0 - a.0, b.1 - a.1].map(|v| v as f64), [p.0 - a.0, p.1 - a.1].map(|v| v as f64));
    let long = vx * vx + vy * vy;
    let t = if long > 0. { ((vx * wx + vy * wy) / long).clamp(0., 1.) } else { 0. };
    (wx - vx * t).hypot(wy - vy * t)
}

/// `shown`: the name of a label as the person sees it, that of a sheet's pin in its sheet.
/// Each free end with the place of its item in the sheet; for a pin of a sheet the place of that pin in it too.
fn free(sheet: &Sexpr, unit: impl Fn(&Sexpr) -> u32, shown: impl Fn(&Sexpr, Option<&str>) -> String) -> Vec<((usize, Option<usize>), XY, Starts)> {
    let pins = drawn(sheet, unit);
    let (mut ends, mut lines, mut buses): (HashMap<At, Vec<(usize, End)>>, _, _) = (HashMap::new(), vec![], vec![]);
    // Items by a number of their own, so that one does not count as connected to itself.
    let mut own = 0;
    let mut put = |at: XY, own: usize, end: End| ends.entry(nm(at)).or_default().push((own, end));
    let mut open: Vec<(usize, (usize, Option<usize>), XY, End, bool)> = vec![];
    let mut entries = vec![];
    for (i, pin) in &pins {
        own += 1;
        put(pin.at, own, End::Pin(*i));
        if !pin.hidden && !matches!(pin.kind.as_str(), "no_connect" | "free") {
            open.push((own, (*i, None), pin.at, End::Pin(*i), false));
        }
    }
    let mut out = vec![];
    for (i, n) in sheet.items().iter().enumerate() {
        own += 1;
        let at = n.xy("at");
        match (n.key(), at) {
            ("label" | "global_label" | "hierarchical_label" | "netclass_flag" | "directive_label", Some(at)) => {
                put(at, own, End::Label);
                if n.key().ends_with("label") && n.key() != "directive_label" {
                    open.push((own, (i, None), at, End::Label, sheet_drag::names_bus(&shown(n, None))));
                }
            }
            ("junction", Some(at)) => put(at, own, End::Dot),
            ("no_connect", Some(at)) => put(at, own, End::Cross),
            ("bus_entry", Some(at)) => {
                let Some(size) = n.xy("size") else { continue };
                let two = [at, [at[0] + size[0], at[1] + size[1]]];
                two.iter().for_each(|p| put(*p, own, End::Entry));
                entries.push((i, two));
            }
            ("sheet", _) => for (k, pin) in n.items().iter().enumerate().filter(|(_, p)| p.key() == "pin") {
                let Some(at) = pin.xy("at") else { continue };
                own += 1;
                put(at, own, End::Label);
                open.push((own, (i, Some(k)), at, End::Label, sheet_drag::names_bus(&shown(pin, Some(&word(n, "uuid"))))));
            },
            ("wire" | "bus" | "polyline", _) => {
                let points: Vec<XY> = n.get("pts").into_iter().flat_map(|p| p.all("xy")).filter_map(|p| Some([p.num(0)?, p.num(1)?])).collect();
                let [a, b] = points[..] else { continue };
                if n.key() == "polyline" {
                    out.extend([a, b].map(|p| ((i, None), p, Starts::Line)));
                    continue;
                }
                let bus = n.key() == "bus";
                let end = if bus { End::Bus } else { End::Wire };
                if bus { buses.push([a, b].map(nm)) } else { lines.push([a, b].map(nm)) }
                for p in [a, b] {
                    put(p, own, end);
                    open.push((own, (i, None), p, end, bus));
                }
            }
            _ => {}
        }
    }
    let kind = |bus: bool| if bus { Starts::Bus } else { Starts::Wire };
    for (own, item, at, end, bus) in open {
        let there = ends[&nm(at)].iter().filter(|o| o.0 != own).map(|o| o.1);
        let joined = there.into_iter().any(|other| match end {
            // Pins drawn on one another in one symbol are one to the person.
            End::Pin(symbol) => match other {
                End::Pin(o) => o != symbol,
                End::Bus | End::Entry => false,
                _ => true,
            },
            End::Label => matches!(other, End::Pin(_) | End::Cross | End::Label),
            End::Wire => other != End::Bus,
            _ => !matches!(other, End::Wire | End::Pin(_)),
        });
        // A label holds on to a line anywhere, one step of the sheet beside it too.
        let held = || end == End::Label && lines.iter().chain(&buses).any(|l| away(nm(at), *l) <= 100.5);
        if !joined && !held() {
            out.push((item, at, kind(bus)));
        }
    }
    for (i, two) in entries {
        let wire = two.map(|p| ends[&nm(p)].iter().any(|o| o.1 == End::Wire));
        let bus = two.map(|p| buses.iter().any(|l| away(nm(p), *l) < 0.5));
        let taken = match () {
            _ if wire[0] && bus[1] || wire[1] && bus[0] => continue,
            _ if wire[0] || bus[0] => Some(0),
            _ if wire[1] || bus[1] => Some(1),
            _ => None,
        };
        // Before it has a bus it is one that looks for a bus.
        let starts = kind(!bus.contains(&true));
        out.extend((0..2).filter(|k| Some(*k) != taken).map(|k| ((i, None), two[k], starts)));
    }
    out
}

impl Doc {
    pub(super) fn free_ends(&mut self) -> R<Vec<LooseEnd>> {
        let sheet = self.whole_sheet()?;
        let ids: HashMap<(u64, u64), u64> = self.items.iter().zip(&self.ids).map(|(t, id)| ((t.uuid_hi, t.uuid_lo), *id)).collect();
        let id = |n: &Sexpr| ids.get(&uuid_words(&word(n, "uuid"))?).copied();
        let vars = std::cell::OnceCell::new();
        let shown = |n: &Sexpr, sheet: Option<&str>| self.spelled(&n.arg(0), "", sheet, &vars);
        Ok(free(&sheet, |n| self.unit_here(n).1, shown).into_iter().filter_map(|((i, pin), at, starts)| {
            let n = &sheet.items()[i];
            Some(LooseEnd { owner: id(pin.map_or(n, |k| &n.items()[k]))?, at, starts })
        }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::pin_swaps::tests::{label, sheet, wire};
    use super::*;
    use crate::editors::sexpr;

    /// The part of the helper has pins at x 94.92 and 105.08, on y 50 and 80.
    fn found(items: &str) -> Vec<(f64, f64, Starts)> {
        let mut all: Vec<_> = free(&sexpr::parse(&sheet(items)).unwrap(), |n| word(n, "unit").parse().unwrap(), |n, _| n.arg(0).replace("${DATA}", "D[0..7]")).into_iter().map(|f| (f.1[0], f.1[1], f.2)).collect();
        all.sort_by(|a, b| (a.1, a.0).partial_cmp(&(b.1, b.0)).unwrap());
        all
    }
    use Starts::{Bus, Line, Wire};

    #[test]
    fn what_nothing_holds_is_free() {
        let far = [(94.92, 80., Wire), (105.08, 80., Wire)];
        let with = |more: &[(f64, f64, Starts)]| more.iter().chain(&far).copied().collect::<Vec<_>>();
        assert_eq!(found(""), with(&[(94.92, 50., Wire), (105.08, 50., Wire)]));
        // A wire takes one pin and has an end itself.
        let one = wire(41, [105.08, 120.], [50.; 2]);
        assert_eq!(found(&one), with(&[(94.92, 50., Wire), (120., 50., Wire)]));
        // Where wires, a label or a cross are, nothing is free.
        let bent = one.clone() + &wire(42, [120.; 2], [50., 60.]) + &label(43, "label", "A", 120., 60.);
        assert_eq!(found(&bent), with(&[(94.92, 50., Wire)]));
        let cross = r#"(no_connect (at 94.92 50) (uuid "40000000-0000-4000-8000-000000000050"))"#;
        assert_eq!(found(&(bent + cross)), far);
        // A label on the middle of a wire is held by it, one beside it is not; a bus is started by its name.
        let names = one + &label(44, "label", "A", 110., 50.) + &label(45, "global_label", "D[0..7]", 110., 60.) + &label(46, "label", "B", 100., 60.);
        assert_eq!(found(&names), with(&[(94.92, 50., Wire), (120., 50., Wire), (100., 60., Wire), (110., 60., Bus)]));
        // So it is when the name comes from the project; one that is not known names a single net.
        let named = label(47, "label", "${DATA}", 100., 60.) + &label(48, "label", "${OTHER}", 110., 60.);
        assert_eq!(found(&named)[2..4], [(100., 60., Bus), (110., 60., Wire)]);
    }
    #[test]
    fn an_entry_looks_for_a_bus_first() {
        let entry = r#"(bus_entry (at 30 30) (size 2.54 -2.54) (stroke (width 0) (type default)) (uuid "40000000-0000-4000-8000-000000000060"))"#;
        let bus = |x: f64, y: [f64; 2]| wire(61, [x; 2], y).replace("(wire", "(bus");
        let near = |items: &str| found(items).into_iter().filter(|f| f.0 < 60.).collect::<Vec<_>>();
        assert_eq!(near(entry), [(32.54, 27.46, Bus), (30., 30., Bus)]);
        // A bus through either end, past it on both sides: the other end takes a wire.
        assert_eq!(near(&(entry.to_owned() + &bus(30., [10., 40.]))), [(30., 10., Bus), (32.54, 27.46, Wire), (30., 40., Bus)]);
        assert_eq!(near(&(entry.to_owned() + &bus(32.54, [10., 40.]))), [(32.54, 10., Bus), (30., 30., Wire), (32.54, 40., Bus)]);
        let both = entry.to_owned() + &bus(30., [10., 40.]) + &wire(62, [32.54, 50.], [27.46; 2]);
        assert_eq!(near(&both), [(30., 10., Bus), (50., 27.46, Wire), (30., 40., Bus)]);
    }
    #[test]
    fn hidden_and_unconnected_pins_start_nothing() {
        let text = sheet("(polyline (pts (xy 1 1) (xy 5 1)) (stroke (width 0) (type default)) (uuid \"40000000-0000-4000-8000-000000000070\"))");
        let text = text.replacen("(pin passive line", "(pin no_connect line", 1).replacen("(length 1.27) (name \"P2\"", "(length 1.27) (hide yes) (name \"P2\"", 1);
        let all = free(&sexpr::parse(&text).unwrap(), |n| word(n, "unit").parse().unwrap(), |n, _| n.arg(0));
        assert_eq!(all.iter().map(|f| (f.1[1], f.2)).collect::<Vec<_>>(), [(1., Line), (1., Line), (80., Wire), (80., Wire)]);
    }
}
