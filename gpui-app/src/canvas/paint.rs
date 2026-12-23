use super::{Rect, Scene, Viewport, XY};
use gpui::{Path, Pixels, Point, Window, point, px, rgba};

fn screen([x, y]: XY) -> Point<Pixels> {
    point(px(x as f32), px(y as f32))
}

/// Batches consecutive same-colour convex shapes without a Lyon tessellation
/// per wire, glyph or grid dot. Preserve painter order across colour changes.
#[derive(Default, Debug)]
struct Batch {
    capture: Option<image::RgbImage>,
    paths: Vec<(Path<Pixels>, u32)>,
    color: u32,
    path: Option<Path<Pixels>>,
}

impl Batch {
    fn flush(&mut self) {
        if let Some(path) = self.path.take() {
            self.paths.push((path, self.color));
        }
    }
    fn convex(&mut self, color: u32, vertices: &[XY]) {
        if let Some(surface) = self.capture.as_mut() {
            raster_polygon(surface, vertices, color);
            return;
        }
        if color != self.color {
            self.flush();
            self.color = color;
        }
        let a = screen(vertices[0]);
        let path = self.path.get_or_insert_with(|| Path::new(a));
        let st = point(0., 1.);
        let mut b = screen(vertices[1]);
        for &p in &vertices[2..] {
            let c = screen(p);
            path.push_triangle((a, b, c), (st, st, st));
            b = c;
        }
    }
    fn rect(&mut self, color: u32, [x, y, r, b]: Rect) {
        self.convex(color, &[[x, y], [r, y], [r, b], [x, b]]);
    }
    fn line(&mut self, color: u32, [x, y]: XY, [r, b]: XY, width: f64) {
        let (dx, dy) = (r - x, b - y);
        let len = dx.hypot(dy);
        if len < 1e-8 {
            return;
        }
        let k = 0.5 * width / len;
        let (u, v) = (-dy * k, dx * k);
        self.convex(
            color,
            &[
                [x + u, y + v],
                [x - u, y - v],
                [r - u, b - v],
                [r + u, b + v],
            ],
        );
    }
    fn grid(&mut self, view: &Viewport, [x, y, w, h]: Rect) {
        let Some(step) = view.grid_step() else { return };
        let [ox, oy] = view.transform().offset;
        let first = |a: f64, o: f64| a + (o - a).rem_euclid(step);
        let mut i = first(x, ox);
        let j0 = first(y, oy);
        let color = 0x394654ff;
        if view.lines {
            let mut j = j0;
            while j < y + h {
                self.rect(0x202b36ff, [x, j.floor(), x + w, j.floor() + 1.]);
                j += step;
            }
        }
        while i < x + w {
            let a = i.floor();
            if view.lines {
                self.rect(0x202b36ff, [a, y, a + 1., y + h]);
            } else {
                let mut j = j0;
                while j < y + h {
                    let b = j.floor();
                    self.rect(color, [a, b, a + 1.25, b + 1.25]);
                    j += step;
                }
            }
            i += step;
        }
    }
}

const MARGIN: f64 = 112.;
pub(super) const CHUNK: usize = 1024;

#[derive(Debug)]
struct Mesh {
    transform: Transform,
    size: XY,
    chunks: Vec<std::sync::Arc<Batch>>,
}

impl Mesh {
    fn placement(&self, t: Transform) -> (f64, XY) {
        let z = t.scale / self.transform.scale;
        (
            z,
            std::array::from_fn(|i| t.offset[i] - self.transform.offset[i] * z),
        )
    }
    fn covers(&self, t: Transform, [x, y, w, h]: Rect) -> bool {
        let (z, [a, b]) = self.placement(t);
        z == 1.
            && a - MARGIN <= x
            && b - MARGIN <= y
            && a + self.size[0] + MARGIN >= x + w
            && b + self.size[1] + MARGIN >= y + h
    }
    fn paint(&self, w: &mut Window, t: Transform) {
        let (zoom, delta) = self.placement(t);
        for (path, color) in self.chunks.iter().flat_map(|c| &c.paths) {
            w.paint_path_zoomed(path, screen(delta), zoom as f32, rgba(*color));
        }
    }
}

#[derive(Debug)]
pub(super) struct Cache {
    scene: Scene,
    mesh: Mesh,
    previous: Option<Mesh>,
    stream: Option<Stream>,
    failed: bool,
}

impl Cache {
    fn matches(&self, scene: &Scene) -> bool {
        self.same_source(scene) && std::sync::Arc::ptr_eq(&scene.revisions, &self.scene.revisions)
    }
    fn same_source(&self, scene: &Scene) -> bool {
        std::sync::Arc::ptr_eq(&scene.document, &self.scene.document)
            && scene.hidden == self.scene.hidden
            && scene.colors == self.scene.colors
    }
    /// Only reuse geometry when its projection, clipping and style are
    /// unchanged. The active cache retains its revision keys until lookup
    /// finishes, so raw pointer identity here never outlives the Arc.
    fn reuse(&self, scene: &Scene) -> Vec<Option<std::sync::Arc<Batch>>> {
        let mut available: std::collections::HashMap<_, _> = self
            .scene
            .revisions
            .iter()
            .zip(&self.mesh.chunks)
            .map(|(run, batch)| (std::sync::Arc::as_ptr(&run.key), batch))
            .collect();
        scene
            .revisions
            .iter()
            .map(|run| available.remove(&std::sync::Arc::as_ptr(&run.key)).cloned())
            .collect()
    }

    fn receive(&mut self) {
        if let Some(stream) = &mut self.stream {
            loop {
                use std::sync::mpsc::TryRecvError;
                let (index, chunk) = match stream.rx.try_recv() {
                    Ok(message) => message,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.failed = true;
                        self.stream = None;
                        eprintln!("Canvas worker stopped before completing the scene");
                        break;
                    }
                };
                self.mesh.chunks[index] = chunk;
                stream.remaining -= 1;
                if stream.remaining == 0 {
                    self.stream = None;
                    self.previous = None;
                    break;
                }
            }
        }
    }
}

impl Batch {
    fn paint(&self, w: &mut Window, delta: XY) {
        for (path, color) in &self.paths {
            w.paint_path_at(path, screen(delta), rgba(*color));
        }
    }
}

fn chunk(scene: &Scene, t: Transform, size: XY, range: std::ops::Range<usize>) -> Batch {
    let (start, end) = (range.start, range.end);
    let mut paths = Batch::default();
    geometry(
        &mut paths,
        scene,
        t,
        [-MARGIN, -MARGIN, size[0] + MARGIN, size[1] + MARGIN],
        scene.items[start..end]
            .iter()
            .zip(scene.boxes[start..end].iter().copied()),
    );
    paths.flush();
    paths
}

use std::sync::{Arc, Mutex};

#[derive(Debug)]
struct Stream {
    started: std::time::Instant,
    // Dropping this queue cancels pending work at the next job boundary.
    _jobs: Arc<Mutex<Vec<(usize, std::ops::Range<usize>)>>>,
    rx: std::sync::mpsc::Receiver<(usize, Arc<Batch>)>,
    remaining: usize,
}

/// A pour can have many more vertices than an entire run of tracks. Split
/// those runs by vertex count without changing the revision cache boundaries.
#[derive(Default)]
struct Parts {
    batches: Vec<(usize, Batch)>,
    remaining: usize,
}

impl Parts {
    fn finish(&mut self, start: usize, batch: Batch) -> Option<Batch> {
        self.remaining -= 1;
        if self.remaining == 0 && self.batches.is_empty() {
            return Some(batch);
        }
        self.batches.push((start, batch));
        if self.remaining != 0 {
            return None;
        }
        self.batches.sort_unstable_by_key(|p| p.0);
        let paths = self.batches.drain(..).flat_map(|(_, b)| b.paths).collect();
        Some(Batch {
            paths,
            ..Batch::default()
        })
    }
}

fn stream_mesh(
    executor: Option<&gpui::BackgroundExecutor>,
    scene: Scene,
    mesh: &mut Mesh,
    mut reuse: Vec<Option<Arc<Batch>>>,
) -> Stream {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut jobs = Vec::new();
    let mut remaining = 0;
    let mut parts = Vec::new();
    let empty = Arc::new(Batch::default());
    reuse.resize(scene.revisions.len(), None);
    for (i, (run, cached)) in scene.revisions.iter().zip(reuse).enumerate() {
        let mut part = Parts::default();
        if let Some(batch) = cached {
            mesh.chunks.push(batch);
        } else {
            mesh.chunks.push(empty.clone());
            remaining += 1;
            let mut start = run.range.start;
            let mut points = 0;
            for j in run.range.clone() {
                if let Shape::Polygon(v, _) = &scene.items[j].shape {
                    points += v.len();
                }
                if points >= 8192 || j + 1 == run.range.end {
                    jobs.push((points, i, start..j + 1));
                    part.remaining += 1;
                    start = j + 1;
                    points = 0;
                }
            }
        }
        parts.push(Mutex::new(part));
    }
    // Start the largest pours first to reduce the tail. Each completed
    // run has its own slot, so foreground items can appear independently.
    jobs.sort_by_key(|job| job.0);
    let workers = executor
        .map_or_else(
            || std::thread::available_parallelism().map_or(1, usize::from),
            |pool| pool.num_cpus(),
        )
        .clamp(1, 8)
        .min(jobs.len());
    let pending = Arc::new(Mutex::new(
        jobs.into_iter()
            .map(|(_, i, range)| (i, range))
            .collect::<Vec<_>>(),
    ));
    let queue = Arc::downgrade(&pending);
    let parts = Arc::new(parts);
    let scene = Arc::new(scene);
    let (t, size) = (mesh.transform, mesh.size);
    let worker = move || {
        loop {
            let Some((i, range)) = queue.upgrade().and_then(|q| q.lock().unwrap().pop()) else {
                break;
            };
            let start = range.start;
            let batch = chunk(&scene, t, size, range);
            if let Some(batch) = parts[i].lock().unwrap().finish(start, batch) {
                if tx.send((i, Arc::new(batch))).is_err() {
                    break;
                }
            }
        }
    };
    if let Some(pool) = executor {
        for _ in 0..workers {
            let work = worker.clone();
            pool.spawn(async move { work() }).detach();
        }
    } else {
        // Loading has no GPUI runtime. Count the reading thread as a worker
        // and keep draining the queue even if a helper cannot be started.
        std::thread::scope(|scope| {
            for _ in 1..workers {
                if std::thread::Builder::new()
                    .spawn_scoped(scope, &worker)
                    .is_err()
                {
                    break;
                }
            }
            worker();
        });
    }
    Stream {
        started: std::time::Instant::now(),
        _jobs: pending,
        rx,
        remaining,
    }
}

fn tessellate(
    scene: &Scene,
    t: Transform,
    size: XY,
    reuse: Vec<Option<std::sync::Arc<Batch>>>,
    mut emit: impl FnMut(std::sync::Arc<Batch>, bool) -> bool,
) {
    let mut reuse = reuse.into_iter();
    for run in scene.revisions.iter() {
        let paths = reuse
            .next()
            .flatten()
            .unwrap_or_else(|| std::sync::Arc::new(chunk(scene, t, size, run.range.clone())));
        if !emit(paths, run.range.end == scene.items.len()) {
            break;
        }
    }
}

/// A fitted mesh prepared on a document reader. No window or GPUI entity
/// crosses threads. Only the scene revision keys and style are retained.
#[derive(Debug)]
pub struct Prepared {
    frame: Rect,
    bounds: Rect,
    cache: Cache,
}

/// Build the initial display list on a worker thread. The frame uses logical
/// window coordinates [left, top, width, height]. The first paint validates
/// the actual layout, document, revisions and layer state before reuse.
pub fn prepare(scene: &Scene, frame: Rect) -> Prepared {
    let mut view = Viewport::default();
    let bounds = scene.bounds();
    view.measure(frame);
    view.fit(bounds);
    ensure_mesh(None, &view, scene, frame);
    let cache = view.cache.take().expect("mesh initialized");
    debug_assert!(cache.stream.is_none() && !cache.failed);
    Prepared {
        frame,
        bounds,
        cache,
    }
}

impl Viewport {
    /// Install a worker's fitted view for a newly opened document.
    pub fn adopt(&mut self, prepared: Prepared) {
        self.measure(prepared.frame);
        self.fit(prepared.bounds);
        self.stats.set(Default::default());
        self.cache.replace(Some(prepared.cache));
    }
}

fn ensure_mesh(
    executor: Option<&gpui::BackgroundExecutor>,
    view: &Viewport,
    scene: &Scene,
    frame: Rect,
) {
    let t = view.transform();
    let [x, y, width, height] = frame;
    let mut slot = view.cache.borrow_mut();
    if let Some(c) = slot.as_mut() {
        c.receive();
    }
    if !slot
        .as_ref()
        .is_some_and(|c| c.matches(scene) && c.mesh.covers(t, frame))
    {
        let mut transform = Transform {
            scale: t.scale,
            offset: [t.offset[0] - x, t.offset[1] - y],
        };
        let mut size = [width, height];
        let mut reuse = Vec::new();
        let previous = slot.take().filter(|c| c.same_source(scene)).and_then(|c| {
            if !c.failed && c.stream.is_none() && c.mesh.covers(t, frame) {
                transform = c.mesh.transform;
                size = c.mesh.size;
                reuse = c.reuse(scene);
            }
            if c.stream.is_none() {
                Some(c.mesh)
            } else {
                c.previous
            }
        });
        let dirty = if reuse.is_empty() {
            scene.items.len()
        } else {
            scene
                .revisions
                .iter()
                .zip(&reuse)
                .filter(|(_, batch)| batch.is_none())
                .map(|(run, _)| run.range.len())
                .sum()
        };
        let mut mesh = Mesh {
            transform,
            size,
            chunks: Vec::new(),
        };
        let base = Scene {
            document: scene.document.clone(),
            revisions: scene.revisions.clone(),
            items: scene.items.clone(),
            boxes: scene.boxes.clone(),
            bounds: scene.bounds,
            hidden: scene.hidden.clone(),
            colors: scene.colors.clone(),
            ..Scene::default()
        };
        let stream = if dirty > CHUNK {
            Some(stream_mesh(executor, base.clone(), &mut mesh, reuse))
        } else {
            tessellate(&base, transform, size, reuse, |paths, _| {
                mesh.chunks.push(paths);
                true
            });
            None
        };
        // Cache identity and colour state only. Retaining coordinates here
        // would force a deep clone on each Arc::make_mut during live edits.
        *slot = Some(Cache {
            scene: Scene {
                document: base.document,
                revisions: base.revisions,
                hidden: base.hidden,
                colors: base.colors,
                ..Scene::default()
            },
            mesh,
            previous: previous.filter(|_| stream.is_some()),
            stream,
            failed: false,
        });
    }
    let cache = slot.as_mut().unwrap();
    cache.receive();
}

