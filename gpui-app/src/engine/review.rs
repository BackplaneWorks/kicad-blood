//! What a review shows: the shapes of the wanted nets and parts, their labels, what is still
//! unrouted, and where the notes go. Asked for again after each edit.
use super::*;
use crate::canvas::{REVIEW_LAYER, Rect, Review, ReviewCallout, ReviewNet};
use crate::editors::schematic_review::SheetConnectivity;
use crate::review_focus::{ReviewFocus, glob};
use std::collections::HashSet;

/// Told apart on a dark board, and from the layer colours.
const PALETTE: [u32; 10] =
    [0xffb020, 0x22d3ee, 0xff5fd2, 0x9be564, 0xff7a45, 0xb79bff, 0x35e0a1, 0xfff06a, 0x6aa8ff, 0xff8fa3];
const MOST: usize = 40;

fn shade(color: u32, by: f64) -> u32 {
    let part = |s: u32| ((((color >> s) & 255) as f64 * by) as u32) << s;
    part(16) | part(8) | part(0)
}
fn merged(a: Option<Rect>, b: Rect) -> Option<Rect> {
    Some(a.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]))
}
fn short(net: &str) -> &str {
    net.rsplit('/').next().unwrap_or(net)
}

/// The names meant by `wanted`, and what was not found.
fn pick<'a>(wanted: &[String], names: &[&'a str]) -> (Vec<&'a str>, Vec<String>) {
    let (mut found, mut missing) = (vec![], vec![]);
    for want in wanted {
        let want = want.trim();
        let mut hits: Vec<_> = names.iter().copied().filter(|n| *n == want).collect();
        if hits.is_empty() && want.contains('*') {
            hits = names.iter().copied().filter(|n| glob(want, n) || glob(want, short(n))).collect();
        } else if hits.is_empty() && !want.is_empty() {
            hits = names.iter().copied().filter(|n| short(n).eq_ignore_ascii_case(want.trim_start_matches('/'))).collect();
            if hits.len() > 1 {
                missing.push(format!("{want} (several nets: {})", hits[..hits.len().min(4)].join(", ")));
                continue;
            }
        }
        if hits.is_empty() {
            missing.push(want.to_owned());
        }
        for hit in hits {
            if found.contains(&hit) {
                continue;
            }
            if found.len() == MOST {
                missing.push(format!("{want} (only the first {MOST} nets are shown)"));
                break;
            }
            found.push(hit);
        }
    }
    (found, missing)
}

// The top-level netlist carries the names assigned across sheet pins.
// Use the live session for the open sheet, even if it has never been saved.
fn schematic_connectivity(doc: &mut dyn Session, file: PathBuf) -> R<SheetConnectivity> {
    let (file, tree, netlist) = schematic_netlist(doc, file)?;
    let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    SheetConnectivity::with_netlist(file, name, &tree, netlist.as_ref())
}

/// The sheet as it stands, and the netlist of the project it is in.
pub(super) fn schematic_netlist(doc: &mut dyn Session, file: PathBuf) -> R<(PathBuf, sexpr::Sexpr, Option<sexpr::Sexpr>)> {
    use crate::editors::sexpr::parse;
    let text = String::from_utf8(doc.render()?).map_err(|e| e.to_string())?;
    let tree = parse(&text).map_err(|e| e.to_string())?;
    let file = super::agents::canonical_path(&file)
        .unwrap_or_else(|_| super::agents::strip_verbatim_prefix(file));
    let root = super::agents::strip_verbatim_prefix(
        super::checks::root_from_tree(&file, &tree, doc.shown_copy(), doc.shown_project_dir()).unwrap_or_else(|_| file.clone()),
    );
    let input = serde_json::json!({"path":file, "root":root});
    let netlist = doc.zone_read("SchExportNetlist", &input)
        .and_then(|raw| serde_json::from_str::<Value>(&raw).map_err(|e|e.to_string()))
        .and_then(|v| parse(v["netlist"].as_str().ok_or("No project netlist")?).map_err(|e| e.to_string()));
    if let Err(e) = &netlist {
        log::warn!("Using local schematic labels for review: {e}");
    }
    Ok((file, tree, netlist.ok()))
}

#[cfg(test)]
impl Document {
    pub(crate) fn review_connectivity(&mut self) -> R<SheetConnectivity> {
        schematic_connectivity(self.engine.as_mut(), self.path.clone())
    }
}

