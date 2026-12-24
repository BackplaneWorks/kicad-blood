//! What a drill chart or a stackup table says follows from the board, and KiCad writes its cells anew whenever a
//! board is read, changed or saved (`pcb_generated_table.cpp`, `pcb_drill_chart.cpp`).
use super::drills::{Hole, Mark, Profile, ordinal};
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use std::collections::{BTreeMap, BTreeSet};

/// The columns there are: heading, side of the text, and whether a new chart has it.
type Known = (&'static str, &'static str, &'static str, bool);
const COLUMNS: [Known; 12] = [
    ("symbol", "SYM", "center", true),
    ("drill_diameter", "DRILL DIA", "right", true),
    ("slot_size", "SLOT W x L", "right", true),
    ("plating", "PLATED", "center", true),
    ("operation_count", "OPS", "right", true),
    ("site_count", "SITE COUNT", "right", false),
    ("layer_span", "FROM / TO", "center", true),
    ("operation", "OPERATION", "left", false),
    ("protection", "PROTECTION", "left", false),
    ("backdrill_stub", "BACKDRILL STUB", "right", false),
    ("aspect_ratio", "ASPECT RATIO", "right", false),
    ("description", "DESCRIPTION", "left", false),
];
const NONE: &str = "\u{2014}";

struct Column {
    id: String,
    heading: String,
    side: String,
    width: f64,
}
fn known(table: &Sexpr) -> &'static [Known] {
    if table.key() == "stackup_table" { &stackup_table::COLUMNS } else { &COLUMNS }
}
fn columns(chart: &Sexpr) -> Vec<Column> {
    let all = known(chart);
    let usual = |id: &str| all.iter().find(|c| c.0 == id);
    let mut out: Vec<Column> = vec![];
    for c in chart.all("column") {
        let of = |key: &str| c.get(key).map(|v| v.arg(0));
        let Some(def) = of("id").and_then(|id| usual(&id)) else { continue };
        if of("hide").as_deref() == Some("yes") || out.iter().any(|o| o.id == def.0) {
            continue;
        }
        out.push(Column {
            id: def.0.into(),
            heading: of("name").unwrap_or(def.1.into()),
            side: of("justify").unwrap_or(def.2.into()),
            width: c.get("width").and_then(|w| w.num(0)).unwrap_or(0.),
        });
    }
    if out.is_empty() {
        out.extend(all.iter().filter(|c| c.3).map(|c| Column { id: c.0.into(), heading: c.1.into(), side: c.2.into(), width: 0. }));
    }
    out
}

/// What a chart takes from the board besides its holes.
pub(super) struct Around {
    /// The stackup in the file. Copper has its place, the rest none.
    stored: Vec<(Option<usize>, Vec<i64>)>,
    /// The same, or KiCad's own when the file has none.
    stack: Vec<(Option<usize>, Vec<i64>)>,
    names: BTreeMap<usize, String>,
    pub(super) setup: Option<Sexpr>,
    layers: Option<Sexpr>,
    /// The board's thickness in nanometres.
    board: i64,
}
impl Around {
    pub(super) fn read(doc: &Doc) -> Self {
        let [setup, layers, general] = ["setup", "layers", "general"].map(|s| doc.section(s).ok());
        let board = general.and_then(|g| g.get("thickness")?.num(0)).map_or(1_600_000, drills::nm);
        let thick = |all: Vec<stackup_table::Layer>| {
            let one = |l: &stackup_table::Layer| (l.name.as_deref().map(ordinal), l.sheets.iter().map(|s| s.thick).collect());
            all.iter().filter(|l| l.name.as_ref().is_none_or(|n| n.ends_with(".Cu"))).map(one).collect::<Vec<_>>()
        };
        let stored = thick(stackup_table::stored(setup.as_ref()));
        let stack = if stored.is_empty() { thick(stackup_table::default(layers.as_ref(), board)) } else { stored.clone() };
        let names = layers.iter().flat_map(|l| l.items().iter().skip(1)).filter_map(|l| {
            let [name, user] = [l.arg(0), l.arg(2)];
            name.ends_with(".Cu").then(|| (ordinal(&name), if user.is_empty() { name.clone() } else { user }))
        }).collect();
        Self { names, stored, stack, board, setup, layers }
    }
    fn name(&self, layer: usize) -> String {
        self.names.get(&layer).cloned().unwrap_or_else(|| match layer {
            0 => "F.Cu".into(),
            31 => "B.Cu".into(),
            n => format!("In{n}.Cu"),
        })
    }
    /// `BOARD_STACKUP::GetLayerDistance`: only half of an inner layer counts.
    fn distance(&self, ends: [usize; 2]) -> i64 {
        let [from, to] = [ends[0].min(ends[1]), ends[0].max(ends[1])];
        let (mut total, mut started) = (0, false);
        for (layer, thick) in &self.stack {
            let ending = started && *layer == Some(to);
            started |= *layer == Some(from);
            if started {
                let half = layer.is_some_and(|l| (l == from || l == to) && l != 0 && l != 31);
                total += thick.iter().map(|t| if half { t / 2 } else { *t }).sum::<i64>();
            }
            if ending {
                break;
            }
        }
        total
    }
    /// `BOARD_STACKUP::GetDrillDepth`: from the side it is drilled, to the middle of what follows.
    fn depth(&self, span: &(String, String, bool)) -> i64 {
        let [from, to] = [ordinal(&span.0), ordinal(&span.1)];
        let (mut total, mut half) = (0, false);
        let mut add = |(layer, thick): &(Option<usize>, Vec<i64>)| {
            total += thick.iter().map(|t| if half { t / 2 } else { *t }).sum::<i64>();
            let done = half;
            half |= *layer == Some(to);
            done
        };
        if to > from {
            self.stored.iter().any(&mut add);
        } else {
            self.stored.iter().rev().any(&mut add);
        }
        total
    }
}