pub(super) fn draw(w: &mut Window, cx: &gpui::App, view: &Viewport, scene: &Scene, frame: Rect) {
    let start = std::time::Instant::now();
    let mut batch = Batch::default();
    batch.grid(view, frame);
    batch.flush();
    batch.paint(w, [0.; 2]);
    batch.paths.clear();
    let t = view.transform();
    let [x, y, width, height] = frame;
    ensure_mesh(Some(cx.background_executor()), view, scene, frame);
    let slot = view.cache.borrow();
    let cache = slot.as_ref().unwrap();
    if cache.stream.is_some() {
        w.request_animation_frame();
    }
    // Avoid submitting a nearly full mesh twice on consecutive frames.
    // Keep the previous picture during edits, but allow progressive display
    // on slow opens after the typical board's first-frame budget.
    if let Some(previous) = &cache.previous {
        previous.paint(w, t);
    } else if cache
        .stream
        .as_ref()
        .is_none_or(|s| s.started.elapsed().as_millis() >= 50)
    {
        cache.mesh.paint(w, t);
    }

    overlays(&mut batch, scene, t, frame);
    if let Some(cursor) = view.cursor {
        let [a, b] = t.project(view.snap(cursor)).map(f64::floor);
        batch.rect(0xcbf1ffa0, [x, b, x + width, b + 1.]);
        batch.rect(0xcbf1ffa0, [a, y, a + 1., y + height]);
    }
    batch.flush();
    batch.paint(w, [0.; 2]);
    let submitted = std::time::Instant::now();
    let last = view.stats.get();
    let frame = last.frames + 1;
    view.stats.set(super::FrameStats {
        submitted: Some(submitted),
        paint_time: submitted - start,
        complete: cache.stream.is_none() && !cache.failed,
        frames: frame,
        items: scene.items.len(),
        ..last
    });
    let stats = std::rc::Rc::downgrade(&view.stats);
    w.after_present(move |_, _| {
        if let Some(stats) = stats.upgrade() {
            let presented = std::time::Instant::now();
            let mut latest = stats.get();
            if std::env::var_os("KB_PROFILE_GPU").is_some() {
                eprintln!(
                    "canvas frame {frame} complete={} paint={:?} present={:?}",
                    latest.complete,
                    submitted - start,
                    presented - submitted
                );
            }
            latest.record_present(frame, presented);
            stats.set(latest);
        }
    });
}

fn overlays(batch: &mut Batch, scene: &Scene, t: Transform, [x, y, width, height]: Rect) {
    let badges = super::presence::layout(&scene.presence, t, [x, y, width, height]);
    for badge in &badges {
        let [a, b, r, d] = badge.region;
        let color = (badge.color & 0xffffff00) | if badge.active { 0xdb } else { 0xa0 };
        let step = if badge.active { f64::INFINITY } else { 10. };
        // Clip each edge before dashing. Only draw true boundaries, even
        // when a high zoom puts the other corners far outside the viewport.
        for row in [b, d] {
            if row < y || row > y + height {
                continue;
            }
            let mut left = a.max(x);
            while left < r.min(x + width) {
                let end = if badge.active { r } else { left + 6. };
                batch.rect(color, [left, row, end.min(r).min(x + width), row + 1.5]);
                left += step;
            }
        }
        for col in [a, r] {
            if col < x || col > x + width {
                continue;
            }
            let mut top = b.max(y);
            while top < d.min(y + height) {
                let end = if badge.active { d } else { top + 6. };
                batch.rect(color, [col, top, col + 1.5, end.min(d).min(y + height)]);
                top += step;
            }
        }
    }
    // Selection and highlight changes must not invalidate board geometry.
    if !scene.selected.is_empty() || !scene.highlighted.is_empty() {
        geometry(
            batch,
            scene,
            t,
            [x, y, x + width, y + height],
            scene
                .items
                .iter()
                .zip(scene.boxes.iter().copied())
                .filter(|(item, _)| {
                    scene.selected.contains(&item.id) || scene.highlighted.contains(&item.id)
                }),
        );
    }
    geometry(
        batch,
        scene,
        t,
        [x, y, x + width, y + height],
        scene.overlay.iter().map(|i| (i, i.bounds())),
    );
    for badge in badges {
        let [a, b, r, d] = badge.rect;
        batch.rect(0x111c29f8, badge.rect);
        batch.rect(badge.color, [a, b, a + 2., d]);
        if badge.active {
            batch.disk(badge.color, [a + 9., b + 10.], 3.);
        } else {
            batch.arc(badge.color, [a + 9., b + 10.], 3., 0., 360., 1.);
        }
        batch.text(
            badge.color,
            [(a + r + 10.) * 0.5, b + 10.],
            &badge.label,
            9.,
            0.,
        );
    }
    for marker in &scene.markers {
        let [a, b] = t.project(marker.at);
        if a < x - 10. || a > x + width + 10. || b < y - 10. || b > y + height + 10. {
            continue;
        }
        batch.arc(0x10161eff, [a, b], 7., 0., 360., 4.);
        batch.arc(marker.color, [a, b], 7., 0., 360., 2.);
        batch.disk(marker.color, [a, b], 2.);
    }
}

use super::{Shape, view::Transform};
use std::f64::consts::{PI, TAU};

fn rotate([x, y]: XY, (s, c): (f64, f64), [a, b]: XY) -> XY {
    [a + c * x - s * y, b + s * x + c * y]
}
fn segments(r: f64) -> usize {
    // Keep chord sagitta below about a quarter pixel at ordinary zoom.
    ((PI * (2. * r).sqrt()).ceil() as usize).clamp(12, 2048)
}
impl Batch {
    fn disk(&mut self, color: u32, [x, y]: XY, r: f64) {
        let n = segments(r);
        let mut a = [x + r, y];
        for i in 1..=n {
            let (s, c) = (TAU * i as f64 / n as f64).sin_cos();
            let b = [x + c * r, y + s * r];
            self.convex(color, &[[x, y], a, b]);
            a = b;
        }
    }
    fn stroke(&mut self, color: u32, a: XY, b: XY, width: f64) {
        self.line(color, a, b, width);
        if width > 1.5 {
            self.disk(color, a, width * 0.5);
            self.disk(color, b, width * 0.5);
        }
    }
    fn arc(&mut self, color: u32, [x, y]: XY, r: f64, start: f64, sweep: f64, width: f64) {
        let n = ((segments(r) as f64 * sweep.abs() / 360.).ceil() as usize).clamp(1, 2048);
        let inner = (r - width * 0.5).max(0.);
        let outer = r + width * 0.5;
        let mut last = None;
        for i in 0..=n {
            let (s, c) = (-(start + sweep * i as f64 / n as f64))
                .to_radians()
                .sin_cos();
            let at = |d: f64| [x + d * c, y + d * s];
            let (a, b) = (at(inner), at(outer));
            if let Some((p, q)) = last {
                self.convex(color, &[p, q, b, a]);
            }
            if (i == 0 || i == n) && sweep.abs() < 360. && width > 1.5 {
                self.disk(color, at(r), width * 0.5);
            }
            last = Some((a, b));
        }
    }
    fn pad(&mut self, color: u32, p: XY, [w, h]: XY, angle: f64, r: f64) {
        let rot = (-angle).to_radians().sin_cos();
        let r = r.min(w * 0.5).min(h * 0.5).max(0.);
        let n = if r > 0. { segments(r).div_ceil(4) } else { 1 };
        let mut points = Vec::with_capacity((n + 1) * 4);
        for (i, (sx, sy)) in [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)]
            .into_iter()
            .enumerate()
        {
            for j in 0..=n {
                let (s, c) = ((i as f64 + j as f64 / n as f64) * PI * 0.5).sin_cos();
                points.push(rotate(
                    [sx * (w * 0.5 - r) + c * r, sy * (h * 0.5 - r) + s * r],
                    rot,
                    p,
                ));
                if r == 0. {
                    break;
                }
            }
        }
        self.convex(color, &points);
    }
    fn text(&mut self, color: u32, p: XY, text: &str, h: f64, angle: f64) {
        if h < 1.5 {
            return;
        }
        let rot = (-angle).to_radians().sin_cos();
        let mut x = -text_width(text) * 0.5;
        for glyph in text.chars().map(glyph) {
            let mut prev = None;
            for pair in glyph[2..].chunks_exact(2) {
                if pair == b" R" {
                    prev = None;
                    continue;
                }
                let dx = (pair[0] as f64 - glyph[0] as f64) / 21.;
                let dy = (pair[1] as f64 - 90.) / 21. + 0.5;
                let q = rotate([(x + dx) * h, dy * h], rot, p);
                if let Some(a) = prev {
                    self.stroke(color, a, q, (h / 7.).max(0.8));
                }
                prev = Some(q);
            }
            x += advance(glyph);
        }
    }
}

fn geometry<'a>(
    batch: &mut Batch,
    scene: &Scene,
    t: Transform,
    [x, y, r, b]: Rect,
    items: impl Iterator<Item = (&'a super::Item, Rect)>,
) {
    let s = t.scale;
    let width = |w: f64| (w * s).max(0.85);
    for (item, [l, u, h, v]) in items {
        if scene.hidden.contains(&item.layer) {
            continue;
        }
        let [x0, y0] = t.project([l, u]);
        let [x1, y1] = t.project([h, v]);
        if x0 > r + 1. || x1 < x - 1. || y0 > b + 1. || y1 < y - 1. {
            continue;
        }
        let color = if scene.selected.contains(&item.id) {
            0xffe26aff
        } else if scene.highlighted.contains(&item.id) {
            0x48fff3ff
        } else {
            scene.colors.get(&item.layer).copied().unwrap_or(item.color)
        };
        match &item.shape {
            Shape::Line(a, b, w) => batch.stroke(color, t.project(*a), t.project(*b), width(*w)),
            Shape::Circle(p, r, w) => {
                if *w <= 0. {
                    batch.disk(color, t.project(*p), r * s)
                } else {
                    batch.arc(color, t.project(*p), r * s, 0., 360., width(*w))
                }
            }
            Shape::Arc(p, r, a, d, w) => batch.arc(color, t.project(*p), r * s, *a, *d, width(*w)),
            Shape::Rect(p, size, angle, r) => {
                batch.pad(color, t.project(*p), size.map(|a| a * s), *angle, r * s)
            }
            Shape::Text(p, text, h, a) => batch.text(color, t.project(*p), text, h * s, *a),
            Shape::Polygon(v, w) => {
                if v.len() < 2 {
                    continue;
                }
                if *w > 0. {
                    let mut prev = t.project(*v.last().unwrap());
                    for &pt in v {
                        let q = t.project(pt);
                        batch.stroke(color, prev, q, width(*w));
                        prev = q;
                    }
                } else {
                    batch.flush();
                    if let Some(surface) = batch.capture.as_mut() {
                        let pts: Vec<_> = v.iter().map(|&p| t.project(p)).collect();
                        raster_polygon(surface, &pts, color);
                        continue;
                    }
                    let mut pb = gpui::PathBuilder::fill();
                    pb.move_to(screen(t.project(v[0])));
                    for &pt in &v[1..] {
                        pb.line_to(screen(t.project(pt)));
                    }
                    pb.close();
                    if let Ok(path) = pb.build() {
                        batch.paths.push((path, color));
                    }
                }
            }
        }
    }
}

fn glyph(c: char) -> &'static [u8] {
    GLYPHS
        .get((c as usize).wrapping_sub(32))
        .unwrap_or(&GLYPHS[31])
        .as_bytes()
}
fn advance(g: &[u8]) -> f64 {
    (g[1] as f64 - g[0] as f64) / 21.
}
pub fn text_width(text: &str) -> f64 {
    text.chars().map(glyph).map(advance).sum()
}

#[test]
fn newstroke_metrics() {
    assert!(GLYPHS.iter().all(|s| s.len() >= 2 && s.len() % 2 == 0));
    assert_eq!(glyph(' '), b"JZ");
    assert_ne!(glyph('Ω'), glyph('?'));
    assert!(text_width("R101") > 3.);
}
// U+0020..U+04FF from KiCad common/newstroke_font.cpp (non-CJK subset).
/*
 * newstroke_font.cpp - definitions for automatically converted font
 *
 * This program source code file is part of KiCad, a free EDA CAD application.
 *
 * Copyright (C) 2010 vladimir uryvaev <vovanius@bk.ru>
 * Copyright The KiCad Developers, see AUTHORS.txt for contributors.
 *
 * This program is free software; you can redistribute it and/or
 * modify it under the terms of the GNU General Public License
 * as published by the Free Software Foundation; either version 2
 * of the License, or (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program.  If not, see <https://www.gnu.org/licenses/>.
 */
