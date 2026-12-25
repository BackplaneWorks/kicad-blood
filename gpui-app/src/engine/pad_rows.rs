//! The settings of one pad in the side panel. Each comes with what `KiCad` changes along with it, by the same way
//! into the file as Pad Properties.
use super::super::board_edits::{self, length, positive};
use super::super::pads::{self, CHAMFERED, CIRCLE, CUSTOM, Look, MIXED, Place, ROUNDED, THROUGH};
use super::super::padstack::Machining;
use super::super::{teardrops, *};
use crate::editors::sexpr::{Sexpr, num, quote};

const TYPE: &str = "Pad type";
const SHAPE: &str = "Pad shape";
const BORE: &str = "Hole shape";
const BORES: [&str; 2] = ["round", "slot"];
const PIN: [(&str, &str); 2] = [("Pin name", "pinfunction"), ("Pin type", "pintype")];
const SIZE: [&str; 2] = ["Size X", "Size Y"];
const HOLE: [&str; 2] = ["Hole size X", "Hole size Y"];
const USE: &str = "Used as";
const SIMULATED: &str = "In simulations";
const COPPER: &str = "Copper layers";
const COPPERS: [&str; 3] = [pads::ALL, pads::ENDS, pads::USED];
const DIE: &str = "Length in the package";
const DELAY: &str = "Delay in the package, ps";
const RADIUS: [&str; 2] = ["Corner radius, %", "Corner radius"];
const CHAMFER: &str = "Chamfer, %";
const PASTE_SHARE: &str = "Paste expansion, %";
const OWN: [&str; 5] = ["Clearance", "Mask expansion", "Paste expansion", "Thermal gap", "Thermal spoke width"];
const SPOKES: &str = "Thermal spoke angle";
const JOIN: &str = "Joins zones by";
const JOINED: &str = "as the footprint or the zone has it";

/// What a setting of a pad can be, where that is a list. Others can be typed for the type of a pin.
pub fn choices(key: &str) -> Vec<String> {
    let of = |all: &[&str]| all.iter().map(|c| c.to_string()).collect();
    match key {
        TYPE => pads::KINDS.iter().map(|k| k.1.to_owned()).collect(),
        // A custom one is drawn in the footprint editor.
        SHAPE => of(&pads::SHAPES[..CUSTOM]),
        BORE => of(&BORES),
        USE => pads::PROPERTIES.iter().map(|k| k.1.to_owned()).collect(),
        SIMULATED => of(&pads::SIMULATED),
        COPPER => of(&COPPERS),
        JOIN => std::iter::once(JOINED).chain(pads::JOINS).map(str::to_owned).collect(),
        "Pin type" => of(crate::editors::symbol_editor::PIN_TYPES),
        _ => vec![],
    }
}

fn plain(v: f64) -> String {
    num((v * 1e6).round() / 1e6).text()
}
fn percent(v: f64) -> String {
    num((v * 1e8).round() / 1e6).text()
}
fn figure(value: &str) -> R<f64> {
    let v = value.trim().trim_end_matches(['%', '°']).trim_end();
    v.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("{value} is not a number"))
}
fn share(value: &str) -> R<f64> {
    figure(value).map(|v| (v * 1e6).round() / 1e8)
}
fn pick(key: &str, value: &str, all: &[String]) -> R<usize> {
    let at = all.iter().position(|c| c.eq_ignore_ascii_case(value));
    at.ok_or_else(|| format!("{key} is one of: {}", all.join("; ")))
}
fn round_cornered(shape: usize) -> bool {
    matches!(shape, ROUNDED | CHAMFERED | MIXED)
}