/// The holes that a chart has as one row.
struct Group<'a> {
    key: String,
    hole: &'a Hole,
    count: usize,
    sites: BTreeSet<[i64; 2]>,
}
fn groups<'a>(chart: &Sexpr, holes: &[&'a Hole], profile: &Profile) -> Vec<Group<'a>> {
    let filter = chart.get("filter");
    let with = |key: &str| filter.and_then(|f| f.get(key)).is_none_or(|v| v.arg(0) == "yes");
    let mut by: BTreeMap<(bool, i64, String), Group> = BTreeMap::new();
    for h in holes {
        let wanted = with(if h.plated { "plated" } else { "npth" })
            && (!h.slot || with("slots"))
            && (h.kind == 0 || with("backdrill"))
            && (h.function != 5 || with("castellated"))
            && (!matches!(h.function, 1 | 2) || with("vias"));
        if wanted {
            let key = profile.key(h);
            let g = by.entry((!h.plated, h.diameter(), key.clone())).or_insert(Group { key, hole: h, count: 0, sites: BTreeSet::new() });
            g.count += 1;
            g.sites.insert(h.at.map(drills::nm));
        }
    }
    by.into_values().collect()
}

fn cell_text(column: &str, g: &Group, mark: Option<&Mark>, profile: &Profile, around: &Around, length: &dyn Fn(i64) -> String) -> String {
    let h = g.hole;
    match column {
        "symbol" => match mark {
            Some(Mark::Letter(l)) => l.clone(),
            Some(Mark::Size) => length(h.diameter()),
            _ => String::new(),
        },
        "drill_diameter" => length(h.diameter()),
        "slot_size" if h.slot => format!("{} x {}", length(h.size[0]), length(h.size[1])),
        "plating" => if h.plated { "Yes" } else { "No" }.into(),
        "operation_count" => g.count.to_string(),
        "site_count" => g.sites.len().to_string(),
        "layer_span" => format!("{} / {}", around.name(h.ends[0]), around.name(h.ends[1])),
        "operation" => if h.kind != 0 { "Backdrill" } else if h.slot { "Slot" } else { "Drill" }.into(),
        "protection" => {
            let p = &h.protection;
            let all = [("filled", p[0]), ("capped", p[1]), ("plugged", p[4] || p[5]), ("covered", p[2] || p[3]), ("tented", p[6] || p[7])];
            let on: Vec<&str> = all.iter().filter(|a| a.1).map(|a| a.0).collect();
            if on.is_empty() { NONE.into() } else { on.join(",") }
        }
        "backdrill_stub" if h.kind != 0 => length(around.depth(&h.span)),
        "aspect_ratio" => match around.distance(h.ends) {
            0 => NONE.into(),
            d => format!("{:.1}:1", d as f64 / h.diameter() as f64),
        },
        "description" => profile.words.get(&g.key).cloned().unwrap_or_default(),
        _ => NONE.into(),
    }
}

