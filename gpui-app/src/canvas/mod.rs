//! GPUI drawing surface. Input belongs to the embedding pane so that menus,
//! keyboard focus and tools can share one editor state.
mod anchors;
mod paint;
pub(crate) mod pictures;
pub(crate) mod worksheet;
mod presence;
pub(crate) mod plan;
mod review;
mod text;
pub use paint::{Prepared, capture_png, prepare};
pub use presence::Presence;
pub(crate) use review::REVIEW_LAYER;
pub use review::{Review, ReviewCallout, ReviewNet};
/// Newstroke advance in multiples of the requested text height.
pub use text::{letter_lines, text_width};
mod view;
use gpui::{ContentMask, IntoElement, Styled, canvas};
pub use view::{FrameStats, Rect, Viewport, XY};

pub fn render(view: &Viewport, scene: &Scene) -> impl IntoElement + use<> {
    surface(view, scene, 0x10161e, false)
}

/// Draw with the host's current theme, without changing document layer colours.
pub fn render_themed(view: &Viewport, scene: &Scene, theme: &crate::theme::Theme) -> impl IntoElement + use<> {
    surface(view, scene, theme.canvas_bg, theme.preset.is_light())
}

fn surface(view: &Viewport, scene: &Scene, background: u32, light: bool) -> impl IntoElement + use<> {
    let measured = view.clone();
    let view = view.clone();
    let scene = scene.clone();
    canvas(
        move |bounds, _, _| {
            let frame = [
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
            ]
            .map(|p| f32::from(p) as f64);
            measured.measure(frame);
            frame
        },
        move |bounds, frame, w, cx| {
            w.with_content_mask(Some(ContentMask { bounds }), |w| {
                w.paint_quad(gpui::fill(bounds, gpui::rgb(background)));
                paint::draw(w, cx, &view, &scene, frame, background, light);
            });
        },
    )
    .size_full()
}

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Generated footprint labels keep the pad ID for picking and selection.
/// Their display layer lets the painter contrast them against the pad fill.
pub(crate) const PAD_NUMBER_LAYER: i32 = i32::MIN;
/// The same for the hole of such a pad, which stays in sight when the pad is selected.
pub(crate) const PAD_HOLE_LAYER: i32 = i32::MIN + 1;
/// Its ink. On paper it is dark as well, as the white number goes over it.
pub(crate) const PAD_HOLE: u32 = 0x0a0e15ff;

/// What a shape belongs to, for showing and hiding. A pad of a part on the back is both.
pub mod class {
    pub const TRACKS: u16 = 1;
    pub const VIAS: u16 = 1 << 1;
    pub const PADS: u16 = 1 << 2;
    pub const ZONES: u16 = 1 << 3;
    pub const FRONT: u16 = 1 << 4;
    pub const BACK: u16 = 1 << 5;
    pub const REFERENCES: u16 = 1 << 6;
    pub const VALUES: u16 = 1 << 7;
    pub const TEXT: u16 = 1 << 8;
    // Drawn over the document rather than part of it.
    pub const RATSNEST: u16 = 1 << 9;
    pub const MARKERS: u16 = 1 << 10;
    pub const GRID: u16 = 1 << 11;
    pub const IMAGES: u16 = 1 << 12;
    pub const OVER: u16 = RATSNEST | MARKERS | GRID;
}

/// World units are mm. Angles are in degrees, positive counter-clockwise
/// (KiCad rotation). A zero stroke on a closed contour requests solid fill.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Line(XY, XY, f64),
    Circle(XY, f64, f64),
    /// Closed polygon or filled region. Scenes share the vertices across edits.
    Polygon(Arc<[XY]>, f64),
    Text(XY, String, f64, f64),
    /// Letters as lines for a round pen of this width, their height, and the words. Scenes share the
    /// lines, as an edit leaves most texts alone.
    Strokes(Arc<[Vec<XY>]>, f64, f64, String),
    Rect(XY, XY, f64, f64),
    Arc(XY, f64, f64, f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u64,
    pub layer: i32,
    /// RRGGBBAA
    pub color: u32,
    pub shape: Shape,
}

