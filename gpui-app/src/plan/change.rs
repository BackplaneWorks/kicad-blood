//! What the person does to a plan with the mouse: moving, reshaping, drawing, putting in order.
//! Each is told to the agent as well, as a constraint that its next plan has to respect.
use super::*;

/// The narrowest corridor, in mm.
const NARROW: f64 = 0.2;

/// The nets a corridor is for.
#[derive(Clone, Debug, PartialEq)]
pub enum For {
    Group(String),
    /// A new group, called by the pattern that found its nets.
    Nets(String, Vec<String>),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Move { ids: BTreeSet<String>, by: XY },
    /// One corner of a corridor's path or a plane's outline.
    Bend { id: String, corner: usize, by: XY },
    /// A corner more, before the one with this number.
    AddCorner { id: String, corner: usize, at: XY },
    DropCorner { id: String, corner: usize },
    Widen { ids: BTreeSet<String>, by: f64 },
    /// One place earlier or later among all corridors.
    Order { ids: BTreeSet<String>, later: bool },
    ToLayer { ids: BTreeSet<String>, layer: String },
    /// The groups of these corridors become one.
    Merge(BTreeSet<String>),
    /// These nets of a corridor's group go beside it, as a group of their own.
    Split { id: String, nets: Vec<String> },
    Note { at: XY, layer: String, text: String, target: String },
    Delete(BTreeSet<String>),
    /// `pitch` is the room one of its nets needs.
    Corridor { layer: String, path: Vec<XY>, nets: For, pitch: f64 },
    Plane { layer: String, outline: Vec<XY>, net: String },
}

/// In whole nanometres, as KiCad keeps them.
fn whole(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}
fn put([x, y]: XY) -> Value {
    json!([whole(x), whole(y)])
}
/// `None` for what is not there: indexing would put a null in its place.
fn shift(points: Option<&mut Value>, by: XY) {
    for p in points.and_then(Value::as_array_mut).into_iter().flatten() {
        if let Ok([x, y]) = point(p) {
            *p = put([x + by[0], y + by[1]]);
        }
    }
}
fn find<'a>(raw: &'a mut Value, id: &str) -> Option<&'a mut Value> {
    let key = ["corridors", "planes", "notes", "splits"].into_iter().find(|key| {
        raw[*key].as_array().is_some_and(|a| a.iter().any(|v| v["id"] == id))
    })?;
    array(raw, key).iter_mut().find(|v| v["id"] == id)
}
/// The corners the person sees and moves.
fn corners(v: &mut Value) -> Option<&mut Vec<Value>> {
    match v.get("path").is_some() {
        true => v["path"].as_array_mut(),
        false => v.get_mut("outline")?.get_mut(0)?.as_array_mut(),
    }
}
fn with_layer(raw: &mut Value, layer: &str, role: &str) {
    let layers = array(raw, "layers");
    if let Some(l) = layers.iter_mut().find(|l| l["layer"] == layer) {
        if role == "power" {
            l["role"] = json!(role);
        }
        return;
    }
    layers.push(json!({ "layer": layer, "note": "", "role": role, "status": "proposed" }));
}
/// `DDR_DQ*`: any run of characters for `*`, any one for `?`. A net may be on any sheet.
pub fn matching<'a>(pattern: &str, nets: impl Iterator<Item = &'a String>) -> Vec<String> {
    fn fits(p: &[char], s: &[char]) -> bool {
        match (p, s) {
            ([], s) => s.is_empty(),
            (['*', rest @ ..], s) => fits(rest, s) || (!s.is_empty() && fits(p, &s[1..])),
            (['?', rest @ ..], [_, s @ ..]) => fits(rest, s),
            ([c, rest @ ..], [d, s @ ..]) => c == d && fits(rest, s),
            _ => false,
        }
    }
    let mut pattern: Vec<char> = pattern.trim().chars().collect();
    pattern.dedup_by(|a, b| *a == '*' && *b == '*');
    let mut out: Vec<String> = nets
        .filter(|n| {
            // The whole name or what comes after a sheet, as the file has it or as it is read. The
            // slash that is read for {slash} parts no sheets.
            let ends = std::iter::once(n.as_str()).chain(n.match_indices('/').map(|(i, _)| &n[i + 1..]));
            ends.flat_map(|n| [n.to_owned(), crate::engine::net_shown(n)]).any(|n| fits(&pattern, &n.chars().collect::<Vec<_>>()))
        })
        .cloned()
        .collect();
    out.sort();
    out
}