/// The room that a cell's text takes around the point where it is centred.
fn extent(cell: &Sexpr) -> R<Option<[f64; 4]>> {
    let (text, [h, w], pen) = letters(cell);
    if text.is_empty() {
        return Ok(None);
    }
    let style = kicad_ffi_TextStyle { width: units(w)?, height: units(h)?, thick: units(pen)?, angle: 0, spacing: 1_000_000, flags: 0, reserved: 0 };
    let (mut runs, mut points) = (vec![kicad_scene_StrokeRun::default(); text.len() * 12 + 16], vec![kicad_scene_Pt::default(); text.len() * 80 + 16]);
    let (mut a, mut b) = (0, 0);
    status("text", unsafe {
        api().kb_text_strokes(text.as_ptr(), text.len(), 0, 0, &style, runs.as_mut_ptr(), runs.len(), points.as_mut_ptr(), points.len(), &mut a, &mut b)
    })?;
    let p = pen / 2.;
    Ok(points[..b as usize].iter().map(|q| xy(q.x, q.y)).map(|[x, y]| [x - p, y - p, x + p, y + p]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]))
}
/// The words of a cell, the height and width of its letters, and the pen.
fn letters(cell: &Sexpr) -> (String, [f64; 2], f64) {
    let font = cell.at(&["effects", "font"]);
    let of = |key: &str, i: usize| font.and_then(|f| f.get(key)?.num(i));
    let (h, w) = (of("size", 0).unwrap_or(1.27), of("size", 1).unwrap_or(1.27));
    let bold = font.is_some_and(|f| f.flag("bold"));
    let pen = of("thickness", 0).unwrap_or(h.min(w) / if bold { 5. } else { 8. });
    (cell.arg(0), [h, w], pen)
}
fn margins(cell: &Sexpr) -> [f64; 4] {
    [0, 1, 2, 3].map(|i| cell.get("margins").and_then(|m| m.num(i)).unwrap_or(1.0025))
}
/// Put the words of a cell on `side`, and keep whether they are mirrored or at the top.
fn aligned(cell: &mut Sexpr, side: &str) {
    let Some(effects) = cell.get_mut("effects") else { return };
    let was: Vec<Sexpr> = effects.get("justify").map(|j| j.items()[1..].to_vec()).unwrap_or_default();
    let mut now: Vec<Sexpr> = if side == "center" { vec![] } else { vec![atom(side)] };
    now.extend(was.into_iter().filter(|w| !matches!(w.text().as_str(), "left" | "right")));
    if now.is_empty() {
        effects.items_mut().retain(|n| n.key() != "justify");
    } else {
        effects.set(list("justify", now));
    }
}
fn plain(layer: &str, stackup: bool, heading: bool) -> Sexpr {
    let font = match (stackup, heading) {
        (false, _) => vec![list("size", [1.27; 2].map(num))],
        (true, true) => vec![list("size", [1.5; 2].map(num)), list("thickness", [num(0.3)])],
        (true, false) => vec![list("size", [1.5; 2].map(num)), list("thickness", [num(0.2)])],
    };
    let mut effects = vec![list("font", font)];
    if layer.starts_with("B.") {
        effects.push(list("justify", [atom("mirror")]));
    }
    list("table_cell", [
        quote(""), list("start", [0.; 2].map(num)), list("end", [1.; 2].map(num)), list("margins", [1.0025; 4].map(num)), list("span", [1.; 2].map(num)),
        list("layer", [quote(layer)]), board_edits::fresh(), list("effects", effects), list("knockout", [atom("no")]),
    ])
}
fn set_after(n: &mut Sexpr, node: Sexpr, after: &[&str]) {
    let at = n.items().iter().rposition(|i| i.key() == node.key());
    if let Some(at) = at {
        n.items_mut()[at] = node;
        return;
    }
    let at = n.items().iter().rposition(|i| after.contains(&i.key())).map_or(1, |i| i + 1);
    n.items_mut().insert(at, node);
}