fn union([x, y, r, b]: Rect, [a, c, d, e]: Rect) -> Rect {
    [x.min(a), y.min(c), r.max(d), b.max(e)]
}
fn pad([x, y, r, b]: Rect, h: f64) -> Rect {
    [x - h, y - h, r + h, b + h]
}
fn at([x, y]: XY) -> Rect {
    [x, y, x, y]
}
impl Shape {
    pub fn is_text(&self) -> bool {
        matches!(self, Shape::Text(..) | Shape::Strokes(..))
    }
}
impl Item {
    pub fn bounds(&self) -> Rect {
        match &self.shape {
            Shape::Line(a, b, w) => pad(union(at(*a), at(*b)), w * 0.5),
            Shape::Circle(p, r, w) | Shape::Arc(p, r, _, _, w) => pad(at(*p), r + w * 0.5),
            Shape::Polygon(v, w) => pad(
                v.iter().copied().map(at).reduce(union).unwrap_or_default(),
                w * 0.5,
            ),
            Shape::Strokes(lines, w, ..) => {
                pad(lines.iter().flatten().copied().map(at).reduce(union).unwrap_or_default(), w * 0.5)
            }
            Shape::Text(p, s, h, _) => pad(
                at(*p),
                h * (text::text_width(s) * 0.5
                    + 1.
                    + 0.8 * s.lines().count().saturating_sub(1) as f64),
            ),
            Shape::Rect([x, y], [w, h], angle, _) => {
                let (s, c) = angle.to_radians().sin_cos();
                let u = 0.5 * (w * c.abs() + h * s.abs());
                let v = 0.5 * (h * c.abs() + w * s.abs());
                [x - u, y - v, x + u, y + v]
            }
        }
    }
}

/// An ERC/DRC marker has a fixed screen radius and stays legible at board fit.
#[derive(Clone, Copy, Debug)]
pub struct Marker {
    pub at: XY,
    pub color: u32,
}

/// Stable mesh identity follows an unchanged run of primitives even
/// when an insertion before it shifts its display-list indices.
#[derive(Clone, Debug)]
struct Run {
    range: std::ops::Range<usize>,
    key: Arc<()>,
}

fn runs(start: usize, end: usize) -> impl Iterator<Item = Run> {
    (start..end).step_by(paint::CHUNK).map(move |i| Run {
        range: i..(i + paint::CHUNK).min(end),
        key: Arc::new(()),
    })
}

/// See `Scene::held`.
#[derive(Clone, Debug, Default)]
pub struct Held {
    whole: HashSet<u64>,
    places: HashSet<u32>,
}
impl Held {
    pub fn has(&self, i: usize, item: &Item) -> bool {
        self.whole.contains(&item.id) || !self.places.is_empty() && self.places.contains(&(i as u32))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    worksheet: Arc<[Item]>,
    logos: Arc<[pictures::Picture]>,
    /// Those placed in the document, under everything else that is drawn.
    pub(crate) pictures: Arc<[pictures::Picture]>,
    page_source: Option<Arc<worksheet::PageSource>>,
    paper: Option<Rect>,
    items: Arc<[Item]>,
    // Stable across edits of one document. Never reuse a previous document's mesh.
    document: Arc<()>,
    revisions: Arc<[Run]>,

    boxes: Arc<[Rect]>,
    bounds: Option<Rect>,
    /// Names this list of items, 0 for one without a name.
    state: u64,
    /// The list this one was made from by changing the items at `dirty`, all others and their places the same.
    base: u64,
    dirty: Arc<[usize]>,
    pub hidden: HashSet<i32>,
    /// One set of `class` bits for each item, or empty when nothing can be told apart.
    pub(crate) classes: Arc<[u16]>,
    /// The net of each item as `net_key` has it, 0 without one, on a board.
    pub(crate) nets: Arc<[u64]>,
    /// The classes that are not shown.
    pub veiled: u16,
    /// Connections still to be made.
    pub airwires: Arc<[[XY; 2]]>,
    /// Where a route or a carried part is heading.
    pub guides: Vec<[XY; 2]>,
    /// Shapes of what can be picked by itself though it is drawn as a part of something: by place, its own number.
    pub(crate) pieces: Arc<[(u32, u64)]>,
    /// The texts of footprints on a board that are drawn.
    pub(crate) tethers: Arc<[Tether]>,
    pub selected: HashSet<u64>,
    pub highlighted: HashSet<u64>,
    /// Nets that stand out, by `net_key`: a pad does without the rest of its footprint.
    pub lit_nets: HashSet<u64>,
    // A probe comes from another view. It never changes the local selection or routing highlight.
    probe: Option<Arc<Probe>>,
    pub markers: Vec<Marker>,
    pub presence: Vec<Presence>,
    pub overlay: Vec<Item>,
    /// What someone is asked to look at. Everything else is dimmed.
    pub review: Option<Arc<Review>>,
    /// The routing plan, over the board and under what is selected.
    pub plan: Option<Arc<crate::plan::View>>,
    pub colors: HashMap<i32, u32>,
}
/// A text of a footprint: the place of its first shape, where it stands and where its footprint does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tether {
    pub shape: u32,
    pub text: XY,
    pub home: XY,
}
#[derive(Clone, Debug, Default)]
struct Probe {
    ids: HashSet<u64>,
    nets: HashSet<u64>,
    // In painter order. Resolve piece IDs once per change, never on every pan frame.
    indices: Vec<usize>,
}

