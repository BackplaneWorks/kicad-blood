//! The routing plan over a board, looking as it does in KiCad: a band for each corridor of the
//! active layer, a tinted area for each plane, and what is agreed about them in the labels.
use super::{Rect, Shape, XY, paint::Batch, text_width, view::{Transform, Viewport}};
use crate::plan::{Corridor, Plane, Problem, Status, View, pick, problems_of};

const PLATE: u32 = 0x131717e6;
const INK: u32 = 0xffffffff;
const DIM: u32 = 0x9ea8a8ff;
const VERIFIED: u32 = 0x5cd173ff;
const PROBLEM: u32 = 0xff6a60ff;
const NOTE: u32 = 0xfad65cf2;
const REJECTED: u32 = 0x737878;
const DRAFT: u32 = 0x3b9ddd;

fn tint(rgb: u32, alpha: f64) -> u32 {
    rgb << 8 | (alpha * 255.).round() as u32
}
/// Halfway along a line.
fn middle(path: &[XY]) -> XY {
    let long = |s: &[XY]| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]);
    let mut left = path.windows(2).map(long).sum::<f64>() * 0.5;
    for s in path.windows(2) {
        let l = long(s);
        if left <= l && l > 0. {
            return [s[0][0] + (s[1][0] - s[0][0]) * left / l, s[0][1] + (s[1][1] - s[0][1]) * left / l];
        }
        left -= l;
    }
    path.first().copied().unwrap_or_default()
}
/// The first `part` of a line.
fn beginning(path: &[XY], part: f64) -> Vec<XY> {
    let long = |a: XY, b: XY| (b[0] - a[0]).hypot(b[1] - a[1]);
    let mut left = path.windows(2).map(|s| long(s[0], s[1])).sum::<f64>() * part.clamp(0., 1.);
    let mut out = vec![path[0]];
    for s in path.windows(2) {
        let l = long(s[0], s[1]);
        if left < l {
            out.push([s[0][0] + (s[1][0] - s[0][0]) * left / l, s[0][1] + (s[1][1] - s[0][1]) * left / l]);
            break;
        }
        left -= l;
        out.push(s[1]);
    }
    out
}

/// The outline of a line `width` wide with round ends: one contour, so a translucent fill is even.
fn band(path: &[XY], width: f64) -> Vec<XY> {
    let mut line: Vec<XY> = vec![];
    for &p in path {
        if line.last().is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) > 1e-6) {
            line.push(p);
        }
    }
    let (h, n) = (width * 0.5, line.len());
    if n < 2 {
        return vec![];
    }
    let angle = |a: XY, b: XY| (b[1] - a[1]).atan2(b[0] - a[0]);
    let off = |[x, y]: XY, a: f64| [x + h * a.cos(), y + h * a.sin()];
    let mut out = vec![];
    let quarter = std::f64::consts::FRAC_PI_2;
    // From one side round the corner to the other, in steps no eye can see.
    let round = |out: &mut Vec<XY>, p: XY, from: f64, by: f64| {
        let steps = (by.abs() * h.max(1.).sqrt() * 2.).ceil().max(1.) as usize;
        out.extend((0..=steps).map(|i| off(p, from + by * i as f64 / steps as f64)));
    };
    for back in [false, true] {
        if back {
            line.reverse();
        }
        for i in 0..n - 1 {
            let a = angle(line[i], line[i + 1]);
            if i == 0 {
                out.push(off(line[0], a - quarter));
            }
            if i + 2 == n {
                round(&mut out, line[n - 1], a - quarter, 2. * quarter);
                continue;
            }
            let next = angle(line[i + 1], line[i + 2]);
            let turn = (next - a + 3. * std::f64::consts::PI).rem_euclid(2. * std::f64::consts::PI) - std::f64::consts::PI;
            if turn >= 0. {
                round(&mut out, line[i + 1], a - quarter, turn);
                continue;
            }
            // Inside the bend the two sides meet, unless a leg is too short for that.
            let reach = h * (turn * 0.5).tan().abs();
            let leg = |a: XY, b: XY| (b[0] - a[0]).hypot(b[1] - a[1]);
            if reach < leg(line[i], line[i + 1]).min(leg(line[i + 1], line[i + 2])) {
                let [x, y] = off(line[i + 1], a - quarter);
                out.push([x - reach * a.cos(), y - reach * a.sin()]);
            } else {
                out.extend([off(line[i + 1], a - quarter), off(line[i + 1], next - quarter)]);
            }
        }
    }
    out
}