#[rustfmt::skip]
const GLYPHS:&[&str]=&[
    "JZ",
    "MWRYSZR[QZRYR[ RRSQGRFSGRSRF",
    "JZNFNJ RVFVJ",
    "H]LM[M RRDL_ RS_YD RYVJV",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG RRCR^",
    "F^J[ZF RMFOGPIOKMLKKJIKGMF RYZZXYVWUUVTXUZW[YZ",
    "E_[[Z[XZUWPQNNMKMINGPFQFSGTITJSLRMLQKRJTJWKYLZN[Q[SZTYWUXRXP",
    "MWSFQJ",
    "KYVcUbS_R]QZPUPQQLRISGUDVC",
    "KYNcObQ_R]SZTUTQSLRIQGODNC",
    "JZMIRKWI ROORKUO RRFRK",
    "E_JSZS RR[RK",
    "MWSZS[R]Q^",
    "E_JSZS",
    "MWRYSZR[QZRYR[",
    "G][EI`",
    "H\\QFSFUGVHWJXNXSWWVYUZS[Q[OZNYMWLSLNMJNHOGQF",
    "H\\X[L[ RR[RFPINKLL",
    "H\\LHMGOFTFVGWHXJXLWOK[X[",
    "H\\KFXFQNTNVOWPXRXWWYVZT[N[LZKY",
    "H\\VMV[ RQELTYT",
    "H\\WFMFLPMOONTNVOWPXRXWWYVZT[O[MZLY",
    "H\\VFRFPGOHMKLOLWMYNZP[T[VZWYXWXRWPVOTNPNNOMPLR",
    "H\\KFYFP[",
    "H\\PONNMMLKLJMHNGPFTFVGWHXJXKWMVNTOPONPMQLSLWMYNZP[T[VZWYXWXSWQVPTO",
    "H\\N[R[TZUYWVXRXJWHVGTFPFNGMHLJLOMQNRPSTSVRWQXO",
    "MWRYSZR[QZRYR[ RRNSORPQORNRP",
    "MWSZS[R]Q^ RRNSORPQORNRP",
    "E_ZMJSZY",
    "E_JPZP RZVJV",
    "E_JMZSJY",
    "I[QYRZQ[PZQYQ[ RMGOFTFVGWIWKVMUNSORPQRQS",
    "D_VQUPSOQOOPNQMSMUNWOXQYSYUXVW RVOVWWXXXZW[U[PYMVKRJNKKMIPHTIXK[N]R^V]Y[",
    "I[MUWU RK[RFY[",
    "G\\SPVQWRXTXWWYVZT[L[LFSFUGVHWJWLVNUOSPLP",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH",
    "G\\L[LFQFTGVIWKXOXRWVVXTZQ[L[",
    "H[MPTP RW[M[MFWF",
    "HZTPMP RM[MFWF",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR",
    "G]L[LF RLPXP RX[XF",
    "MWR[RF",
    "JZUFUUTXRZO[M[",
    "G\\L[LF RX[OO RXFLR",
    "HYW[M[MF",
    "F^K[KFRUYFY[",
    "G]L[LFX[XF",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "G\\L[LFTFVGWHXJXMWOVPTQLQ",
    "G]Z]X\\VZSWQVOV RP[NZLXKTKMLINGPFTFVGXIYMYTXXVZT[P[",
    "G\\X[QQ RL[LFTFVGWHXJXMWOVPTQLQ",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG",
    "JZLFXF RR[RF",
    "G]LFLWMYNZP[T[VZWYXWXF",
    "I[KFR[YF",
    "F^IFN[RLV[[F",
    "H\\KFY[ RYFK[",
    "I[RQR[ RKFRQYF",
    "H\\KFYFK[Y[",
    "KYVbQbQDVD",
    "KYID[_",
    "KYNbSbSDND",
    "LXNHREVH",
    "JZJ]Z]",
    "NVPESH",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR",
    "H[M[MF RMNOMSMUNVOWQWWVYUZS[O[MZ",
    "HZVZT[P[NZMYLWLQMONNPMTMVN",
    "I\\W[WF RWZU[Q[OZNYMWMQNOONQMUMWN",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT",
    "MYOMWM RR[RISGUFWF",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN",
    "H[M[MF RV[VPUNSMPMNNMO",
    "MWR[RM RRFQGRHSGRFRH",
    "MWRMR_QaObNb RRFQGRHSGRFRH",
    "IZN[NF RPSV[ RVMNU",
    "MXU[SZRXRF",
    "D`I[IM RIOJNLMOMQNRPR[ RRPSNUMXMZN[P[[",
    "I\\NMN[ RNOONQMTMVNWPW[",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "H[MMMb RMNOMSMUNVOWQWWVYUZS[O[MZ",
    "I\\WMWb RWZU[Q[OZNYMWMQNOONQMUMWN",
    "KXP[PM RPQQORNTMVM",
    "J[NZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN",
    "MYOMWM RRFRXSZU[W[",
    "H[VMV[ RMMMXNZP[S[UZVY",
    "JZMMR[WM",
    "G]JMN[RQV[ZM",
    "IZL[WM RLMW[",
    "JZMMR[ RWMR[P`OaMb",
    "IZLMWML[W[",
    "KYVcUcSbR`RVQTOSQRRPRFSDUCVC",
    "H\\RbRD",
    "KYNcOcQbR`RVSTUSSRRPRFQDOCNC",
    "KZMSNRPQTSVRWQ",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "JZ",
    "MWROQNRMSNRORM RRUSaRbQaRURb",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RRJR^",
    "H[LMTM RL[W[ RO[OIPGRFUFWG",
    "H]LLOO RLYOV RVOYL RVVYY RVVTWQWOVNTNQOOQNTNVOWQWTVV",
    "F^JTZT RJMZM RRQR[ RKFRQYF",
    "MWRFRQ RRbRW",
    "I[N]P^S^U]V[UYOSNQNPONQM RVGTFQFOGNIOKUQVSVTUVSW",
    "LXNFOGNHMGNFNH RVFWGVHUGVFVH",
    "@dRCMDHGELDQEVH[M^R_W^\\[_V`Q_L\\GWDRC RVKTJPJNKLMKOKSLUNWPXTXVW",
    "KZOEQDSDUEVGVN RVMTNQNOMNKOIQHVH",
    "H\\RMLSRY RXWTSXO",
    "E_JQZQZV",
    "RR",
    "@dNXNJTJVKWMWOVQTRNR RRCMDHGELDQEVH[M^R_W^\\[_V`Q_L\\GWDRC RWXRR",
    "LXMGWG",
    "JZRFPGOIPKRLTKUITGRF",
    "E_JOZO RRWRG RZ[J[",
    "JZNAP@S@UAVCVEUGNNVN",
    "JZN@V@RESEUFVHVKUMSNPNNM",
    "NVTEQH",
    "H^MMMb RWXXZZ[ RMXNZP[T[VZWXWM",
    "F]VMV[ ROMOXNZL[ RZMMMKNJP",
    "JZRRQSRTSSRRRT",
    "MWR\\T]U_TaRbOb",
    "JZVNNN RNCPBR@RN",
    "KYQNOMNKNGOEQDSDUEVGVKUMSNQN",
    "H\\RMXSRY RLWPSLO",
    "G]KQYQ RVNNN RNCPBR@RN RUYUa RQSN]W]",
    "G]KQYQ RVNNN RNCPBR@RN RNTPSSSUTVVVXUZNaVa",
    "G]KQYQ RN@V@RESEUFVHVKUMSNPNNM RUYUa RQSN]W]",
    "I[SORNSMTNSOSM RWaUbPbNaM_M]N[OZQYRXSVSU",
    "I[MUWU RK[RFY[ RP>SA",
    "I[MUWU RK[RFY[ RT>QA",
    "I[MUWU RK[RFY[ RNAR>VA",
    "I[MUWU RK[RFY[ RMAN@P?TAV@W?",
    "I[MUWU RK[RFY[ RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "I[MUWU RK[RFY[ RRFPEOCPAR@TAUCTERF",
    "F`JURU RRPYP RH[OF\\F RRFR[\\[",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH RR\\T]U_TaRbOb",
    "H[MPTP RW[M[MFWF RP>SA",
    "H[MPTP RW[M[MFWF RT>QA",
    "H[MPTP RW[M[MFWF RNAR>VA",
    "H[MPTP RW[M[MFWF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "MWR[RF RP>SA",
    "MWR[RF RT>QA",
    "MWR[RF RNAR>VA",
    "MWR[RF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "G\\L[LFQFTGVIWKXOXRWVVXTZQ[L[ RIPQP",
    "G]L[LFX[XF RMAN@P?TAV@W?",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RP>SA",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RT>QA",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RNAR>VA",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RMAN@P?TAV@W?",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "E_LMXY RXMLY",
    "G]ZFJ[ RP[NZLXKTKMLINGPFTFVGXIYMYTXXVZT[P[",
    "G]LFLWMYNZP[T[VZWYXWXF RP>SA",
    "G]LFLWMYNZP[T[VZWYXWXF RT>QA",
    "G]LFLWMYNZP[T[VZWYXWXF RNAR>VA",
    "G]LFLWMYNZP[T[VZWYXWXF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "I[RQR[ RKFRQYF RT>QA",
    "G\\LFL[ RLKTKVLWMXOXRWTVUTVLV",
    "F]K[KJLHMGOFRFTGUHVJVMSMQNPPPQQSSTVTXUYWYXXZV[R[PZ",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RPESH",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RTEQH",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RNHREVH",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RMHNGPFTHVGWF",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RRHPGOEPCRBTCUETGRH",
    "D`INKMOMQNRP R[ZY[U[SZRXRPSNUMYM[N\\P\\RRSKSITHVHXIZK[O[QZRX",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RR\\T]U_TaRbOb",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RPESH",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RTEQH",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RNHREVH",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "MWR[RM RPESH",
    "MWR[RM RTEQH",
    "LXNHREVH RR[RM",
    "LXNFOGNHMGNFNH RVFWGVHUGVFVH RR[RM",
    "I\\SCQI RWNUMQMONNOMQMXNZP[T[VZWXWLVITGRFNE",
    "I\\NMN[ RNOONQMTMVNWPW[ RMHNGPFTHVGWF",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RPESH",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RTEQH",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RNHREVH",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RMHNGPFTHVGWF",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "E_RLSMRNQMRLRN RRXSYRZQYRXRZ RZSJS",
    "H[XMK[ RP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "H[VMV[ RMMMXNZP[S[UZVY RPESH",
    "H[VMV[ RMMMXNZP[S[UZVY RTEQH",
    "H[VMV[ RMMMXNZP[S[UZVY RNHREVH",
    "H[VMV[ RMMMXNZP[S[UZVY RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "JZMMR[ RWMR[P`OaMb RTEQH",
    "H[MFMb RMNOMSMUNVOWQWWVYUZS[O[MZ",
    "JZMMR[ RWMR[P`OaMb RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "I[MUWU RK[RFY[ RM@W@",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RMGWG",
    "I[MUWU RK[RFY[ RN>O@QASAU@V>",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RNEOGQHSHUGVE",
    "I[MUWU RK[RFY[W]V_WaYb[b",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RW[U]T_UaWbYb",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH RT>QA",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RTEQH",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH RNAR>VA",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RNHREVH",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH RR?Q@RAS@R?RA",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RRFQGRHSGRFRH",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH RN>RAV>",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RNERHVE",
    "G\\L[LFQFTGVIWKXOXRWVVXTZQ[L[ RN>RAV>",
    "IfW[WF RWZU[Q[OZNYMWMQNOONQMUMWN RbF`J",
    "G\\L[LFQFTGVIWKXOXRWVVXTZQ[L[ RIPQP",
    "I\\W[WF RWZU[Q[OZNYMWMQNOONQMUMWN RRHZH",
    "H[MPTP RW[M[MFWF RM@W@",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RMGWG",
    "H[MPTP RW[M[MFWF RN>O@QASAU@V>",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RNEOGQHSHUGVE",
    "H[MPTP RW[M[MFWF RR?Q@RAS@R?RA",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RRFQGRHSGRFRH",
    "H[MPTP RW[M[MFWF RR[P]O_PaRbTb",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RR[P]O_PaRbTb",
    "H[MPTP RW[M[MFWF RN>RAV>",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RNERHVE",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR RNAR>VA",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN RNHREVH",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR RN>O@QASAU@V>",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN RNEOGQHSHUGVE",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR RR?Q@RAS@R?RA",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN RRFQGRHSGRFRH",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR RR\\T]U_TaRbOb",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN RRGPFODPBRAUA",
    "G]L[LF RLPXP RX[XF RNAR>VA",
    "H[M[MF RV[VPUNSMPMNNMO RIAM>QA",
    "G]IJ[J RL[LF RLPXP RX[XF",
    "H[M[MF RV[VPUNSMPMNNMO RJHRH",
    "MWR[RF RMAN@P?TAV@W?",
    "MWR[RM RMHNGPFTHVGWF",
    "MWR[RF RM@W@",
    "MWR[RM RMGWG",
    "MWR[RF RN>O@QASAU@V>",
    "MWR[RM RNEOGQHSHUGVE",
    "MWR[RF RR[P]O_PaRbTb",
    "MWR[RM RR[P]O_PaRbTb",
    "MWR[RF RR?Q@RAS@R?RA",
    "MWR[RM",
    "MgR[RF RbFbUaX_Z\\[Z[",
    "MaR[RM RRFQGRHSGRFRH R\\M\\_[aYbXb R\\F[G\\H]G\\F\\H",
    "JZUFUUTXRZO[M[ RQAU>YA",
    "MWRMR_QaObNb RNHREVH",
    "G\\L[LF RX[OO RXFLR RR\\T]U_TaRbOb",
    "IZN[NF RPSV[ RVMNU RR\\T]U_TaRbOb",
    "IZNMN[ RPSV[ RVMNU",
    "HYW[M[MF RO>LA",
    "MXU[SZRXRF RTEQH",
    "HYW[M[MF RR\\T]U_TaRbOb",
    "MXU[SZRXRF RR\\T]U_TaRbOb",
    "HYW[M[MF RVHSK",
    "M^U[SZRXRF RZFXJ",
    "HYW[M[MF RUNTOUPVOUNUP",
    "M\\U[SZRXRF RYOZPYQXPYOYQ",
    "HYW[M[MF RJQPM",
    "MXU[SZRXRF ROQUM",
    "G]L[LFX[XF RT>QA",
    "I\\NMN[ RNOONQMTMVNWPW[ RTEQH",
    "G]L[LFX[XF RR\\T]U_TaRbOb",
    "I\\NMN[ RNOONQMTMVNWPW[ RR\\T]U_TaRbOb",
    "G]L[LFX[XF RN>RAV>",
    "I\\NMN[ RNOONQMTMVNWPW[ RNERHVE",
    "MjSFQJ R\\M\\[ R\\O]N_MbMdNePe[",
    "G]LFL[ RLINGPFTFVGWHXJX^W`VaTbQb",
    "I\\NMN[ RNOONQMTMVNWPW_VaTbRb",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RM@W@",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RMGWG",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RN>O@QASAU@V>",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RNEOGQHSHUGVE",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RQ>NA RX>UA",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RQENH RXEUH",
    "E`RPYP RRFR[ R\\FNFLGJIIMITJXLZN[\\[",
    "C`[ZY[U[SZRXRPSNUMYM[N\\P\\RRT RRQQOPNNMKMINHOGQGWHYIZK[N[PZQYRW",
    "G\\X[QQ RL[LFTFVGWHXJXMWOVPTQLQ RT>QA",
    "KXP[PM RPQQORNTMVM RTEQH",
    "G\\X[QQ RL[LFTFVGWHXJXMWOVPTQLQ RR\\T]U_TaRbOb",
    "KXP[PM RPQQORNTMVM RR\\T]U_TaRbOb",
    "G\\X[QQ RL[LFTFVGWHXJXMWOVPTQLQ RN>RAV>",
    "KXP[PM RPQQORNTMVM RNERHVE",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG RT>QA",
    "J[NZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN RTEQH",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG RNAR>VA",
    "J[NZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN RNHREVH",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG RR\\T]U_TaRbOb",
    "J[NZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN RR\\T]U_TaRbOb",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG RN>RAV>",
    "J[NZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN RNERHVE",
    "JZLFXF RR[RF RR\\T]U_TaRbOb",
    "MYOMWM RRFRXSZU[W[ RR\\T]U_TaRbOb",
    "JZLFXF RR[RF RN>RAV>",
    "M[OMWM RYFXI RRFRXSZU[W[",
    "JZLFXF RR[RF RNQVQ",
    "MYOMWM RRFRXSZU[W[ ROSUS",
    "G]LFLWMYNZP[T[VZWYXWXF RMAN@P?TAV@W?",
    "H[VMV[ RMMMXNZP[S[UZVY RMHNGPFTHVGWF",
    "G]LFLWMYNZP[T[VZWYXWXF RM@W@",
    "H[VMV[ RMMMXNZP[S[UZVY RMGWG",
    "G]LFLWMYNZP[T[VZWYXWXF RN>O@QASAU@V>",
    "H[VMV[ RMMMXNZP[S[UZVY RNEOGQHSHUGVE",
    "G]LFLWMYNZP[T[VZWYXWXF RRAP@O>P<R;T<U>T@RA",
    "H[VMV[ RMMMXNZP[S[UZVY RRHPGOEPCRBTCUETGRH",
    "G]LFLWMYNZP[T[VZWYXWXF RQ>NA RX>UA",
    "H[VMV[ RMMMXNZP[S[UZVY RQENH RXEUH",
    "G]LFLWMYNZP[T[VZWYXWXF RR[P]O_PaRbTb",
    "H[VMV[ RMMMXNZP[S[UZVY RV[T]S_TaVbXb",
    "F^IFN[RLV[[F RNAR>VA",
    "G]JMN[RQV[ZM RNHREVH",
    "I[RQR[ RKFRQYF RNAR>VA",
    "JZMMR[ RWMR[P`OaMb RNHREVH",
    "JZLFXF RR[RF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "H\\KFYFK[Y[ RT>QA",
    "IZLMWML[W[ RTEQH",
    "H\\KFYFK[Y[ RR?Q@RAS@R?RA",
    "IZLMWML[W[ RRFQGRHSGRFRH",
    "H\\KFYFK[Y[ RN>RAV>",
    "IZLMWML[W[ RNERHVE",
    "MYR[RISGUFWF",
    "H[M[MF RMNOMSMUNVOWQWWVYUZS[O[MZ RJHRH",
    "C\\LFL[T[VZWYXWXTWRVQSPLP RFKFIGGIFSFUGVHWJWLVNUOSP",
    "G\\VFLFL[R[UZWXXVXSWQUORNLN",
    "H[WFMFM[ RMNOMSMUNVOWQWWVYUZS[O[MZ",
    "H]MFM[S[VZXXYVYSXQVOSNMN",
    "IZNMN[S[UZVXVUUSSRNR",
    "I^MHNGQFSFVGXIYKZOZRYVXXVZS[Q[NZMY",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH RMHKGJEKCLB",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RTMTIUGWFYF",
    "G\\L[LFQFTGVIWKXOXRWVVXTZQ[L[ RIPQP",
    "C\\FKFIGGIFQFTGVIWKXOXRWVVXTZQ[L[LF",
    "H]NFXFX[R[OZMXLVLSMQOORNXN",
    "I\\MFWFW[ RWNUMQMONNOMQMWNYOZQ[U[WZ",
    "I\\Q[T[VZWYXWXQWOVNTMQMONNOMQMWNYOZQ[T\\V]W_VaTbPbNa",
    "I\\WPPP RM[W[WFMF",
    "F^MHNGQFSFVGXIYKZOZRYVXXVZS[Q[NZLXKVJRZP",
    "G[PPTP RWGUFPFNGMHLJLLMNNOPPMQLRKTKWLYMZO[U[WZ",
    "HZTPMP RM[MFWF RM[M_LaJbHb",
    "MYOMWM RR[RISGUFWF RR[R_QaObMb",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR RMHKGJEKCLB",
    "I[KFU[U_TaRbPaO_O[YF",
    "D`I[IF RIOJNLMOMQNRPRXSZU[X[ZZ[Y\\W\\P[NZM",
    "MZRFRWSYTZV[X[",
    "MWR[RF RNPVP",
    "G_L[LF RX[OO RLRWGYF[G\\I\\K",
    "IZNMN[ RPSV[ RVMNU RNMNIOGQFSF",
    "MXU[SZRXRF RNOVO",
    "JZRMM[ RMFOFPGRMW[ RNLTH",
    "Ca\\F\\[ R\\XZZX[V[TZSYRWRF RRWQYPZN[L[JZIYHWHF",
    "G]L[LFX[XF RL[L_KaIbGb",
    "I\\NMN[ RNOONQMTMVNWPWb",
    "G]KPYP RPFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RVGXFYDXBWA",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RUNWMXKWIVH",
    "DaSGQFMFKGIIHMHTIXKZM[Q[SZUXVTVMUISGUFYF[G\\I\\b",
    "E^RNPMMMKNJOIQIWJYKZM[P[RZSYTWTQSORNTMVMXNYPYb",
    "C\\LFL[ RFKFIGGIFTFVGWHXJXMWOVPTQLQ",
    "H[MMMb RMNOMSMUNVOWQWWVYUZS[O[MZ RRMRISGUFWF",
    "G\\LFL[ RQVXb RLKTKVLWMXOXRWTVUTVLV",
    "H\\XZU[P[NZMYLWLUMSNRPQTPVOWNXLXJWHVGTFOFLG",
    "IZVZT[P[NZMXMWNUPTSTUSVQVPUNSMPMNN",
    "H[W[L[SPLFWF",
    "JYWbUbSaR_RIQGOFMGLIMKOLQKRI",
    "MYOMWM RRFRXSZU[W[W_VaTbRb",
    "HZR[RF RKKKILGNFXF",
    "MYOMWM RWFUFSGRIRXSZU[W[",
    "JZLFXF RR[RF RR[R_SaUbWb",
    "G]LFLWMYNZP[T[VZWYXWXFZE[CZAY@",
    "H[VMV[ RMMMXNZP[S[UZVY RVMXLYJXHWG",
    "F^ZFUFUJWKYMZPZUYXWZT[P[MZKXJUJPKMMKOJOFJF",
    "G]LFLWMYNZP[T[VZXXYVYIXGWF",
    "I`RQR[ RKFRQXGZF\\G]I]K",
    "J^MMR[ RMbOaP`R[VNXMZN[P[R",
    "H\\KFYFK[Y[ RNPVP",
    "IZLMWML[W[ RNTVT",
    "H\\KFXFQNTNVOWPXRXWWYVZT[N[LZKY",
    "H\\YFLFSNPNNOMPLRLWMYNZP[V[XZYY",
    "JZWMNMUVRVPWOXNZN^O`PaRbUbWa",
    "JZMMVMOTSTUUVWVXUZS[Q[O\\N^N_OaQbVb",
    "H\\LHMGOFTFVGWHXJXLWOK[X[ RNSVS",
    "H\\WFMFLPMOONTNVOWPXRXWWYVZT[O[MZLY",
    "JZVMOMNSPRSRUSVUVXUZS[P[NZ",
    "J^MZP[T[WZYXZVZSYQWOTNPNPF RLITI",
    "H[MMMb RMONNPMTMVNWPWSVUM^",
    "MWRFRb",
    "JZOFOb RUFUb",
    "MWRFRb ROWUW ROQUQ",
    "MWRYSZR[QZRYR[ RRSQGRFSGRSRF",
    "GpL[LFQFTGVIWKXOXRWVVXTZQ[L[ R_FmF_[m[ Rb>fAj>",
    "GmL[LFQFTGVIWKXOXRWVVXTZQ[L[ R_MjM_[j[ RaEeHiE",
    "ImW[WF RWZU[Q[OZNYMWMQNOONQMUMWN R_MjM_[j[ RaEeHiE",
    "HiW[M[MF RdFdUcXaZ^[\\[",
    "HcW[M[MF R^M^_]a[bZb R^F]G^H_G^F^H",
    "MbU[SZRXRF R]M]_\\aZbYb R]F\\G]H^G]F]H",
    "GmL[LFX[XF RhFhUgXeZb[`[",
    "GgL[LFX[XF RbMb_aa_b^b RbFaGbHcGbFbH",
    "IfNMN[ RNOONQMTMVNWPW[ RaMa_`a^b]b RaF`GaHbGaFaH",
    "I[MUWU RK[RFY[ RN>RAV>",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RNERHVE",
    "MWR[RF RN>RAV>",
    "MWR[RM RNERHVE",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RN>RAV>",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RNERHVE",
    "G]LFLWMYNZP[T[VZWYXWXF RN>RAV>",
    "H[VMV[ RMMMXNZP[S[UZVY RNERHVE",
    "G]LFLWMYNZP[T[VZWYXWXF RN?O@NAM@N?NA RV?W@VAU@V?VA RM;W;",
    "H[VMV[ RMMMXNZP[S[UZVY RNFOGNHMGNFNH RVFWGVHUGVFVH RM@W@",
    "G]LFLWMYNZP[T[VZWYXWXF RN?O@NAM@N?NA RV?W@VAU@V?VA RT9Q<",
    "H[VMV[ RMMMXNZP[S[UZVY RNFOGNHMGNFNH RVFWGVHUGVFVH RT>QA",
    "G]LFLWMYNZP[T[VZWYXWXF RN?O@NAM@N?NA RV?W@VAU@V?VA RN9R<V9",
    "H[VMV[ RMMMXNZP[S[UZVY RNFOGNHMGNFNH RVFWGVHUGVFVH RN>RAV>",
    "G]LFLWMYNZP[T[VZWYXWXF RN?O@NAM@N?NA RV?W@VAU@V?VA RP9S<",
    "H[VMV[ RMMMXNZP[S[UZVY RNFOGNHMGNFNH RVFWGVHUGVFVH RP>SA",
    "I[NNPMTMVNWPWXVZT[P[NZMXMVWT",
    "I[MUWU RK[RFY[ RN?O@NAM@N?NA RV?W@VAU@V?VA RM;W;",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RNFOGNHMGNFNH RVFWGVHUGVFVH RM@W@",
    "I[MUWU RK[RFY[ RR?Q@RAS@R?RA RM;W;",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RRFQGRHSGRFRH RM@W@",
    "F`JURU RRPYP RH[OF\\F RRFR[\\[ RO@Y@",
    "D`INKMOMQNRP R[ZY[U[SZRXRPSNUMYM[N\\P\\RRSKSITHVHXIZK[O[QZRX RMGWG",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR RSV[V",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN RS^[^",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR RN>RAV>",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN RNERHVE",
    "G\\L[LF RX[OO RXFLR RN>RAV>",
    "IZN[NF RPSV[ RVMNU RJANDRA",
    "G]R[P]O_PaRbTb RPFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "H[R[P]O_PaRbTb RP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "G]R[P]O_PaRbTb RPFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RM@W@",
    "H[R[P]O_PaRbTb RP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RMGWG",
    "H\\KFXFQNTNVOWPXRXWWYVZT[N[LZKY RN>RAV>",
    "JZMMVMOVRVTWUXVZV^U`TaRbObMa RNERHVE",
    "MWRMR_QaObNb RNERHVE",
    "GpL[LFQFTGVIWKXOXRWVVXTZQ[L[ R_FmF_[m[",
    "GmL[LFQFTGVIWKXOXRWVVXTZQ[L[ R_MjM_[j[",
    "ImW[WF RWZU[Q[OZNYMWMQNOONQMUMWN R_MjM_[j[",
    "F[VGTFQFNGLIKKJOJRKVLXNZQ[S[VZWYWRSR RT>QA",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN RTEQH",
    "CaH[HF RHPTP RTFTXUZW[Z[\\Z]X]M",
    "G\\LFLb RLINGPFTFVGWHXJXOWRUUL^",
    "G]L[LFX[XF RP>SA",
    "I\\NMN[ RNOONQMTMVNWPW[ RPESH",
    "I[MUWU RK[RFY[ RZ9X< RR;P<O>P@RAT@U>T<R;",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RZ@XC RRBPCOEPGRHTGUETCRB",
    "F`JURU RRPYP RH[OF\\F RRFR[\\[ RV>SA",
    "D`INKMOMQNRP R[ZY[U[SZRXRPSNUMYM[N\\P\\RRSKSITHVHXIZK[O[QZRX RTEQH",
    "G]ZFJ[ RP[NZLXKTKMLINGPFTFVGXIYMYTXXVZT[P[ RT>QA",
    "H[XMK[ RP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RTEQH",
    "I[MUWU RK[RFY[ ROAL> RVAS>",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR ROHLE RVHSE",
    "I[MUWU RK[RFY[ RNAO?Q>S>U?VA",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RNHOFQESEUFVH",
    "H[MPTP RW[M[MFWF ROAL> RVAS>",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT ROHLE RVHSE",
    "H[MPTP RW[M[MFWF RNAO?Q>S>U?VA",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RNHOFQESEUFVH",
    "MWR[RF ROAL> RVAS>",
    "MWR[RM ROHLE RVHSE",
    "MWR[RF RNAO?Q>S>U?VA",
    "MWR[RM RNHOFQESEUFVH",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF ROAL> RVAS>",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ ROHLE RVHSE",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RNAO?Q>S>U?VA",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RNHOFQESEUFVH",
    "G\\X[QQ RL[LFTFVGWHXJXMWOVPTQLQ ROAL> RVAS>",
    "KXP[PM RPQQORNTMVM RPHME RWHTE",
    "G\\X[QQ RL[LFTFVGWHXJXMWOVPTQLQ RNAO?Q>S>U?VA",
    "KXP[PM RPQQORNTMVM ROHPFRETEVFWH",
    "G]LFLWMYNZP[T[VZWYXWXF ROAL> RVAS>",
    "H[VMV[ RMMMXNZP[S[UZVY ROHLE RVHSE",
    "G]LFLWMYNZP[T[VZWYXWXF RNAO?Q>S>U?VA",
    "H[VMV[ RMMMXNZP[S[UZVY RNHOFQESEUFVH",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG RS`SaRcQd",
    "J[NZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN RS`SaRcQd",
    "JZLFXF RR[RF RS`SaRcQd",
    "MYOMWM RRFRXSZU[W[ RU`UaTcSd",
    "I]VRXTYVY[X]V_T`Lb RLHMGOFUFWGXHYJYNXPVRTSNU",
    "J[UWVXWZW]V_U`SaMb RMNOMSMUNVOWQWTVVUWSXOY",
    "G]L[LF RLPXP RX[XF RN>RAV>",
    "H[M[MF RV[VPUNSMPMNNMO RI>MAQ>",
    "G]L[LFX[XF RX[Xb",
    "IbWFWXXZZ[\\[^Z_X^V\\UZVV^ RWNUMQMONNOMQMWNYOZQ[T[VZWX",
    "G]NFLGKIKKLMMNOO RVFXGYIYKXMWNUO ROOUOWPXQYSYWXYWZU[O[MZLYKWKSLQMPOO",
    "J[MJMMNORQVOWMWJ RPQTQVRWTWXVZT[P[NZMXMTNRPQ",
    "H\\KFYFK[Y[Y_XaVbTb",
    "IZLMWML[W[W_VaTbRb",
    "I[MUWU RK[RFY[ RR?Q@RAS@R?RA",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RRFQGRHSGRFRH",
    "H[MPTP RW[M[MFWF RR\\T]U_TaRbOb",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RR\\T]U_TaRbOb",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RN?O@NAM@N?NA RV?W@VAU@V?VA RM;W;",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RNFOGNHMGNFNH RVFWGVHUGVFVH RM@W@",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RMAN@P?TAV@W? RM;W;",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RMHNGPFTHVGWF RM@W@",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RR?Q@RAS@R?RA",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RRFQGRHSGRFRH",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RR?Q@RAS@R?RA RM;W;",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RRFQGRHSGRFRH RM@W@",
    "I[RQR[ RKFRQYF RM@W@",
    "JZMMR[ RWMR[P`OaMb RMGWG",
    "M]RFRXSZU[W[YZZXYVWUUVQ^",
    "IbNMN[ RNOONQMTMVNWPWXXZZ[\\[^Z_X^V\\UZVV^",
    "M]OMWM RRFRXSZU[W[YZZXYVWUUVQ^",
    "MWRMR_QaObNb",
    "D`R[RF RRZP[L[JZIYHWHQIOJNLMPMRNTMXMZN[O\\Q\\W[YZZX[T[RZ",
    "D`RMRb RRZP[L[JZIYHWHQIOJNLMPMRNTMXMZN[O\\Q\\W[YZZX[T[RZ",
    "I[MUWU RK[RFY[ RXCL`",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH RXCL`",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RWHM`",
    "HYW[M[MF RIOQO",
    "JZLFXF RR[RF RXCL`",
    "J[P[R^T_W_ RNZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN",
    "IZLMWML[N[P\\R^T_W_",
    "J^MGPFTFWGYIZKZNYPWRTSPSP[",
    "J^NNPMTMVNWOXQXSWUVVTWPWP[",
    "G\\SPVQWRXTXWWYVZT[L[LFSFUGVHWJWLVNUOSPLP RIUOU",
    "G]IM[M RLFLWMYNZP[T[VZWYXWXF",
    "I[Y[RFK[",
    "H[MPTP RW[M[MFWF RXCL`",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RWHM`",
    "JZUFUUTXRZO[M[ RQPYP",
    "MWRMR_QaObNb ROTUT RRFQGRHSGRFRH",
    "G]XFX^Y`Za\\b^b RXIVGTFPFNGLIKMKTLXNZP[T[VZXX",
    "I\\WMW^X`Ya[b]b RWZU[Q[OZNYMWMQNOONQMUMWN",
    "G\\X[QQ RL[LFTFVGWHXJXMWOVPTQLQ RIQOQ",
    "KXP[PM RPQQORNTMVM RMTUT",
    "I[KIYI RRQR[ RKFRQYF",
    "JZLQXQ RMMR[ RWMR[P`OaMb",
    "H[MMMXNZP[T[VZ RMNOMTMVNWPWRVTTUOUMV",
    "H]YMVWUYTZR[P[NZMYLVLRMONNPMRMTNUOVQWXXZZ[",
    "G\\K[NQOOPNRMTMVNWOXRXVWYVZT[R[PZOYNWMPLNJM",
    "H[RFPFNGMIM[ RMNOMSMUNVOWQWWVYUZS[O[MZ",
    "J\\NNPMTMVNWOXQXWWYVZT[P[NZ",
    "HZVNTMPMNNMOLQLWMYNZP[S[UZVXUVSUQVM^",
    "I\\W[WF RWZU[Q[OZNYMWMQNOONQMUMWN RW[W_XaZb\\b",
    "I\\\\FZFXGWIW[ RWZU[Q[OZNYMWMQNOONQMUMWN",
    "I[NZP[T[VZWXWPVNTMPMNNMPMRWT",
    "I[NNPMTMVNWPWXVZT[P[NZMXMVWT",
    "IbNNPMTMVNWPWXVZT[P[NZMXMV\\S\\U]W_X`X",
    "IZPTNUMWMXNZP[T[VZ RRTPTNSMQMPNNPMTMVN",
    "J[TTVSWQWPVNTMPMNN RRTTTVUWWWXVZT[P[NZ",
    "JaRTTTVUWWWXVZT[P[NZ RNNPMTMVNWPWQVSTT[S[U\\W^X_X",
    "H[TTVSWQWPVNTMPMNNMOLRLVMYNZP[T[VZWXWWVUTTRT",
    "MWRMR_QaObNb ROTUT",
    "I\\WMW^V`UaSbPbNa RWZU[Q[OZNYMWMQNOONQMUMWN RWMWIXGZF\\F",
    "I\\WYVZT[P[NZMXMQNOONQMWMW^V`UaSbMb",
    "HZUNSMPMNNMOLQLWMYNZP[T[VZVUSU",
    "JZMMU[U_TaRbPaO_O[WM",
    "JZMMTVUXTZR[PZOXPVWM",
    "I\\WMWb RNMNXOZQ[T[VZWY",
    "H[RFPFNGMIM[ RV[VPUNSMPMNNMO",
    "H[RFPFNGMIM[ RV[VPUNSMPMNNMO RV[V_UaSbQb",
    "MWR[RM ROTUT RRFQGRHSGRFRH",
    "MXRMRXSZU[",
    "MWR[RM RU[O[ RUMOM",
    "MXU[SZRXRF RMONNPMTOVNWM",
    "IYU[SZRXRF RRQQOONMOLQMSOTWT",
    "MXRFR_SaUbWb",
    "GZLFLXMZO[ RLMVMOVRVTWUXVZV^U`TaRbObMa",
    "D`[M[[ R[YZZX[U[SZRXRM RRXQZO[L[JZIXIM",
    "D`[M[[ R[YZZX[U[SZRXRM RRXQZO[L[JZIXIM R[[[b",
    "D`I[IM RIOJNLMOMQNRPR[ RRPSNUMXMZN[P[[[_ZaXbVb",
    "I\\NMN[ RNOONQMTMVNWPW[ RN[N_MaKbIb",
    "I\\NMN[ RNOONQMTMVNWPW[W_XaZb\\b",
    "H[M[MMV[VM",
    "H[LTWT RP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "E]RTXT RRMR[ RZMMMKNJOIQIWJYKZM[Z[",
    "G]RTRXSZU[V[XZYXYQXOWNUMOMMNLOKQKXLZN[O[QZRX",
    "G]RFRb RPMTMVNXPYRYVXXVZT[P[NZLXKVKRLPNNPM",
    "LYTMT[ RTWSYRZP[N[",
    "LYTMT[ RTWSYRZP[N[ RTMTF",
    "LYTMT[ RTWSYRZP[N[ RT[T_UaWbYb",
    "KXP[PM RPQQORNTMVM RP[Pb",
    "KXP[PM RPQQORNTMVM RP[P_QaSbUb",
    "KXM[S[ RVMTMRNQOPRP[",
    "LYW[Q[ RNMPMRNSOTRT[",
    "I[RUW[ RN[NMTMVNWPWRVTTUNU",
    "I[RSWM RNMN[T[VZWXWVVTTSNS",
    "J[NZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN RN[N_OaQbSb",
    "KYWFUFSGRIR_QaObMb",
    "MWRMR_QaObNb ROTUT RRMRISGUFWF",
    "KYMFOFQGRIRXSZU[W[",
    "KYWFUFSGRIR_QaObMaL_M]O\\V\\",
    "KWU[M[ RRbRPQNOMMM",
    "MYOMWM RRFR_SaUbWb",
    "H[JRYR RVMV[ RMMMXNZP[S[UZVY",
    "I\\XMUMUPWRXTXWWYVZT[Q[OZNYMWMTNRPPPMMM",
    "H[MMMXNZP[S[UZVYWWWPVNUM",
    "JZW[RMM[",
    "G]Z[VMRWNMJ[",
    "JZW[RM RM[RMTHUGWF",
    "KYRTR[ RMMRTWM",
    "IZLMWML[W[W_XaZb\\b",
    "IZLMWML[T[VZWXVVTURVN^",
    "JZMMVMOVRVTWUXVZV^U`TaRbObMa",
    "JZMMVMOVRVTWUXVZV^U`TaRbPbNaM_N]P\\R]Uc",
    "J^MGPFTFWGYIZKZNYPWRTSPSP[",
    "FZWGTFPFMGKIJKJNKPMRPSTST[",
    "J^MZP[T[WZYXZVZSYQWOTNPNPF",
    "F[WHVGSFQFNGLIKKJOJYK]L_NaQbSbVaW`",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RROQPRQSPRORQ",
    "I[STVUWWWXVZT[N[NMSMUNVPVQUSSTNT",
    "I\\PTNUMWMXNZP[T[VZWYXVXRWOVNTMPMNNMPMQNSPTRT",
    "HZUNSMPMNNMOLQLWMYNZP[T[VZVUSU RUMUIVGXFZF",
    "H[MTVT RMMM[ RVMV[",
    "LXRMR_QaObMaL_M]O\\V\\ RRFQGRHSGRFRH",
    "J[VMVb RTUNM RN[VS",
    "JYOMO[V[",
    "I\\WMWb RWZU[Q[OZNYMWMQNOONQMUMWN RWMWIXGZF\\F",
    "J^MGPFTFWGYIZKZNYPWRTSPSP[ RLXTX",
    "FZWGTFPFMGKIJKJNKPMRPSTST[ RPXXX",
    "D`R[RF RRM]MR[][ RRZP[L[JZIYHWHQIOJNLMPMRN",
    "E`RFR[ RRNPMMMKNJOIQIWJYKZM[P[RZ RRM\\MUVXVZW[X\\Z\\^[`ZaXbUbSa",
    "D`R[RF RRM]MR[Z[\\Z]X\\VZUXVT^ RRZP[L[JZIYHWHQIOJNLMPMRN",
    "G^IMQM RLFLXMZO[QZS[W[YZZXZWYUWTTTRSQQQPRNTMWMYN",
    "I[KMTM RNFNXOZQ[T[ RYFWFUGTIT_SaQbOb",
    "F^HMPM RKFKXLZN[P[RZ RZNXMTMRNQOPQPWQYRZT[W[YZZXYVWUUVQ^",
    "F]HMPMP[ RK[KILGNFPF RPOQNSMVMXNYPY_XaVbTb",
    "G^LFLXMZO[QZS[W[YZZXZWYUWTTTRSQQQPRNTMWMYN",
    "H^MM[MP[ RMFMXNZP[[[",
    "G]JSN[RUV[ZS RJFNNRHVNZF",
    "G]XXXSLSLX RXKXFLFLK",
    "I\\WMWb RNMNXOZQ[T[VZWY RNMNIMGKFIF",
    "I\\\\bZbXaW_WM RNMNXOZQ[T[VZWY RNMNIMGKFIF",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "H[MFM[ RXPMP",
    "IZNTVT RNMN[",
    "G]R[RF RKOKFYFYO",
    "I[R[RF RMOMFWFWO",
    "MWSFQJ",
    "MWS[Q_",
    "G]LFL[XFX[",
    "H\\MMM[WMW[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "NVR`RcSdTd",
    "J\\NZP[T[VZWYXWXQWOVNTMPMNN",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RRSQTRUSTRSRU",
    "J\\NZP[T[VZWYXWXQWOVNTMPMNN RRSQTRUSTRSRU",
    "MWSZS[R]Q^ RRNSORPQORNRP",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "F^K[KFYFY[K[",
    "NVTEQH",
    "LXNFOGNHMGNFNH RVFWGVHUGVFVH RT>QA",
    "G[MUWU RK[RFY[ RMEJH",
    "JZRRQSRTSSRRRT",
    "B[MPTP RW[M[MFWF RHEEH",
    "A]L[LF RLPXP RX[XF RGEDH",
    "GWR[RF RMEJH",
    "RR",
    "B]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RHEEH",
    "RR",
    "@[RQR[ RKFRQYF RFECH",
    "@^J[O[OWMVKTJQJLKIMGPFTFWGYIZLZQYTWVUWU[Z[ RFECH",
    "MXRMRXSZU[ RNFOGNHMGNFNH RVFWGVHUGVFVH RT>QA",
    "I[MUWU RK[RFY[",
    "G\\SPVQWRXTXWWYVZT[L[LFSFUGVHWJWLVNUOSPLP",
    "HZM[MFXF",
    "I[K[RFY[K[",
    "H[MPTP RW[M[MFWF",
    "H\\KFYFK[Y[",
    "G]L[LF RLPXP RX[XF",
    "F^OPUP RPFTFVGXIYKZNZSYVXXVZT[P[NZLXKVJSJNKKLINGPF",
    "MWR[RF",
    "G\\L[LF RX[OO RXFLR",
    "I[K[RFY[",
    "F^K[KFRUYFY[",
    "G]L[LFX[XF",
    "H[L[W[ RLFWF RUPNP",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "G]L[LFXFX[",
    "G\\L[LFTFVGWHXJXMWOVPTQLQ",
    "RR",
    "H[W[L[SPLFWF",
    "JZLFXF RR[RF",
    "I[RQR[ RKFRQYF",
    "G]R[RF RPITIWJYLZNZRYTWVTWPWMVKTJRJNKLMJPI",
    "H\\KFY[ RYFK[",
    "G]R[RF RHFJGKIKNLQMROSUSWRXQYNYIZG\\F",
    "F^J[O[OWMVKTJQJLKIMGPFTFWGYIZLZQYTWVUWU[Z[",
    "MWR[RF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "I[RQR[ RKFRQYF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "H]YMVWUYTZR[P[NZMYLVLRMONNPMRMTNUOVQWXXZZ[ RTEQH",
    "IZPTNUMWMXNZP[T[VZ RRTPTNSMQMPNNPMTMVN RTEQH",
    "I\\NMN[ RNOONQMTMVNWPWb RTEQH",
    "MXRMRXSZU[ RTEQH",
    "H[MMMXNZP[S[UZVYWWWPVNUM RNFOGNHMGNFNH RVFWGVHUGVFVH RT>QA",
    "H]YMVWUYTZR[P[NZMYLVLRMONNPMRMTNUOVQWXXZZ[",
    "H[SOUPVQWSWWVYUZS[P[NZMY RKbLaM_MINGPFSFUGVIVLUNSOQO",
    "JZRYRb RLMMMNNRYWM",
    "H[SMPMNNMOLQLWMYNZP[S[UZVYWWWQVOUNSMPLNKMINGPFTFVG",
    "IZPTNUMWMXNZP[T[VZ RRTPTNSMQMPNNPMTMVN",
    "HZMFWFPMNPMSMWNYOZQ[S[U\\V^V_UaSbRb",
    "I\\NMN[ RNOONQMTMVNWPWb",
    "H[LPWP RPFSFUGVHWKWVVYUZS[P[NZMYLVLKMHNGPF",
    "MXRMRXSZU[",
    "IZNMN[ RPSV[ RVMNU",
    "JZRMM[ RMFOFPGRMW[",
    "H^MMMb RWXXZZ[ RMXNZP[T[VZWXWM",
    "J[MMR[WPWOVM",
    "HZMFWF RQFOGNINLONQOUO RQOOPNQMSMWNYOZQ[S[U\\V^V_UaSbRb",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "F]VMV[ ROMOXNZL[ RZMMMKNJP",
    "H\\MbMQNOONQMTMVNWOXQXWWYVZT[Q[OZMX",
    "HZVNTMPMNNMOLQLWMYNZP[S[U\\V^V_UaSb",
    "H\\YMPMNNMOLQLWMYNZP[S[UZVYWWWQVOUNSM",
    "H\\LPMNOMXM RRMRXSZU[",
    "H[MMMXNZP[S[UZVYWWWPVNUM",
    "G]MMLNKPKVLXNZP[T[VZXXYVYPXNVMUMSNRPRb",
    "IZWMLb RLMNNOPT_UaWb",
    "G]RMRb RKMKVLXNZP[T[VZXXYVYM",
    "G]RTRX RMMLNKPKXLZN[O[QZRXSZU[V[XZYXYPXNWM",
    "LXNFOGNHMGNFNH RVFWGVHUGVFVH RRMRXSZU[",
    "H[MMMXNZP[S[UZVYWWWPVNUM RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RTEQH",
    "H[MMMXNZP[S[UZVYWWWPVNUM RTEQH",
    "G]RTRX RMMLNKPKXLZN[O[QZRXSZU[V[XZYXYPXNWM RTEQH",
    "G\\L[LF RXFLR ROOX[Qb",
    "H[SOUPVQWSWWVYUZS[P[NZMXMINGPFSFUGVIVLUNSOQO",
    "H[JPKQLSLVMYNZP[S[UZVYWVWKVHUGSFPFNGMHLJLLMNNOPPWP",
    "I\\KFMFOGQIRKR[ RRKSHTGVFWFYGZI",
    "NiTEQH RXFZF\\G^I_K_[ R_K`HaGcFdFfGgI",
    "I\\KFMFOGQIRKR[ RRKSHTGVFWFYGZI RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "G]RFRb RPMTMVNXPYRYVXXVZT[P[NZLXKVKRLPNNPM",
    "F^RTRX R[MIM RMMLNKPKXLZN[O[QZRXSZU[V[XZYXYPXNWM",
    "IZLMNNOPOXNZM[LZLXMVVRWPWNVMUNTPTXUZW[V^U`TaRb",
    "G]R[Rb RPFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "H[R[Rb RP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "FZWFQFNGLIKKJOJRKVLXNZQ[R[T\\U^U_TaSbQb",
    "HZVMPMNNMOLQLWMYNZP[R[T\\U^U_TaRbPb",
    "HZTPMP RM[MFWF",
    "MZVPRP RWFUFSGRIR_QaOb",
    "H\\MFOGPILSXNTXUZW[",
    "I[RFMPWPR[",
    "H\\NGNL RXIULTNTW RKIMGPFTFVGXIYKZOZUYYX[",
    "H\\L[UR RR[WV RLMPNSPURWVXZXb",
    "CaRWRR R\\XY]V`SaMa RLFJGHIGLGUHXJZL[N[PZQYRWSYTZV[X[ZZ\\X]U]L\\IZGXF",
    "G]RTRX RXZW\\S`PaOa RMMLNKPKXLZN[O[QZRXSZU[V[XZYXYPXNWM",
    "G]XFXb RPFNGLIKMKTLXNZP[T[VZXX",
    "I\\WMWb RQMONNOMQMWNYOZQ[T[VZWY",
    "F]KFK[ RKQMOPNTNVOXQYTYWXZW\\U^R`Nb",
    "I[WLWMVPTRRSPSNRMPMONMPLRLTMVPWSWWVYUZS[M[",
    "F]KHLGOFTFWGXHYJYLXOVQJ[N^Q_V_Y^",
    "J[NNPMTMVNWPWRVTTVN[P]R^U^W]",
    "G]I[[[ RIFJFLGXZZ[ R[FZFXGLZJ[",
    "H[KMMNVZX[K[MZVNXM",
    "G\\XEVFOFMGLHKJKWLYMZO[T[VZWYXWXPWNVMTLNLLMKN",
    "H[WEVFTGPGNHMILKLWMYNZP[S[UZVYWWWQVOUNSMOMMNLO",
    "G]RFRb RKQKMYMYQ",
    "I[MMWM RRFRb",
    "IZLMNNOPOXNZM[LZLXMVVRWPWNVMUNTPTXUZW[",
    "H\\WbQbOaN`M^MQNOONQMTMVNWOXQXWWYVZT[Q[OZMX",
    "HZVZT[P[NZMYLWLQMONNPMTMVN",
    "MWRMR_QaObNb RRFQGRHSGRFRH",
    "G]KPYP RPFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "HZLTST RVZT[P[NZMYLWLQMONNPMTMVN",
    "J\\XTQT RNZP[T[VZWYXWXQWOVNTMPMNN",
    "G\\LFL[ RLKTKVLWMXOXRWTVUTVLV",
    "H[MFMb RMNOMSMUNVOWQWWVYUZS[O[MZ",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH",
    "F^K[KFRMYFY[",
    "G]LbLMRSXMX[",
    "G\\J`S` RMbMQNOONQMTMVNWOXQXWWYVZT[Q[OZMX",
    "I^MYNZQ[S[VZXXYVZRZOYKXIVGSFQFNGMH",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH RROQPRQSPRORQ",
    "I^MYNZQ[S[VZXXYVZRZOYKXIVGSFQFNGMH RROQPRQSPRORQ",
    "H[MPTP RW[M[MFWF RP>SA",
    "H[MPTP RW[M[MFWF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "JbLFXF RR[RF RRMXM[N]P^S^\\]_[aXbVb",
    "HZM[MFXF RT>QA",
    "F[JPTP RWYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH",
    "H\\LZO[T[VZWYXWXUWSVRTQPPNOMNLLLJMHNGPFUFXG",
    "MWR[RF",
    "MWR[RF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "JZUFUUTXRZO[M[",
    "AbC[D[FZGXILJILGOFRFR[X[[Z]X^V^S]Q[OXNRN",
    "AbF[FF RRFR[X[[Z]X^V^S]Q[OXNFN",
    "JbLFXF RR[RF RRMXM[N]P^S^[",
    "G\\L[LF RX[OO RXFLR RT>QA",
    "G]LFL[XFX[ RP>SA",
    "G[KFRT RYFPXNZL[K[ RN>O@QASAU@V>",
    "G]R[R` RLFL[X[XF",
    "I[MUWU RK[RFY[",
    "G\\VFLFL[R[UZWXXVXSWQUORNLN",
    "G\\SPVQWRXTXWWYVZT[L[LFSFUGVHWJWLVNUOSPLP",
    "HZM[MFXF",
    "F^[`[[I[I` RW[WFRFPGOHNJL[",
    "H[MPTP RW[M[MFWF",
    "BbOOF[ RR[RF RRRFF R^[UO R^FRR",
    "I]PPTP RMGOFTFVGWHXJXLWNVOTPWQXRYTYWXYWZU[O[MZ",
    "G]LFL[XFX[",
    "G]LFL[XFX[ RN>O@QASAU@V>",
    "G\\L[LF RX[OO RXFLR",
    "F\\W[WFTFQGOINLLXKZI[H[",
    "F^K[KFRUYFY[",
    "G]L[LF RLPXP RX[XF",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "G]L[LFXFX[",
    "G\\L[LFTFVGWHXJXMWOVPTQLQ",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH",
    "JZLFXF RR[RF",
    "G[KFRT RYFPXNZL[K[",
    "G]R[RF RPITIWJYLZNZRYTWVTWPWMVKTJRJNKLMJPI",
    "H\\KFY[ RYFK[",
    "G]XFX[ RLFL[Z[Z`",
    "H\\WFW[ RLFLNMPNQPRWR",
    "CaRFR[ RHFH[\\[\\F",
    "CaRFR[ RHFH[\\[\\F R\\[^[^`",
    "F]HFMFM[S[VZXXYVYSXQVOSNMN",
    "Da\\F\\[ RIFI[O[RZTXUVUSTQROONIN",
    "H]MFM[S[VZXXYVYSXQVOSNMN",
    "I^ZQPQ RMHNGQFSFVGXIYKZOZRYVXXVZS[Q[NZMY",
    "CaHFH[ ROPHP RTFXFZG\\I]M]T\\XZZX[T[RZPXOTOMPIRGTF",
    "G\\RQK[ RW[WFOFMGLHKJKMLOMPOQWQ",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR",
    "H[WEVFTGPGNHMILKLWMYNZP[S[UZVYWWWQVOUNSMOMMNLO",
    "I[STVUWWWXVZT[N[NMSMUNVPVQUSSTNT",
    "JYO[OMWM",
    "H[WOVNTMPMNNMOLQLWMYNZP[S[UZVYWWWJVHUGSFOFMG",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT",
    "F^QTJ[ RRUJM RRMR[ RZ[ST RZMRU",
    "K[RTTT RNNPMTMVNWPWQVSTTVUWWWXVZT[P[NZ",
    "H\\MMM[WMW[",
    "H\\MMM[WMW[ RNEOGQHSHUGVE",
    "IZNMN[ RPSV[ RVMNU",
    "I[V[VMSMQNPPOXNZL[",
    "G]L[LMRXXMX[",
    "H[MTVT RMMM[ RVMV[",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "H[M[MMVMV[",
    "H[MMMb RMNOMSMUNVOWQWWVYUZS[O[MZ",
    "HZVZT[P[NZMYLWLQMONNPMTMVN",
    "KYMMWM RRMR[",
    "JZMMR[ RWMR[P`OaMb",
    "G]RFRb RPMTMVNXPYRYVXXVZT[P[NZLXKVKRLPNNPM",
    "IZL[WM RLMW[",
    "I\\WMW[ RNMN[Y[Y`",
    "J\\VMV[ RNMNROTQUVU",
    "F^RMR[ RKMK[Y[YM",
    "F^RMR[ RKMK[Y[YM RY[[[[`",
    "HZJMNMN[S[UZVXVUUSSRNR",
    "F^YMY[ RKMK[P[RZSXSURSPRKR",
    "IZNMN[S[UZVXVUUSSRNR",
    "J\\XTQT RNNPMTMVNWOXQXWWYVZT[P[NZ",
    "E_JTPT RJMJ[ RT[RZQYPWPQQORNTMWMYNZO[Q[WZYYZW[T[",
    "I[RUM[ RV[VMPMNNMPMRNTPUVU",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RPESH",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "M^OKXK RRFR[ RRSSRUQWQYRZTZ[Y^WaVb",
    "JYO[OMWM RTEQH",
    "HZLTST RVZT[P[NZMYLWLQMONNPMTMVN",
    "J[NZP[T[VZWXWWVUTTQTOSNQNPONQMTMVN",
    "MWR[RM RRFQGRHSGRFRH",
    "LXNFOGNHMGNFNH RVFWGVHUGVFVH RR[RM",
    "MWRMR_QaObNb RRFQGRHSGRFRH",
    "E^H[JZKXLPMNOMRMR[W[YZZXZUYSWRRR",
    "D^IMI[ RRMR[W[YZZXZVYTWSIS",
    "M^OKXK RRFR[ RRSSRUQWQYRZTZ[",
    "IZNMN[ RPSV[ RVMNU RTEQH",
    "H\\MMM[WMW[ RPESH",
    "JZMMR[ RWMR[P`OaMb RNEOGQHSHUGVE",
    "H]R[R` RMMM[W[WM",
    "CaRWRR RLFJGHIGLGUHXJZL[N[PZQYRWSYTZV[X[ZZ\\X]U]L\\IZGXF",
    "G]RTRX RMMLNKPKXLZN[O[QZRXSZU[V[XZYXYPXNWM",
    "F]IIVI RMFM[S[VZXXYVYSXQVOSNMN",
    "HZJMTM RNFN[S[UZVXVUUSSRNR",
    "D`IFI[ RYPIP R\\Y[ZX[V[SZQXPVOROOPKQISGVFXF[G\\H",
    "F^KMK[ RWTKT RZZX[T[RZQYPWPQQORNTMXMZN",
    "F^LSXS RRSR[ RH[RF\\[",
    "I[NUVU RRUR[ RK[RMY[",
    "AbF[FF RFS\\S RVSV[ RL[VF`[",
    "E_J[JM RVUV[ RZUJU RO[VM][",
    "E_R[RPJFZFRP RI[IVJSLQOPUPXQZS[V[[",
    "G]R[RTLMXMRT RK[KXLVMUOTUTWUXVYXY[",
    "AcF[FF RFPSP RV[VPNF^FVP RM[MVNSPQSPYP\\Q^S_V_[",
    "DaI[IM RITST RV[VTPM\\MVT RO[OXPVQUSTYT[U\\V]X][",
    "H\\OPSP RNAQFSBTAUA RLGNFSFUGVHWJWLVNUOSPVQWRXTXWWYVZT[O[M\\L^L_MaObWb",
    "J[RTTT ROHRMTIUHVH RNNPMTMVNWPWQVSTTVUWWWXVZT[Q[O\\N^N_OaQbVb",
    "G]R[RF RHFJGKIKNLQMROSUSWRXQYNYIZG\\F",
    "G]RMRb RKMKVLXNZP[T[VZXXYVYM",
    "G]KPYP RPFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "H[LTWT RP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "I[KFR[YF",
    "JZMMR[WM",
    "I[KFR[YF ROAL> RVAS>",
    "JZMMR[WM ROHLE RVHSE",
    "GmPFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF R`Me[ RjMe[c`ba`b",
    "HkP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ R^Mc[ RhMc[a``a^b",
    "CaRXR^ RRCRI RMFJGHIGLGUHXJZM[W[ZZ\\X]U]L\\IZGWFMF",
    "G]RYR] RRKRO ROMMNLOKQKWLYMZO[U[WZXYYWYQXOWNUMOM",
    "CaRWRR RLFJGHIGLGUHXJZL[N[PZQYRWSYTZV[X[ZZ\\X]U]L\\IZGXF RLBM@O?R?U@X@",
    "G]RTRX RMMLNKPKXLZN[O[QZRXSZU[V[XZYXYPXNWM RLIMGOFRFUGXG",
    "CaRWRR RLFJGHIGLGUHXJZL[N[PZQYRWSYTZV[X[ZZ\\X]U]L\\IZGXF RM<W< RR<R?",
    "G]RTRX RMMLNKPKXLZN[O[QZRXSZU[V[XZYXYPXNWM RMEWE RRERH",
    "FZWGTFPFMGKIJKJNKPMRPSTST[",
    "FZVNTMPMNNMOLQLSMUNVPWTWT[",
    "H[N]UO ROQWU RT[LW",
    "JZMHMFWGWE",
    "JZMHUEVH",
    "NVPESH",
    "NVTEQH",
    "KZLIMGOFRFUGXG",
    ":j>R?PAOCPDR RC^D\\F[H\\I^ RCFDDFCHDIF ROcPaR`TaUc ROAP?R>T?UA R[^\\\\^[`\\a^ R[F\\D^C`DaF R`RaPcOePfR",
    ":jDQ>Q RH[D_ RHGDC RR_Re RRCR= R\\[`_ R\\G`C R`QfQ",
    "G]LFL[XFX[[[Ub RN>O@QASAU@V>",
    "H\\MMM[WMW[Z[Tb RNEOGQHSHUGVE",
    "H]MFM[S[VZXXYVYSXQVOSNMN RJIPI",
    "IZKMQM RNFN[S[UZVXVUUSSRNR",
    "G\\L[LFTFVGWHXJXMWOVPTQLQ RTMXS",
    "H[MMMb RMNOMSMUNVOWQWWVYUZS[O[MZ RSWW]",
    "HZM[MFXFXA",
    "JYO[OMWMWH",
    "HZM[MFXF RJQRQ",
    "JYO[OMWM RLTTT",
    "H]M[MFXF RMMSMVNXPYSY\\X_VaSbQb",
    "J\\O[OMWM ROTTTVUWVXXX[W^UaTb",
    "BbOOF[ RR[RF RRRFF R^[UO R^FRR R^[`[``",
    "F^QTJ[ RRUJM RRMR[ RZ[ST RZMRU RZ[\\[\\`",
    "I]PPTP RMGOFTFVGWHXJXLWNVOTPWQXRYTYWXYWZU[O[MZ RR\\T]U_TaRbOb",
    "K[RTTT RNNPMTMVNWPWQVSTTVUWWWXVZT[P[NZ RR\\T]U_TaRbOb",
    "G\\L[LF RX[OO RXFLR RX[Z[Z`",
    "IZNMN[ RPSV[ RVMNU RV[X[X`",
    "G\\L[LF RX[OO RXFLR RPKPS",
    "IZNMN[ RPSV[ RVMNU RRORW",
    "G\\L[LF RX[OO RXFLR RIJOJ",
    "IZN[NF RPSV[ RVMNU RKJQJ",
    "E\\X[OO RXFLR RGFLFL[",
    "HZPSV[ RVMNU RJMNMN[",
    "G]L[LF RLPXP RX[XF RX[Z[Z`",
    "H[MTVT RMMM[ RVMV[X[X`",
    "GeL[LF RLPXP RX[XFcF",
    "H`MTVT RMMM[ RV[VM^M",
    "GhL[LFXFX[ RXM^MaNcPdSd\\c_aa^b\\b",
    "HcM[MMVMV[ RVT[T]U^V_X_[^^\\a[b",
    "F^QFNGLIKKJOJRKVLXNZQ[S[VZXXYVZRZMYJWIVITJSMSRTVUXWZY[[[",
    "H\\QMPMNNMOLQLWMYNZP[T[VZWYXWXRWPUOSPRRRWSYTZV[Y[",
    "F[WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGWH RR\\T]U_TaRbOb",
    "HZVZT[P[NZMYLWLQMONNPMTMVN RR\\T]U_TaRbOb",
    "JZLFXF RR[RF RR[T[T`",
    "KYMMWM RRMR[T[T`",
    "I[RQR[ RKFRQYF",
    "JZR[Rb RMMR[WM",
    "I[RQR[ RKFRQYF RNUVU",
    "JZR[Rb RMMR[WM RN]V]",
    "H\\KFY[ RYFK[ RX[Z[Z`",
    "IZL[WM RLMW[ RV[X[X`",
    "D]FFRF RXFX[ RLFL[Z[Z`",
    "G\\RMIM RWMW[ RNMN[Y[Y`",
    "H\\WFW[ RLFLNMPNQPRWR RW[Y[Y`",
    "J\\VMV[ RNMNROTQUVU RV[X[X`",
    "H\\WFW[ RLFLNMPNQPRWR RRNRV",
    "J\\VMV[ RNMNROTQUVU RRQRY",
    "G]L[LFL[ RLPRPUQWSXVX[",
    "H[M[MF RV[VPUNSMPMNNMO",
    "@^WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGXIYKZOJQGQEPDOCMCK",
    "E[VZT[P[NZMXMPNNPMTMVNWPWRMTKTISHQHO",
    "@^WYVZS[Q[NZLXKVJRJOKKLINGQFSFVGXIYKZOJQGQEPDOCMCK RR[P]O_PaRbTb",
    "E[VZT[P[NZMXMPNNPMTMVNWPWRMTKTISHQHO RR[P]O_PaRbTb",
    "MWR[RF",
    "BbOOF[ RR[RF RRRFF R^[UO R^FRR RN>O@QASAU@V>",
    "F^QTJ[ RRUJM RRMR[ RZ[ST RZMRU RNEOGQHSHUGVE",
    "G\\L[LF RX[OO RXFLR RX[X_WaUbSb",
    "IZNMN[ RPSV[ RVMNU RV[V_UaSbQb",
    "F\\W[WFTFQGOINLLXKZI[H[ RW[Z[Tb",
    "I[V[VMSMQNPPOXNZL[ RV[Y[Sb",
    "G]L[LF RLPXP RX[XF RX[X_WaUbSb",
    "H[MTVT RMMM[ RVMV[V_UaSbQb",
    "G]L[LF RLPXP RX[XF RX[[[Ub",
    "H[MTVT RMMM[ RVMV[Y[Sb",
    "H\\WFW[ RLFLNMPNQPRWR RW[U[U`",
    "J\\VMV[ RNMNROTQUVU RV[T[T`",
    "F^K[KFRUYFY[\\[Vb",
    "G]L[LMRXXMX[[[Ub",
    "MWR[RF",
    "I[MUWU RK[RFY[ RN>O@QASAU@V>",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RNEOGQHSHUGVE",
    "I[MUWU RK[RFY[ RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "I\\W[WPVNTMPMNN RWZU[P[NZMXMVNTPSUSWR RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "F`JURU RRPYP RH[OF\\F RRFR[\\[",
    "D`INKMOMQNRP R[ZY[U[SZRXRPSNUMYM[N\\P\\RRSKSITHVHXIZK[O[QZRX",
    "H[MPTP RW[M[MFWF RN>O@QASAU@V>",
    "I[VZT[P[NZMXMPNNPMTMVNWPWRMT RNEOGQHSHUGVE",
    "F^MHNGQFSFVGXIYKZOZRYVXXVZS[Q[NZLXKVJRZP",
    "I[NNPMTMVNWPWXVZT[P[NZMXMVWT",
    "F^MHNGQFSFVGXIYKZOZRYVXXVZS[Q[NZLXKVJRZP RNBOCNDMCNBND RVBWCVDUCVBVD",
    "I[NNPMTMVNWPWXVZT[P[NZMXMVWT RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "BbOOF[ RR[RF RRRFF R^[UO R^FRR RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "F^QTJ[ RRUJM RRMR[ RZ[ST RZMRU RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "I]PPTP RMGOFTFVGWHXJXLWNVOTPWQXRYTYWXYWZU[O[MZ RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "K[RTTT RNNPMTMVNWPWQVSTTVUWWWXVZT[P[NZ RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "H\\KFXFQNTNVOWPXRXWWYVZT[N[LZKY",
    "JZMMVMOVRVTWUXVZV^U`TaRbObMa",
    "G]LFL[XFX[ RM@W@",
    "H\\MMM[WMW[ RMGWG",
    "G]LFL[XFX[ RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "H\\MMM[WMW[ RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "G]PFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "H[P[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "G]KPYP RPFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF",
    "H[LTWT RP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[",
    "G]KPYP RPFTFVGXIYMYTXXVZT[P[NZLXKTKMLINGPF RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "H[LTWT RP[NZMYLWLQMONNPMSMUNVOWQWWVYUZS[P[ RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "I^ZPPP RMYNZQ[S[VZXXYVZRZOYKXIVGSFQFNGMH RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "J\\XTQT RNZP[T[VZWYXWXQWOVNTMPMNN RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "G[KFRT RYFPXNZL[K[ RM@W@",
    "JZMMR[ RWMR[P`OaMb RMGWG",
    "G[KFRT RYFPXNZL[K[ RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "JZMMR[ RWMR[P`OaMb RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "G[KFRT RYFPXNZL[K[ RQ>NA RX>UA",
    "JZMMR[ RWMR[P`OaMb RQENH RXEUH",
    "H\\WFW[ RLFLNMPNQPRWR RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "J\\VMV[ RNMNROTQUVU RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "HZM[MFXF RM[O[O`",
    "JYO[OMWM RO[Q[Q`",
    "Da\\F\\[ RIFI[O[RZTXUVUSTQROONIN RN?O@NAM@N?NA RV?W@VAU@V?VA",
    "F^YMY[ RKMK[P[RZSXSURSPRKR RNFOGNHMGNFNH RVFWGVHUGVFVH",
    "HZWFMFM[Q[Q_PaNbLb RJQRQ",
    "JYWMOMO[S[S_RaPbNb RLTTT",
    "H\\KFY[ RYFK[ RX[X_WaUbSb",
    "IZL[WM RLMW[ RV[V_UaSbQb",
    "H\\KFY[ RYFK[ RNPVP",
    "IZL[WM RLMW[ RNTVT",
];

#[test]
fn geometry_culls_and_batches_while_preserving_layer_order() {
    use super::Item;
    let item = |id, layer, color, shape| Item {
        id,
        layer,
        color,
        shape,
    };
    let mut scene = Scene::new(vec![
        item(1, 0, 1, Shape::Line([0., 1.], [4., 1.], 0.2)),
        item(2, 0, 1, Shape::Arc([0., 1.], 1., 0., 90., 0.1)),
        item(3, 1, 2, Shape::Rect([0., 0.], [1., 2.], 30., 0.1)),
        item(4, 2, 3, Shape::Circle([0., 0.], 1., 0.)),
        item(5, 3, 4, Shape::Text([200., 0.], "OFF".into(), 1., 0.)),
        item(
            6,
            4,
            5,
            Shape::Polygon(vec![[0., 0.], [2., 0.], [1., 2.]], 0.),
        ),
    ]);
    scene.hidden.insert(2);
    scene.selected.insert(3);
    scene.colors.insert(0, 42);
    let mut batch = Batch::default();
    geometry(
        &mut batch,
        &scene,
        Transform {
            offset: [0., 0.],
            scale: 10.,
        },
        [-10., -10., 50., 50.],
        scene.items.iter().zip(scene.boxes.iter().copied()),
    );
    batch.flush();
    assert_eq!(
        batch.paths.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
        vec![42, 0xffe26aff, 5]
    );
}

/// Encode an offscreen software snapshot of the document and live overlays.
/// Intended for a background IPC worker. Uses the current display list and
/// camera (logical pixels/mm), excluding UI chrome, grid and pointer. This
/// is independent of GPU presentation and does not measure frame latency.
pub fn capture_png(
    scene: &Scene,
    camera: (XY, f64),
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let ([cx, cy], scale) = camera;
    if width == 0
        || height == 0
        || width > 16384
        || height > 16384
        || u64::from(width) * u64::from(height) > 32 * 1024 * 1024
    {
        return Err("Invalid capture dimensions (maximum 16384 per side and 32 megapixels)".into());
    }
    if !super::view::valid_camera([cx, cy], scale) {
        return Err("Invalid capture camera".into());
    }
    let frame = [0., 0., width as f64, height as f64];
    let t = Transform {
        offset: [frame[2] * 0.5 - cx * scale, frame[3] * 0.5 - cy * scale],
        scale,
    };
    let mut batch = Batch {
        capture: Some(image::RgbImage::from_pixel(
            width,
            height,
            image::Rgb([16, 22, 30]),
        )),
        ..Batch::default()
    };
    let mut base = scene.clone();
    base.selected.clear();
    base.highlighted.clear();
    geometry(
        &mut batch,
        &base,
        t,
        frame,
        scene.items.iter().zip(scene.boxes.iter().copied()),
    );
    overlays(&mut batch, scene, t, frame);
    let mut data = Vec::new();
    image::codecs::png::PngEncoder::new(&mut data)
        .write_image(
            batch.capture.as_ref().unwrap().as_raw(),
            width,
            height,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| e.to_string())?;
    Ok(data)
}

/// Pixel-centre even/odd scan conversion. Clip the loop limits before
/// iterating so zooming into a large copper pour stays bounded by the image.
fn raster_polygon(surface: &mut image::RgbImage, pts: &[XY], color: u32) {
    let [red, green, blue, alpha] = color.to_be_bytes();
    if alpha == 0 || pts.len() < 3 {
        return;
    }
    let alpha = alpha as u32;
    let (mut low, mut high) = (surface.height(), 0);
    let index = |x: f64| (x - 0.5).ceil() as u32;
    for &[_x, y] in pts {
        low = low.min(index(y));
        high = high.max(index(y));
    }
    let mut hits = Vec::with_capacity(4);
    for row in low..high.min(surface.height()) {
        let line = row as f64 + 0.5;
        hits.clear();
        let mut prev = pts[pts.len() - 1];
        for &q in pts {
            if (prev[1] > line) != (q[1] > line) {
                hits.push(index(
                    prev[0] + (q[0] - prev[0]) * (line - prev[1]) / (q[1] - prev[1]),
                ));
            }
            prev = q;
        }
        hits.sort_unstable();
        for pair in hits.chunks_exact(2) {
            for col in pair[0]..pair[1].min(surface.width()) {
                let pixel = surface.get_pixel_mut(col, row);
                for (d, s) in pixel.0.iter_mut().zip([red, green, blue]) {
                    *d = ((alpha * s as u32 + (255 - alpha) * (*d as u32) + 127) / 255) as u8;
                }
            }
        }
    }
}

#[test]
fn snapshot_tracks_camera_visibility_highlights_and_markers() {
    let mut scene = Scene::new(vec![super::Item {
        id: 5,
        layer: 3,
        color: 0xff00ffff,
        shape: Shape::Rect([15., 4.], [4., 4.], 0., 0.),
    }]);
    let capture = |scene: &Scene| {
        image::load_from_memory(&capture_png(scene, ([15., 4.], 10.), 80, 60).unwrap())
            .unwrap()
            .to_rgb8()
    };
    assert_eq!(capture(&scene).get_pixel(40, 30).0, [255, 0, 255]);
    scene.highlighted.insert(5);
    assert_eq!(capture(&scene).get_pixel(40, 30).0, [72, 255, 243]);
    scene.hidden.insert(3);
    assert_eq!(capture(&scene).get_pixel(40, 30).0, [16, 22, 30]);
    scene.markers.push(super::Marker {
        at: [15., 4.],
        color: 0xff0000ff,
    });
    assert_eq!(capture(&scene).get_pixel(40, 30).0, [255, 0, 0]);
    assert!(capture_png(&scene, ([0., 0.], 1.), u32::MAX, u32::MAX).is_err());
}

#[test]
fn chunking_retains_order_and_observes_cancellation() {
    let scene = Scene::new(
        (0..CHUNK * 2 + 1)
            .map(|i| super::Item {
                id: i as u64,
                layer: 0,
                color: (i / CHUNK) as u32,
                shape: Shape::Line([0., 0.], [1., 1.], 0.1),
            })
            .collect(),
    );
    let t = Transform {
        scale: 1.,
        offset: [0., 0.],
    };
    let mut seen = Vec::new();
    tessellate(&scene, t, [100.; 2], vec![], |batch, last| {
        seen.push((batch.paths[0].1, last));
        true
    });
    assert_eq!(seen, [(0, false), (1, false), (2, true)]);
    let mut n = 0;
    tessellate(&scene, t, [100.; 2], vec![], |_, _| {
        n += 1;
        false
    });
    assert_eq!(n, 1);
}

#[test]
fn split_pours_merge_in_source_order_even_when_workers_finish_in_reverse() {
    let mut parts = Parts {
        remaining: 3,
        ..Default::default()
    };
    let batch = |color| {
        let mut batch = Batch::default();
        batch.rect(color, [0., 0., 1., 1.]);
        batch.flush();
        batch
    };
    assert!(parts.finish(900, batch(3)).is_none());
    assert!(parts.finish(20, batch(2)).is_none());
    let ready = parts.finish(0, batch(1)).unwrap();
    assert_eq!(
        ready.paths.iter().map(|p| p.1).collect::<Vec<_>>(),
        [1, 2, 3]
    );
}

#[test]
fn prepared_mesh_survives_handoff_and_revalidates_on_resize_or_style_change() {
    let mut scene = Scene::new(
        (0..CHUNK * 2 + 1)
            .map(|i| super::Item {
                id: i as u64,
                layer: 1,
                color: 0xffffffff,
                shape: Shape::Line([0., 0.], [10., 5.], 0.01),
            })
            .collect(),
    );
    let frame = [44., 32., 1208., 894.];
    let prepared =
        std::thread::scope(|scope| scope.spawn(|| prepare(&scene, frame)).join().unwrap());
    assert_eq!(prepared.cache.mesh.chunks.len(), 3);
    assert!(
        prepared
            .cache
            .mesh
            .chunks
            .iter()
            .all(|batch| !batch.paths.is_empty())
    );
    let first = prepared.cache.mesh.chunks[0].clone();
    let mut view = Viewport::default();
    view.adopt(prepared);
    ensure_mesh(None, &view, &scene, frame);
    let reused = || {
        Arc::ptr_eq(
            &first,
            &view.cache.borrow().as_ref().unwrap().mesh.chunks[0],
        )
    };
    assert!(reused());
    let smaller = [44., 32., 500., 350.];
    view.measure(smaller);
    ensure_mesh(None, &view, &scene, smaller);
    assert!(!reused());
    scene.hidden.insert(1);
    ensure_mesh(None, &view, &scene, smaller);
    assert!(
        view.cache
            .borrow()
            .as_ref()
            .unwrap()
            .mesh
            .chunks
            .iter()
            .all(|batch| batch.paths.is_empty())
    );
}

#[test]
fn cached_zoom_matches_new_projection() {
    let mesh = Mesh {
        transform: Transform {
            scale: 5.,
            offset: [6., 3.],
        },
        size: [800., 600.],
        chunks: Vec::new(),
    };
    let t = Transform {
        scale: 12.,
        offset: [-8., 66.],
    };
    let (zoom, delta) = mesh.placement(t);
    let p = [-10., 3.];
    let a = mesh.transform.project(p);
    for i in 0..2 {
        assert!((a[i] * zoom + delta[i] - t.project(p)[i]).abs() < 1e-10);
    }
}

#[test]
fn inserted_and_removed_tracks_reuse_shifted_meshes() {
    use super::{Item, Shape};
    use std::sync::Arc;
    let item = |id| Item {
        id,
        layer: 0,
        color: 0xcc5566ff,
        shape: Shape::Line([0., 0.], [2., 1.], 0.01),
    };
    let mut scene = Scene::new((0..5 * CHUNK as u64).map(item).collect());
    scene.selected.extend([10, 11]);
    scene.highlighted.insert(12);
    scene.hidden.insert(13);
    scene.overlay.push(item(9000));
    let transform = Transform {
        scale: 4.,
        offset: [5., 5.],
    };
    let size = [100., 100.];
    let mut chunks = Vec::new();
    tessellate(&scene, transform, size, vec![], |batch, _| {
        chunks.push(batch);
        true
    });
    let cache = Cache {
        scene: scene.clone(),
        mesh: Mesh {
            transform,
            size,
            chunks,
        },
        previous: None,
        stream: None,
        failed: false,
    };
    let mut next = scene.items().to_vec();
    next.remove(10);
    next.insert(CHUNK * 3 + 20, item(6000));
    scene.refresh_from(Scene::new(next.clone()));
    assert_eq!(scene.items(), next);
    assert_eq!(scene.selected, [11].into_iter().collect());
    assert!(scene.highlighted.contains(&12) && scene.hidden.contains(&13));
    assert_eq!(scene.overlay, [item(9000)]);
    let reused = cache.reuse(&scene);
    let reused_count: usize = scene
        .revisions
        .iter()
        .zip(&reused)
        .filter(|(_, m)| m.is_some())
        .map(|(r, _)| r.range.len())
        .sum();
    assert_eq!(reused_count, 3 * CHUNK);
    let mut new = Vec::new();
    tessellate(&scene, transform, size, reused, |batch, _| {
        new.push(batch);
        true
    });
    for i in [1, 2, 4] {
        assert!(new.iter().any(|m| Arc::ptr_eq(m, &cache.mesh.chunks[i])));
    }
    let revisions = scene.revisions.clone();
    scene.refresh_from(Scene::new(next));
    assert!(Arc::ptr_eq(&scene.revisions, &revisions));
    scene.apply_delta(&[20], vec![item(7000)]);
    assert_eq!(scene.items().last().unwrap().id, 7000);
    assert_eq!(
        scene
            .revisions
            .iter()
            .flat_map(|r| r.range.clone())
            .collect::<Vec<_>>(),
        (0..5 * CHUNK).collect::<Vec<_>>()
    );
}