impl Probe {
    fn resolve(&mut self, scene: &Scene) {
        self.indices.clear();
        let held = scene.held(&self.ids);
        if held.whole.is_empty() && self.nets.is_empty() {
            self.indices.extend(held.places.into_iter().map(|i| i as usize));
            self.indices.sort_unstable();
            return;
        }
        // Hover usually names one component or one net. Avoid hashing every primitive
        // on a large board for those two cases.
        if self.ids.is_empty() && self.nets.len() == 1 {
            let key = *self.nets.iter().next().unwrap();
            self.indices.extend(scene.nets.iter().enumerate().filter_map(|(i, &n)| (n == key).then_some(i)));
        } else if self.nets.is_empty() && self.ids.len() == 1 {
            let id = *self.ids.iter().next().unwrap();
            self.indices.extend(scene.items.iter().enumerate().filter_map(|(i, item)| (item.id == id).then_some(i)));
        } else {
            for (i, item) in scene.items.iter().enumerate() {
                if held.has(i, item) || scene.nets.get(i).is_some_and(|n| self.nets.contains(n)) {
                    self.indices.push(i);
                }
            }
        }
    }
}
/// How a scene tells nets apart.
pub fn net_key(name: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    name.hash(&mut h);
    h.finish().max(1)
}
fn state() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
impl Scene {
    pub fn new(items: Vec<Item>) -> Self {
        let boxes = items.iter().map(Item::bounds).collect();
        Self::boxed(items, boxes)
    }
    /// `new` for items whose bounds are known.
    pub(crate) fn boxed(items: Vec<Item>, boxes: Vec<Rect>) -> Self {
        let boxes: Arc<[Rect]> = boxes.into();
        let bounds = boxes.iter().copied().reduce(union);
        Self {
            revisions: runs(0, items.len()).collect(),
            items: items.into(),
            boxes,
            bounds,
            state: state(),
            ..Self::default()
        }
    }
    /// The scene with other shapes in some places and nothing else moved. `older` is the one this was made from: when
    /// nobody shows it any more, its lists are brought up to date instead of copying all of this one's.
    pub(crate) fn patched(&self, mut changes: Vec<(usize, Item)>, older: Option<Self>) -> Self {
        changes.retain(|(i, item)| self.items[*i] != *item);
        let mut lists = older.filter(|old| self.base != 0 && self.base == old.state).map(|old| (old.items, old.boxes));
        if let Some((items, boxes)) = &mut lists
            && let (Some(items), Some(boxes)) = (Arc::get_mut(items), Arc::get_mut(boxes))
        {
            for &i in self.dirty.iter() {
                items[i] = self.items[i].clone();
                boxes[i] = self.boxes[i];
            }
        } else {
            lists = None;
        }
        let (mut items, mut boxes) = lists.unwrap_or_else(|| (self.items.clone(), self.boxes.clone()));
        let dirty: Arc<[usize]> = changes.iter().map(|(i, _)| *i).collect();
        let mut bounds = self.bounds;
        if !changes.is_empty() {
            let (items, boxes) = (Arc::make_mut(&mut items), Arc::make_mut(&mut boxes));
            // What reached the edge may have been all that did.
            let inside = |b: Rect| self.bounds.is_some_and(|a| b[0] > a[0] && b[1] > a[1] && b[2] < a[2] && b[3] < a[3]);
            let safe = changes.iter().all(|(i, _)| inside(self.boxes[*i]));
            for (i, item) in changes {
                boxes[i] = item.bounds();
                bounds = bounds.map(|b| union(b, boxes[i]));
                items[i] = item;
            }
            if !safe {
                bounds = boxes.iter().copied().reduce(union);
            }
        }
        Self {
            revisions: runs(0, items.len()).collect(),
            bounds,
            items,
            boxes,
            pictures: self.pictures.clone(),
            classes: self.classes.clone(),
            nets: self.nets.clone(),
            state: state(),
            base: self.state,
            dirty,
            ..Self::default()
        }
    }
    fn veils(&self, i: usize) -> bool {
        self.veiled != 0 && self.classes.get(i).is_some_and(|c| c & self.veiled != 0)
    }
    fn stands_out(&self, i: usize) -> bool {
        self.items.get(i).is_some_and(|item| self.highlighted.contains(&item.id))
            || !self.lit_nets.is_empty() && self.nets.get(i).is_some_and(|n| *n != 0 && self.lit_nets.contains(n))
    }
    /// Whether item `i` is on a visible layer and of a visible class.
    pub(crate) fn shows(&self, i: usize) -> bool {
        !self.veils(i) && self.items.get(i).is_some_and(|item| !self.hidden.contains(&item.layer))
    }
    /// Merge the confirmed display list for this same document, preserving
    /// camera-independent state. Do not pass a router's speculative world.
    /// Matching full slices guards against stale or incomplete dirty bounds.
    /// The pictures to be seen: the title block's, and the document's own on layers that are shown.
    fn prints(&self) -> impl Iterator<Item = &pictures::Picture> {
        self.logos.iter().chain(self.pictures.iter().filter(|p| self.veiled & class::IMAGES == 0 && !self.hidden.contains(&p.layer)))
    }
    pub fn refresh_from(&mut self, next: Scene) {
        self.worksheet = next.worksheet.clone();
        self.logos = next.logos.clone();
        self.pictures = next.pictures.clone();
        self.page_source = next.page_source.clone();
        self.paper = next.paper;
        let classes = std::mem::replace(&mut self.classes, next.classes.clone());
        // A veiled class is not in the mesh, so items of another class are drawn anew though they look the same.
        let reclassed = |old: std::ops::Range<usize>, now: std::ops::Range<usize>| {
            !Arc::ptr_eq(&classes, &next.classes) && classes.get(old) != next.classes.get(now)
        };
        self.nets = next.nets.clone();
        self.pieces = next.pieces.clone();
        self.tethers = next.tethers.clone();
        if let Some(probe) = &mut self.probe {
            Arc::make_mut(probe).resolve(&next);
        }
        let last = std::mem::replace(&mut self.state, next.state);
        if next.base != 0 && next.base == last {
            let mut revisions = self.revisions.to_vec();
            for i in next.dirty.iter() {
                let run = revisions.partition_point(|run| run.range.end <= *i);
                revisions[run].key = Arc::new(());
            }
            for run in &mut revisions {
                if reclassed(run.range.clone(), run.range.clone()) {
                    run.key = Arc::new(());
                }
            }
            self.revisions = revisions.into();
            self.items = next.items;
            self.boxes = next.boxes;
            self.bounds = next.bounds;
            return;
        }
        if self.items == next.items && !reclassed(0..classes.len(), 0..next.classes.len()) {
            return;
        }
        let mut revisions = Vec::new();
        let mut cursor = 0;
        let mut shift = 0isize;
        // Anchor old runs by parent id. A parent can have several primitives,
        // so check the predicted index first, then its first occurrence.
        let mut anchors = HashMap::new();
        if self.items.len() != next.items.len()
            || self
                .revisions
                .iter()
                .any(|run| self.items[run.range.start].id != next.items[run.range.start].id)
        {
            for run in self.revisions.iter() {
                anchors.insert(self.items[run.range.start].id, None);
            }
            for (i, item) in next.items.iter().enumerate() {
                if let Some(slot) = anchors.get_mut(&item.id) {
                    slot.get_or_insert(i);
                }
            }
        }
        for run in self.revisions.iter() {
            let old = &self.items[run.range.clone()];
            let predicted = run.range.start.checked_add_signed(shift);
            let first = anchors.get(&old[0].id).copied().flatten();
            let Some(at) = [predicted, first, Some(run.range.start)]
                .into_iter()
                .flatten()
                .find(|&i| i >= cursor && next.items.get(i..i + old.len()) == Some(old))
            else {
                continue;
            };
            // Fold small old runs into the next dirty span to avoid a new
            // tiny batch per appended primitive during continuous routing.
            if old.len() < paint::CHUNK / 2 && at + old.len() != next.items.len() {
                continue;
            }
            revisions.extend(runs(cursor, at));
            cursor = at + old.len();
            revisions.push(Run {
                range: at..cursor,
                key: if reclassed(run.range.clone(), at..cursor) { Arc::new(()) } else { run.key.clone() },
            });
            shift = at as isize - run.range.start as isize;
        }
        revisions.extend(runs(cursor, next.items.len()));
        self.revisions = revisions.into();
        self.items = next.items;
        self.boxes = next.boxes;
        self.bounds = next.bounds;
        if !self.selected.is_empty() || !self.highlighted.is_empty() {
            let live: HashSet<_> = self.items.iter().map(|it| it.id).collect();
            self.selected.retain(|id| live.contains(id));
            self.highlighted.retain(|id| live.contains(id));
        }
    }