/// After its kind, its footprint and its number.
pub(super) fn rows(pad: &Sexpr, look: &Look, turn: f64) -> Properties {
    let mut out: Properties = vec![];
    let mut add = |key: &str, value: String| out.push((key.into(), value, true));
    let (_, _, holed, joins) = pads::KINDS[look.kind];
    if joins {
        add("Number", look.number.clone());
        add("Net", look.net.clone());
        for (key, word) in PIN {
            add(key, pad.get(word).map(|n| text_vars::plain(&n.arg(0))).unwrap_or_default());
        }
    }
    add("X", plain(look.at[0]));
    add("Y", plain(look.at[1]));
    add("Angle", plain((look.angle + turn).rem_euclid(360.)));
    add(TYPE, pads::KINDS[look.kind].1.into());
    // Copper that differs from layer to layer is for Pad Properties, as in KiCad.
    if look.stack == 0 {
        add(SHAPE, pads::SHAPES[look.shape].into());
        add(SIZE[0], plain(look.size[0]));
        if look.shape != CIRCLE {
            add(SIZE[1], plain(look.size[1]));
        }
        if matches!(look.shape, ROUNDED | MIXED) {
            add(RADIUS[0], percent(look.radius));
            // The file has the share with six decimals, so the last one of this would be noise.
            add(RADIUS[1], plain((look.radius * look.size[0].min(look.size[1]) * 1e5).round() / 1e5));
        }
        if matches!(look.shape, CHAMFERED | MIXED) {
            add(CHAMFER, percent(look.chamfer));
        }
    }
    if holed {
        add(BORE, BORES[usize::from(look.slot)].into());
        add(HOLE[0], plain(look.hole[0]));
        if look.slot {
            add(HOLE[1], plain(look.hole[1]));
        }
        if !look.slot {
            for (key, value) in look.machining.rows(look.kind == THROUGH) {
                add(&key, value);
            }
        }
    }
    add(USE, pads::PROPERTIES[look.property].1.into());
    add(SIMULATED, pads::SIMULATED[look.simulated].into());
    if look.kind == THROUGH && COPPERS.contains(&look.copper.as_str()) {
        add(COPPER, look.copper.clone());
    }
    if joins {
        add(DIE, plain(look.die));
        add(DELAY, plain(look.delay));
    }
    let own = |v: Option<f64>| v.map(plain).unwrap_or_default();
    for (key, v) in OWN.iter().zip([look.clearance, look.mask, look.paste, look.gap, look.spoke]) {
        add(key, own(v));
    }
    add(PASTE_SHARE, look.paste_share.map(percent).unwrap_or_default());
    add(SPOKES, plain(look.spoke_angle));
    add(JOIN, look.join.map_or(JOINED, |j| pads::JOINS[j]).into());
    for (key, value) in teardrops::properties(pad) {
        add(&key, value);
    }
    let layers = pad.get("layers").map(|l| l.items()[1..].iter().map(Sexpr::text).collect::<Vec<_>>().join(", "));
    out.push(("Layers".into(), layers.unwrap_or_default(), false));
    out
}

/// `PAD::SetFrontShape`: corners that were not round get the radius of the IPC. Where `KiCad` leaves a chamfered one
/// without a cut corner, all are cut, as in Pad Properties.
fn reshape(look: &mut Look, shape: usize) {
    if shape == look.shape {
        return;
    }
    let was = look.shape;
    if was == CIRCLE {
        look.size[1] = look.size[0];
    }
    let least = look.size[0].min(look.size[1]);
    if matches!(shape, ROUNDED | MIXED) && (!round_cornered(was) || look.radius <= 0.) && least > 0. {
        look.radius = (0.25f64).min(least * 0.25) / least;
    }
    if matches!(shape, CHAMFERED | MIXED) && look.corners == [false; 4] {
        look.corners = [true; 4];
    }
    let usual = |s| if s == CIRCLE { 45. } else { 90. };
    if was != CUSTOM && look.spoke_angle == usual(was) {
        look.spoke_angle = usual(shape);
    }
    look.shape = shape;
}