/// The part of a line inside the frame, as shares of its length.
fn clip(a: XY, b: XY, frame: Rect) -> Option<(f64, f64)> {
    let (mut low, mut high) = (0f64, 1f64);
    for i in 0..2 {
        let d = b[i] - a[i];
        let (near, far) = (frame[i] - a[i], frame[i + 2] - a[i]);
        if d.abs() < 1e-9 {
            if near > 0. || far < 0. {
                return None;
            }
            continue;
        }
        let (u, v) = (near / d, far / d);
        (low, high) = (low.max(u.min(v)), high.min(u.max(v)));
    }
    (low < high).then_some((low, high))
}
fn outline(batch: &mut Batch, color: u32, path: &[XY], closed: bool, width: f64, dash: Option<f64>, frame: Rect) {
    let last = if closed { path.last().copied().zip(path.first().copied()) } else { None };
    let mut walked = 0.;
    for (a, b) in path.windows(2).map(|s| (s[0], s[1])).chain(last) {
        let long = (b[0] - a[0]).hypot(b[1] - a[1]);
        let at = |d: f64| [a[0] + (b[0] - a[0]) * d / long, a[1] + (b[1] - a[1]) * d / long];
        if let Some((low, high)) = clip(a, b, frame).filter(|_| long > 0.) {
            let (low, high) = (low * long, high * long);
            match dash {
                None => batch.line(color, at(low), at(high), width),
                Some(dash) => {
                    // The pattern runs on round the corners.
                    let mut d = low - (walked + low).rem_euclid(2. * dash);
                    while d < high {
                        let (from, to) = (d.max(low), (d + dash).min(high));
                        if from < to {
                            batch.line(color, at(from), at(to), width);
                        }
                        d += 2. * dash;
                    }
                }
            }
        }
        walked += long;
    }
}