    /// Replace all primitives belonging to each changed parent id. Existing
    /// slots keep painter order, new primitives append in engine order. A
    /// replacement wins if its id also appears in the deletion list.
    pub fn apply_delta(&mut self, removed_ids: &[u64], replacements: Vec<Item>) {
        use std::collections::VecDeque;
        if removed_ids.is_empty() && replacements.is_empty() {
            return;
        }
        self.state = 0;
        let mut edits: HashMap<u64, VecDeque<usize>> = removed_ids
            .iter()
            .map(|id| (*id, VecDeque::new()))
            .collect();
        for (i, item) in replacements.iter().enumerate() {
            edits.entry(item.id).or_default().push_back(i);
        }
        let mut deleted_ids: HashSet<_> = removed_ids.iter().copied().collect();
        for item in &replacements {
            deleted_ids.remove(&item.id);
        }
        let mut pending: Vec<_> = replacements.into_iter().map(Some).collect();
        let mut remove = Vec::new();
        let mut changed = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            if let Some(queue) = edits.get_mut(&item.id) {
                if let Some(j) = queue.pop_front() {
                    changed.push((i, pending[j].take().unwrap()));
                } else {
                    remove.push(i);
                }
            }
        }
        let mut revisions = self.revisions.to_vec();
        if !changed.is_empty() {
            let items = Arc::make_mut(&mut self.items);
            let boxes = Arc::make_mut(&mut self.boxes);
            for (i, item) in changed {
                boxes[i] = item.bounds();
                items[i] = item;
                let index = revisions.partition_point(|run| run.range.end <= i);
                revisions[index].key = Arc::new(());
            }
        }
        if !remove.is_empty() || pending.iter().any(Option::is_some) {
            let mut deleted = remove.into_iter().peekable();
            let mut items = Vec::with_capacity(self.items.len() + pending.len());
            let mut boxes = Vec::with_capacity(items.capacity());
            for (i, item) in self.items.iter().enumerate() {
                if deleted.next_if_eq(&i).is_none() {
                    items.push(item.clone());
                    boxes.push(self.boxes[i]);
                }
            }
            for item in pending.into_iter().flatten() {
                boxes.push(item.bounds());
                items.push(item);
            }
            self.revisions = revisions.into();
            let bounds = boxes.iter().copied().reduce(union);
            self.refresh_from(Scene {
                worksheet: self.worksheet.clone(),
                logos: self.logos.clone(),
                pictures: self.pictures.clone(),
                page_source: self.page_source.clone(),
                paper: self.paper,
                items: items.into(),
                boxes: boxes.into(),
                bounds,
                ..Scene::default()
            });
            return;
        }
        self.revisions = revisions.into();
        self.bounds = self.boxes.iter().copied().reduce(union);
        for id in deleted_ids {
            self.selected.remove(&id);
            self.highlighted.remove(&id);
        }
    }
    /// The bounds of each item.
    pub(crate) fn boxes(&self) -> &[Rect] {
        &self.boxes
    }
    pub fn items(&self) -> &[Item] {
        &self.items
    }
    pub fn bounds(&self) -> Rect {
        match (self.bounds, self.paper) {
            (Some(content), Some(page)) => union(content, page),
            (content, page) => content.or(page).unwrap_or([-50., -50., 50., 50.]),
        }
    }
    /// Highlight a probe from a sibling view. Two empty slices clear it.
    /// Returns whether the targets changed, so repeated pointer events need no repaint.
    pub fn set_probe(&mut self, ids: &[u64], nets: &[String]) -> bool {
        let ids: HashSet<_> = ids.iter().copied().collect();
        let nets: HashSet<_> = nets.iter().filter(|n| !n.is_empty()).map(|n| net_key(n)).collect();
        if ids.is_empty() && nets.is_empty() {
            return self.probe.take().is_some();
        }
        if self.probe.as_ref().is_some_and(|p| p.ids == ids && p.nets == nets) {
            return false;
        }
        let mut probe = Probe { ids, nets, indices: Vec::new() };
        probe.resolve(self);
        self.probe = Some(Arc::new(probe));
        true
    }
    /// Fit the visible probe alone, even while another net is highlighted locally.
    pub fn probe_bounds(&self) -> Option<Rect> {
        self.probe.as_ref()?.indices.iter().copied().filter(|&i| self.shows(i))
            .filter_map(|i| self.boxes.get(i).copied()).reduce(union)
    }
    /// Around all that stands out: of a part that is only its lit pads.
    pub fn lit_bounds(&self) -> Option<Rect> {
        (0..self.items.len()).filter(|&i| self.stands_out(i)).filter_map(|i| self.boxes.get(i).copied()).reduce(union)
    }
    /// Which shapes belong to these: all of an item, or only what is drawn of a piece.
    pub fn held(&self, ids: &HashSet<u64>) -> Held {
        let whole: HashSet<u64> = ids.iter().copied().filter(|id| !crate::engine::is_piece(*id)).collect();
        let places = if whole.len() == ids.len() { HashSet::new() } else { self.pieces.iter().filter(|p| ids.contains(&p.1)).map(|p| p.0).collect() };
        Held { whole, places }
    }
    /// The shapes of these, each with its place.
    pub fn among(&self, ids: &HashSet<u64>) -> impl Iterator<Item = (usize, &Item)> {
        let held = self.held(ids);
        self.items.iter().enumerate().filter(move |(i, item)| held.has(*i, item))
    }
    pub fn bounds_of(&self, ids: &[u64]) -> Option<Rect> {
        self.among(&ids.iter().copied().collect()).map(|(i, _)| self.boxes[i]).reduce(union)
    }
    pub fn selection_bounds(&self) -> Option<Rect> {
        self.among(&self.selected).map(|(i, _)| self.boxes[i]).reduce(union)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lit_bounds_are_of_the_net_and_not_of_the_whole_part() {
        let item = |x| Item { id: 1, layer: 0, color: 0xffffffff, shape: Shape::Circle([x, 0.], 1., 0.) };
        let mut scene = Scene::new(vec![item(1.), item(6.)]);
        scene.nets = [net_key("A"), net_key("B")].into();
        assert_eq!(scene.lit_bounds(), None);
        scene.lit_nets.insert(net_key("B"));
        assert_eq!(scene.lit_bounds(), Some([5., -1., 7., 1.]));
        scene.highlighted.insert(1);
        assert_eq!(scene.lit_bounds(), Some([0., -1., 7., 1.]));
    }
    #[test]
    fn probing_a_piece_survives_reordering_without_touching_local_state() {
        let item = |id, x| Item { id, layer: 0, color: 0xffffffff, shape: Shape::Circle([x, 0.], 1., 0.) };
        let pin = (1 << 51) | 3;
        let mut scene = Scene::new(vec![item(1, 0.), item(1, 5.), item(1, 7.), item(2, 30.)]);
        scene.pieces = [(1, pin), (2, pin)].into();
        scene.selected.insert(2);
        scene.highlighted.insert(1);
        let original = scene.clone();
        assert!(scene.set_probe(&[pin], &[]));
        assert!(!scene.set_probe(&[pin, pin], &[]));
        assert_eq!(scene.probe_bounds(), Some([4., -1., 8., 1.]));
        assert_eq!(original.probe_bounds(), None);
        let mut next = Scene::new(vec![item(1, 9.), item(2, 30.), item(1, 40.)]);
        next.pieces = [(0, pin)].into();
        next.nets = [0, net_key("A"), net_key("B")].into();
        scene.refresh_from(next);
        assert_eq!(scene.probe_bounds(), Some([8., -1., 10., 1.]));
        assert!(scene.set_probe(&[], &["A".into()]));
        assert_eq!(scene.probe_bounds(), Some([29., -1., 31., 1.]));
        assert!(scene.set_probe(&[pin], &["A".into()]));
        assert_eq!(scene.probe_bounds(), Some([8., -1., 31., 1.]));
        scene.hidden.insert(0);
        assert_eq!(scene.probe_bounds(), None);
        scene.hidden.clear();
        assert!(scene.set_probe(&[1], &[]));
        assert_eq!(scene.probe_bounds(), Some([8., -1., 41., 1.]));
        assert!(scene.set_probe(&[], &[]));
        assert!(!scene.set_probe(&[], &[]));
        assert_eq!(scene.selected, original.selected);
        assert_eq!(scene.highlighted, original.highlighted);
    }
    #[test]
    fn selection_includes_every_piece_of_a_pad() {
        let item = |shape| Item {
            id: 1,
            layer: 0,
            color: 0xffffffff,
            shape,
        };
        let mut scene = Scene::new(vec![
            item(Shape::Rect([2., 3.], [4., 2.], 90., 0.2)),
            item(Shape::Circle([2., 3.], 0.5, 0.)),
        ]);
        assert!(scene.selection_bounds().is_none());
        scene.selected.insert(1);
        let b = scene.selection_bounds().unwrap();
        for (x, want) in b.into_iter().zip([1., 1., 3., 5.]) {
            assert!((x - want).abs() < 1e-8);
        }
    }
}