impl Change {
    /// The items it is about, when it is right for them whatever else has changed in the plan.
    pub(super) fn alone(&self) -> Option<Vec<&str>> {
        Some(match self {
            Self::Move { ids, .. } | Self::Widen { ids, .. } | Self::ToLayer { ids, .. } | Self::Delete(ids) => ids.iter().map(String::as_str).collect(),
            Self::Bend { id, .. } | Self::AddCorner { id, .. } | Self::DropCorner { id, .. } => vec![id],
            Self::Note { .. } | Self::Plane { .. } | Self::Corridor { nets: For::Nets(..), .. } => vec![],
            Self::Order { .. } | Self::Merge(_) | Self::Split { .. } | Self::Corridor { .. } => return None,
        })
    }
    /// Its name in the plan's history, and the items it touched.
    pub(super) fn apply(&self, plan: &Plan, raw: &mut Value) -> Result<(&'static str, Vec<String>), String> {
        let all = |ids: &BTreeSet<String>| ids.iter().cloned().collect::<Vec<_>>();
        let gone = |id: &str| format!("{id} is no longer in the plan");
        let shaped = |raw: &mut Value, id: &str, why: &str| {
            if let Some(v) = find(raw, id).filter(|v| v.get("path").is_some() || v.get("outline").is_some()) {
                v["edited"] = json!(true);
                constrain(raw, "path", id, why);
            }
        };
        Ok(match self {
            Self::Move { ids, by } => {
                for id in ids {
                    let v = find(raw, id).ok_or_else(|| gone(id))?;
                    if let Some(rings) = v.get_mut("outline").and_then(Value::as_array_mut) {
                        rings.iter_mut().for_each(|r| shift(Some(r), *by));
                    } else if let Ok([x, y]) = point(&v["at"]) {
                        v["at"] = put([x + by[0], y + by[1]]);
                        continue;
                    } else {
                        shift(v.get_mut("path"), *by);
                        shift(v.get_mut("vias"), *by);
                    }
                    shaped(raw, id, &format!("the person moved {id} by ({:.2}, {:.2}) mm: keep it there", by[0], by[1]));
                }
                ("move", all(ids))
            }
            Self::Bend { id, corner, by } => {
                let v = find(raw, id).and_then(corners).and_then(|c| c.get_mut(*corner)).ok_or_else(|| gone(id))?;
                let [x, y] = point(v)?;
                *v = put([x + by[0], y + by[1]]);
                shaped(raw, id, &format!("the person reshaped {id}: keep its shape"));
                ("reshape", vec![id.clone()])
            }
            Self::AddCorner { id, corner, at } => {
                let c = find(raw, id).and_then(corners).filter(|c| *corner <= c.len()).ok_or_else(|| gone(id))?;
                c.insert(*corner, put(*at));
                shaped(raw, id, &format!("the person reshaped {id}: keep its shape"));
                ("reshape", vec![id.clone()])
            }
            Self::DropCorner { id, corner } => {
                let v = find(raw, id).ok_or_else(|| gone(id))?;
                let least = if v.get("path").is_some() { 2 } else { 3 };
                let c = corners(v).filter(|c| *corner < c.len()).ok_or_else(|| gone(id))?;
                if c.len() <= least {
                    return Err(format!("It needs at least {least} corners. With no corner picked, Delete removes all of it"));
                }
                c.remove(*corner);
                shaped(raw, id, &format!("the person reshaped {id}: keep its shape"));
                ("reshape", vec![id.clone()])
            }
            Self::Widen { ids, by } => {
                let mut some = false;
                for id in ids {
                    let Some(v) = find(raw, id).filter(|v| v.get("width").is_some()) else { continue };
                    let width = whole((v["width"].as_f64().unwrap_or(1.) * by).max(NARROW));
                    (v["width"], v["edited"], some) = (json!(width), json!(true), true);
                    constrain(raw, "width", id, &format!("the person set {id} to {width:.2} mm wide"));
                }
                if !some {
                    return Err("Only corridors have a width".into());
                }
                ("width", all(ids))
            }
            Self::Order { ids, later } => {
                let mut rank: Vec<(i64, String)> = plan.corridors.iter().map(|c| (c.order, c.id.clone())).collect();
                rank.sort_by_key(|r| r.0);
                let before: Vec<String> = rank.iter().map(|r| r.1.clone()).collect();
                if *later {
                    rank.reverse();
                }
                for i in 1..rank.len() {
                    if ids.contains(&rank[i].1) && !ids.contains(&rank[i - 1].1) {
                        rank.swap(i, i - 1);
                    }
                }
                if *later {
                    rank.reverse();
                }
                if rank.iter().map(|r| &r.1).eq(&before) {
                    let end = if *later { "last" } else { "first" };
                    return Err(if ids.iter().any(|id| before.contains(id)) { format!("It is already {end}") } else { "Only corridors have an order".into() });
                }
                for (i, (_, id)) in rank.iter().enumerate() {
                    if let Some(v) = find(raw, id) {
                        v["order"] = json!(i + 1);
                    }
                    if ids.contains(id) {
                        constrain(raw, "order", id, &format!("the person wants {id} routed as number {}", i + 1));
                    }
                }
                ("order", all(ids))
            }
            Self::ToLayer { ids, layer } => {
                for id in ids {
                    let v = find(raw, id).ok_or_else(|| gone(id))?;
                    v["layer"] = json!(layer);
                    if v.get("path").is_some() || v.get("outline").is_some() {
                        v["edited"] = json!(true);
                        constrain(raw, "layer", id, &format!("the person moved {id} to {layer}"));
                    }
                }
                with_layer(raw, layer, "signal");
                ("layer", all(ids))
            }
            Self::Merge(ids) => {
                let mut groups: Vec<&str> = vec![];
                for c in plan.corridors.iter().filter(|c| ids.contains(&c.id) && !c.group.is_empty()) {
                    if !groups.contains(&c.group.as_str()) {
                        groups.push(&c.group);
                    }
                }
                let [into, others @ ..] = &groups[..] else { return Err("Pick corridors of two groups or more".into()) };
                if others.is_empty() {
                    return Err("These are one group already".into());
                }
                for old in others {
                    let list = array(raw, "groups");
                    let Some(i) = list.iter().position(|g| g["id"] == **old) else { continue };
                    let from = list.remove(i);
                    if let Some(to) = list.iter_mut().find(|g| g["id"] == **into) {
                        for key in ["nets", "diff_pairs"] {
                            let have = array(to, key);
                            for v in from[key].as_array().into_iter().flatten() {
                                if !have.contains(v) {
                                    have.push(v.clone());
                                }
                            }
                        }
                    }
                    for c in array(raw, "corridors").iter_mut().filter(|c| c["group"] == **old) {
                        c["group"] = json!(into);
                    }
                }
                constrain(raw, "group", into, &format!("the person merged groups into {into}: route them as one bus"));
                ("merge", all(ids))
            }
            Self::Split { id, nets } => {
                let c = plan.corridors.iter().find(|c| c.id == *id).ok_or_else(|| gone(id))?;
                let group = plan.group(&c.group).ok_or("This corridor has no group to split")?;
                let moving = group.nets.iter().filter(|n| nets.contains(n)).count();
                let all_nets = group.nets.len();
                if moving == 0 || moving == all_nets {
                    return Err("Some nets have to go and some have to stay".into());
                }
                let new = free(raw, "g");
                let groups = array(raw, "groups");
                let old = groups.iter_mut().find(|g| g["id"] == c.group.as_str()).ok_or_else(|| gone(&c.group))?;
                let mut split = old.clone();
                split["id"] = json!(new);
                split["name"] = json!(format!("{} (split)", group.name));
                split["color"] = json!("");
                array(&mut split, "nets").retain(|n| nets.iter().any(|m| *n == m.as_str()));
                array(old, "nets").retain(|n| !nets.iter().any(|m| *n == m.as_str()));
                // A pair stays with its nets. One that is torn apart is none any more.
                let both = |pair: &Value, going: bool| pair.as_array().is_some_and(|p| p.iter().all(|n| nets.iter().any(|m| *n == m.as_str()) == going));
                array(&mut split, "diff_pairs").retain(|p| both(p, true));
                array(old, "diff_pairs").retain(|p| both(p, false));
                groups.push(split);
                let width = whole((c.width * moving as f64 / all_nets as f64).max(0.4));
                let left = whole((c.width - width).max(0.4));
                let made = free(raw, "c");
                let order = plan.corridors.len() + 1;
                let old = find(raw, id).ok_or_else(|| gone(id))?;
                let mut copy = old.clone();
                (old["width"], old["edited"]) = (json!(left), json!(true));
                for (key, v) in [
                    ("id", json!(made)), ("group", json!(new)), ("order", json!(order)), ("width", json!(width)),
                    ("edited", json!(true)), ("author", json!("person")),
                ] {
                    copy[key] = v;
                }
                // Beside the other one, so that both can be seen.
                shift(copy.get_mut("path"), [0., left * 0.5 + width * 0.5 + 0.5]);
                array(raw, "corridors").push(copy);
                constrain(raw, "group", &new, &format!("the person split {moving} nets out of {} into {new}", c.group));
                ("split", vec![id.clone()])
            }
            Self::Note { at, layer, text, target } => {
                let id = free(raw, "n");
                array(raw, "notes").push(json!({ "at": put(*at), "author": "person", "id": id, "layer": layer, "target": target, "text": text }));
                let k = free(raw, "k");
                array(raw, "constraints").push(json!({ "author": "person", "id": k, "kind": "free", "ref": "", "target": target, "text": text }));
                ("note", vec![id])
            }
            Self::Delete(ids) => {
                for id in ids {
                    let v = find(raw, id).ok_or_else(|| gone(id))?;
                    if v.get("outline").is_some() || v.get("width").is_some() {
                        constrain(raw, "removed", id, &format!("the person deleted {id}: do not propose it again"));
                    }
                }
                // What a note asked of the agent goes with it.
                let notes: Vec<(String, String)> = plan.notes.iter().filter(|n| ids.contains(&n.id)).map(|n| (n.text.clone(), n.target.clone())).collect();
                array(raw, "constraints").retain(|k| {
                    !(k["kind"] == "free" && k["author"] == "person" && notes.iter().any(|(text, target)| k["text"] == text.as_str() && k["target"] == target.as_str()))
                });
                for key in ["corridors", "planes", "notes", "splits"] {
                    array(raw, key).retain(|v| !v["id"].as_str().is_some_and(|id| ids.contains(id)));
                }
                ("delete", all(ids))
            }
            Self::Corridor { layer, path, nets, pitch } => {
                let (group, count) = match nets {
                    For::Group(id) => (id.clone(), plan.group(id).ok_or_else(|| gone(id))?.nets.len()),
                    For::Nets(name, nets) => {
                        let id = free(raw, "g");
                        array(raw, "groups").push(json!({
                            "color": "", "diff_pairs": [], "id": id, "locked": false, "max_length": 0.0, "max_skew": 0.0,
                            "name": name, "netclass": "", "nets": nets, "status": "proposed",
                        }));
                        (id, nets.len())
                    }
                };
                let id = free(raw, "c");
                let order = plan.corridors.iter().map(|c| c.order).max().unwrap_or(0) + 1;
                array(raw, "corridors").push(json!({
                    "author": "person", "edited": true, "escapes": [], "from": [], "group": group, "id": id, "layer": layer, "locked": false,
                    "notes": [], "order": order, "path": path.iter().map(|p| put(*p)).collect::<Vec<_>>(), "status": "proposed", "to": [], "vias": [],
                    "width": whole((count as f64 * pitch.max(0.22)).max(0.8)),
                }));
                with_layer(raw, layer, "signal");
                constrain(raw, "path", &id, &format!("the person drew {id} for {group} on {layer}: route it this way"));
                ("add", vec![id])
            }
            Self::Plane { layer, outline, net } => {
                let id = free(raw, "p");
                let priority = plan.planes.iter().map(|p| p.priority).max().unwrap_or(0) + 1;
                array(raw, "planes").push(json!({
                    "author": "person", "color": "", "edited": true, "id": id, "layer": layer, "locked": false, "net": net,
                    "outline": [outline.iter().map(|p| put(*p)).collect::<Vec<_>>()], "priority": priority, "reference": "", "status": "proposed",
                }));
                with_layer(raw, layer, "power");
                constrain(raw, "path", &id, &format!("the person drew the {net} plane region {id} on {layer}"));
                ("add", vec![id])
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};

    fn sample() -> Plan {
        Plan::parse(SAMPLE).unwrap()
    }
    fn after(change: Change) -> Plan {
        sample().decide(&Decision::Shape(change)).unwrap()
    }

    #[test]
    fn moving_takes_vias_along_but_not_the_ends_at_the_pads() {
        let p = after(Change::Move { ids: ids(&["c-1", "p-1", "n-1"]), by: [1., 0.1234567] });
        assert_eq!((p.corridors[0].path[1], p.corridors[0].vias[0], p.corridors[0].escapes[0]), ([11., 0.123457], [11., 10.123457], [0., 0.]));
        assert_eq!((p.planes[0].outline[0][2], p.notes[0].at), ([21., 20.123457], [2., 1.123457]));
        assert!(p.corridors[0].edited && p.planes[0].edited && !p.corridors[1].edited);
        let told: Vec<_> = p.raw["constraints"].as_array().unwrap().iter().map(|k| k["target"].as_str().unwrap()).collect();
        assert_eq!(told, ["c-1", "p-1"]);
        assert_eq!((p.revision(), &p.raw["history"][0]["op"], &p.raw["later"]), (18, &json!("move"), &sample().raw["later"]));
    }

    #[test]
    fn nothing_is_added_that_kicad_does_not_write() {
        let all = ids(&["c-1", "p-1", "n-1"]);
        let nets = For::Nets("A".into(), vec!["/A".into()]);
        let changes = [
            Change::Move { ids: all.clone(), by: [1., 1.] },
            Change::Move { ids: ids(&["s-1"]), by: [1., 1.] },
            Change::ToLayer { ids: all, layer: "B.Cu".into() },
            Change::Bend { id: "p-1".into(), corner: 0, by: [1., 1.] },
            Change::Widen { ids: ids(&["c-1", "p-1"]), by: 2. },
            Change::Order { ids: ids(&["c-1"]), later: true },
            Change::Corridor { layer: "F.Cu".into(), path: vec![[0., 0.], [1., 0.]], nets, pitch: 0. },
            Change::Plane { layer: "F.Cu".into(), outline: vec![[0., 0.], [1., 0.], [1., 1.]], net: "GND".into() },
            Change::Note { at: [0., 0.], layer: "*".into(), text: "t".into(), target: String::new() },
        ];
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<BTreeSet<_>>();
        let was = sample();
        for change in changes {
            let now = was.decide(&Decision::Shape(change.clone())).unwrap();
            assert_eq!(keys(&now.raw), keys(&was.raw));
            for list in ["corridors", "planes", "notes", "splits", "groups", "layers"] {
                let mut known = was.raw[list].as_array().unwrap().iter().map(keys).fold(BTreeSet::new(), |a, b| &a | &b);
                known.insert("edited".into());
                for v in now.raw[list].as_array().unwrap() {
                    assert!(keys(v).is_subset(&known) && !v.to_string().contains("null"), "{change:?}: {v}");
                }
            }
        }
    }

    #[test]
    fn corners_come_and_go() {
        let p = after(Change::Bend { id: "c-1".into(), corner: 1, by: [0., -2.] });
        assert_eq!(p.corridors[0].path, [[0., 0.], [10., -2.], [10., 10.]]);
        let p = after(Change::AddCorner { id: "p-1".into(), corner: 1, at: [10., -3.] });
        assert_eq!(p.planes[0].outline[0][1], [10., -3.]);
        let p = after(Change::DropCorner { id: "c-1".into(), corner: 1 });
        assert_eq!(p.corridors[0].path, [[0., 0.], [10., 10.]]);
        let why = p.decide(&Decision::Shape(Change::DropCorner { id: "c-1".into(), corner: 0 })).unwrap_err();
        assert!(why.contains("at least 2"), "{why}");
        // Only the newest word about a shape counts.
        let again = p.decide(&Decision::Shape(Change::Move { ids: ids(&["c-1"]), by: [1., 1.] })).unwrap();
        assert_eq!(again.raw["constraints"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn order_width_and_layer() {
        let p = after(Change::Order { ids: ids(&["c-2"]), later: false });
        assert_eq!(p.corridors.iter().map(|c| c.order).collect::<Vec<_>>(), [2, 1]);
        for (id, later, why) in [("c-2", true, "already last"), ("c-1", false, "already first"), ("p-1", true, "Only corridors")] {
            assert!(sample().decide(&Decision::Shape(Change::Order { ids: ids(&[id]), later })).unwrap_err().contains(why));
        }
        let p = after(Change::Widen { ids: ids(&["c-1", "c-2"]), by: 0.1 });
        assert_eq!((p.corridors[0].width, p.corridors[1].width), (0.24, 0.2));
        let p = after(Change::ToLayer { ids: ids(&["c-1"]), layer: "B.Cu".into() });
        assert_eq!((p.corridors[0].layer.as_str(), p.layers.last().unwrap().name.as_str()), ("B.Cu", "B.Cu"));
    }

    #[test]
    fn drawing_merging_and_deleting() {
        let nets = vec!["/A0".to_string(), "/A1".into()];
        let p = after(Change::Corridor { layer: "B.Cu".into(), path: vec![[0., 0.], [3., 0.]], nets: For::Nets("A*".into(), nets), pitch: 0.5 });
        let c = p.corridors.last().unwrap();
        assert_eq!((c.id.as_str(), c.group.as_str(), c.order, c.width, c.status, c.edited), ("c-3", "g-2", 3, 1., Status::Proposed, true));
        let p = p.decide(&Decision::Shape(Change::Merge(ids(&["c-1", "c-3"])))).unwrap();
        assert_eq!((p.groups.len(), p.groups[0].nets.len(), p.corridors[2].group.as_str()), (1, 4, "g-1"));
        assert!(p.decide(&Decision::Shape(Change::Merge(ids(&["c-1", "c-3"])))).unwrap_err().contains("one group already"));
        let p = p.decide(&Decision::Shape(Change::Delete(ids(&["c-1", "p-1"])))).unwrap();
        assert_eq!((p.corridors.len(), p.planes.len()), (2, 0));
        let p = after(Change::Plane { layer: "F.Cu".into(), outline: vec![[0., 0.], [1., 0.], [1., 1.]], net: "GND".into() });
        assert_eq!((p.planes[1].id.as_str(), p.planes[1].priority, p.layers[0].power), ("p-2", 3, true));
    }

    #[test]
    fn a_group_is_split_with_its_pairs() {
        let source = SAMPLE.replace(r#""nets": ["/DQ0", "/DQ1"], "diff_pairs": [["/P", "/N"]]"#, r#""nets": ["/DQ0", "/P", "/DQ1", "/N"], "diff_pairs": [["/P", "/N"], ["/DQ0", "/P"]]"#);
        let plan = Plan::parse(&source).unwrap();
        let split = |nets: &[&str]| plan.decide(&Decision::Shape(Change::Split { id: "c-1".into(), nets: nets.iter().map(|n| n.to_string()).collect() }));
        let p = split(&["/P", "/N", "/ELSEWHERE"]).unwrap();
        assert_eq!((&p.groups[0].nets[..], &p.groups[1].nets[..]), (&["/DQ0".to_string(), "/DQ1".into()][..], &["/P".to_string(), "/N".into()][..]));
        assert_eq!((p.raw["groups"][0]["diff_pairs"].to_string(), p.raw["groups"][1]["diff_pairs"].to_string()), ("[]".into(), r#"[["/P","/N"]]"#.into()));
        let (a, b) = (&p.corridors[0], &p.corridors[2]);
        assert_eq!((a.width, b.width, b.order, b.group.as_str(), b.path[0]), (1.2, 1.2, 3, "g-2", [0., 1.7]));
        assert!(split(&["/ELSEWHERE"]).is_err() && split(&["/P", "/N", "/DQ0", "/DQ1"]).is_err());
    }

    #[test]
    fn a_deleted_note_no_longer_binds_the_agent() {
        let p = after(Change::Note { at: [1., 2.], layer: "F.Cu".into(), text: "short, please".into(), target: "c-1".into() });
        assert_eq!((p.notes[1].text.as_str(), p.raw["constraints"][0]["kind"].as_str()), ("short, please", Some("free")));
        let p = p.decide(&Decision::Shape(Change::Delete(ids(&["n-2"])))).unwrap();
        assert!(p.raw["constraints"].as_array().unwrap().is_empty() && p.notes.len() == 1);
    }

    #[test]
    fn nets_are_found_by_pattern_on_any_sheet() {
        let nets: Vec<String> = ["/DDR/DQ1", "/DDR/DQ0", "DQ2", "/DQS", "GND"].map(String::from).to_vec();
        assert_eq!(matching("DQ?", nets.iter()), ["/DDR/DQ0", "/DDR/DQ1", "/DQS", "DQ2"]);
        assert_eq!(matching("GND", nets.iter()), ["GND"]);
        let own = ["/VPP{slash}MCLR".to_string()];
        assert!(["VPP/*", "/VPP/MCLR", "/VPP{slash}*"].iter().all(|p| matching(p, own.iter()) == own));
        assert!(matching("MCLR", own.iter()).is_empty());
        assert!(matching("**Q**9", nets.iter()).is_empty());
    }
}