#[derive(Clone, Copy)]
enum Mark {
    Check(u32),
    Pencil,
    Lock,
    Warn,
}
fn mark(batch: &mut Batch, kind: Mark, [x, y]: XY) {
    match kind {
        Mark::Check(color) => {
            batch.line(color, [x - 4., y + 0.5], [x - 1., y + 3.5], 1.8);
            batch.line(color, [x - 1.4, y + 3.5], [x + 4.5, y - 3.5], 1.8);
        }
        Mark::Pencil => {
            batch.line(INK, [x - 3., y + 3.], [x + 3.4, y - 3.4], 2.6);
            batch.line(INK, [x - 4.6, y + 4.6], [x - 3., y + 3.], 1.2);
        }
        Mark::Lock => {
            batch.rect(INK, [x - 4., y - 0.5, x + 4., y + 5.]);
            outline(batch, INK, &[[x - 2.4, y - 0.5], [x - 2.4, y - 3.6], [x + 2.4, y - 3.6], [x + 2.4, y - 0.5]], false, 1.4, None, [f64::MIN, f64::MIN, f64::MAX, f64::MAX]);
        }
        Mark::Warn => {
            batch.disk(PROBLEM, [x, y], 5.5);
            batch.line(0x131717ff, [x, y - 3.2], [x, y + 0.8], 1.6);
            batch.disk(0x131717ff, [x, y + 2.8], 1.);
        }
    }
}
fn marks(status: Status, edited: bool, locked: bool) -> Vec<Mark> {
    let mut out = match status {
        Status::Verified => vec![Mark::Check(VERIFIED); 2],
        Status::Approved | Status::Routing | Status::Routed => vec![Mark::Check(INK)],
        _ => vec![],
    };
    out.extend(edited.then_some(Mark::Pencil));
    out.extend(locked.then_some(Mark::Lock));
    out
}
/// Words, marks and how many problems, on a dark plate around `at`.
fn label(batch: &mut Batch, at: XY, words: &str, marks: &[Mark], problems: usize, rim: u32) {
    const H: f64 = 11.;
    let count = if problems > 0 { problems.to_string() } else { String::new() };
    let wide = text_width(words) * H;
    let gap = if words.is_empty() { 0. } else { 5. };
    let after = marks.len() as f64 * 13. + if problems > 0 { 16. + text_width(&count) * H } else { 0. };
    if words.is_empty() && after == 0. {
        return;
    }
    let w = wide + if after > 0. { gap + after } else { 0. } + 14.;
    let [x, y] = [at[0] - w * 0.5, at[1]];
    batch.rect(rim, [x - 1.2, y - 10.2, x + w + 1.2, y + 10.2]);
    batch.rect(PLATE | 0xff, [x, y - 9., x + w, y + 9.]);
    batch.text(INK, [x + 7. + wide * 0.5, y], words, H, 0.);
    let mut x = x + 7. + wide + gap;
    for m in marks {
        mark(batch, *m, [x + 6., y]);
        x += 13.;
    }
    if problems > 0 {
        mark(batch, Mark::Warn, [x + 7., y]);
        batch.text(PROBLEM, [x + 16. + text_width(&count) * H * 0.5, y], &count, H, 0.);
    }
}
fn ordinal(n: i64) -> String {
    let end = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

/// Every hole is joined to the outline by a cut without width, which an even-odd fill leaves whole.
fn whole(outline: &[Vec<XY>]) -> Vec<XY> {
    let mut out = outline.first().cloned().unwrap_or_default();
    let Some(&start) = out.first() else { return out };
    for hole in outline.iter().skip(1).filter(|h| h.len() > 2) {
        out.push(start);
        out.extend(hole);
        out.extend([hole[0], start]);
    }
    out
}
/// A place inside an area for its name: the middle, or the roomiest of a few rows across it.
fn inner(rings: &[Vec<XY>]) -> XY {
    let [l, t, r, b] = rings[0].iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, p| [a[0].min(p[0]), a[1].min(p[1]), a[2].max(p[0]), a[3].max(p[1])]);
    let mut best = (0., [(l + r) * 0.5, (t + b) * 0.5]);
    for share in [0.5, 0.35, 0.65, 0.2, 0.8] {
        let y = t + (b - t) * share;
        let mut hits: Vec<f64> = vec![];
        for ring in rings {
            for i in 0..ring.len() {
                let ([a, u], [c, v]) = (ring[i], ring[(i + 1) % ring.len()]);
                if (u > y) != (v > y) {
                    hits.push(a + (c - a) * (y - u) / (v - u));
                }
            }
        }
        hits.sort_by(f64::total_cmp);
        for s in hits.chunks_exact(2) {
            // The middle row wins unless another is clearly wider.
            if s[1] - s[0] > best.0 * 1.2 {
                best = (s[1] - s[0], [(s[0] + s[1]) * 0.5, y]);
            }
        }
    }
    best.1
}

/// The lines of a note and how much room it takes on the screen, right and down of its place.
fn note(text: &str) -> (Vec<String>, XY) {
    let lines = super::review::wrap(text, 26);
    let wide = lines.iter().map(|l| text_width(l) * 10.5).fold(0., f64::max);
    let room = [wide + 12., lines.len() as f64 * 15. + 6.];
    (lines, room)
}
/// The note at a place on the board.
pub fn note_at(view: &View, [x, y]: XY, px_per_mm: f64) -> Option<&str> {
    let mut notes = view.plan.notes.iter().filter(|n| n.layer == "*" || n.layer == view.layer);
    let on = |n: &&crate::plan::Note| {
        let ([dx, dy], [w, h]) = ([(x - n.at[0]) * px_per_mm, (y - n.at[1]) * px_per_mm], note(&n.text).1);
        (0. ..=w).contains(&dx) && (0. ..=h).contains(&dy)
    };
    // The last one drawn is on top.
    notes.rfind(on).map(|n| n.id.as_str())
}