/// Whether it is a setting of the copper and the hole, which `look` then has.
fn change(look: &mut Look, key: &str, value: &str, copper: &[String], turn: f64, back: bool) -> R<bool> {
    let index = |all: &[&str]| all.iter().position(|k| *k == key);
    let word = || pick(key, value, &choices(key));
    let maybe = |by: fn(&str) -> R<f64>| if value.is_empty() { Ok(None) } else { by(value).map(Some) };
    if let Some(i) = index(&OWN) {
        let v = maybe(length)?;
        *[&mut look.clearance, &mut look.mask, &mut look.paste, &mut look.gap, &mut look.spoke][i] = v;
        return Ok(true);
    }
    if let Some(i) = index(&SIZE) {
        look.size[i] = positive(value)?;
        return Ok(true);
    }
    if let Some(i) = index(&HOLE) {
        look.hole[i] = positive(value)?;
        if !look.slot {
            look.hole[1] = look.hole[0];
        }
        return Ok(true);
    }
    match key {
        "Number" => look.number = value.into(),
        "Net" => look.net = value.into(),
        "Angle" => look.angle = pads::turned(figure(value)? - turn),
        TYPE => {
            let to = word()?;
            if to != look.kind {
                *look = look.of_kind(to, back);
            }
        }
        SHAPE if value == pads::SHAPES[look.shape] => {}
        SHAPE => reshape(look, word()?),
        BORE => {
            look.slot = word()? == 1;
            if !look.slot {
                look.hole[1] = look.hole[0];
            } else {
                // These need a round hole.
                look.machining = Machining::default();
            }
        }
        USE => look.property = word()?,
        SIMULATED => look.simulated = word()?,
        COPPER => look.copper = COPPERS[word()?].into(),
        DIE => look.die = length(value)?,
        DELAY => look.delay = figure(value)?,
        CHAMFER => look.chamfer = share(value)?,
        PASTE_SHARE => look.paste_share = maybe(share)?,
        SPOKES => look.spoke_angle = figure(value)?,
        JOIN => look.join = word()?.checked_sub(1),
        _ if key == RADIUS[0] => look.radius = share(value)?,
        _ if key == RADIUS[1] => look.radius = length(value)? / look.size[0].min(look.size[1]),
        _ => return look.machining.change(key, value, look.hole[0].max(look.hole[1]), copper),
    }
    Ok(true)
}

impl Doc {
    /// Changes this setting of the pad in this place of a footprint. Where it lies is that of the footprint, which
    /// goes along, as in `KiCad`.
    pub(in super::super) fn set_pad_row(&self, fp: &mut Sexpr, at: usize, key: &str, value: &str) -> R<()> {
        let (value, new_net) = (value.trim(), key == board_edits::NEW_NET);
        let key = if new_net { "Net" } else { key };
        if new_net {
            self.may_name_net(value)?;
        }
        let (place, copper, back) = (Place::of(fp)?, self.copper_names(), pads::on_back(fp));
        let pad = fp.all("pad").nth(at).ok_or("The footprint has no such pad")?.clone();
        let was = Look::read(&pad, &place, &copper);
        if let Some(axis) = ["X", "Y"].iter().position(|k| *k == key) {
            let mut by = [0.; 2];
            by[axis] = length(value)? - was.at[axis];
            if by != [0.; 2] {
                board_edits::shift(fp, by);
            }
            return Ok(());
        }
        let known = rows(&pad, &was, place.turn).into_iter().any(|r| r.0 == key && r.2);
        if !known {
            return Err(format!("This pad has no {key} to change here"));
        }
        let mut new = pad.clone();
        if let Some((_, word)) = PIN.iter().find(|p| p.0 == key) {
            pads::put(&mut new, &pads::ORDER, word, (!value.is_empty()).then(|| crate::editors::sexpr::list(word, [quote(value)])));
        } else if !teardrops::set(&mut new, key, value)? {
            let mut to = was.clone();
            if !change(&mut to, key, value, &copper, place.turn, back)? {
                return Err(format!("{key} cannot be changed"));
            }
            if key == "Net" && !new_net && !value.is_empty() && !self.has_net(value) {
                return Err(format!("The board has no net {value}"));
            }
            to.check()?;
            new = self.remade(&pad, &was, &to, &place, &copper)?;
        }
        let slot = fp.items_mut().iter_mut().filter(|c| c.key() == "pad").nth(at);
        *slot.ok_or("The footprint has no such pad")? = new;
        Ok(())
    }
}
