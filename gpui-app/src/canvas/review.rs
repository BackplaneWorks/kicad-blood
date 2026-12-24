//! A review: some nets and parts in full, everything else dimmed under them, with notes on top.
use super::{Rect, Scene, XY, paint::Batch, text_width, view::Transform};

/// Shapes a review shows although their own layer is hidden, such as courtyards.
pub(crate) const REVIEW_LAYER: i32 = i32::MIN + 1;
const PLATE: u32 = 0x0b1119f2;
const INK: u32 = 0xf4f8fbff;

#[derive(Clone, Debug, PartialEq)]
pub struct ReviewNet {
    pub name: String,
    /// RRGGBBAA
    pub color: u32,
    /// Connections still to be routed.
    pub unrouted: usize,
    /// Listed, but dimmed like the rest.
    pub hidden: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewCallout {
    pub number: usize,
    pub at: XY,
    /// The part or pad it is about, which the note stays beside.
    pub over: Option<Rect>,
    pub label: String,
}
#[derive(Clone, Debug, Default)]
pub struct Review {
    pub title: Option<String>,
    pub nets: Vec<ReviewNet>,
    pub parts: Vec<String>,
    pub callouts: Vec<ReviewCallout>,
    /// What was asked for and is not in the document.
    pub missing: Vec<String>,
    /// All of it, with a margin.
    pub bounds: Option<Rect>,
    /// How much of everything else stays visible, from 0 to 1.
    pub dim: f32,
    pub markers: bool,
    pub legend: bool,
    /// The nets and parts as drawn over the dimmed document.
    pub(crate) scene: Scene,
    /// Reference names and what they stand over, drawn at one size on screen.
    pub(crate) tags: Vec<(Rect, String)>,
}

impl Review {
    pub(crate) fn veil(&self, background: u32) -> u32 {
        (background << 8) | ((1. - self.dim.clamp(0., 1.)) * 255.).round() as u32
    }
    /// The focused shapes, on the layers that are visible now.
    pub(super) fn visible(&self, scene: &Scene) -> Scene {
        let mut shown = self.scene.clone();
        shown.hidden = scene.hidden.clone();
        shown
    }
}

/// Words on lines of at most `max` characters.
pub(super) fn wrap(text: &str, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    for word in text.split_whitespace() {
        let mut word: String = word.chars().filter(|c| !c.is_control()).collect();
        if word.chars().count() > max {
            word = word.chars().take(max - 1).chain(['…']).collect();
        }
        match lines.last_mut() {
            Some(line) if line.chars().count() + word.chars().count() < max => *line += &format!(" {word}"),
            _ => lines.push(word),
        }
    }
    if lines.len() > 4 {
        lines.truncate(4);
        lines[3].push('…');
    }
    lines
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The first of `spots` that is inside the frame and free, or the first inside it.
fn place(spots: &[XY], [w, h]: XY, frame: Rect, taken: &[Rect]) -> Rect {
    let boxes = spots.iter().map(|&[a, b]| {
        let a = a.clamp(frame[0] + 2., (frame[2] - w - 2.).max(frame[0] + 2.));
        let b = b.clamp(frame[1] + 2., (frame[3] - h - 2.).max(frame[1] + 2.));
        [a, b, a + w, b + h]
    });
    let boxes: Vec<_> = boxes.collect();
    let clash = |r: &Rect| {
        taken.iter().filter(|t| overlaps(*r, **t)).map(|t| (r[2].min(t[2]) - r[0].max(t[0])) * (r[3].min(t[3]) - r[1].max(t[1]))).sum::<f64>()
    };
    boxes.iter().copied().min_by(|a, b| clash(a).total_cmp(&clash(b))).unwrap_or_default()
}

/// Names, notes and, in a picture, the legend. `[x, y, r, b]` is the canvas on screen.
pub(super) fn notes(batch: &mut Batch, review: &Review, t: Transform, frame: Rect, picture: bool) {
    let mut taken: Vec<Rect> = vec![];
    let seen = |[a, b]: XY| a >= frame[0] && b >= frame[1] && a <= frame[2] && b <= frame[3];
    if picture && review.legend {
        taken.push(legend(batch, review, frame));
    }
    let area = |[x, y, r, b]: Rect| {
        let ([x, y], [r, b]) = (t.project([x, y]), t.project([r, b]));
        [x, y, r, b]
    };
    let pins: Vec<_> = review
        .callouts
        .iter()
        .map(|c| (c, t.project(c.at), c.over.map(area)))
        .filter(|(_, p, over)| over.map_or(seen(*p), |o| overlaps(o, frame)))
        .collect();
    taken.extend(pins.iter().map(|(_, [a, b], over)| over.unwrap_or([a - 10., b - 10., a + 10., b + 10.])));
    taken.extend(review.tags.iter().map(|(part, _)| area(*part)));
    for (area, name) in &review.tags {
        let [[a, b], [r, d]] = [t.project([area[0], area[1]]), t.project([area[2], area[3]])];
        if !overlaps([a, b, r, d], frame) {
            continue;
        }
        let size = [text_width(name) * 11. + 10., 17.];
        let mid = (a + r - size[0]) * 0.5;
        let across = (b + d - size[1]) * 0.5;
        let spots = [[mid, b - 20.], [mid, d + 3.], [r + 3., across], [a - size[0] - 3., across], [mid, b - 38.], [mid, d + 21.]];
        let rect = place(&spots, size, frame, &taken);
        batch.rect(PLATE, rect);
        batch.text(INK, [(rect[0] + rect[2]) * 0.5, (rect[1] + rect[3]) * 0.5], name, 11., 0.);
        taken.push(rect);
    }
    const NOTE: u32 = 0xffd54aff;
    let mut plates = vec![];
    for (callout, at, over) in &pins {
        let lines = wrap(&callout.label, 34);
        if lines.is_empty() && over.is_none() {
            continue;
        }
        let width = lines.iter().map(|l| text_width(l) * 10.5).fold(0., f64::max);
        let left = if over.is_none() { 0. } else if lines.is_empty() { 10. } else { 22. };
        let size = [width + 16. + left, lines.len().max(1) as f64 * 16. + 8.];
        let ([a, b], [w, h]) = (*at, size);
        let mut spots = vec![];
        for far in [18., 48., 90., 140.] {
            if let Some([x, y, r, d]) = *over {
                let across = (y + d - h) * 0.5;
                spots.extend([[r + far, across], [x - far - w, across], [r + far, y - h], [r + far, d], [x - far - w, y - h], [x - far - w, d]]);
                spots.extend([[(x + r - w) * 0.5, y - far - h], [(x + r - w) * 0.5, d + far]]);
                continue;
            }
            spots.extend([[a + far, b - far - h * 0.5], [a + far, b + far - h * 0.5], [a - far - w, b - far - h * 0.5], [a - far - w, b + far - h * 0.5]]);
            spots.extend([[a - w * 0.5, b - far - h], [a - w * 0.5, b + far], [a + far, b - h * 0.5], [a - far - w, b - h * 0.5]]);
        }
        let rect = place(&spots, size, frame, &taken);
        taken.push(rect);
        // The line ends at the part's edge.
        let at = over.map_or(*at, |[x, y, r, d]| {
            [((rect[0] + rect[2]) * 0.5).clamp(x, r), ((rect[1] + rect[3]) * 0.5).clamp(y, d)]
        });
        plates.push((rect, at, left, callout.number, lines));
    }
    for (rect, at, left, ..) in &plates {
        let near = [at[0].clamp(rect[0], rect[2]), at[1].clamp(rect[1], rect[3])];
        batch.line(0x0b1119ff, *at, near, 4.);
        batch.line(NOTE, *at, near, 1.5);
        if *left > 0. {
            batch.disk(0x0b1119ff, *at, 4.5);
            batch.disk(NOTE, *at, 3.);
        }
    }
    for (rect, _, left, number, lines) in &plates {
        let [a, b, r, d] = *rect;
        batch.rect(NOTE, [a - 1., b - 1., r + 1., d + 1.]);
        batch.rect(PLATE | 0xff, *rect);
        for (i, line) in lines.iter().enumerate() {
            let x = a + 8. + left + text_width(line) * 10.5 * 0.5;
            batch.text(INK, [x, b + 12. + i as f64 * 16.], line, 10.5, 0.);
        }
        if *left > 0. {
            let at = [a + 13., (b + d) * 0.5];
            batch.disk(NOTE, at, 8.5);
            batch.text(0x0b1119ff, at, &number.to_string(), 10., 0.);
        }
    }
    for (callout, at, _) in pins.iter().filter(|p| p.2.is_none()) {
        batch.disk(0x0b1119ff, *at, 11.);
        batch.disk(NOTE, *at, 9.5);
        batch.text(0x0b1119ff, *at, &callout.number.to_string(), 10.5, 0.);
    }
}

fn legend(batch: &mut Batch, review: &Review, [x, y, right, _]: Rect) -> Rect {
    let mut rows: Vec<(Option<u32>, String)> = vec![];
    rows.extend(review.title.iter().flat_map(|t| wrap(t, 44)).map(|l| (None, l)));
    rows.extend(review.nets.iter().map(|n| {
        let open = if n.unrouted > 0 { format!("  ({} unrouted)", n.unrouted) } else { String::new() };
        (Some(n.color), format!("{}{open}", n.name))
    }));
    if !review.parts.is_empty() {
        rows.extend(wrap(&format!("Parts: {}", review.parts.join(", ")), 44).into_iter().map(|l| (None, l)));
    }
    if !review.missing.is_empty() {
        rows.extend(wrap(&format!("Not found: {}", review.missing.join(", ")), 44).into_iter().map(|l| (Some(0xff5c5cff), l)));
    }
    if rows.is_empty() {
        return [x, y, x, y];
    }
    let indent = |c: &Option<u32>| if c.is_some() { 24. } else { 10. };
    let width = rows.iter().map(|(c, l)| text_width(l) * 11. + indent(c) + 10.).fold(0., f64::max);
    let rect = [x + 10., y + 10., (x + 10. + width).min(right - 4.), y + 20. + rows.len() as f64 * 18.];
    batch.rect(0x3a4a5aff, [rect[0] - 1., rect[1] - 1., rect[2] + 1., rect[3] + 1.]);
    batch.rect(PLATE | 0xff, rect);
    for (i, (color, line)) in rows.iter().enumerate() {
        let mid = rect[1] + 14. + i as f64 * 18.;
        if let Some(color) = color {
            batch.rect(*color, [rect[0] + 8., mid - 4., rect[0] + 18., mid + 4.]);
        }
        batch.text(INK, [rect[0] + indent(color) + text_width(line) * 5.5, mid], line, 11., 0.);
    }
    rect
}

#[test]
fn notes_wrap_and_keep_clear_of_each_other() {
    let lines = wrap("Check the return path under this pair before we order the board", 20);
    assert!(lines.len() == 4 && lines.iter().all(|l| l.chars().count() <= 20), "{lines:?}");
    let frame = [0., 0., 200., 100.];
    let first = place(&[[10., 10.]], [50., 20.], frame, &[]);
    let second = place(&[[10., 10.], [10., 40.]], [50., 20.], frame, &[first]);
    assert!(!overlaps(first, second));
    let edge = place(&[[190., 95.]], [50., 20.], frame, &[]);
    assert!(edge[2] <= 200. && edge[3] <= 100.);
}
