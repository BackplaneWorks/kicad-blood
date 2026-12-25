//! What a board has, item by item, for changes to many of them at once: KiCad's Edit Track & Via
//! Properties, Global Deletions and Swap Layers.
use super::board_edits::{Batch, depth};
use super::*;
use crate::editors::sexpr::{Sexpr, quote};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    Track,
    Through,
    Micro,
    Blind,
    Buried,
    Zone,
    Teardrop,
    /// A drawn shape. On `Edge.Cuts` it is part of the outline.
    Shape,
    Text,
    Footprint,
    /// Dimensions, tables, pictures and the like.
    Other,
}
impl Class {
    pub fn via(self) -> bool {
        matches!(self, Self::Through | Self::Micro | Self::Blind | Self::Buried)
    }
}

/// An item of the board itself, not of a footprint.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: u64,
    pub class: Class,
    pub net: String,
    /// The two that a via joins, or those of a zone. A through via has copper on all.
    pub layers: Vec<String>,
    /// The width of a track, or the size of a via.
    pub size: f64,
    pub drill: f64,
    pub locked: bool,
}
impl Line {
    fn of(id: u64, n: &Sexpr, net: String) -> Self {
        let size = |k: &str| n.get(k).and_then(|s| s.num(0)).unwrap_or(0.);
        let layers: Vec<String> = match n.get("layers").or(n.get("layer")) {
            Some(l) => names(l).collect(),
            None => vec![],
        };
        let class = match n.key() {
            "segment" | "arc" => Class::Track,
            "via" if n.flag("micro") => Class::Micro,
            "via" if n.flag("buried") => Class::Buried,
            // Older files say blind for both.
            "via" if n.flag("blind") => if layers.iter().any(|l| l == "F.Cu" || l == "B.Cu") { Class::Blind } else { Class::Buried },
            "via" => Class::Through,
            "zone" if n.get("attr").is_some_and(|a| a.get("teardrop").is_some()) => Class::Teardrop,
            "zone" => Class::Zone,
            "gr_text" | "gr_text_box" => Class::Text,
            "footprint" => Class::Footprint,
            k if k.starts_with("gr_") => Class::Shape,
            _ => Class::Other,
        };
        let size = if class == Class::Track { size("width") } else { size("size") };
        let drill = if class.via() { n.get("drill").and_then(|s| s.num(0)).unwrap_or(0.) } else { 0. };
        Self { id, class, net, layers, size, drill, locked: n.flag("locked") }
    }
    /// Whether it has anything on the layer.
    pub fn on(&self, layer: &str) -> bool {
        let copper = layer.ends_with(".Cu");
        match self.class {
            Class::Through => copper,
            Class::Micro | Class::Blind | Class::Buried if self.layers.len() == 2 => {
                let (a, b) = (depth(&self.layers[0]), depth(&self.layers[1]));
                copper && (a.min(b)..=a.max(b)).contains(&depth(layer))
            }
            _ => self.layers.iter().any(|l| l == layer || l == "*.Cu" && copper || l == "F&B.Cu" && matches!(layer, "F.Cu" | "B.Cu")),
        }
    }
}

/// The names in `(layer …)` or `(layers …)`. The rest is `knockout` or settings in brackets.
fn names(n: &Sexpr) -> impl Iterator<Item = String> {
    n.items()[1..].iter().filter(|a| is_name(a)).map(Sexpr::text)
}
fn is_name(a: &Sexpr) -> bool {
    matches!(a, Sexpr::Atom(a) if a != "knockout")
}

/// What its net class asks of a net. `None` where neither it nor the default class says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetSizes {
    pub class: String,
    pub width: Option<f64>,
    /// Size and drill.
    pub via: Option<(f64, f64)>,
    pub micro: Option<(f64, f64)>,
}

/// The names of the layers with others in their place. `F&B.Cu` and `*.Cu` stand for several.
/// False when nothing changed.
fn swap(n: &mut Sexpr, to: &BTreeMap<String, String>, copper: &[String]) -> bool {
    let (via, open) = (n.key() == "via", super::exposed::is_open(n) && matches!(n.key(), "segment" | "arc"));
    if open {
        // The mask over it goes along with its copper.
        let Some(new) = super::exposed::copper(n).and_then(|l| to.get(&l).filter(|t| **t != l)) else { return false };
        let margin = super::exposed::margin(n);
        super::exposed::lay(n, new, true, margin);
        return true;
    }
    let Sexpr::List(items) = n else { return false };
    let mut changed = false;
    for c in items.iter_mut() {
        if !matches!(c.key(), "layer" | "layers") {
            changed |= swap(c, to, copper);
            continue;
        }
        let mut was: Vec<String> = vec![];
        for name in names(c) {
            match name.as_str() {
                "*.Cu" => was.extend(copper.iter().cloned()),
                "F&B.Cu" => was.extend(["F.Cu".into(), "B.Cu".into()]),
                _ => was.push(name),
            }
        }
        let mut next: Vec<String> = vec![];
        for name in &was {
            let new = to.get(name).unwrap_or(name);
            if !next.contains(new) {
                next.push(new.clone());
            }
        }
        if was.iter().collect::<BTreeSet<_>>() == next.iter().collect() {
            continue;
        }
        if via {
            next.sort_by_key(|l| depth(l));
        }
        changed = true;
        let rest: Vec<Sexpr> = c.items()[1..].iter().filter(|a| !is_name(a)).cloned().collect();
        let key = c.items()[0].clone();
        *c = Sexpr::List([key].into_iter().chain(next.iter().map(|l| quote(l))).chain(rest).collect());
    }
    changed
}