pub(super) fn draw(batch: &mut Batch, view: &View, t: Transform, frame: Rect) {
    if view.alone {
        batch.rect(view.backdrop << 8 | 0xd2, frame);
    }
    let on = |layer: &str| layer == view.layer;
    let mut planes: Vec<&Plane> = view.plan.planes.iter().filter(|p| on(&p.layer)).collect();
    planes.sort_by_key(|p| p.priority);
    for p in &planes {
        plane(batch, view, p, t, frame);
    }
    for s in view.plan.splits.iter().filter(|s| on(&s.layer)) {
        let path: Vec<XY> = s.path.iter().map(|&p| t.project(p)).collect();
        outline(batch, 0x131717ff, &path, false, 3.5, Some(6.), frame);
        let chosen = view.selected.contains(&s.id);
        outline(batch, INK, &path, false, if chosen { 2.5 } else { 1.5 }, (!chosen).then_some(6.), frame);
    }
    let mut corridors: Vec<&Corridor> = view.plan.corridors.iter().filter(|c| on(&c.layer) && c.path.len() > 1).collect();
    corridors.sort_by_key(|c| c.order);
    for c in &corridors {
        fan(batch, view, c, t, frame);
    }
    for c in &corridors {
        corridor(batch, view, c, t, frame);
    }
    for p in view.problems.iter().filter(|p| on(&p.layer)) {
        if let Some([x, y]) = p.at.map(|at| t.project(at)) {
            batch.disk(INK, [x, y], 7.5);
            mark(batch, Mark::Warn, [x, y]);
        }
    }
    // The words last, so that nothing covers them.
    for c in &corridors {
        named(batch, view, c, t);
    }
    for n in view.plan.notes.iter().filter(|n| n.layer == "*" || on(&n.layer)) {
        let [x, y] = t.project(n.at);
        let (lines, [w, h]) = note(&n.text);
        let area = [x, y, x + w, y + h];
        let (rim, r) = if view.selected.contains(&n.id) { (INK, 2.5) } else { (0x6b5a1cff, 1.) };
        batch.rect(rim, [area[0] - r, area[1] - r, area[2] + r, area[3] + r]);
        batch.rect(NOTE | 0xff, area);
        for (i, line) in lines.iter().enumerate() {
            batch.text(0x1a1a1aff, [x + 6. + text_width(line) * 10.5 * 0.5, y + 10.5 + i as f64 * 15.], line, 10.5, 0.);
        }
    }
    if let Some(d) = &view.draft {
        let path: Vec<XY> = d.path.iter().map(|&p| t.project(p)).collect();
        if d.plane && path.len() > 2 {
            batch.area(tint(DRAFT, 0.3), &path);
        } else if !d.plane {
            batch.area(tint(DRAFT, 0.4), &band(&path, (1.5 * t.scale).max(12.)));
        }
        outline(batch, INK, &path, d.plane, 1.6, None, frame);
        handles(batch, DRAFT, &path, None);
    }
    overview(batch, view, frame);
    head(batch, view, frame);
}