/// A length in the units and with the digits that the table has.
fn lengths(table: &Sexpr) -> impl Fn(i64) -> String + use<> {
    let digits = table.get("precision").and_then(|p| p.num(0)).unwrap_or(3.).clamp(0., 6.) as usize;
    let unit = table.get("units").map(|u| u.arg(0)).unwrap_or_default();
    move |v| {
        let mm = v as f64 / 1e6;
        match unit.as_str() {
            "inch" => format!("{:.digits$}\u{2033}", mm / 25.4),
            "mils" => format!("{:.digits$} mil", mm / 25.4 * 1000.),
            _ => format!("{mm:.digits$} mm"),
        }
    }
}
/// The chart as KiCad writes it for these holes. What a hole is marked with goes to `profile`.
pub(super) fn rebuilt(chart: &Sexpr, holes: &[&Hole], profile: &mut Profile, around: &Around) -> R<Sexpr> {
    let columns = columns(chart);
    let length = lengths(chart);
    if chart.key() == "stackup_table" {
        let ids: Vec<&str> = columns.iter().map(|c| c.id.as_str()).collect();
        let rows = stackup_table::rows(around.setup.as_ref(), around.layers.as_ref(), around.board, &ids, &length);
        let (keys, texts) = rows.into_iter().unzip();
        return written(chart, &columns, keys, texts, None, vec![]);
    }
    let rows = groups(chart, holes, profile);
    let marks = profile.assign(rows.iter().map(|g| g.hole));
    profile.known.extend(marks.clone());
    let texts = rows.iter().map(|g| columns.iter().map(|c| cell_text(&c.id, g, marks.get(&g.key), profile, around, &length)).collect()).collect();
    let totals = chart.get("totals").is_none_or(|t| t.arg(0) == "yes").then(|| {
        let sites: BTreeSet<_> = rows.iter().flat_map(|g| g.sites.iter().copied()).collect();
        format!("{} OPS / {} SITES", rows.iter().map(|g| g.count).sum::<usize>(), sites.len())
    });
    let shapes = rows.iter().enumerate().filter_map(|(i, g)| match marks.get(&g.key) {
        Some(Mark::Shape(s)) => Some(list("shape", [num((i + 1) as f64), num(*s as f64)])),
        _ => None,
    }).collect();
    written(chart, &columns, rows.into_iter().map(|g| g.key).collect(), texts, totals, shapes)
}
/// `PCB_GENERATED_TABLE::RebuildCells`: the table with these rows under its headings, and the
/// totals below them.
fn written(chart: &Sexpr, columns: &[Column], keys: Vec<String>, rows: Vec<Vec<String>>, totals: Option<String>, shapes: Vec<Sexpr>) -> R<Sexpr> {
    let mut texts: Vec<Vec<String>> = vec![columns.iter().map(|c| c.heading.clone()).collect()];
    texts.extend(rows);
    let has_totals = totals.is_some();
    if let Some(totals) = totals {
        let mut row = vec![String::new(); columns.len()];
        row[0] = totals;
        texts.push(row);
    }

    // Each row takes the look of the one that reported the same before.
    let was: Vec<&Sexpr> = chart.get("cells").map(|c| c.all("table_cell").collect()).unwrap_or_default();
    let across = chart.get("column_count").and_then(|c| c.num(0)).map_or(1, |c| (c as usize).max(1));
    let had = was.len() / across;
    let mut keyed: BTreeMap<String, usize> = chart.get("row_keys").into_iter().flat_map(|k| k.all("key")).filter_map(|k| Some((k.arg(1), k.num(0)? as usize))).filter(|k| k.1 < had).collect();
    let by_place = keyed.is_empty();
    if by_place {
        let last = had.saturating_sub(usize::from(has_totals));
        keyed.extend((1..last).filter_map(|r| Some((keys.get(r - 1)?.clone(), r))));
    }
    let old_last = if by_place { had.saturating_sub(1 + usize::from(has_totals)) } else { keyed.values().copied().max().unwrap_or(0) };
    let from: Vec<Option<usize>> = (0..texts.len()).map(|r| match r {
        0 => Some(0),
        r if r <= keys.len() => keyed.get(&keys[r - 1]).copied(),
        _ => Some(old_last + 1),
    }.filter(|r| *r < had)).collect();
    let layer = chart.get("layer").map(|l| l.arg(0)).unwrap_or("Dwgs.User".into());
    let data = |r: usize| r >= 1 && r <= keys.len();
    let carried = |r: usize, c: usize| from[r].filter(|_| c < across).map(|o| was[o * across + c]);
    let mut cells = vec![];
    for (r, row) in texts.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            let mut cell = carried(r, c).cloned().unwrap_or_else(|| {
                let near = (1..texts.len()).flat_map(|d| [r.checked_sub(d), Some(r + d)]).flatten().filter(|n| r > 0 && data(*n)).find_map(|n| carried(n, c));
                let mut cell = near.cloned().unwrap_or_else(|| plain(&layer, chart.key() == "stackup_table", r == 0));
                cell.set(board_edits::fresh());
                cell
            });
            if cell.arg(0) != *text {
                cell.items_mut()[1] = quote(text);
                cell.items_mut().retain(|n| n.key() != "render_cache");
            }
            aligned(&mut cell, &columns[c].side);
            cells.push(cell);
        }
    }

    let had_shapes: Vec<Sexpr> = chart.get("row_shapes").map(|s| s.all("shape").cloned().collect()).unwrap_or_default();
    let had_keys = chart.get("row_keys").map_or(0, |k| k.all("key").count());
    let in_place = keyed.len() == keys.len() && had_keys == keys.len() && from.iter().enumerate().all(|(r, f)| *f == Some(r));
    let same = in_place && across == columns.len() && had == texts.len() && shapes == had_shapes && was.iter().zip(texts.iter().flatten()).all(|(c, t)| c.arg(0) == *t);

    // The sizes: text decides, but a height that still holds its text stays.
    let across_now = columns.len();
    let room: Vec<Option<[f64; 4]>> = cells.iter().map(extent).collect::<R<_>>()?;
    let mut widths = vec![0.; across_now];
    let (mut need, mut least) = (vec![0.; texts.len()], vec![0.; texts.len()]);
    for (i, cell) in cells.iter().enumerate() {
        let (r, c) = (i / across_now, i % across_now);
        let [left, top, right, bottom] = margins(cell);
        let [x0, y0, x1, y1] = room[i].unwrap_or_default();
        widths[c] = f64::max(widths[c], x1 - x0 + 1.5 * (left + right)).max(columns[c].width);
        need[r] = f64::max(need[r], y1 - y0 + top + bottom);
        least[r] = f64::max(least[r], 2. * f64::max(-y0, y1));
        if data(r) {
            let (_, [h, _], pen) = letters(cell);
            need[r] = f64::max(need[r], INTERLINE * h + pen + top + bottom);
        }
    }
    let height = |o: usize| chart.get("row_heights").and_then(|h| h.num(o)).unwrap_or(0.);
    let held: Vec<f64> = from.iter().map(|f| f.map_or(0., height)).collect();
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    (0..texts.len()).filter(|r| data(*r) && held[*r] > 0.).for_each(|r| *counts.entry(drills::nm(held[r])).or_default() += 1);
    let tallest = (0..texts.len()).filter(|r| data(*r)).map(|r| need[r]).fold(0., f64::max);
    let common = counts.iter().max_by_key(|(h, n)| (**n, **h)).map_or(tallest, |c| *c.0 as f64 / 1e6);
    let heights: Vec<f64> = (0..texts.len()).map(|r| {
        let h = if data(r) && held[r] == 0. { common } else { held[r] };
        if h > 0. && h >= least[r] { h } else { need[r] }
    }).collect();
    // Letters of the computer's fonts are not measured here, so such a table gets no smaller.
    let had_width = |c: usize| chart.get("column_widths").and_then(|w| w.num(c)).unwrap_or(0.);
    let other_font = cells.iter().any(|c| c.at(&["effects", "font", "face"]).is_some());
    if other_font && across == across_now {
        widths.iter_mut().enumerate().for_each(|(c, w)| *w = w.max(had_width(c)));
    }
    // A table that says the same and fits keeps its layout to the last digit.
    let near = |a: f64, b: f64| (a - b).abs() < 0.05;
    if same && widths.iter().enumerate().all(|(c, w)| near(*w, had_width(c))) && heights.iter().zip(&held).all(|(a, b)| near(*a, *b)) {
        return Ok(chart.clone());
    }

    let mut out = chart.clone();
    let head = ["uuid", "locked", "layer", "units", "precision", "column"];
    if keys.is_empty() {
        out.items_mut().retain(|n| n.key() != "row_keys");
    } else {
        let keys = keys.iter().enumerate().map(|(i, k)| list("key", [num((i + 1) as f64), quote(k)]));
        set_after(&mut out, list("row_keys", keys), &head);
    }
    match columns.iter().position(|c| c.id == "symbol").filter(|_| !shapes.is_empty()) {
        Some(at) => {
            let all = std::iter::once(list("column", [num(at as f64)])).chain(shapes);
            set_after(&mut out, list("row_shapes", all), &["uuid", "locked", "layer", "units", "precision", "column", "row_keys", "filter", "totals"]);
        }
        None => out.items_mut().retain(|n| n.key() != "row_shapes"),
    }
    out.set(list("column_count", [num(across_now as f64)]));
    out.set(list("column_widths", widths.into_iter().map(num)));
    out.set(list("row_heights", heights.into_iter().map(num)));
    out.set(list("cells", cells));
    plates::layout(&mut out)?;
    Ok(out)
}
/// The room from one line of KiCad's letters to the next, by their height.
const INTERLINE: f64 = 1.68 * 0.9583;