impl Doc {
    /// Every item of the board, those of footprints left out.
    pub(super) fn lines(&mut self) -> R<Vec<Line>> {
        if self.kind != KB_DOC_BOARD {
            return Err("This works on a board".into());
        }
        let mut seen = std::collections::HashSet::new();
        // Teardrops have no name. Their ids hold until the next change.
        let mut drops: HashMap<u64, Sexpr> = self.made_drops()?.into_iter().collect();
        let mut out = vec![];
        for id in self.ids.iter().copied() {
            if !seen.insert(id) {
                continue;
            }
            let t = self.get(id)?;
            let n = match drops.remove(&id) {
                Some(n) => n,
                None if t.uuid_hi | t.uuid_lo == 0 => continue,
                None => self.expression(t)?,
            };
            let net = if t.net_len > 0 { self.text_at(t.net_off, t.net_len)?.to_owned() } else { String::new() };
            out.push(Line::of(id, &n, net));
        }
        Ok(out)
    }
    pub(super) fn net_sizes(&mut self, path: &Path, nets: BTreeSet<String>) -> R<HashMap<String, NetSizes>> {
        let project = path.with_extension("kicad_pro");
        let Ok(text) = std::fs::read(&project) else { return Ok(HashMap::new()) };
        let text: Value = serde_json::from_slice(&text).map_err(|e| format!("The project file is damaged: {e}"))?;
        let classes = text.pointer("/net_settings/classes").and_then(Value::as_array).cloned().unwrap_or_default();
        let micro = |class: &str| {
            let of = |name: &str, key: &str| classes.iter().find(|c| c["name"] == name).and_then(|c| c[key].as_f64()).filter(|v| *v > 0.);
            let size = |key| of(class, key).or_else(|| of("Default", key));
            size("microvia_diameter").zip(size("microvia_drill"))
        };
        let mut out = HashMap::new();
        for net in nets {
            let found = dispatch("pcb.query_netclass", &serde_json::json!({ "project": project, "net": net }))?;
            let size = |k: &str| found[k].as_i64().filter(|v| *v > 0).map(mm);
            let class = found["primary"].as_str().unwrap_or("Default").to_owned();
            let via = size("via_diameter_nm").zip(size("via_drill_nm"));
            out.insert(net, NetSizes { width: size("track_width_nm"), via, micro: micro(&class), class });
        }
        Ok(out)
    }
    /// Tracks, vias that do not go all the way through, zones and drawings on other layers. Parts
    /// stay as they are, as in KiCad. Zones lose their fill.
    pub(super) fn swap_layers(&mut self, actor: &str, to: &BTreeMap<String, String>) -> R<Vec<u64>> {
        for (from, to) in to {
            self.known_layer(from)?;
            self.known_layer(to)?;
            if from.ends_with(".Cu") != to.ends_with(".Cu") {
                return Err(format!("{from} cannot become {to}: only one of them is copper"));
            }
        }
        let copper: Vec<String> = self.layers.iter().filter(|l| l.copper).map(|l| l.name.clone()).collect();
        let mut batch = Batch::default();
        let mut drops = self.made_drops()?;
        let mut swapped = false;
        for (_, n) in &mut drops {
            swapped |= swap(n, to, &copper);
        }
        for line in self.lines()? {
            if matches!(line.class, Class::Through | Class::Footprint) || drops.iter().any(|d| d.0 == line.id) {
                continue;
            }
            let mut n = self.expression(self.get(line.id)?)?;
            if swap(&mut n, to, &copper) {
                if n.key() == "zone" {
                    n.items_mut().retain(|c| !matches!(c.key(), "filled_polygon" | "fill_segments"));
                }
                if n.key() == "via" && n.get("layers").is_some_and(|l| l.items().len() < 3) {
                    return Err("A via would begin and end on the same layer".into());
                }
                batch.put.push(n);
            }
        }
        if batch.put.is_empty() && !swapped {
            return Err("Nothing is on these layers".into());
        }
        let drops = swapped.then(|| drops.into_iter().map(|d| d.1).collect());
        self.commit_with_drops(actor, "Swap layers", batch, drops)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Line {
        Line::of(1, &sexpr::parse(text).unwrap(), String::new())
    }
    fn swapped(text: &str) -> String {
        let to = [("F.Cu", "In1.Cu"), ("In1.Cu", "F.Cu"), ("F.SilkS", "B.SilkS")].map(|(a, b)| (a.to_owned(), b.to_owned())).into();
        let copper = ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"].map(String::from);
        let mut n = sexpr::parse(text).unwrap();
        if swap(&mut n, &to, &copper) { n.compact() } else { "same".into() }
    }

    #[test]
    fn items_are_told_apart() {
        let track = line(r#"(segment (start 0 0) (end 1 1) (width 0.25) (locked yes) (layer "In1.Cu") (net "A"))"#);
        assert_eq!((track.class, track.size, track.locked), (Class::Track, 0.25, true));
        assert!(track.on("In1.Cu") && !track.on("F.Cu"));
        let through = line(r#"(via (at 0 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "A"))"#);
        assert_eq!((through.class, through.size, through.drill), (Class::Through, 0.6, 0.3));
        assert!(through.on("In2.Cu") && !through.on("F.SilkS"));
        let blind = line(r#"(via blind (at 0 0) (size 0.6) (drill 0.3) (layers "F.Cu" "In2.Cu") (net "A"))"#);
        assert!(blind.class == Class::Blind && blind.on("In1.Cu") && !blind.on("B.Cu"));
        assert_eq!(line(r#"(via blind (at 0 0) (size 0.6) (drill 0.3) (layers "In1.Cu" "In2.Cu"))"#).class, Class::Buried);
        assert_eq!(line(r#"(via micro (at 0 0) (size 0.3) (drill 0.1) (layers "F.Cu" "In1.Cu"))"#).class, Class::Micro);
        assert_eq!(line(r#"(zone (net "A") (layer "F.Cu") (attr (teardrop (type padvia))))"#).class, Class::Teardrop);
        assert!(line(r#"(zone (net "A") (layers "F&B.Cu"))"#).on("B.Cu"));
        assert_eq!(line(r#"(gr_line (start 0 0) (end 1 1) (layer "Edge.Cuts"))"#).class, Class::Shape);
        assert_eq!(line(r#"(gr_text "x" (at 0 0) (layer "F.SilkS" knockout))"#).class, Class::Text);
    }

    #[test]
    fn layers_are_swapped_by_name() {
        assert_eq!(swapped(r#"(segment (width 0.2) (layer "F.Cu"))"#), r#"(segment (width 0.2) (layer "In1.Cu"))"#);
        assert_eq!(swapped(r#"(segment (width 0.2) (layer "B.Cu"))"#), "same");
        assert_eq!(swapped(r#"(gr_text "F.Cu" (layer "F.SilkS" knockout))"#), r#"(gr_text "F.Cu" (layer "B.SilkS" knockout))"#);
        // A via's pair stays in order. Both layers changing places is no change to a zone.
        assert_eq!(swapped(r#"(via blind (layers "In1.Cu" "In2.Cu"))"#), r#"(via blind (layers "F.Cu" "In2.Cu"))"#);
        assert_eq!(swapped(r#"(zone (layers "F.Cu" "In1.Cu"))"#), "same");
        assert_eq!(swapped(r#"(zone (layers "F&B.Cu"))"#), r#"(zone (layers "In1.Cu" "B.Cu"))"#);
    }

    /// On KICAD_TEST_BOARD: F.Cu and B.Cu change places, tracks are deleted, each undone to the
    /// byte. The copies in KICAD_TEST_OUT are for KiCad to read.
    #[test]
    #[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
    fn a_whole_board_changes_at_once() {
        let env = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
        let mut doc = Document::open(&env("KICAD_TEST_BOARD")).unwrap();
        let before = doc.text().unwrap();
        let start = std::time::Instant::now();
        let lines = doc.lines().unwrap();
        let read = start.elapsed();
        let nets: BTreeSet<String> = lines.iter().map(|l| l.net.clone()).filter(|n| !n.is_empty()).collect();
        let sizes = doc.net_sizes(nets).unwrap();
        eprintln!("result: {} items in {read:?}, {} nets in {:?}", lines.len(), sizes.len(), start.elapsed() - read);
        let to: BTreeMap<String, String> = [("F.Cu", "B.Cu"), ("B.Cu", "F.Cu")].map(|(a, b)| (a.into(), b.into())).into();
        doc.apply(&Edit::SwapLayers { to: to.clone() }).unwrap();
        std::fs::write(env("KICAD_TEST_OUT").join("swapped.kicad_pcb"), doc.text().unwrap()).unwrap();
        let tracks = |doc: &mut Document, layer: &str| doc.lines().unwrap().iter().filter(|l| l.class == Class::Track && l.layers == [layer]).count();
        let had = |layer: &str| lines.iter().filter(|l| l.class == Class::Track && l.layers == [layer]).count();
        assert_eq!((tracks(&mut doc, "F.Cu"), tracks(&mut doc, "B.Cu")), (had("B.Cu"), had("F.Cu")));
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
        let ids = lines.iter().filter(|l| l.class == Class::Track || l.class.via()).map(|l| l.id).collect();
        doc.apply(&Edit::Delete { ids }).unwrap();
        assert!(!doc.lines().unwrap().iter().any(|l| l.class == Class::Track || l.class.via()));
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
    }
}