fn plane(batch: &mut Batch, view: &View, p: &Plane, t: Transform, frame: Rect) {
    let rings: Vec<Vec<XY>> = p.outline.iter().map(|r| r.iter().map(|&q| t.project(q)).collect()).collect();
    if rings.first().is_none_or(|r| r.len() < 3) {
        return;
    }
    let chosen = view.selected.contains(&p.id);
    let ids = [p.id.as_str()];
    let problems = problems_of(&view.problems, &ids).count();
    let rgb = if p.status == Status::Rejected { REJECTED } else { p.color.unwrap_or_else(|| pick(&p.net)) };
    let fill = if view.alone { 0.8 } else { 0.42 };
    let fill = fill * match p.status {
        Status::Proposed => 0.7,
        s if s.done() => 0.35,
        _ => 1.,
    };
    batch.area(tint(rgb, fill), &whole(&rings));
    let (edge, width) = match () {
        _ if chosen => (INK, 2.5),
        _ if problems > 0 => (PROBLEM, 2.),
        _ if p.status == Status::Verified => (VERIFIED, 1.5),
        _ => (tint(rgb, 0.95), 1.2),
    };
    let dash = (p.status == Status::Proposed && !p.edited && !chosen).then_some(6.);
    for ring in &rings {
        outline(batch, edge, ring, true, width, dash, frame);
    }
    if chosen {
        handles(batch, rgb, &rings[0], picked_corner(view, &p.id));
    }
    let [x, y] = inner(&rings);
    let size = rings[0].iter().fold([f64::MAX, f64::MIN], |a, q| [a[0].min(q[1]), a[1].max(q[1])]);
    if size[1] - size[0] > 30. {
        label(batch, [x, y], &crate::engine::net_shown(&p.net), &marks(p.status, p.edited, p.locked), problems, tint(rgb, 1.));
    }
}
fn picked_corner(view: &View, id: &str) -> Option<usize> {
    view.corner.as_ref().filter(|c| c.0 == id).map(|c| c.1)
}
fn handles(batch: &mut Batch, rgb: u32, path: &[XY], picked: Option<usize>) {
    for (i, &[x, y]) in path.iter().enumerate() {
        if picked == Some(i) {
            batch.rect(0x131717ff, [x - 8., y - 8., x + 8., y + 8.]);
            batch.rect(INK, [x - 7., y - 7., x + 7., y + 7.]);
        }
        batch.rect(INK, [x - 4., y - 4., x + 4., y + 4.]);
        batch.rect(tint(rgb, 1.), [x - 3., y - 3., x + 3., y + 3.]);
    }
}
fn own<'a>(view: &'a View, c: &'a Corridor) -> Vec<&'a Problem> {
    let ids = [c.id.as_str(), c.group.as_str()];
    let all: Vec<&Problem> = problems_of(&view.problems, &ids).collect();
    all
}
fn corridor(batch: &mut Batch, view: &View, c: &Corridor, t: Transform, frame: Rect) {
    let path: Vec<XY> = c.path.iter().map(|&p| t.project(p)).collect();
    // A thin one still reads as a band, and can be clicked.
    let width = (c.width * t.scale).max(12.);
    let around = path.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, p| [a[0].min(p[0]), a[1].min(p[1]), a[2].max(p[0]), a[3].max(p[1])]);
    if around[0] - width > frame[2] || around[2] + width < frame[0] || around[1] - width > frame[3] || around[3] + width < frame[1] {
        return;
    }
    let chosen = view.selected.contains(&c.id);
    let problems = own(view, c).len();
    let rgb = if c.status == Status::Rejected { REJECTED } else { view.plan.corridor_color(c) };
    let shape = band(&path, width);
    let fill = match c.status {
        Status::Routed | Status::Verified => 0.,
        Status::Approved | Status::Routing => 0.62,
        _ => 0.36,
    };
    if fill > 0. {
        batch.area(tint(rgb, fill), &shape);
    }
    // It fills from where it begins, as the connections are made.
    if c.status == Status::Routing && c.total > 0 && c.routed > 0 {
        batch.area(tint(rgb, 0.92), &band(&beginning(&path, c.routed as f64 / c.total as f64), width));
    }
    let (edge, line) = match () {
        _ if chosen => (INK, 2.5),
        _ if problems > 0 => (PROBLEM, 2.),
        _ if c.status == Status::Verified => (VERIFIED, 2.),
        _ if c.locked => (tint(rgb, 0.95), 2.),
        _ => (tint(rgb, 0.95), 1.3),
    };
    let dash = (c.status == Status::Proposed && !c.edited && !chosen && problems == 0).then_some(6.);
    outline(batch, edge, &shape, true, line, dash, frame);
    if !c.status.done() {
        outline(batch, tint(rgb, 0.95), &path, false, 1.2, None, frame);
    }
    let ends = [path[0], path[path.len() - 1]];
    let nearest = |p: XY| {
        let far = |e: &XY| (e[0] - p[0]).hypot(e[1] - p[1]);
        if far(&ends[0]) <= far(&ends[1]) { ends[0] } else { ends[1] }
    };
    for (list, via) in [(&c.vias, true), (&c.escapes, false)] {
        for p in list.iter().map(|&p| t.project(p)) {
            outline(batch, tint(rgb, 0.7), &[p, nearest(p)], false, 1., None, frame);
            let around = |r: f64| [[p[0], p[1] - r], [p[0] + r, p[1]], [p[0], p[1] + r], [p[0] - r, p[1]]];
            if via {
                batch.area(0xf2f5f5ff, &around(5.2));
                batch.area(PLATE | 0xff, &around(3.6));
            } else {
                batch.disk(tint(rgb, 1.), p, 3.5);
                batch.disk(PLATE | 0xff, p, 1.8);
            }
        }
    }
    if chosen {
        handles(batch, rgb, &path, picked_corner(view, &c.id));
    }
}
/// Thin lines from both ends of a corridor to the pads its nets have on the parts there.
fn fan(batch: &mut Batch, view: &View, c: &Corridor, t: Transform, frame: Rect) {
    let Some(group) = view.plan.group(&c.group) else { return };
    let color = tint(if c.status == Status::Rejected { REJECTED } else { view.plan.corridor_color(c) }, 0.55);
    for (parts, end) in [(&c.from, c.path[0]), (&c.to, c.path[c.path.len() - 1])] {
        for pads in parts.iter().flat_map(|part| group.nets.iter().filter_map(|net| view.board.pads.get(&(part.clone(), net.clone())))) {
            for &pad in pads {
                outline(batch, color, &[t.project(end), t.project(pad)], false, 0.8, None, frame);
            }
        }
    }
}