/// Isolated process only, as GPUI's headless platform switch is global.
/// Exercises actual GPUI layout and paint, without any GPU presentation.
#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "run separately with --ignored and a temporary HOME"]
fn headless_camera_stream() {
    use gpui::{
        AnyWindowHandle, AppContext, Application, Bounds, WindowBounds, WindowOptions, point, px,
        size,
    };
    use std::time::{Duration, Instant};
    struct Surface(Viewport, Scene);
    impl gpui::Render for Surface {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            render(&self.0, &self.1)
        }
    }
    gpui::enable_headless_windows();
    Application::headless().run(|cx| {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(800.)));
        let scene = Scene::new(
            (0..2049)
                .map(|i| Item {
                    id: i,
                    layer: 0,
                    color: 0xc83434ff,
                    shape: Shape::Rect([(i % 64) as f64, (i / 64) as f64], [0.8, 0.6], 45., 0.1),
                })
                .collect(),
        );
        // Optionally exercise a real Blood scene on the document thread.
        let (scene, prepared) = std::thread::spawn(move || {
            let scene = if let Some(path) = std::env::var_os("KB_TEST_BOARD") {
                crate::engine::Document::open(std::path::Path::new(&path))
                    .unwrap()
                    .scene()
                    .unwrap()
            } else {
                scene
            };
            let start = Instant::now();
            let prepared = prepare(&scene, [0., 0., 1280., 800.]);
            eprintln!(
                "Prepared {} items in {:?}",
                scene.items.len(),
                start.elapsed()
            );
            (scene, prepared)
        })
        .join()
        .unwrap();
        let count = scene.items.len();
        assert!(count > 0);
        let mut view = Viewport::default();
        view.adopt(prepared);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Surface(view.clone(), scene)),
            )
            .unwrap();
        AnyWindowHandle::from(window)
            .update(cx, |_, w, cx| {
                w.refresh();
                w.draw(cx).clear();
            })
            .unwrap();
        assert!(
            view.frame_stats().complete,
            "prepared view streamed on first draw"
        );
        assert_eq!(view.frame_stats().items, count);
        let mut samples = Vec::new();
        let mut elapsed = Vec::new();
        for i in 0..25 {
            window
                .update(cx, |s, _, _| {
                    if i % 5 == 0 {
                        s.0.zoom(point(px(430.), px(260.)), 1.08);
                    } else {
                        s.0.pan([4., -2.]);
                    }
                })
                .unwrap();
            let before = view.frame_stats().frames;
            let start = Instant::now();
            loop {
                AnyWindowHandle::from(window)
                    .update(cx, |_, w, cx| {
                        w.refresh();
                        w.draw(cx).clear();
                    })
                    .unwrap();
                let stats = view.frame_stats();
                assert!(stats.frames > before);
                if stats.complete {
                    assert_eq!(stats.items, count);
                    samples.push(stats.paint_time);
                    elapsed.push(start.elapsed());
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
        }
        samples.sort();
        elapsed.sort();
        eprintln!(
            "Time to complete headless draw p50 {:?}, p95 {:?}",
            elapsed[12], elapsed[23]
        );
        eprintln!("CPU paint p50 {:?}, p95 {:?}", samples[12], samples[23]);
        window.update(cx, |_, w, _| w.remove_window()).unwrap();
        cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn a_changed_scene_is_the_same_as_a_new_one() {
    let dot = |id: u64, x: f64| Item { id, layer: 0, color: 1, shape: Shape::Circle([x, 0.], 1., 0.) };
    let like = |scene: &Scene| {
        let whole = Scene::new(scene.items().to_vec());
        assert!(scene.boxes() == whole.boxes() && scene.bounds == whole.bounds);
    };
    let first = Scene::new((0..3000).map(|i| dot(i, i as f64)).collect());
    let mut shown = first.clone();
    let key = |scene: &Scene, run: usize| Arc::as_ptr(&scene.revisions[run].key);
    let keys: Vec<_> = (0..3).map(|run| key(&shown, run)).collect();
    // The last one was the edge: the bounds shrink. The first says nothing new.
    let second = first.patched(vec![(0, dot(0, 0.)), (2999, dot(2999, 5.))], None);
    like(&second);
    assert_eq!(second.dirty[..], [2999]);
    shown.refresh_from(second.clone());
    assert!(shown.items() == second.items() && shown.bounds == second.bounds);
    assert_eq!([0, 1].map(|run| key(&shown, run)), keys[..2]);
    assert!(key(&shown, 2) != keys[2]);
    // Nobody has the first any more, so its memory is taken, with what the second changed put right.
    let memory = first.items.as_ptr();
    let third = second.patched(vec![(7, dot(7, 9000.))], Some(first));
    like(&third);
    assert_eq!(third.items.as_ptr(), memory);
    assert!(third.items()[2999] == dot(2999, 5.) && third.items()[7] == dot(7, 9000.));
    // The second is still on show and stays as it is.
    let fourth = third.patched(vec![(8, dot(8, 1.))], Some(second.clone()));
    like(&fourth);
    assert!(fourth.items.as_ptr() != second.items.as_ptr() && shown.items() == second.items());
    // A list that is not the next after what is shown is compared, not trusted.
    shown.refresh_from(fourth.clone());
    assert!(shown.items() == fourth.items() && shown.bounds == fourth.bounds);
    shown.apply_delta(&[], vec![dot(3, 2.)]);
    let fifth = fourth.patched(vec![(9, dot(9, 1.))], None);
    shown.refresh_from(fifth.clone());
    assert!(shown.items() == fifth.items());
}

#[test]
fn an_item_of_another_class_is_drawn_anew() {
    let dots = |n: u64| (0..n).map(|id| Item { id, layer: 0, color: 1, shape: Shape::Circle([id as f64, 0.], 1., 0.) }).collect::<Vec<_>>();
    let classes = |n: usize, text: usize| -> Arc<[u16]> { (0..n).map(|i| if i == text { class::TEXT } else { class::VALUES }).collect() };
    let keys = |scene: &Scene| scene.revisions.iter().map(|run| Arc::as_ptr(&run.key)).collect::<Vec<_>>();
    let differ = |a: &[*const ()], b: &[*const ()]| a.iter().zip(b).map(|(a, b)| a != b).collect::<Vec<_>>();
    let mut first = Scene::new(dots(3000));
    first.classes = classes(3000, 5);
    let mut shown = first.clone();
    // Changed in place, with the same shapes.
    let old = shown.clone();
    let mut next = first.patched(vec![], None);
    next.classes = classes(3000, 2999);
    shown.refresh_from(next);
    assert_eq!(differ(&keys(&old), &keys(&shown)), [true, false, true]);
    // A list made anew, with the same shapes.
    let old = shown.clone();
    let mut next = Scene::new(dots(3000));
    next.classes = classes(3000, 1500);
    shown.refresh_from(next);
    assert_eq!(differ(&keys(&old), &keys(&shown)), [false, true, true]);
    // And with one more at the end.
    let old = shown.clone();
    let mut next = Scene::new(dots(3001));
    next.classes = classes(3001, 0);
    shown.refresh_from(next);
    assert_eq!(differ(&keys(&old), &keys(&shown))[..2], [true, true]);
    // The same classes in another list change nothing.
    let old = shown.clone();
    let mut next = Scene::new(dots(3001));
    next.classes = classes(3001, 0);
    shown.refresh_from(next);
    assert_eq!(keys(&old), keys(&shown));
}