/// The other side of the board, as `PCB_GENERATED_TABLE::Flip` has it: the columns change their
/// order for good, or the next rebuild would put them back.
pub(super) fn flip(table: &mut Sexpr) {
    let across = table.get("column_count").and_then(|c| c.num(0)).map_or(1, |c| (c as usize).max(1));
    let kind = std::mem::replace(&mut table.items_mut()[0], atom("table"));
    plates::flip(table);
    table.items_mut()[0] = kind;
    let mut turned: Vec<Sexpr> = table.all("column").cloned().collect();
    for c in table.items_mut().iter_mut().filter(|c| c.key() == "column") {
        *c = turned.pop().unwrap();
    }
    if let Some(at) = table.get_mut("row_shapes").and_then(|s| s.get_mut("column")) {
        let was = at.num(0).unwrap_or(0.);
        at.items_mut()[1] = num(across as f64 - 1. - was);
    }
    // The totals stay where a rebuild puts them.
    let data = table.get("row_keys").map_or(0, |k| k.all("key").count());
    if let Some(cells) = table.get_mut("cells") {
        for row in cells.items_mut()[1..].chunks_exact_mut(across).skip(1 + data) {
            let mut texts: Vec<Sexpr> = row.iter().map(|c| c.items()[1].clone()).collect();
            for c in row.iter_mut() {
                c.items_mut()[1] = texts.pop().unwrap();
            }
        }
    }
}