const COLUMN: f64 = 96.;
/// The room for a layer's name over its picture.
const NAME: f64 = 20.;
/// All layers of the plan, small, in a column at the right: each one's name and place.
fn panels(view: &View, frame: Rect) -> Vec<(&str, Rect)> {
    let Some([l, u, r, d]) = view.board.bounds.filter(|b| view.alone && b[2] > b[0] && b[3] > b[1]) else { return vec![] };
    let ([x, y, right, bottom], n) = (frame, view.plan.layers.len());
    // In a narrow window the plan itself needs the room.
    if n == 0 || right - x < 480. {
        return vec![];
    }
    let (aspect, room) = ((d - u) / (r - l), bottom - y - 24.);
    let (gap, name) = (10., NAME);
    let wide = |cols: usize| (COLUMN - (cols - 1) as f64 * gap) / cols as f64;
    let rows = |cols: usize| n.div_ceil(cols) as f64;
    let fits = |cols: &usize| rows(*cols) * (wide(*cols) * aspect + name + gap) <= room;
    let cols = (1..=4).find(fits).unwrap_or(4);
    let w = wide(cols).min((room / rows(cols) - name - gap) / aspect);
    if w < 8. {
        return vec![];
    }
    let mut layers: Vec<&str> = view.plan.layers.iter().map(|l| l.name.as_str()).collect();
    layers.sort_by_key(|l| view.board.stack.iter().position(|s| s == l).unwrap_or(usize::MAX));
    let from = [right - COLUMN - 14., y + 12.];
    let place = |i: usize| {
        let at = [from[0] + (i % cols) as f64 * (w + gap), from[1] + (i / cols) as f64 * (w * aspect + name + gap)];
        [at[0], at[1], at[0] + w, at[1] + name + w * aspect]
    };
    layers.into_iter().enumerate().map(|(i, l)| (l, place(i))).collect()
}
/// The board fills what the column and the line at the top leave of the canvas, which is about to
/// become `lost` pixels lower.
pub fn fit_beside(view: &View, port: &mut Viewport, lost: f64) {
    let (Some([l, t, r, b]), Some([w, h])) = (view.board.bounds, port.size_px()) else { return };
    let h = (h - lost).max(100.);
    let (side, top) = if panels(view, [0., 0., w, h]).is_empty() { (0., 40.) } else { (COLUMN + 24., 40.) };
    let scale = 0.9 * ((w - side) / (r - l).max(0.01)).min((h - top) / (b - t).max(0.01));
    port.fit([l, t - top / scale, r + side / scale, b]);
}
/// The layer whose small picture is under the mouse.
pub fn overview_at(view: &View, port: &Viewport, raw: XY) -> Option<String> {
    let ([w, h], ([cx, cy], scale)) = (port.size_px()?, port.camera());
    let [x, y] = [(raw[0] - cx) * scale + w * 0.5, (raw[1] - cy) * scale + h * 0.5];
    let hit = |r: &Rect| (r[0] - 4. ..=r[2] + 4.).contains(&x) && (r[1]..=r[3] + 4.).contains(&y);
    panels(view, [0., 0., w, h]).into_iter().find(|p| hit(&p.1)).map(|p| p.0.to_owned())
}
fn overview(batch: &mut Batch, view: &View, frame: Rect) {
    let all = panels(view, frame);
    let (Some([left, top, right, _]), false) = (view.board.bounds, all.is_empty()) else { return };
    batch.rect(0x0d0f0fff, [frame[2] - COLUMN - 24., frame[1], frame[2], frame[3]]);
    for (name, [x, y, r, b]) in all {
        let (y, scale, active) = (y + NAME, (r - x) / (right - left), name == view.layer);
        let edge = if active { (INK, 1.6) } else { (tint(0x5a6464, 1.), 1.) };
        batch.rect(edge.0, [x - 4. - edge.1, y - 4. - edge.1, r + 4. + edge.1, b + 4. + edge.1]);
        batch.rect(PLATE | 0xff, [x - 4., y - 4., r + 4., b + 4.]);
        let power = view.plan.layers.iter().any(|l| l.name == name && l.power);
        let words = if r - x < 60. { name.to_owned() } else { format!("{name} {}", if power { "power" } else { "signal" }) };
        batch.text(if active { INK } else { DIM }, [x + text_width(&words) * 4.5, y - 13.5], &words, 9., 0.);
        let t = Transform { scale, offset: [x - left * scale, y - top * scale] };
        let inside = [x - 4., y - 4., r + 4., b + 4.];
        let mut planes: Vec<&Plane> = view.plan.planes.iter().filter(|p| p.layer == name && p.outline.first().is_some_and(|o| o.len() > 2)).collect();
        planes.sort_by_key(|p| p.priority);
        for p in planes {
            // A plane may reach past the edge of the board, but not of its panel.
            let hold = |p: XY| [p[0].clamp(inside[0], inside[2]), p[1].clamp(inside[1], inside[3])];
            let rings: Vec<Vec<XY>> = p.outline.iter().map(|o| o.iter().map(|&q| hold(t.project(q))).collect()).collect();
            batch.area(tint(p.color.unwrap_or_else(|| pick(&p.net)), 0.85), &whole(&rings));
        }
        for c in view.plan.corridors.iter().filter(|c| c.layer == name) {
            let path: Vec<XY> = c.path.iter().map(|&p| t.project(p)).collect();
            outline(batch, tint(view.plan.corridor_color(c), 0.95), &path, false, (c.width * scale).max(3.), None, inside);
        }
        for s in &view.board.outline {
            let color = 0xb4bebeff;
            match s {
                Shape::Line(a, b, _) => outline(batch, color, &[t.project(*a), t.project(*b)], false, 1., None, inside),
                Shape::Arc(p, r, a, sweep, _) => batch.arc(color, t.project(*p), r * scale, *a, *sweep, 1.),
                Shape::Circle(p, r, _) => batch.arc(color, t.project(*p), r * scale, 0., 360., 1.),
                Shape::Polygon(v, _) => outline(batch, color, &v.iter().map(|&p| t.project(p)).collect::<Vec<_>>(), true, 1., None, inside),
                _ => {}
            }
        }
    }
}
fn named(batch: &mut Batch, view: &View, c: &Corridor, t: Transform) {
    let path: Vec<XY> = c.path.iter().map(|&p| t.project(p)).collect();
    let nets = view.plan.group(&c.group).map_or(0, |g| g.nets.len());
    let mut words = match nets {
        _ if c.status == Status::Routing && c.total > 0 => format!("{}/{}", c.routed, c.total),
        0 => String::new(),
        1 => "1 net".into(),
        n => format!("{n} nets"),
    };
    if c.order > 0 && !c.status.done() {
        words = if words.is_empty() { ordinal(c.order) } else { format!("{words}, {}", ordinal(c.order)) };
    }
    let problems = own(view, c);
    let rim = match () {
        _ if !problems.is_empty() => PROBLEM,
        _ if c.status == Status::Verified => VERIFIED,
        _ => tint(if c.status == Status::Rejected { REJECTED } else { view.plan.corridor_color(c) }, 1.),
    };
    let at = middle(&path);
    label(batch, at, &words, &marks(c.status, c.edited, c.locked), problems.len(), rim);
    if view.selected.contains(&c.id) {
        let state = if c.status == Status::Proposed && c.edited { "edited" } else { c.status.name() };
        label(batch, [at[0], at[1] - 24.], &format!("{}: {state}", view.plan.name(c)), &[], 0, tint(0x9ea8a8, 1.));
    }
}