impl Doc {
    pub(super) fn review(&mut self, focus: &ReviewFocus) -> R<Review> {
        let board = self.kind == KB_DOC_BOARD;
        let sheet = if board {
            None
        } else {
            let path = self.folder.join(format!("{}.kicad_sch", self.project));
            Some(schematic_connectivity(self, path)?)
        };
        let mut missing;
        let names: Vec<String>;
        // By record, the net it is drawn for.
        let mut nets: Vec<Option<u32>> = vec![None; self.items.len()];
        if let Some(sheet) = &sheet {
            let all: Vec<&str> = sheet.net_uuids.keys().map(String::as_str).collect();
            let (found, lost) = pick(&focus.nets, &all);
            missing = lost;
            let mut by_uuid = HashMap::new();
            for (n, name) in found.iter().enumerate() {
                for uuid in &sheet.net_uuids[*name] {
                    by_uuid.insert(uuid_words(uuid), n as u32);
                }
            }
            names = found.into_iter().map(str::to_owned).collect();
            for (i, t) in self.items.iter().enumerate() {
                if (t.uuid_hi, t.uuid_lo) != (0, 0) {
                    nets[i] = by_uuid.get(&Some((t.uuid_hi, t.uuid_lo))).copied();
                }
            }
        } else {
            let mut all: Vec<&str> = vec![];
            let mut last = "";
            for t in self.items.iter().filter(|t| t.net_len > 0) {
                let name = self.text_at(t.net_off, t.net_len)?;
                if name != last {
                    all.push(name);
                    last = name;
                }
            }
            all.sort_unstable();
            all.dedup();
            let (found, lost) = pick(&focus.nets, &all);
            missing = lost;
            let index: HashMap<&str, u32> = found.iter().enumerate().map(|(i, n)| (*n, i as u32)).collect();
            if !index.is_empty() {
                for (i, t) in self.items.iter().enumerate().filter(|(_, t)| t.net_len > 0) {
                    nets[i] = index.get(self.text_at(t.net_off, t.net_len)?).copied();
                }
            }
            names = found.into_iter().map(str::to_owned).collect();
        }

        let hidden: Vec<bool> = names.iter().map(|n| focus.hidden.contains(n)).collect();
        let mut parts: Vec<(String, Vec<u64>)> = vec![];
        for name in &focus.refs {
            let name = name.trim();
            if parts.iter().any(|p| p.0.eq_ignore_ascii_case(name)) {
                continue;
            }
            match self.part(sheet.as_ref(), name) {
                Ok((name, ids)) => parts.push((name, ids)),
                Err(_) => missing.push(name.to_owned()),
            }
        }
        let shown: HashSet<u64> = parts.iter().flat_map(|p| &p.1).copied().collect();

        let scene = self.scene.as_ref().ok_or("No Blood scene available")?;
        if self.owners.len() != scene.items().len() {
            return Err("The drawing changed meanwhile".into());
        }
        let bright: HashMap<i32, f64> = self.layers.iter().filter(|l| l.copper).map(|l| {
            (l.id, match l.name.as_str() { "F.Cu" => 1., "B.Cu" => 0.62, _ => 0.8 })
        }).collect();
        let courtyards: HashSet<i32> = self.layers.iter().filter(|l| l.name.ends_with(".CrtYd") || l.name.ends_with(".Courtyard")).map(|l| l.id).collect();
        let (mut items, mut copper, mut bounds) = (vec![], vec![vec![]; names.len()], None);
        let mut plain: HashMap<u64, Rect> = HashMap::new();
        for (item, &owner) in scene.items().iter().zip(&self.owners) {
            let t = &self.items[owner as usize];
            let part = shown.contains(&item.id);
            let Some(net) = nets[owner as usize] else {
                if part {
                    let mut item = item.clone();
                    if courtyards.contains(&item.layer) {
                        (item.layer, item.color) = (REVIEW_LAYER, 0xf4f8fbd0);
                    } else if !item.shape.is_text() || !board {
                        let b = item.bounds();
                        plain.entry(item.id).and_modify(|a| *a = merged(Some(*a), b).unwrap()).or_insert(b);
                    }
                    items.push(item);
                }
                continue;
            };
            let mut item = item.clone();
            if hidden[net as usize] {
                if part {
                    items.push(item.clone());
                }
                if board && bright.contains_key(&item.layer) {
                    copper[net as usize].push(Copper::new(&item, owner, t.kind));
                }
                continue;
            }
            let color = PALETTE[net as usize % PALETTE.len()];
            if item.layer == KB_LAYER_HOLE as i32 || item.shape.is_text() && t.kind == KB_ITEM_PAD {
                items.push(item);
                continue;
            }
            let rgb = shade(color, bright.get(&item.layer).copied().unwrap_or(1.));
            let outline = item.layer == KB_LAYER_ZONE_OUTLINE as i32;
            let alpha = if t.kind != KB_ITEM_ZONE { 0xff } else if outline { 0x90 } else { 0x46 };
            item.color = rgb << 8 | alpha;
            // A pour can cover the board, which says nothing about where to look.
            if t.kind != KB_ITEM_ZONE {
                bounds = merged(bounds, item.bounds());
            }
            if part {
                let b = item.bounds();
                plain.entry(item.id).and_modify(|a| *a = merged(Some(*a), b).unwrap()).or_insert(b);
            }
            if board && !outline && bright.contains_key(&item.layer) {
                copper[net as usize].push(Copper::new(&item, owner, t.kind));
            }
            items.push(item);
        }
        if bounds.is_none() && parts.is_empty() {
            bounds = items.iter().map(Item::bounds).fold(None, merged);
        }

        let mut tags = vec![];
        for (name, ids) in &parts {
            for area in ids.iter().filter_map(|id| plain.get(id)) {
                bounds = merged(bounds, *area);
                tags.push((*area, name.clone()));
            }
        }
        if board {
            let nets: Vec<_> = nets.iter().map(|n| n.filter(|&n| !hidden[n as usize])).collect();
            self.pad_labels(&shown, &nets, &plain, &mut items)?;
        }
        let mut callouts = vec![];
        for note in &focus.callouts {
            let at = match (note.x, note.y, &note.part, &note.net) {
                (Some(x), Some(y), ..) if x.is_finite() && y.is_finite() => Some(([x, y], None)),
                (.., Some(part), _) => self.anchor(sheet.as_ref(), part.trim()),
                (.., Some(net)) => {
                    let (found, _) = pick(std::slice::from_ref(net), &names.iter().map(String::as_str).collect::<Vec<_>>());
                    let name = found.first().copied();
                    match (&sheet, name) {
                        (Some(sheet), Some(name)) => sheet.net_anchors.get(name).map(|&at| (at, None)),
                        (None, Some(name)) => {
                            let n = names.iter().position(|x| x == name).unwrap_or_default();
                            middle(&copper[n]).map(|at| (at, None))
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            match at {
                Some((at, over)) => {
                    bounds = merged(bounds, over.unwrap_or([at[0], at[1], at[0], at[1]]));
                    callouts.push(ReviewCallout { number: callouts.len() + 1, at, over, label: note.label.clone() });
                }
                None => missing.push(format!(
                    "note \"{}\" at {}",
                    note.label,
                    note.part.as_ref().or(note.net.as_ref()).map_or("no place", |s| s)
                )),
            }
        }
        let nets = names.into_iter().enumerate().map(|(n, name)| {
            let color = PALETTE[n % PALETTE.len()] << 8 | 0xff;
            let lines = if focus.ratsnest { unrouted(&copper[n]) } else { vec![] };
            for &[a, b] in lines.iter().filter(|_| !hidden[n]) {
                items.push(Item { id: 0, layer: REVIEW_LAYER, color: 0x0b1119ff, shape: Shape::Line(a, b, 0.22) });
                items.push(Item { id: 0, layer: REVIEW_LAYER, color: color, shape: Shape::Line(a, b, 0.1) });
                for p in [a, b] {
                    items.push(Item { id: 0, layer: REVIEW_LAYER, color: 0xffffffff, shape: Shape::Circle(p, 0.3, 0.1) });
                }
            }
            ReviewNet { name, color, unrouted: lines.len(), hidden: hidden[n] }
        }).collect();
        let m = focus.margin_mm.max(0.);
        Ok(Review {
            title: focus.title.clone(),
            nets,
            parts: parts.into_iter().map(|p| p.0).collect(),
            callouts,
            missing,
            bounds: bounds.map(|[x, y, r, b]| [x - m, y - m, r + m, b + m]),
            dim: focus.dim_others.clamp(0., 1.),
            markers: focus.markers,
            legend: focus.legend,
            scene: Scene::new(items),
            tags,
        })
    }

    /// A part and every unit of it on this sheet.
    fn part(&mut self, sheet: Option<&SheetConnectivity>, name: &str) -> R<(String, Vec<u64>)> {
        if let Some(sheet) = sheet
            && let Some((name, uuids)) = sheet.ref_uuids.iter().find(|(r, _)| r.eq_ignore_ascii_case(name))
        {
            let ids = uuids.iter().map(|u| Session::find(self, u)).collect::<R<_>>()?;
            return Ok((name.clone(), ids));
        }
        let id = Session::find(self, name)?;
        let name = if uuid_words(name).is_none() { name.to_ascii_uppercase() } else {
            let node = self.expression(self.get(id)?)?;
            let own = self.reference(&node);
            own.or_else(|| node.all("property").find(|p| p.arg(0) == "Reference").map(|p| p.arg(1))).unwrap_or(name.to_owned())
        };
        Ok((name, vec![id]))
    }

    /// Where a part or pad is, and what it covers.
    fn anchor(&mut self, sheet: Option<&SheetConnectivity>, address: &str) -> Option<(XY, Option<Rect>)> {
        let mid = |b: Rect| [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5];
        if let Ok((_, ids)) = self.part(sheet, address) {
            let t = self.get(*ids.first()?).ok()?;
            let at = xy(t.at_x, t.at_y);
            let shapes = self.scene.iter().flat_map(|s| s.items());
            let own = shapes.filter(|i| ids.contains(&i.id) && !i.shape.is_text());
            return Some((at, own.map(Item::bounds).fold(None, merged)));
        }
        self.find_child(address).ok().map(|c| (mid(c.bounds), Some(c.bounds)))
    }

    /// Pad numbers and nets on the wanted parts, and a mark at pin 1.
    fn pad_labels(&self, shown: &HashSet<u64>, nets: &[Option<u32>], plain: &HashMap<u64, Rect>, items: &mut Vec<Item>) -> R<()> {
        let mut pads: Vec<usize> =
            (0..self.items.len()).filter(|&i| self.items[i].kind == KB_ITEM_PAD && shown.contains(&self.ids[i])).collect();
        pads.sort_by_key(|&i| {
            let t = &self.items[i];
            std::cmp::Reverse((t.x1 - t.x0) as i128 * (t.y1 - t.y0) as i128)
        });
        let mut done: Vec<(Rect, &str)> = vec![];
        for i in pads {
            let t = &self.items[i];
            let number = self.text_at(t.name_off, t.name_len)?;
            let b = [mm(t.x0), mm(t.y0), mm(t.x1), mm(t.y1)];
            let ([w, h], mid) = ([b[2] - b[0], b[3] - b[1]], [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5]);
            let net = short(self.text_at(t.net_off, t.net_len)?);
            // Pads stacked on or inside another of their net, such as the vias of a thermal pad.
            if done.iter().any(|(a, n)| *n == net && mid[0] > a[0] && mid[0] < a[2] && mid[1] > a[1] && mid[1] < a[3]) {
                continue;
            }
            done.push((b, net));
            let net = if net.starts_with("unconnected-(") { "" } else { net };
            let mut label = number.to_owned();
            if !net.is_empty() && !number.is_empty() {
                label += "\n";
            }
            label += &net.chars().take(18).collect::<String>();
            if !label.is_empty() {
                let (long, wide, angle) = if h > w { (h, w, 90.) } else { (w, h, 0.) };
                let rows = label.lines().count() as f64;
                let size = (long * 0.9 / text_width(&label).max(0.1)).min(wide * 0.8 / (rows * 1.6 - 0.6)).min(1.2);
                let color = if nets[i].is_some() { 0x0b1119ff } else { 0xffffffff };
                items.push(Item { id: self.ids[i], layer: REVIEW_LAYER, color, shape: Shape::Text(mid, label, size, angle) });
            }
            if matches!(number, "1" | "A1")
                && let Some(part) = plain.get(&self.ids[i])
            {
                // Beside the pad, away from the part's middle, pointing at it.
                let away = [mid[0] - (part[0] + part[2]) * 0.5, mid[1] - (part[1] + part[3]) * 0.5];
                let k = usize::from(away[1].abs() > away[0].abs());
                let side = if away[k] < 0. { -1. } else { 1. };
                let size = w.min(h).clamp(0.3, 1.);
                let mut tip = mid;
                tip[k] += side * ([w, h][k] * 0.5 + 0.12);
                let corner = |s: f64| {
                    let mut p = tip;
                    p[k] += side * size;
                    p[1 - k] += s * size * 0.6;
                    p
                };
                let shape = Shape::Polygon([tip, corner(1.), corner(-1.)].into(), 0.);
                items.push(Item { id: self.ids[i], layer: REVIEW_LAYER, color: 0xffffffff, shape });
            }
        }
        Ok(())
    }
}

/// One piece of copper of a net.
#[derive(Clone)]
pub(super) struct Copper {
    owner: u32,
    pub(super) layer: i32,
    kind: u32,
    shape: Shape,
    area: Rect,
}

fn arc_ends(center: XY, radius: f64, start: f64, sweep: f64) -> [XY; 2] {
    [start, start + sweep].map(|a| {
        let (sin, cos) = (-a).to_radians().sin_cos();
        [center[0] + radius * cos, center[1] + radius * sin]
    })
}

impl Copper {
    pub(super) fn new(item: &Item, owner: u32, kind: u32) -> Self {
        Self { owner, layer: item.layer, kind, shape: item.shape.clone(), area: item.bounds() }
    }
    /// Where something else may start.
    pub(super) fn ends(&self) -> Vec<XY> {
        match &self.shape {
            Shape::Line(a, b, _) => vec![*a, *b],
            Shape::Circle(p, ..) | Shape::Rect(p, ..) | Shape::Text(p, ..) => vec![*p],
            Shape::Arc(p, r, from, sweep, _) => arc_ends(*p, *r, *from, *sweep).to_vec(),
            Shape::Strokes(..) => vec![],
            Shape::Polygon(v, _) if self.kind == KB_ITEM_ZONE => v.to_vec(),
            Shape::Polygon(..) => vec![[(self.area[0] + self.area[2]) * 0.5, (self.area[1] + self.area[3]) * 0.5]],
        }
    }
    /// Whether something that ends at `p`, `slack` wide to each side, touches this. KiCad allows a
    /// track half its width and a via its radius too.
    pub(super) fn holds(&self, p: XY, slack: f64, rows: Option<&Rows>) -> bool {
        // Edges that only just meet do not count.
        let near = if slack > 0. { slack - 1e-6 } else { 1e-6 };
        let [x, y, r, b] = self.area;
        if p[0] < x - near || p[1] < y - near || p[0] > r + near || p[1] > b + near {
            return false;
        }
        let far = |a: XY, b: XY| (a[0] - b[0]).hypot(a[1] - b[1]);
        match &self.shape {
            Shape::Line(a, b, w) => {
                apart(p, *a, *b) <= w * 0.5 + near
            }
            Shape::Circle(c, r, w) => far(p, *c) <= r + w * 0.5 + near,
            Shape::Arc(c, r, start, sweep, w) => {
                let reach = w * 0.5 + near;
                if (far(p, *c) - r).abs() > reach {
                    return false;
                }
                // The nearest point on the circle must lie on the drawn sweep.
                // Outside it, only the rounded ends can reach the other copper.
                let angle = (c[1] - p[1]).atan2(p[0] - c[0]).to_degrees();
                let along = if *sweep < 0. { start - angle } else { angle - start };
                along.rem_euclid(360.) <= sweep.abs()
                    || arc_ends(*c, *r, *start, *sweep).into_iter().any(|end| far(p, end) <= reach)
            }
            Shape::Rect(c, size, angle, radius) => {
                let (s, k) = angle.to_radians().sin_cos();
                let [u, v] = [p[0] - c[0], p[1] - c[1]];
                // Measure from the inner rectangle so the pad radius and the
                // track's round cap add radially, even at a square pad corner.
                let [x, y] = size.map(|side| side * 0.5);
                let r = radius.min(x).min(y).max(0.);
                let dx = ((u * k - v * s).abs() - (x - r)).max(0.);
                let dy = ((u * s + v * k).abs() - (y - r)).max(0.);
                dx * dx + dy * dy <= (r + near).powi(2)
            }
            Shape::Polygon(v, _) => {
                let inside = match rows {
                    Some(rows) => rows.inside(v, p),
                    None => crossings(v, 0..v.len(), p),
                };
                // A pour must hold the end itself. For pads also check edges
                // within the track radius, including those in adjacent rows.
                if inside || self.kind == KB_ITEM_ZONE || near < 0. {
                    return inside;
                }
                let touches = |i: usize| apart(p, v[i], v[(i + 1) % v.len()]) <= near;
                match rows {
                    Some(rows) => rows.across(p[1] - near, p[1] + near).any(touches),
                    None => (0..v.len()).any(touches),
                }
            }
            Shape::Text(..) | Shape::Strokes(..) => false,
        }
    }
}
/// How far `p` is from the line from `a` to `b`.
fn apart(p: XY, a: XY, b: XY) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let t = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-12);
    let t = t.clamp(0., 1.);
    (p[0] - a[0] - d[0] * t).hypot(p[1] - a[1] - d[1] * t)
}
fn cross(a: XY, b: XY, c: XY, d: XY) -> bool {
    let side = |a: XY, b: XY, p: XY| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) > 0.;
    side(a, b, c) != side(a, b, d) && side(c, d, a) != side(c, d, b)
}
fn crossings(v: &[XY], edges: impl Iterator<Item = usize>, [x, y]: XY) -> bool {
    edges
        .filter(|&i| {
            let ([a, b], [c, d]) = (v[i], v[(i + 1) % v.len()]);
            (b > y) != (d > y) && x < (c - a) * (y - b) / (d - b) + a
        })
        .count()
        % 2
        == 1
}
/// A pour's edges by height, as it can have tens of thousands.
pub(super) struct Rows {
    top: f64,
    step: f64,
    edges: Vec<Vec<u32>>,
}
impl Rows {
    fn new(v: &[XY], area: Rect) -> Self {
        let n = (v.len() / 8).clamp(1, 4096);
        let step = ((area[3] - area[1]) / n as f64).max(1e-6);
        let mut edges = vec![vec![]; n];
        let row = |y: f64| (((y - area[1]) / step) as usize).min(n - 1);
        for i in 0..v.len() {
            let (a, b) = (v[i][1], v[(i + 1) % v.len()][1]);
            for r in &mut edges[row(a.min(b))..=row(a.max(b))] {
                r.push(i as u32);
            }
        }
        Self { top: area[1], step, edges }
    }
    fn row(&self, y: f64) -> usize {
        (((y - self.top) / self.step).max(0.) as usize).min(self.edges.len() - 1)
    }
    /// The edges that may be between two heights.
    fn across(&self, top: f64, bottom: f64) -> impl Iterator<Item = usize> + '_ {
        self.edges[self.row(top)..=self.row(bottom)].iter().flatten().map(|&i| i as usize)
    }
    fn inside(&self, v: &[XY], p: XY) -> bool {
        let row = self.row(p[1]);
        crossings(v, self.edges[row].iter().map(|&i| i as usize), p)
    }
}