/// A new table of the kind `key` with nothing in it yet, as KiCad starts one.
pub(super) fn blank(key: &str, layer: &str) -> Sexpr {
    let line = || list("stroke", [list("width", [num(0.1)]), list("type", [atom("default")])]);
    let on = |key: &str| list(key, [atom("yes")]);
    let columns = known(&list(key, [])).iter().filter(|c| c.3).map(|c| list("column", [list("id", [atom(c.0)])]));
    let mut all = vec![board_edits::fresh(), list("layer", [quote(layer)])];
    all.extend(columns);
    all.extend([
        list("column_count", [num(1.)]),
        list("border", [on("external"), on("header"), line()]),
        list("separators", [on("rows"), on("cols"), line()]),
        list("column_widths", []),
        list("row_heights", []),
        list("cells", []),
    ]);
    list(key, all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    #[ignore = "KICAD_TEST_BOARDS (separated by :), KICAD_TEST_OUT and the Blood engine"]
    fn new_tables_are_what_kicad_would_write() {
        let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
        for (i, path) in std::env::var("KICAD_TEST_BOARDS").unwrap().split(':').enumerate() {
            let mut doc = Document::open(Path::new(path)).unwrap();
            let before = doc.text().unwrap();
            for (kind, y) in [("drill_chart", 20.), ("stackup_table", 120.)] {
                let (text, _) = doc.new_drawing(kind, "F.Cu").unwrap();
                doc.apply(&Edit::Paste { text, from: [0.; 2], to: [20., y], numbers: None }).unwrap();
            }
            let file = out.join(format!("{i}.kicad_pcb"));
            doc.save_as(&file).unwrap();
            // What was written is what a chart says when it is read again.
            let mut again = Document::open(&file).unwrap();
            let written = again.text().unwrap();
            again.save().unwrap();
            assert_eq!(again.text().unwrap(), written, "{path}");
            // Both on the other side, as they are read there.
            let text = again.text().unwrap();
            let ids: Vec<u64> = sexpr::parse(&text).unwrap().items().iter().filter(|n| matches!(n.key(), "drill_chart" | "stackup_table"))
                .map(|n| again.find(&n.get("uuid").unwrap().arg(0)).unwrap()).collect();
            again.apply(&Edit::Flip { ids, center: [100., 100.], mirror: Default::default() }).unwrap();
            again.save_as(&out.join(format!("f{i}.kicad_pcb"))).unwrap();
            while doc.text().unwrap() != before {
                doc.undo().unwrap();
            }
            eprintln!("{i} {path}");
        }
    }
}
