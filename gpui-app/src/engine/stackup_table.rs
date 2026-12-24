//! The rows of a stackup table: the layers a board is made of, as `stackup_table_model.cpp` lists
//! them. Layers that the stored stackup does not have are there with KiCad's usual values.
use super::*;
use crate::editors::sexpr::Sexpr;

pub(super) const COLUMNS: [(&str, &str, &str, bool); 7] = [
    ("layer", "Layer Name", "left", true),
    ("type", "Type", "left", true),
    ("material", "Material", "left", true),
    ("thickness", "Thickness", "right", true),
    ("color", "Color", "left", true),
    ("epsilon_r", "Epsilon R", "right", true),
    ("loss_tangent", "Loss Tangent", "right", true),
];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sheet {
    material: String,
    color: String,
    /// In nanometres.
    pub(super) thick: i64,
    epsilon: f64,
    loss: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Layer {
    /// The name in the file. An insulator has none.
    pub(super) name: Option<String>,
    kind: String,
    pub(super) sheets: Vec<Sheet>,
}
const UNKNOWN: &str = "Not specified";

/// What a layer is when nothing is said of it.
fn usual(name: Option<&str>) -> Layer {
    let blank = Sheet { material: String::new(), color: String::new(), thick: 0, epsilon: 1., loss: 0. };
    let vague = Sheet { material: UNKNOWN.into(), color: UNKNOWN.into(), ..blank.clone() };
    let (kind, sheet) = match name.map(|n| n.rsplit('.').next().unwrap_or(n)) {
        None => ("core", Sheet { material: "FR4".into(), color: UNKNOWN.into(), epsilon: 4.5, loss: 0.02, ..blank }),
        Some("Cu") => ("copper", Sheet { thick: 35_000, ..blank }),
        Some("Paste") => ("solderpaste", blank),
        Some("Mask") => ("soldermask", Sheet { thick: 10_000, epsilon: 3.3, ..vague }),
        _ => ("silkscreen", vague),
    };
    Layer { name: name.map(String::from), kind: kind.into(), sheets: vec![sheet] }
}

/// The layers as they are stored in `(stackup …)`.
pub(super) fn stored(setup: Option<&Sexpr>) -> Vec<Layer> {
    let mut out: Vec<Layer> = vec![];
    for n in setup.and_then(|s| s.get("stackup")).into_iter().flat_map(|s| s.all("layer")) {
        let name = Some(n.arg(0)).filter(|n| ["Cu", "Mask", "Paste", "SilkS"].iter().any(|k| n.strip_suffix(k).is_some_and(|n| n.ends_with('.'))));
        if name.is_some() && out.iter().any(|l| l.name == name) {
            // Older versions could write a stackup twice.
            break;
        }
        let mut layer = usual(name.as_deref());
        for i in &n.items()[1..] {
            let last = layer.sheets.last_mut().unwrap();
            match i.key() {
                "type" => layer.kind = i.arg(0),
                "thickness" => last.thick = i.num(0).map_or(0, drills::nm),
                "material" => last.material = i.arg(0),
                "color" => last.color = i.arg(0),
                "epsilon_r" => last.epsilon = i.num(0).unwrap_or(1.),
                "loss_tangent" => last.loss = i.num(0).unwrap_or(0.),
                _ if i.text() == "addsublayer" => {
                    layer.sheets.push(Sheet { material: String::new(), color: String::new(), thick: 0, epsilon: 1., loss: 0. });
                }
                _ => {}
            }
        }
        out.push(layer);
    }
    out
}
/// `BOARD_STACKUP::BuildDefaultStackupList`, for the layers that a board has.
pub(super) fn default(layers: Option<&Sexpr>, board: i64) -> Vec<Layer> {
    let has: Vec<String> = layers.map(|l| l.items()[1..].iter().map(|l| l.arg(0)).collect()).unwrap_or_default();
    let on = |name: &&str| has.iter().any(|h| h == name);
    let mut copper: Vec<&String> = has.iter().filter(|h| h.ends_with(".Cu")).collect();
    copper.sort_by_key(|n| drills::ordinal(n));
    let masks = ["F.Mask", "B.Mask"].iter().filter(|m| on(m)).count() as i64;
    let core = (board - 35_000 * copper.len() as i64 - 10_000 * masks) / (copper.len() as i64 - 1).max(1);
    let named = |name: &str, kind: &str| Layer { kind: kind.into(), ..usual(Some(name)) };
    let mut out: Vec<Layer> = [("F.SilkS", "Top Silk Screen"), ("F.Paste", "Top Solder Paste"), ("F.Mask", "Top Solder Mask")]
        .iter().filter(|l| on(&l.0)).map(|l| named(l.0, l.1)).collect();
    for (i, name) in copper.iter().enumerate() {
        out.push(usual(Some(name)));
        if i + 1 < copper.len() {
            let mut gap = usual(None);
            gap.kind = if i % 2 == 0 { "core" } else { "prepreg" }.into();
            gap.sheets[0].thick = core;
            out.push(gap);
        }
    }
    out.extend([("B.Mask", "Bottom Solder Mask"), ("B.Paste", "Bottom Solder Paste"), ("B.SilkS", "Bottom Silk Screen")].iter().filter(|l| on(&l.0)).map(|l| named(l.0, l.1)));
    out
}
/// The stored ones on the layers there are now, by name and insulators by number.
fn in_step(stored: Vec<Layer>, mut all: Vec<Layer>) -> Vec<Layer> {
    let mut gaps = stored.iter().filter(|l| l.name.is_none());
    for layer in &mut all {
        let own = if layer.name.is_none() { gaps.next() } else { stored.iter().find(|l| l.name == layer.name) };
        if let Some(own) = own {
            *layer = own.clone();
        }
    }
    all
}

/// The name that KiCad shows for a layer that the board has not named.
fn standard(name: &str) -> String {
    name.replace(".SilkS", ".Silkscreen")
}
fn number(v: f64) -> String {
    let text = format!("{v:.10}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}
fn first_large(text: &str) -> String {
    let small = text.to_lowercase();
    let mut chars = small.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}
/// The key of each row and its cells in the order of `columns`.
pub(super) fn rows(setup: Option<&Sexpr>, layers: Option<&Sexpr>, board: i64, columns: &[&str], length: &dyn Fn(i64) -> String) -> Vec<(String, Vec<String>)> {
    let user = |name: &str| {
        let own = layers.and_then(|l| l.items()[1..].iter().find(|l| l.arg(0) == name)).map(|l| l.arg(2)).unwrap_or_default();
        if own.is_empty() { standard(name) } else { own }
    };
    let (mut out, mut above, mut gap) = (vec![], String::new(), 0);
    for layer in in_step(stored(setup), default(layers, board)) {
        if let Some(name) = layer.name.as_ref().filter(|n| n.ends_with(".Cu")) {
            above.clone_from(name);
        }
        gap += usize::from(layer.name.is_none());
        let count = layer.sheets.len();
        for (i, sheet) in layer.sheets.iter().enumerate() {
            let (key, name) = match &layer.name {
                Some(name) => (format!("L:{}", standard(name)), user(name)),
                None if count < 2 => (format!("D:{above}:{i}"), format!("Dielectric {gap}")),
                None => (format!("D:{above}:{i}"), format!("Dielectric {gap} ({}/{count})", i + 1)),
            };
            let thick = layer.name.as_ref().is_none_or(|n| n.ends_with(".Cu") || n.ends_with(".Mask"));
            let cell = |column: &&str| match *column {
                "layer" => name.clone(),
                "type" => first_large(&layer.kind),
                "material" => sheet.material.clone(),
                "thickness" if thick => length(sheet.thick),
                "thickness" => UNKNOWN.into(),
                "color" => sheet.color.clone(),
                "epsilon_r" => number(sheet.epsilon),
                "loss_tangent" => number(sheet.loss),
                _ => String::new(),
            };
            out.push((key, columns.iter().map(cell).collect()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr;
    use core::prelude::v1::test;

    #[test]
    fn a_stackup_has_the_layers_of_the_board_now() {
        let layers = sexpr::parse(r#"(layers (0 "F.Cu" signal "Top") (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (3 "B.Mask" user) (5 "F.SilkS" user))"#).unwrap();
        let setup = sexpr::parse(r#"(setup (stackup (layer "F.Cu" (type "copper") (thickness 0.07)) (layer "dielectric 1" (type "prepreg") (thickness 0.1) (material "A") (epsilon_r 4.2) addsublayer (thickness 0.2) (material "B")) (layer "In9.Cu" (type "copper"))))"#).unwrap();
        let mm = |v: i64| format!("{}", v as f64 / 1e6);
        let rows = rows(Some(&setup), Some(&layers), 1_600_000, &["layer", "type", "material", "thickness", "epsilon_r"], &mm);
        let text: Vec<String> = rows.iter().map(|r| format!("{}: {}", r.0, r.1.join(", "))).collect();
        assert_eq!(text, [
            "L:F.Silkscreen: F.Silkscreen, Top silk screen, Not specified, Not specified, 1",
            "L:F.Cu: Top, Copper, , 0.07, 1",
            "D:F.Cu:0: Dielectric 1 (1/2), Prepreg, A, 0.1, 4.2",
            "D:F.Cu:1: Dielectric 1 (2/2), Prepreg, B, 0.2, 1",
            "L:In1.Cu: In1.Cu, Copper, , 0.035, 1",
            "D:In1.Cu:0: Dielectric 2, Prepreg, FR4, 0.483333, 4.5",
            "L:In2.Cu: In2.Cu, Copper, , 0.035, 1",
            "D:In2.Cu:0: Dielectric 3, Core, FR4, 0.483333, 4.5",
            "L:B.Cu: B.Cu, Copper, , 0.035, 1",
            "L:B.Mask: B.Mask, Bottom solder mask, Not specified, 0.01, 3.3",
        ]);
    }
}