/// Which layer's plan this is and how far it is.
fn head(batch: &mut Batch, view: &View, frame: Rect) {
    let layer = view.plan.layers.iter().find(|l| l.name == view.layer);
    let mut words = format!("Routing plan  {}", view.layer);
    if let Some(l) = layer {
        words += &format!("  {}, {}", if l.power { "power" } else { "signal" }, l.status.name());
    }
    match view.progress().get(view.layer.as_str()) {
        Some((done, all)) => words += &format!("  {done}/{all} routed"),
        None if !view.plan.planes.iter().any(|p| p.layer == view.layer) => words += "  nothing planned here",
        None => {}
    }
    let wide = text_width(&words) * 11.;
    let [x, y] = [frame[0] + 12., frame[1] + 12.];
    batch.rect(DIM, [x - 1., y - 1., x + wide + 17., y + 23.]);
    batch.rect(PLATE | 0xff, [x, y, x + wide + 16., y + 22.]);
    batch.text(INK, [x + 8. + wide * 0.5, y + 11.], &words, 11., 0.);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(ring: &[XY]) -> f64 {
        (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>().abs() * 0.5
    }

    #[test]
    fn a_band_is_one_contour_round_its_line() {
        let end = std::f64::consts::PI * 25.;
        assert!((area(&band(&[[0., 0.], [100., 0.]], 10.)) - 1000. - end).abs() < 1.);
        // Both ways round a corner: two legs, a round end, and a quarter outside less the overlap inside.
        for y in [100., -100.] {
            let bent = area(&band(&[[0., 0.], [100., 0.], [100., y]], 10.));
            assert!((bent - 2000. - end - end * 0.25 + 25.).abs() < 1., "{bent}");
        }
        assert!(band(&[[3., 3.], [3., 3.]], 10.).is_empty());
    }

    #[test]
    fn halves_and_beginnings_follow_the_line() {
        let path = [[0., 0.], [10., 0.], [10., 30.]];
        assert_eq!(middle(&path), [10., 10.]);
        assert_eq!(beginning(&path, 0.125), [[0., 0.], [5., 0.]]);
        assert_eq!(beginning(&path, 1.).last(), Some(&[10., 30.]));
    }

    #[test]
    fn a_name_stays_inside_an_l() {
        let l = [[0., 0.], [100., 0.], [100., 10.], [10., 10.], [10., 100.], [0., 100.]];
        let [x, y] = inner(&[l.to_vec()]);
        assert!((0. ..=100.).contains(&x) && (y < 10. || x < 10.), "{x} {y}");
        // Nor in a hole.
        let square = |a: f64, b: f64| vec![[a, a], [b, a], [b, b], [a, b]];
        let [x, y] = inner(&[square(0., 100.), square(30., 70.)]);
        assert!(!(30. ..70.).contains(&x) || !(30. ..70.).contains(&y), "{x} {y}");
    }

    #[test]
    fn layers_are_shown_small_in_the_order_of_the_stack() {
        let mut plan = crate::plan::Plan::parse(crate::plan::tests::SAMPLE).unwrap();
        plan.layers.reverse();
        let board = crate::plan::Board { bounds: Some([10., 10., 110., 60.]), stack: ["F.Cu", "In4.Cu", "B.Cu"].map(String::from).to_vec(), ..Default::default() };
        let mut view = View { plan, board: board.into(), alone: true, ..View::default() };
        let all = panels(&view, [0., 0., 800., 600.]);
        assert_eq!(all, [("F.Cu", [690., 12., 786., 80.]), ("In4.Cu", [690., 90., 786., 158.])]);
        let port = Viewport::default();
        port.measure([44., 40., 800., 600.]);
        let ([x, y], s) = port.camera();
        let at = |px: XY| overview_at(&view, &port, [x + (px[0] - 400.) / s, y + (px[1] - 300.) / s]);
        assert_eq!((at([700., 100.]).as_deref(), at([700., 200.]), at([100., 100.])), (Some("In4.Cu"), None, None));
        // Beside the column, the board is all in view.
        let mut port = port;
        fit_beside(&view, &mut port, 0.);
        let right = port.transform().project([110., 60.]);
        assert!(right[0] < 44. + 680. && right[0] > 44. + 600., "{right:?}");
        // Many layers get narrower columns; a low window still holds them.
        view.plan.layers = (0..12).map(|i| crate::plan::Layer { name: format!("L{i}"), ..Default::default() }).collect();
        let many = panels(&view, [0., 0., 800., 300.]);
        assert!(many.len() == 12 && many.iter().all(|p| p.1[3] <= 300. && p.1[2] <= 800.), "{many:?}");
        assert!(panels(&view, [0., 0., 400., 600.]).is_empty());
    }

    #[test]
    fn orders_are_spelled() {
        assert_eq!([1, 2, 3, 4, 11, 12, 21, 112].map(ordinal), ["1st", "2nd", "3rd", "4th", "11th", "12th", "21st", "112th"]);
    }

    #[test]
    fn a_long_line_is_clipped_before_it_is_dashed() {
        assert_eq!(clip([-1e6, 5.], [1e6, 5.], [0., 0., 10., 10.]).map(|(a, b)| ((b - a) * 2e6).round()), Some(10.));
        assert_eq!(clip([-5., 20.], [5., 20.], [0., 0., 10., 10.]), None);
    }
}