/// The middle of the longest track, or some other copper.
fn middle(copper: &[Copper]) -> Option<XY> {
    let long = |c: &&Copper| match c.shape {
        Shape::Line(a, b, _) => (a[0] - b[0]).hypot(a[1] - b[1]),
        _ => 0.,
    };
    let best = copper.iter().filter(|c| c.kind != KB_ITEM_ZONE).max_by(|a, b| long(a).total_cmp(&long(b))).or(copper.first())?;
    match best.shape {
        Shape::Line(a, b, _) => Some([(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]),
        _ => best.ends().first().copied(),
    }
}

/// The shortest lines that would join a net's separate pieces.
fn unrouted(copper: &[Copper]) -> Vec<[XY; 2]> {
    join(pieces(copper).into_iter().map(|p| p.1).collect())
}

/// The parts of a net that are not connected, each as its copper and where something may join it.
/// Loose pours without a pad or track do not count, as in KiCad.
pub(super) fn pieces(copper: &[Copper]) -> Vec<(Vec<usize>, Vec<XY>)> {
    // A pad or via is one conductor on all of its layers. Each contour of a pour is its own.
    let mut nodes: Vec<usize> = Vec::with_capacity(copper.len());
    let mut first: HashMap<u32, usize> = HashMap::new();
    for (i, c) in copper.iter().enumerate() {
        nodes.push(if c.kind == KB_ITEM_ZONE { i } else { *first.entry(c.owner).or_insert(i) });
    }
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let mut up: Vec<usize> = (0..copper.len()).collect();
    let rows: Vec<Option<Rows>> = copper.iter().map(|c| match &c.shape {
        Shape::Polygon(v, _) if v.len() > 32 => Some(Rows::new(v, c.area)),
        _ => None,
    }).collect();
    // Small copper by place, so that only near things are compared.
    const CELL: f64 = 2.;
    let cell = |p: XY| [(p[0] / CELL).floor() as i64, (p[1] / CELL).floor() as i64];
    let mut grid: HashMap<(i32, [i64; 2]), Vec<usize>> = HashMap::new();
    let mut pours: HashMap<i32, Vec<usize>> = HashMap::new();
    for (i, c) in copper.iter().enumerate() {
        if c.kind == KB_ITEM_ZONE {
            pours.entry(c.layer).or_default().push(i);
            continue;
        }
        let ([a, b], [r, d]) = (cell([c.area[0], c.area[1]]), cell([c.area[2], c.area[3]]));
        for x in a..=r {
            for y in b..=d {
                grid.entry((c.layer, [x, y])).or_default().push(i);
            }
        }
    }
    for (i, c) in copper.iter().enumerate().filter(|(_, c)| c.kind != KB_ITEM_ZONE) {
        let slack = match c.shape {
            Shape::Line(.., w) | Shape::Arc(.., w) => w * 0.5,
            // A via's ring joins a track that passes beside its middle.
            Shape::Circle(_, r, w) => r + w * 0.5,
            _ => 0.,
        };
        for p in c.ends() {
            let mut near: Vec<usize> = vec![];
            let ([a, b], [r, d]) = (cell([p[0] - slack, p[1] - slack]), cell([p[0] + slack, p[1] + slack]));
            for x in a..=r {
                for y in b..=d {
                    near.extend(grid.get(&(c.layer, [x, y])).into_iter().flatten());
                }
            }
            for &j in near.iter().chain(pours.get(&c.layer).into_iter().flatten()) {
                let (a, b) = (root(&mut up, nodes[i]), root(&mut up, nodes[j]));
                if a != b && copper[j].holds(p, slack, rows[j].as_ref()) {
                    up[a] = b;
                }
            }
        }
    }
    // A pour may also reach only the edge of something, whose middle is outside it.
    for (j, c) in copper.iter().enumerate().filter(|(_, c)| c.kind != KB_ITEM_ZONE) {
        for &i in pours.get(&c.layer).into_iter().flatten() {
            let (pour, Shape::Polygon(v, _)) = (&copper[i], &copper[i].shape) else { continue };
            let (a, b) = (root(&mut up, nodes[i]), root(&mut up, nodes[j]));
            let apart = pour.area[0] > c.area[2] || pour.area[1] > c.area[3] || pour.area[2] < c.area[0] || pour.area[3] < c.area[1];
            if a == b || apart {
                continue;
            }
            let touches = match &rows[i] {
                Some(rows) => rows.across(c.area[1], c.area[3]).any(|k| c.holds(v[k], 0., None)),
                None => v.iter().any(|p| c.holds(*p, 0., None)),
            };
            if touches {
                up[a] = b;
            }
        }
    }
    // Tracks may also cross where neither ends.
    for near in grid.values() {
        for (k, &i) in near.iter().enumerate() {
            let Shape::Line(a, b, _) = copper[i].shape else { continue };
            for &j in &near[k + 1..] {
                let Shape::Line(c, d, _) = copper[j].shape else { continue };
                let (p, q) = (root(&mut up, nodes[i]), root(&mut up, nodes[j]));
                if p != q && cross(a, b, c, d) {
                    up[p] = q;
                }
            }
        }
    }
    let mut groups: HashMap<usize, (Vec<usize>, Vec<XY>)> = HashMap::new();
    for (i, c) in copper.iter().enumerate().filter(|(_, c)| c.kind != KB_ITEM_ZONE) {
        let group = groups.entry(root(&mut up, nodes[i])).or_default();
        group.0.push(i);
        group.1.extend(c.ends());
    }
    groups.into_values().collect()
}

pub(super) fn join(mut left: Vec<Vec<XY>>) -> Vec<[XY; 2]> {
    // One order whatever the hashing, largest first.
    left.sort_by(|a, b| b.len().cmp(&a.len()).then(a[0][0].total_cmp(&b[0][0])).then(a[0][1].total_cmp(&b[0][1])));
    if left.len() < 2 {
        return vec![];
    }
    if left.len() > 32 || left.iter().map(Vec::len).sum::<usize>() > 512 {
        return indexed_join(left);
    }
    scan_join(left)
}

fn scan_join(mut left: Vec<Vec<XY>>) -> Vec<[XY; 2]> {
    let mut lines = vec![];
    let nearest = |from: &[XY], to: &[XY], best: &mut (f64, [XY; 2])| {
        for a in from {
            for b in to {
                let d = (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
                if d < best.0 {
                    *best = (d, [*a, *b]);
                }
            }
        }
    };
    let mut newest = left.remove(0);
    let mut reach = vec![(f64::INFINITY, [[0.; 2]; 2]); left.len()];
    while !left.is_empty() {
        for (group, best) in left.iter().zip(&mut reach) {
            nearest(&newest, group, best);
        }
        let next = (0..left.len()).min_by(|&a, &b| reach[a].0.total_cmp(&reach[b].0)).unwrap();
        lines.push(reach.remove(next).1);
        newest = left.remove(next);
    }
    lines
}

/// Prim's algorithm with one candidate per connected endpoint. Removing an
/// island can only increase the distance to the nearest remaining endpoint.
/// Refresh stale candidates only when they reach the front of the queue.
fn indexed_join(mut groups: Vec<Vec<XY>>) -> Vec<[XY; 2]> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    // Median-split k-d tree. Each node counts points still available below
    // it, including itself, to skip completely connected subtrees.
    struct Node {
        point: XY,
        group: usize,
        index: usize,
        live: usize,
        parent: Option<usize>,
    }
    fn build(tree: &mut [Node], start: usize, parent: Option<usize>, axis: usize, ids: &mut [Vec<usize>]) {
        if tree.is_empty() { return }
        let n = tree.len();
        let (lo, node, hi) = tree.select_nth_unstable_by(n / 2, |a, b| a.point[axis].total_cmp(&b.point[axis]));
        let id = start + n / 2;
        node.parent = parent;
        node.live = n;
        ids[node.group].push(id);
        build(lo, start, Some(id), 1 - axis, ids);
        build(hi, id + 1, Some(id), 1 - axis, ids);
    }

    // Squared distances are nonnegative, so their bits sort in distance order.
    // Ties prefer the first destination group and, within it, the earliest
    // source group added, then the original source and destination point order.
    type Edge = (u64, usize, usize, usize, usize);
    fn visit(tree: &[Node], axis: usize, used: &[bool], p: XY, best: &mut Edge) {
        if tree.is_empty() { return }
        let (lo, rest) = tree.split_at(tree.len() / 2);
        let node = &rest[0];
        if node.live == 0 { return }
        if !used[node.group] {
            let d = (p[0] - node.point[0]).powi(2) + (p[1] - node.point[1]).powi(2);
            *best = (*best).min((d.to_bits(), node.group, best.2, best.3, node.index));
        }
        let gap = p[axis] - node.point[axis];
        let hi = &rest[1..];
        let (near, far) = if gap < 0. { (lo, hi) } else { (hi, lo) };
        visit(near, 1 - axis, used, p, best);
        if gap * gap <= f64::from_bits(best.0) {
            visit(far, 1 - axis, used, p, best);
        }
    }

    let mut tree = Vec::new();
    for (group, points) in groups.iter_mut().enumerate() {
        // A single via often contributes identical points on many layers.
        let mut seen = HashSet::new();
        points.retain(|p| seen.insert(p.map(f64::to_bits)));
        tree.extend(points.iter().enumerate().map(|(index, &point)| Node {
            point, group, index, live: 0, parent: None,
        }));
    }
    let mut ids = vec![Vec::new(); groups.len()];
    build(&mut tree, 0, None, 0, &mut ids);
    let mut used = vec![false; groups.len()];
    let mut queue = BinaryHeap::new();
    let mut order = vec![0usize];
    let mut lines = Vec::with_capacity(groups.len() - 1);
    while order.len() < groups.len() {
        let rank = order.len() - 1;
        let group = order[rank];
        used[group] = true;
        for &id in &ids[group] {
            let mut next = Some(id);
            while let Some(i) = next {
                tree[i].live -= 1;
                next = tree[i].parent;
            }
        }
        let nearest = |rank: usize, index: usize| {
            let p = groups[order[rank]][index];
            let mut edge = (f64::INFINITY.to_bits(), usize::MAX, rank, index, 0);
            visit(&tree, 0, &used, p, &mut edge);
            Reverse(edge)
        };
        for i in 0..groups[group].len() {
            queue.push(nearest(rank, i));
        }
        loop {
            let Reverse(edge @ (_, target, rank, a, b)) = queue.pop().unwrap();
            if used[target] {
                queue.push(nearest(rank, a));
                continue;
            }
            lines.push([groups[order[rank]][a], groups[target][b]]);
            order.push(target);
            // The popped endpoint is still a source. Queue its old distance
            // as a lower bound until the new target has been removed.
            queue.push(Reverse(edge));
            break;
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(owner: u32, kind: u32, layer: i32, shape: Shape) -> Copper {
        Copper::new(&Item { id: 0, layer, color: 0, shape }, owner, kind)
    }

    #[test]
    fn indexed_airwires_match_exhaustive_search_including_ties() {
        for (count, size) in [(2, 513), (3, 1), (33, 2), (100, 24), (401, 4), (700, 1)] {
            let groups: Vec<Vec<XY>> = (0..count).map(|i| {
                (0..1 + (i * 19 + 7) % size).map(|j| {
                    let k = i * 13 + j / 2;
                    [(k % 29) as f64, ((k * 5) % 31) as f64]
                }).collect()
            }).collect();
            assert_eq!(indexed_join(groups.clone()), scan_join(groups));
        }
    }

    #[test]
    fn pad_contacts_respect_round_corners_and_track_width() {
        let pad = |r| piece(0, KB_ITEM_PAD, 0, Shape::Rect([1., 2.], [4., 2.], 90., r));
        assert!(pad(0.).holds([1.95, 3.95], 0., None));
        assert!(!pad(0.5).holds([1.95, 3.95], 0.1, None));
        assert!(pad(0.5).holds([1.95, 3.95], 0.15, None));
        assert!(!pad(0.).holds([2.08, 4.08], 0.1, None));

        // With enough vertices to use the row index, the track end only
        // touches the pad through its radius. A pour uses the centre instead.
        let points: Vec<XY> = (0..64).map(|i| {
            let (s, c) = (std::f64::consts::TAU * i as f64 / 64.).sin_cos();
            [c, s]
        }).collect();
        let polygon = |kind| piece(0, kind, 0, Shape::Polygon(points.clone().into(), 0.));
        let pad = polygon(KB_ITEM_PAD);
        let rows = Rows::new(&points, pad.area);
        for index in [None, Some(&rows)] {
            assert!(pad.holds([0., 1.08], 0.1, index));
            assert!(!pad.holds([0., 1.11], 0.1, index));
            assert!(!polygon(KB_ITEM_ZONE).holds([0., 1.08], 0.1, index));
        }
        let track = piece(1, KB_ITEM_TRACK, 0, Shape::Line([0., 1.08], [0., 2.], 0.2));
        assert!(unrouted(&[pad, track]).is_empty());
    }

    #[test]
    fn arc_contacts_stop_at_the_round_caps() {
        let arc = |start, sweep| piece(0, KB_ITEM_TRACK, 0, Shape::Arc([0., 0.], 2., start, sweep, 0.2));
        let track = |x| piece(1, KB_ITEM_TRACK, 0, Shape::Line([x, 0.], [x * 2., 0.], 0.2));
        for (start, sweep) in [(315., 90.), (45., -90.), (225., 270.), (135., -270.)] {
            assert!(unrouted(&[arc(start, sweep), track(2.)]).is_empty());
            assert_eq!(unrouted(&[arc(start, sweep), track(-2.)]).len(), 1);
        }
        let quarter = arc(0., 90.);
        for point in [[2., 0.15], [-0.15, -2.]] {
            assert!(!quarter.holds(point, 0., None));
            assert!(quarter.holds(point, 0.1, None));
        }
        assert!(!quarter.holds([2., 0.21], 0.1, None));
        assert!(arc(0., -360.).holds([-2., 0.], 0., None));
    }

    #[test]
    fn pieces_join_by_touch_through_vias_and_pours() {
        let pad = |o, x: f64| piece(o, KB_ITEM_PAD, 0, Shape::Rect([x, 0.], [1., 1.], 0., 0.));
        let track = |o, a: f64, b: f64, l| piece(o, KB_ITEM_TRACK, l, Shape::Line([a, 0.], [b, 0.], 0.2));
        let via = |o, x: f64| [0, 2].map(|l| piece(o, KB_ITEM_VIA, l, Shape::Circle([x, 0.], 0.3, 0.)));
        assert!(unrouted(&[pad(0, 0.), pad(1, 10.), track(2, 0.4, 10., 0)]).is_empty());
        // The track is on the other side until a via joins it.
        let mut net = vec![pad(0, 0.), pad(1, 10.), track(2, 0., 10., 2)];
        assert_eq!(unrouted(&net).len(), 2);
        net.extend(via(3, 0.));
        net.extend(via(4, 10.));
        assert!(unrouted(&net).is_empty());
        let pour = |a: f64, b: f64| piece(9, KB_ITEM_ZONE, 0, Shape::Polygon([[a, -1.], [b, -1.], [b, 1.], [a, 1.]].into(), 0.));
        assert!(unrouted(&[pad(0, 0.), pad(1, 10.), pour(-1., 11.)]).is_empty());
        let up = piece(5, KB_ITEM_TRACK, 0, Shape::Line([5., -3.], [5., 3.], 0.2));
        assert!(unrouted(&[pad(0, 0.), track(2, 0., 10., 0), up]).is_empty());
        // Two islands of one zone join nothing, and a third one is not itself unrouted.
        let gap = unrouted(&[pad(0, 0.), pad(1, 10.), pour(-1., 4.), pour(6., 11.), pour(20., 30.)]);
        assert_eq!(gap, [[[0., 0.], [10., 0.]]]);
    }

    #[test]
    fn names_resolve_or_are_reported() {
        let names = ["/a/VBUS", "/b/VBUS", "GND", "/USB_DP", "/USB_DN"];
        let ask = |w: &str| pick(&[w.to_owned()], &names);
        assert_eq!(ask("GND").0, ["GND"]);
        assert_eq!(ask("usb_dp").0, ["/USB_DP"]);
        assert_eq!(ask("USB_*").0, ["/USB_DP", "/USB_DN"]);
        assert!(ask("VBUS").0.is_empty() && ask("VBUS").1[0].contains("several nets"));
        assert_eq!(ask("NOPE").1, ["NOPE"]);
    }

    #[test]
    #[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
    fn cached_airwires_match_the_first_read() {
        let mut doc = Document::open(std::path::Path::new(&std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
        let first = doc.unrouted().unwrap();
        eprintln!("{} airwires", first.iter().map(|net| net.lines.len()).sum::<usize>());
        assert_eq!(doc.unrouted().unwrap(), first);
    }

    /// KiCad finds nothing unconnected on a finished board, so neither may this, on any net.
    #[test]
    #[ignore = "requires KICAD_TEST_BOARD, finished and filled, and the real Blood library"]
    fn a_finished_board_has_nothing_unrouted() {
        let mut doc = Document::open(std::path::Path::new(&std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
        let nets = doc.nets().unwrap();
        let start = std::time::Instant::now();
        let mut open = vec![];
        for some in nets.chunks(MOST) {
            let focus = ReviewFocus { nets: some.iter().map(|n| n.0.clone()).collect(), ..Default::default() };
            let review = doc.review(&focus).unwrap();
            assert!(review.missing.is_empty(), "{:?}", review.missing);
            open.extend(review.nets.into_iter().filter(|n| n.unrouted > 0).map(|n| (n.name, n.unrouted)));
        }
        eprintln!("{} nets in {:?}", nets.len(), start.elapsed());
        let most = nets.iter().max_by_key(|n| n.1).unwrap();
        let focus = ReviewFocus { nets: vec![most.0.clone()], ..Default::default() };
        let start = std::time::Instant::now();
        doc.review(&focus).unwrap();
        eprintln!("{} with {} pads in {:?}", most.0, most.1, start.elapsed());
        assert!(open.is_empty(), "{open:?}");
        // Take the tracks away from a net of two pads: it must show.
        let (net, _) = nets.iter().find(|(n, pads)| *pads == 2 && doc.net_items(n).unwrap().len() >= 3).unwrap();
        let mut ids = doc.net_items(net).unwrap();
        ids.retain(|&id| doc.kind(id).unwrap().0 == "track");
        doc.apply(&Edit::Delete { ids }).unwrap();
        let focus = ReviewFocus { nets: vec![net.clone(), "NO SUCH NET".into()], ..Default::default() };
        let review = doc.review(&focus).unwrap();
        assert!(review.nets[0].unrouted > 0, "{net}");
        assert!(review.missing == ["NO SUCH NET"]);
    }
}
