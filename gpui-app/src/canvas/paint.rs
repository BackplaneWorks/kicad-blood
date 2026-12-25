use super::{Rect, Scene, Viewport, XY};
use gpui::{Path, Pixels, Point, Window, point, px, rgba};

// Transform each submitted path once. The mesh stays reusable across theme
// switches, and layer values from the engine never change.
/// The hole of a selected or a lit pad: darker than its copper, and the number still reads on it.
const CHOSEN_HOLE: u32 = 0xb08f2cff;
const LIT_HOLE: u32 = 0x239f97ff;

fn paper_ink(color: u32) -> u32 {
    let [r, g, b, a] = color.to_be_bytes();
    match color >> 8 {
        // Schematic knockouts and board / footprint drill holes.
        0x10161e | 0x0a0e14 => return 0xfafbfb00 | a as u32,
        c if c == super::PAD_HOLE >> 8 => return 0x33290c00 | a as u32, // holes under pad numbers
        0x3a3520 => return 0xfff2c600 | a as u32, // symbol body
        0xff9494 | 0xe05252 => return 0xa1293000 | a as u32, // symbol outlines and pins
        0x70dbda | 0x4ec9b0 => return 0x00686600 | a as u32, // pin names
        0xa3bffa | 0x7fb2e5 => return 0x23589600 | a as u32,
        0xf1f5fa | 0xe5edf4 => return 0x20354800 | a as u32, // labels and references
        0xffcc80 => return 0x8d450000 | a as u32,
        0xffffff => return color, // footprint pad numbers
        0xf2eda1 => return 0x45330000 | a as u32, // front silk
        0xe8b2a7 => return 0x66221b00 | a as u32, // back silk
        _ => {}
    }
    // Preserve hue and transparency. Leave already-dark copper intact.
    let luma = (54 * r as u32 + 183 * g as u32 + 19 * b as u32) / 256;
    if luma <= 102 {
        return color;
    }
    let shade = |v: u8| (v as u32 * 102 / luma) as u8;
    u32::from_be_bytes([shade(r), shade(g), shade(b), a])
}

fn paper_layer(color: u32) -> u32 {
    let ink = paper_ink(color);
    // Muted translucent fills overlap on multilayer boards. Leave enough
    // paper visible for the fine traces and silk printed above the pours.
    let alpha = ink & 0xff;
    if alpha < 0x80 {
        (ink & 0xffffff00) | (alpha / 3)
    } else {
        ink
    }
}

fn screen([x, y]: XY) -> Point<Pixels> {
    point(px(x as f32), px(y as f32))
}

/// Batches consecutive same-colour convex shapes without a Lyon tessellation
/// per wire, glyph or grid dot. Preserve painter order across colour changes.
#[derive(Default, Debug)]
pub(super) struct Batch {
    capture: Option<image::RgbImage>,
    paths: Vec<(Path<Pixels>, u32)>,
    color: u32,
    path: Option<Path<Pixels>>,
}

/// Vertices from which on a path takes no more: 4 MB.
const FULL: usize = 1 << 18;

impl Batch {
    fn flush(&mut self) {
        if let Some(mut path) = self.path.take() {
            // The box must not cut the soft edge of the outermost shapes.
            path.outset(px(1.));
            self.paths.push((path, self.color));
        }
    }
    /// Adds triangles made elsewhere. Every path costs time in every frame, so those of one colour share theirs.
    fn join(&mut self, path: Path<Pixels>, color: u32) {
        if color != self.color || self.path.as_ref().is_some_and(|path| path.vertex_count() >= FULL) {
            self.flush();
            self.color = color;
        }
        match &mut self.path {
            Some(last) => last.append(&path),
            None => self.path = Some(path),
        }
    }
    fn convex(&mut self, color: u32, vertices: &[XY]) {
        if let Some(surface) = self.capture.as_mut() {
            raster_polygon(surface, vertices, color);
            return;
        }
        if color != self.color || self.path.as_ref().is_some_and(|path| path.vertex_count() >= FULL) {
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
    pub(super) fn rect(&mut self, color: u32, [x, y, r, b]: Rect) {
        self.convex(color, &[[x, y], [r, y], [r, b], [x, b]]);
    }
    pub(super) fn line(&mut self, color: u32, [x, y]: XY, [r, b]: XY, width: f64) {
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
    fn grid(&mut self, view: &Viewport, [x, y, w, h]: Rect, light: bool) {
        let Some(step) = view.grid_step() else { return };
        // The lattice goes through the grid origin.
        let [ox, oy] = view.transform().project(view.grid_at);
        let first = |a: f64, o: f64| a + (o - a).rem_euclid(step);
        let mut i = first(x, ox);
        let j0 = first(y, oy);
        let color = if light { 0xb7c7cdff } else { 0x394654ff };
        let line = if light { 0xe1e9ebff } else { 0x202b36ff };
        if view.lines {
            let mut j = j0;
            while j < y + h {
                self.rect(line, [x, j.floor(), x + w, j.floor() + 1.]);
                j += step;
            }
        }
        while i < x + w {
            let a = i.floor();
            if view.lines {
                self.rect(line, [a, y, a + 1., y + h]);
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
    /// Whether this shows all there is of `scene` in the frame: the frame is within what was drawn, or the scene is.
    fn covers(&self, t: Transform, [x, y, w, h]: Rect, scene: &Scene) -> bool {
        let (z, [a, b]) = self.placement(t);
        let [right, bottom] = self.size.map(|v| v + MARGIN);
        z == 1.
            && (a - MARGIN <= x && b - MARGIN <= y && a + right >= x + w && b + bottom >= y + h
                || scene.bounds.is_none_or(|[l, u, r, d]| {
                    let ([l, u], [r, d]) = (self.transform.project([l, u]), self.transform.project([r, d]));
                    l >= -MARGIN && u >= -MARGIN && r <= right && d <= bottom
                }))
    }
    fn vertices(&self) -> usize {
        self.chunks.iter().map(|c| c.vertices()).sum()
    }
    fn paint(&self, w: &mut Window, t: Transform, light: bool) {
        let (zoom, delta) = self.placement(t);
        for (path, color) in self.chunks.iter().flat_map(|c| &c.paths) {
            w.paint_path_zoomed(path, screen(delta), zoom as f32, rgba(if light { paper_layer(*color) } else { *color }));
        }
    }
}

#[derive(Debug)]
pub(super) struct Cache {
    scene: Scene,
    mesh: Mesh,
    previous: Option<Mesh>,
    stream: Option<Stream>,
    /// Chunks that came from the stream and have not been sent to the GPU ahead of being shown.
    unsent: Vec<usize>,
    /// Frames still to be drawn before all of the mesh is on the GPU.
    settling: usize,
    failed: bool,
}

/// Vertices sent ahead in one frame, 32 MB: half of what the renderer sends in one. The Mac's GPU reads them where they
/// are written, without a copy pass, and takes 64 MB in the same time. On Windows (Radeon 780M, VCU118) a frame costs
/// 27 ms with 32 MB and 34 ms with 64 MB, so fewer frames are sooner done; 128 MB holds single frames up for 80 ms.
/// (Few in the tests, whose pictures are small.)
const AHEAD: usize = if cfg!(test) {
    1 << 13
} else if cfg!(any(target_os = "macos", target_os = "windows")) {
    1 << 22
} else {
    1 << 21
};
/// Vertices that go with the frame that shows them, as the renderer keeps that many at once: most pictures whole.
const AT_ONCE: usize = if cfg!(test) { AHEAD } else { 1 << 22 };

impl Cache {
    fn matches(&self, scene: &Scene) -> bool {
        self.same_source(scene) && std::sync::Arc::ptr_eq(&scene.revisions, &self.scene.revisions)
    }
    fn same_document(&self, scene: &Scene) -> bool {
        std::sync::Arc::ptr_eq(&scene.document, &self.scene.document)
    }
    fn same_source(&self, scene: &Scene) -> bool {
        self.same_document(scene)
            && scene.hidden == self.scene.hidden
            // What is drawn over the document is not in the mesh.
            && (scene.veiled ^ self.scene.veiled) & !super::class::OVER == 0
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

    /// What to show until the next picture of `scene` is ready.
    fn retire(self, scene: &Scene) -> Option<Mesh> {
        match self.stream {
            _ if !self.same_document(scene) => None,
            Some(_) => self.previous,
            // Part of a picture.
            None if self.failed => self.previous,
            // One not on the GPU yet holds up the frame that shows it.
            None if self.previous.is_some() && !self.unsent.is_empty() => self.previous,
            None => Some(self.mesh),
        }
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
                if Window::KEPT_VERTICES > 0 {
                    self.unsent.push(index);
                }
                stream.remaining -= 1;
                if stream.remaining == 0 {
                    self.stream = None;
                    break;
                }
            }
        }
        self.settle();
    }

    /// Lets go of the last picture once this one is whole and on the GPU but for what goes with one frame.
    fn settle(&mut self) {
        if self.stream.is_none() && !self.failed && self.unsent.iter().map(|&i| self.mesh.chunks[i].vertices()).sum::<usize>() <= AT_ONCE {
            self.unsent.clear();
            if let Some(last) = self.previous.take() {
                // Both together may have been more than is kept: the rest follows with the frames that show it.
                let over = (last.vertices() + self.mesh.vertices()).saturating_sub(Window::KEPT_VERTICES);
                self.settling = if Window::KEPT_VERTICES > 0 { over.div_ceil(AHEAD) } else { 0 };
            }
        }
    }

    /// The chunks whose turn it is to be sent.
    fn next(&mut self) -> Vec<std::sync::Arc<Batch>> {
        let mut out = vec![];
        let mut room = AHEAD;
        while let Some(&i) = self.unsent.last() {
            let count = self.mesh.chunks[i].vertices();
            if count > room && !out.is_empty() {
                break;
            }
            self.unsent.pop();
            room = room.saturating_sub(count);
            if count > 0 {
                out.push(self.mesh.chunks[i].clone());
            }
        }
        out
    }

    /// Send some of the new picture while the last is shown. A picture sent as a whole with the first frame that
    /// shows it holds that frame up, or the next one that somebody waits for.
    fn send(&mut self, w: &mut Window) {
        for batch in self.next() {
            for (path, _) in &batch.paths {
                w.send_path_ahead(path);
            }
        }
        if self.stream.is_some() || self.previous.is_some() && !self.failed || !self.unsent.is_empty() || self.settling > 0 {
            w.request_animation_frame();
        }
        self.settling = self.settling.saturating_sub(1);
    }
}

impl Batch {
    fn vertices(&self) -> usize {
        self.paths.iter().map(|(path, _)| path.vertex_count()).sum()
    }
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
        false,
        (start..end).filter(|&i| !scene.veils(i)).map(|i| (&scene.items[i], scene.boxes[i])),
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
        let mut whole = Batch::default();
        for (path, color) in self.batches.drain(..).flat_map(|(_, b)| b.paths) {
            whole.join(path, color);
        }
        whole.flush();
        Some(whole)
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
    ensure_mesh(None, &view, &view.cache, scene, frame);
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
    slot: &std::cell::RefCell<Option<Cache>>,
    scene: &Scene,
    frame: Rect,
) {
    let t = view.transform();
    let [x, y, width, height] = frame;
    let mut slot = slot.borrow_mut();
    if let Some(c) = slot.as_mut() {
        c.receive();
    }
    if !slot
        .as_ref()
        .is_some_and(|c| c.matches(scene) && c.mesh.covers(t, frame, scene))
    {
        let mut transform = Transform {
            scale: t.scale,
            offset: [t.offset[0] - x, t.offset[1] - y],
        };
        let mut size = [width, height];
        let mut reuse = Vec::new();
        // The last picture stays up while a layer or a class is being switched, too.
        let previous = slot.take().and_then(|c| {
            if c.same_source(scene) && !c.failed && c.stream.is_none() && c.mesh.covers(t, frame, scene) {
                transform = c.mesh.transform;
                size = c.mesh.size;
                reuse = c.reuse(scene);
            }
            c.retire(scene)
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
            classes: scene.classes.clone(),
            nets: scene.nets.clone(),
            veiled: scene.veiled,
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
                veiled: base.veiled,
                colors: base.colors,
                ..Scene::default()
            },
            mesh,
            previous: previous.filter(|_| stream.is_some()),
            stream,
            unsent: vec![],
            settling: 0,
            failed: false,
        });
    }
    let cache = slot.as_mut().unwrap();
    cache.receive();
}

pub(super) fn draw(w: &mut Window, cx: &gpui::App, view: &Viewport, scene: &Scene, frame: Rect, background: u32, light: bool) {
    let start = std::time::Instant::now();
    let mut batch = Batch::default();
    if scene.veiled & super::class::GRID == 0 {
        batch.grid(view, frame, light);
    }
    let t = view.transform();
    let [x, y, width, height] = frame;
    geometry(&mut batch, scene, t, [x, y, x + width, y + height], false,
        scene.worksheet.iter().map(|i| (i, i.bounds())));
    batch.flush();
    batch.paint(w, [0.; 2]);
    batch.paths.clear();
    for picture in scene.prints() { picture.paint(w, t, frame); }
    super::pictures::forget(w, &view.prints, &[&scene.logos, &scene.pictures]);
    ensure_mesh(Some(cx.background_executor()), view, &view.cache, scene, frame);
    let mut slot = view.cache.borrow_mut();
    let cache = slot.as_mut().unwrap();
    cache.send(w);
    // Avoid submitting a nearly full mesh twice on consecutive frames.
    // Keep the previous picture during edits, but allow progressive display
    // on slow opens after the typical board's first-frame budget.
    if let Some(previous) = &cache.previous {
        previous.paint(w, t, light);
    } else if cache
        .stream
        .as_ref()
        .is_none_or(|s| s.started.elapsed().as_millis() >= 50)
    {
        cache.mesh.paint(w, t, light);
    }
    let mut complete = cache.stream.is_none() && cache.previous.is_none() && !cache.failed;
    drop(slot);
    match &scene.review {
        None => drop(view.review.take()),
        Some(review) => {
            batch.rect(review.veil(background), [x, y, x + width, y + height]);
            batch.flush();
            batch.paint(w, [0.; 2]);
            batch.paths.clear();
            ensure_mesh(Some(cx.background_executor()), view, &view.review, &review.visible(scene), frame);
            let mut slot = view.review.borrow_mut();
            let cache = slot.as_mut().unwrap();
            cache.send(w);
            complete &= cache.stream.is_none() && cache.previous.is_none() && !cache.failed;
            // A schematic has thin strokes on bare paper. A board has
            // solid copper and dark pad labels that need bright fills.
            cache.previous.as_ref().unwrap_or(&cache.mesh).paint(w, t, light && scene.nets.is_empty());
        }
    }

    overlays(&mut batch, scene, t, frame, false, light);
    // KiCad marks the origins with a cross in a circle, one of them slanted. None at the page's corner.
    let grid = view.grid_at != [0.; 2] && scene.veiled & super::class::GRID == 0;
    let ink = if light { 0x50646eff } else { 0xb4c3cdff };
    for (at, color, slant) in [(view.grid_at, ink, true)].into_iter().filter(|_| grid).chain([(view.drill_at, 0xd23c3cff, false)].into_iter().filter(|m| m.0 != [0.; 2])) {
        let [a, b] = t.project(at);
        if a < x - 20. || a > x + width + 20. || b < y - 20. || b > y + height + 20. {
            continue;
        }
        batch.arc(color, [a, b], 9., 0., 360., 1.25);
        let (u, v) = if slant { (9., 9.) } else { (13., 0.) };
        batch.line(color, [a - u, b - v], [a + u, b + v], 1.25);
        batch.line(color, [a - v, b + u], [a + v, b - u], 1.25);
    }
    if let Some(cursor) = view.cursor {
        let [a, b] = t.project(view.magnet.unwrap_or(view.snap(cursor))).map(f64::floor);
        batch.rect(if light { 0x164f63c0 } else { 0xcbf1ffa0 }, [x, b, x + width, b + 1.]);
        batch.rect(if light { 0x164f63c0 } else { 0xcbf1ffa0 }, [a, y, a + 1., y + height]);
    }
    batch.flush();
    batch.paint(w, [0.; 2]);
    let submitted = std::time::Instant::now();
    let last = view.stats.get();
    let frame = last.frames + 1;
    view.stats.set(super::FrameStats {
        submitted: Some(submitted),
        paint_time: submitted - start,
        complete,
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

fn overlays(batch: &mut Batch, scene: &Scene, t: Transform, [x, y, width, height]: Rect, picture: bool, light: bool) {
    if let Some(plan) = scene.plan.as_ref().filter(|_| scene.review.is_none()) {
        super::plan::draw(batch, plan, t, [x, y, x + width, y + height]);
        batch.flush();
    }
    let planned = batch.paths.len();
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
    let held = scene.held(&scene.selected);
    // Draw transient probes below local selection. Skip overlaps so translucent pours
    // are only highlighted once, and leave the cached board geometry alone.
    if let Some(probe) = &scene.probe {
        let items = probe.indices.iter().copied().filter_map(|i| {
            let item = scene.items.get(i)?;
            if scene.veils(i) || held.has(i, item) || scene.stands_out(i) {
                return None;
            }
            Some((item, scene.boxes[i]))
        });
        shapes(batch, scene, t, [x, y, x + width, y + height], (true, false), items);
    }
    // Selection and highlight changes must not invalidate board geometry.
    if !scene.selected.is_empty() || !scene.highlighted.is_empty() || !scene.lit_nets.is_empty() {
        for (i, (item, area)) in scene.items.iter().zip(scene.boxes.iter().copied()).enumerate() {
            let (lit, chosen) = (scene.stands_out(i), held.has(i, item));
            if (lit || chosen) && !scene.veils(i) {
                shapes(batch, scene, t, [x, y, x + width, y + height], (lit, chosen), std::iter::once((item, area)));
            }
        }
    }
    if scene.veiled & super::class::RATSNEST == 0 && scene.review.is_none() {
        let across = width;
        let mut wire = |[a, b]: [XY; 2], color, width| {
            let ([a, b], [c, d]) = (t.project(a), t.project(b));
            if a.max(c) >= x && a.min(c) <= x + across && b.max(d) >= y && b.min(d) <= y + height {
                batch.line(color, [a, b], [c, d], width);
            }
        };
        scene.airwires.iter().for_each(|w| wire(*w, 0xe6fbffd8, 1.2));
        scene.guides.iter().for_each(|w| wire(*w, 0xffffffff, 2.));
    }
    geometry(
        batch,
        scene,
        t,
        [x, y, x + width, y + height],
        false,
        scene.overlay.iter().map(|i| (i, i.bounds())),
    );
    // Editor ink goes on paper. Badges and callout text below have their
    // own opaque dark plates and keep the actor / net colour.
    if light {
        batch.flush();
        for (_, color) in &mut batch.paths[planned..] {
            *color = match *color {
                0x10161eff => 0xffffffff, // selected pad number
                0xffffffff => 0x163e62ff, // routing guides
                0xffe26aff => 0xad4c00ff,
                CHOSEN_HOLE => 0x6b2c00ff,
                LIT_HOLE => 0x0d3b38ff,
                _ => paper_ink(*color),
            };
        }
    }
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
    let markers = scene.review.as_ref().is_none_or(|r| r.markers) && scene.veiled & super::class::MARKERS == 0;
    for marker in scene.markers.iter().filter(|_| markers) {
        let [a, b] = t.project(marker.at);
        if a < x - 10. || a > x + width + 10. || b < y - 10. || b > y + height + 10. {
            continue;
        }
        batch.arc(0x10161eff, [a, b], 7., 0., 360., 4.);
        batch.arc(marker.color, [a, b], 7., 0., 360., 2.);
        batch.disk(marker.color, [a, b], 2.);
    }
    if let Some(review) = &scene.review {
        super::review::notes(batch, review, t, [x, y, x + width, y + height], picture);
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
/// How far `p` is from the line from `a` to `b`.
fn off(p: XY, a: XY, b: XY) -> f64 {
    let ([u, v], [x, y]) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let len = u * u + v * v;
    let k = if len > 0. { ((x * u + y * v) / len).clamp(0., 1.) } else { 0. };
    (x - k * u).hypot(y - k * v)
}
fn disk([x, y]: XY, r: f64) -> Vec<XY> {
    // Few corners for a dot, as large as the circle: one with less in it looks fainter. Off by 0.11 pixels at most.
    let (n, r) = match r {
        _ if r < 0.434 => (4, r * 1.2533),
        _ if r < 1.1 => (6, r * 1.0996),
        _ if r < 2. => (8, r * 1.0539),
        _ => (segments(r), r),
    };
    let corner = |i| {
        let (s, c) = (TAU * i as f64 / n as f64).sin_cos();
        [x + c * r, y + s * r]
    };
    (0..n).map(corner).collect()
}
/// A line with round ends as one outline: half a circle round each end.
fn capsule(a: XY, b: XY, r: f64) -> Vec<XY> {
    let half = if r < 1.5 { 4 } else { segments(r).div_ceil(2) };
    let from = (b[1] - a[1]).atan2(b[0] - a[0]) - PI * 0.5;
    let corner = |[x, y]: XY, from: f64, i: usize| {
        let (s, c) = (from + PI * i as f64 / half as f64).sin_cos();
        [x + c * r, y + s * r]
    };
    (0..=half).map(|i| corner(b, from, i)).chain((0..=half).map(|i| corner(a, from + PI, i))).collect()
}
impl Batch {
    /// Fills any contour, even-odd.
    pub(super) fn area(&mut self, color: u32, pts: &[XY]) {
        if pts.len() < 2 {
            return;
        }
        if let Some(surface) = self.capture.as_mut() {
            return raster_polygon(surface, pts, color);
        }
        let mut pb = gpui::PathBuilder::fill();
        pb.move_to(screen(pts[0]));
        for &p in &pts[1..] {
            pb.line_to(screen(p));
        }
        pb.close();
        // Triangles, not outlines, are joined: outlines that overlap would cut each other out.
        if let Ok(path) = pb.build() {
            self.join(path, color);
        }
    }
    pub(super) fn disk(&mut self, color: u32, p: XY, r: f64) {
        self.convex(color, &disk(p, r));
    }
    fn stroke(&mut self, color: u32, a: XY, b: XY, width: f64) {
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        if len <= 1e-8 {
            return self.disk(color, a, width * 0.5);
        }
        if width <= 1.5 {
            // Too thin for round ends, but a dot would not be seen without any.
            let [u, v] = if len < 2. * width { [0, 1].map(|i| (b[i] - a[i]) * 0.5 * width / len) } else { [0., 0.] };
            return self.line(color, [a[0] - u, a[1] - v], [b[0] + u, b[1] + v], width);
        }
        self.convex(color, &capsule(a, b, width * 0.5));
    }
    /// Lines through `points`, without those that are less than a tenth of a pixel off the line past them.
    fn strokes(&mut self, color: u32, mut points: impl Iterator<Item = XY>, width: f64) {
        let Some(mut last) = points.next() else { return };
        let Some(mut end) = points.next() else { return self.stroke(color, last, last, width) };
        let mut passed = Vec::new();
        for q in points {
            passed.push(end);
            if passed.len() > 16 || passed.iter().any(|&p| off(p, last, q) > 0.1) {
                self.stroke(color, last, end, width);
                last = end;
                passed.clear();
            }
            end = q;
        }
        self.stroke(color, last, end, width);
    }
    pub(super) fn arc(&mut self, color: u32, [x, y]: XY, r: f64, start: f64, sweep: f64, width: f64) {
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
    pub(super) fn text(&mut self, color: u32, p: XY, text: &str, h: f64, angle: f64) {
        if h < 1.5 {
            return;
        }
        let rot = (-angle).to_radians().sin_cos();
        let lines = text.lines().count();
        for (index, line) in text.lines().enumerate() {
            let center = super::text_width(line) * 0.5;
            let row = (index as f64 - (lines as f64 - 1.) * 0.5) * 1.6;
            super::text::layout(line, |x, advance, run, glyph| {
                let at = |dx, dy| rotate([(x - center + dx) * h, (row + dy) * h], rot, p);
                let width =
                    (h * run.scale / if glyph.starts_with(b"Po") { 15. } else { 7. }).max(0.8);
                if let Some(y) = run.bar {
                    self.stroke(color, at(0., y), at(advance, y), width);
                }
                let mut prev = None;
                for pair in glyph[2..].chunks_exact(2) {
                    if pair == b" R" {
                        prev = None;
                        continue;
                    }
                    let dx = (pair[0] as f64 - glyph[0] as f64) / 21.;
                    let dy = (pair[1] as f64 - 90.) / 21. + 0.5;
                    let q = at(dx * run.scale, dy * run.scale + run.y);
                    if let Some(a) = prev {
                        self.stroke(color, a, q, width);
                    }
                    prev = Some(q);
                }
            });
        }
    }
}

fn geometry<'a>(batch: &mut Batch, scene: &Scene, t: Transform, frame: Rect, lit: bool, items: impl Iterator<Item = (&'a super::Item, Rect)>) {
    shapes(batch, scene, t, frame, (lit, false), items);
}
/// `lit` shapes stand out, `chosen` ones are selected.
fn shapes<'a>(
    batch: &mut Batch,
    scene: &Scene,
    t: Transform,
    [x, y, r, b]: Rect,
    (lit, chosen): (bool, bool),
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
        let color = if item.layer == super::PAD_NUMBER_LAYER
            && (lit || chosen || scene.selected.contains(&item.id) || scene.highlighted.contains(&item.id))
        {
            0x10161eff
        } else if item.layer == super::PAD_HOLE_LAYER && (chosen || scene.selected.contains(&item.id)) {
            CHOSEN_HOLE
        } else if item.layer == super::PAD_HOLE_LAYER && (lit || scene.highlighted.contains(&item.id)) {
            LIT_HOLE
        } else if chosen || scene.selected.contains(&item.id) {
            0xffe26aff
        } else if lit || scene.highlighted.contains(&item.id) {
            // Pours lie over each other, and what is on them has to stay readable.
            let alpha = scene.colors.get(&item.layer).copied().unwrap_or(item.color) & 0xff;
            0x48fff300 | if matches!(item.shape, Shape::Polygon(..)) && alpha < 0xff { alpha / 8 } else { alpha }
        } else if item.color == super::pictures::FRAME {
            continue;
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
            // Letters too small to read are left out.
            Shape::Strokes(_, _, h, _) if h * s < 1.5 => {}
            Shape::Strokes(lines, w, ..) => {
                for line in lines.iter() {
                    batch.strokes(color, line.iter().map(|&p| t.project(p)), width(*w));
                }
            }
            Shape::Polygon(v, w) => {
                if v.len() < 2 {
                    continue;
                }
                if *w > 0. {
                    batch.strokes(color, v.last().into_iter().chain(v.iter()).map(|&p| t.project(p)), width(*w));
                } else {
                    let pts: Vec<_> = v.iter().map(|&p| t.project(p)).collect();
                    batch.area(color, &pts);
                }
            }
        }
    }
}

#[test]
fn light_layers_retain_alpha_and_contrast() {
    for layer in ["F.Cu", "B.Cu", "F.SilkS", "Edge.Cuts", "Wires", "Labels", "Symbols", "Sheets"] {
        let color = crate::theme::layer_color_u32(layer) << 8 | 0x52;
        let [r, g, b, a] = paper_ink(color).to_be_bytes();
        assert_eq!(a, 0x52);
        let luma = 54 * r as u32 + 183 * g as u32 + 19 * b as u32;
        assert!(luma < 108 * 256, "{layer}");
    }
    assert_eq!(paper_ink(0x10161eff), 0xfafbfbff);
    assert_eq!(paper_layer(0xc83434ff), 0xc83434ff);
    assert_eq!(paper_layer(0xc8343452), 0xc834341b);
}

#[test]
fn highlighted_pad_keeps_a_contrasting_number() {
    use super::Item;
    let mut scene = Scene::new(vec![
        Item {
            id: 1,
            layer: 0,
            color: 0xff0000ff,
            shape: Shape::Rect([0., 0.], [2., 2.], 0., 0.),
        },
        Item {
            id: 1,
            layer: super::PAD_HOLE_LAYER,
            color: super::PAD_HOLE,
            shape: Shape::Circle([0., 0.], 0.5, 0.),
        },
        Item {
            id: 1,
            layer: super::PAD_NUMBER_LAYER,
            color: 0xffffffff,
            shape: Shape::Text([0., 0.], "1".into(), 1., 0.),
        },
    ]);
    let luma = |c: u32| {
        let [r, g, b, _] = c.to_be_bytes().map(|v| (v as f64 / 255.).powf(2.2));
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let contrast = |a: u32, b: u32| (luma(a) / luma(b)).max(luma(b) / luma(a));
    // Neither lit nor selected, the number is white in both themes.
    assert!(contrast(super::PAD_HOLE, 0xffffffff) > 4.5 && contrast(paper_ink(super::PAD_HOLE), 0xffffffff) > 4.5);
    for (light, selected, fill, hole, ink) in [
        (false, false, 0x48fff3ff, LIT_HOLE, 0x10161eff),
        (true, false, paper_ink(0x48fff3ff), 0x0d3b38ff, 0xffffffff),
        (false, true, 0xffe26aff, CHOSEN_HOLE, 0x10161eff),
        (true, true, 0xad4c00ff, 0x6b2c00ff, 0xffffffff),
    ] {
        scene.highlighted.insert(1);
        if selected {
            scene.selected.insert(1);
        }
        let mut batch = Batch::default();
        overlays(
            &mut batch,
            &scene,
            Transform {
                offset: [20., 20.],
                scale: 10.,
            },
            [0., 0., 40., 40.],
            false,
            light,
        );
        batch.flush();
        assert_eq!(
            batch.paths.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            [fill, hole, ink]
        );
        assert!(contrast(hole, ink) > 4.5 && contrast(fill, hole) > 1.8, "{light} {selected}: {} {}", contrast(hole, ink), contrast(fill, hole));
    }
}

#[test]
fn probe_paints_only_the_named_pad_and_yields_to_selection() {
    let pad = (1 << 51) | (1 << 49) | 1;
    let item = |x| super::Item {
        id: 7,
        layer: 0,
        color: 0xff0000ff,
        shape: Shape::Rect([x, 0.], [x + 1., 1.], 0., 0.),
    };
    let mut scene = Scene::new(vec![item(0.), item(2.)]);
    scene.pieces = [(0, pad), (1, pad + 1)].into();
    let colors = |scene: &Scene| {
        let mut batch = Batch::default();
        let t = Transform { offset: [2., 2.], scale: 10. };
        overlays(&mut batch, scene, t, [0., 0., 40., 40.], false, false);
        batch.flush();
        batch.paths.iter().map(|(_, c)| *c).collect::<Vec<_>>()
    };
    scene.set_probe(&[pad], &[]);
    assert_eq!(colors(&scene), [0x48fff3ff]);
    scene.selected.insert(pad);
    assert_eq!(colors(&scene), [0xffe26aff]);
    scene.set_probe(&[pad + 1], &[]);
    assert_eq!(colors(&scene), [0x48fff3ff, 0xffe26aff]);
    scene.set_probe(&[], &[]);
    assert_eq!(colors(&scene), [0xffe26aff]);
}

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
            Shape::Polygon([[0., 0.], [2., 0.], [1., 2.]].into(), 0.),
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
        false,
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
    base.lit_nets.clear();
    base.probe = None;
    geometry(&mut batch, &base, t, frame, false, scene.worksheet.iter().map(|i| (i, i.bounds())));
    if let Some(surface) = &mut batch.capture {
        for picture in scene.prints() { picture.raster(surface, t); }
    }
    geometry(
        &mut batch,
        &base,
        t,
        frame,
        false,
        scene.items.iter().zip(scene.boxes.iter().copied()),
    );
    if let Some(review) = &scene.review {
        batch.rect(review.veil(0x10161e), frame);
        let shown = review.visible(scene);
        geometry(&mut batch, &shown, t, frame, false, shown.items.iter().zip(shown.boxes.iter().copied()));
    }
    overlays(&mut batch, scene, t, frame, true, false);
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
    ensure_mesh(None, &view, &view.cache, &scene, frame);
    let reused = || {
        Arc::ptr_eq(
            &first,
            &view.cache.borrow().as_ref().unwrap().mesh.chunks[0],
        )
    };
    assert!(reused());
    let smaller = [44., 32., 500., 350.];
    view.measure(smaller);
    ensure_mesh(None, &view, &view.cache, &scene, smaller);
    assert!(!reused());
    scene.hidden.insert(1);
    ensure_mesh(None, &view, &view.cache, &scene, smaller);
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

/// A picture of `scene`, and the cache after a zoom step from it: the next one is whole and none of it sent.
#[cfg(all(test, target_os = "linux"))]
fn zoomed(scene: &Scene) -> (Arc<Batch>, Cache) {
    let frame = [44., 32., 1208., 894.];
    let mut view = Viewport::default();
    view.adopt(prepare(scene, frame));
    let last = view.cache.borrow().as_ref().unwrap().mesh.chunks[0].clone();
    view.zoom(gpui::point(gpui::px(300.), gpui::px(300.)), 1.5);
    ensure_mesh(None, &view, &view.cache, scene, frame);
    let cache = view.cache.take().unwrap();
    assert!(cache.stream.is_none() && cache.unsent.len() == 3);
    (last, cache)
}

#[cfg(all(test, target_os = "linux"))]
fn dots() -> Scene {
    let dot = |i: usize| super::Item { id: i as u64, layer: 1, color: 0xffffffff, shape: Shape::Line([0., 0.], [10., 5.], 0.01) };
    Scene::new((0..CHUNK * 2 + 1).map(dot).collect())
}

#[test]
#[cfg(target_os = "linux")]
fn the_last_picture_stays_until_the_next_is_on_the_gpu() {
    let (last, mut cache) = zoomed(&dots());
    assert!(Arc::ptr_eq(&last, &cache.previous.as_ref().unwrap().chunks[0]));
    let mut sent = vec![];
    while cache.previous.is_some() {
        let turn = cache.next();
        assert!(turn.len() == 1 || turn.iter().map(|b| b.vertices()).sum::<usize>() <= AHEAD);
        sent.extend(turn);
        cache.receive();
    }
    // What fits in one frame goes with the first that shows it.
    let left = cache.mesh.chunks.iter().filter(|c| !sent.iter().any(|s| Arc::ptr_eq(s, c)));
    assert!(!sent.is_empty() && left.map(|c| c.vertices()).sum::<usize>() <= AT_ONCE);
    assert!(cache.unsent.is_empty() && cache.settling == 0);
    // One that was never finished does not take its place.
    let (_, mut cache) = zoomed(&dots());
    cache.failed = true;
    cache.unsent.clear();
    cache.receive();
    assert!(cache.previous.is_some());
}

#[test]
#[cfg(target_os = "linux")]
fn a_change_goes_on_from_the_last_picture_that_was_ready() {
    let scene = dots();
    for (sent, failed, stays) in [(false, false, true), (true, false, false), (false, true, true), (true, true, true)] {
        let (last, mut cache) = zoomed(&scene);
        cache.failed = failed;
        if sent {
            cache.unsent.clear();
        }
        let shown = cache.retire(&scene).unwrap();
        assert_eq!(Arc::ptr_eq(&last, &shown.chunks[0]), stays, "sent {sent}, failed {failed}");
    }
    // The first picture has none before it.
    let cache = prepare(&scene, [44., 32., 1208., 894.]).cache;
    assert!(cache.previous.is_none() && !cache.unsent.is_empty() && cache.retire(&scene).is_some());
}

#[test]
fn the_last_picture_stays_while_visibility_changes() {
    let mut scene = Scene::new(vec![super::Item {
        id: 1,
        layer: 1,
        color: 0xffffffff,
        shape: Shape::Line([0., 0.], [10., 5.], 0.01),
    }]);
    let frame = [44., 32., 1208., 894.];
    let mut view = Viewport::default();
    view.adopt(prepare(&scene, frame));
    let first = view.cache.borrow().as_ref().unwrap().mesh.chunks[0].clone();
    // The grid, markers and ratsnest are drawn over the picture, which stays as it is.
    scene.veiled = super::class::OVER;
    ensure_mesh(None, &view, &view.cache, &scene, frame);
    let cache = view.cache.take().unwrap();
    assert!(Arc::ptr_eq(&first, &cache.mesh.chunks[0]));
    // Anything else is drawn anew, behind the old picture.
    scene.veiled |= super::class::TRACKS;
    scene.hidden.insert(1);
    assert!(!cache.same_source(&scene));
    assert!(Arc::ptr_eq(&first, &cache.retire(&scene).unwrap().chunks[0]));
    // Another document never shows through.
    let cache = prepare(&scene, frame).cache;
    assert!(cache.retire(&Scene::new(scene.items().to_vec())).is_none());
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
        unsent: vec![],
        settling: 0,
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

#[test]
fn a_lit_net_leaves_the_other_pads_of_its_footprint() {
    let pad = |x: f64| super::Item { id: 7, layer: 0, color: 0xc83434ff, shape: Shape::Rect([x, 5.], [2., 2.], 0., 0.) };
    let mut scene = Scene::new(vec![pad(2.), pad(6.)]);
    scene.nets = [super::net_key("VBUS"), super::net_key("GND")].into();
    scene.lit_nets.insert(super::net_key("GND"));
    let at = |scene: &Scene| {
        let shot = image::load_from_memory(&capture_png(scene, ([4., 5.], 10.), 80, 40).unwrap()).unwrap().to_rgb8();
        [20, 60].map(|x| shot.get_pixel(x, 20).0)
    };
    assert_eq!(at(&scene), [[200, 52, 52], [72, 255, 243]]);
    scene.lit_nets.clear();
    assert_eq!(at(&scene), [[200, 52, 52]; 2]);
}

#[test]
fn a_picture_with_the_whole_scene_serves_any_pan() {
    let line = |id, a, b| super::Item { id, layer: 1, color: 0xffffffff, shape: Shape::Line(a, b, 0.01) };
    let mut scene = Scene::new(vec![line(1, [0., 0.], [10., 5.])]);
    let frame = [44., 32., 800., 600.];
    let mesh = Mesh { transform: Transform { scale: 20., offset: [10., 10.] }, size: [800., 600.], chunks: Vec::new() };
    let at = |scale, x| Transform { scale, offset: [x, 42.] };
    assert!(mesh.covers(at(20., 54.), frame, &scene));
    assert!(mesh.covers(at(20., -5000.), frame, &scene), "nothing was left out that the pan could bring in");
    assert!(!mesh.covers(at(21., 54.), frame, &scene), "another scale needs its own curves");
    // What lies past the margin was left out, so a far pan needs a new picture and a short one does not.
    scene.apply_delta(&[], vec![line(2, [100., 0.], [101., 0.])]);
    assert!(mesh.covers(at(20., 0.), frame, &scene));
    assert!(!mesh.covers(at(20., -900.), frame, &scene));
}

#[test]
fn areas_of_one_colour_share_a_path_and_lose_nothing() {
    let square = |x: f64| [[x, 0.], [x + 10., 0.], [x + 10., 10.], [x, 10.]];
    // A frame round a hole, its outline cut open once as pours are saved.
    let holed = [[0., 0.], [30., 0.], [30., 30.], [0., 30.], [0., 0.], [10., 10.], [10., 20.], [20., 20.], [20., 10.], [10., 10.]];
    let size = |shapes: &[(u32, &[XY])]| {
        let mut batch = Batch::default();
        for (color, points) in shapes {
            batch.area(*color, points);
        }
        batch.flush();
        batch.paths.iter().map(|(path, color)| (*color, path.vertex_count())).collect::<Vec<_>>()
    };
    let (a, b) = (square(0.), square(5.));
    // They overlap, and still each keeps its triangles.
    assert_eq!(size(&[(1, &a), (1, &b)]), [(1, 12)]);
    let one = size(&[(1, &holed)])[0].1;
    assert_eq!(size(&[(1, &holed), (1, &a), (1, &holed)]), [(1, 2 * one + 6)]);
    // Another colour between them keeps its place.
    assert_eq!(size(&[(1, &a), (2, &b), (1, &a)]), [(1, 6), (2, 6), (1, 6)]);
    // Bounds take in what was added, or it would be clipped.
    let mut batch = Batch::default();
    batch.rect(1, [0., 0., 1., 1.]);
    batch.area(1, &square(50.));
    batch.flush();
    let mut whole = Batch::default();
    whole.area(1, &[[0., 0.], [60., 0.], [60., 10.], [0., 10.]]);
    whole.flush();
    assert_eq!(batch.paths[0].0.bounds(), whole.paths[0].0.bounds());
    // A full path takes no more.
    let mut batch = Batch::default();
    for _ in 0..FULL / 6 + 2 {
        batch.area(1, &a);
    }
    batch.flush();
    assert_eq!(batch.paths.len(), 2);
}

#[test]
fn dots_and_round_ends_keep_their_size() {
    // Twice the area of each corner's triangle, all turning the same way or the outline is not convex.
    let area = |v: &[XY]| {
        let turn = |a: XY, b: XY, c: XY| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        assert!((0..v.len()).all(|i| turn(v[i], v[(i + 1) % v.len()], v[(i + 2) % v.len()]) > -1e-9));
        v[1..].windows(2).map(|w| turn(v[0], w[0], w[1])).sum::<f64>() * 0.5
    };
    for r in [0.2, 0.4339, 0.434, 0.439, 1.0999, 1.1, 1.9999] {
        let dot = disk([50., 50.], r);
        assert!((area(&dot) / (PI * r * r) - 1.).abs() < 1e-3 && dot.len() <= 8, "{r}");
        assert!(dot.iter().all(|p| (p[0] - 50.).hypot(p[1] - 50.) < r + 0.11));
    }
    for (r, len) in [(0.8, 0.1), (1.4, 9.), (1.6, 4.), (10., 7.), (200., 1000.)] {
        for (s, c) in [0.3, 1.9, 3.1, 5.5_f64].map(f64::sin_cos) {
            let whole = len * 2. * r + PI * r * r;
            let got = area(&capsule([50., 50.], [50. + len * c, 50. + len * s], r));
            assert!(got <= whole && whole - got < (PI * r * r * 0.1).min(PI * 2. * r * 0.25), "{r} {len}: {got} of {whole}");
        }
    }
    // A single point is a dot, thin or not. Turns too small to see go, the ends stay.
    let drawn = |points: Vec<XY>, width| {
        let mut batch = Batch::default();
        batch.strokes(1, points.into_iter(), width);
        batch.flush();
        batch.vertices()
    };
    assert_eq!((drawn(vec![[5., 5.]], 1.), drawn(vec![[5., 5.]], 3.), drawn(vec![], 2.)), (12, 18, 0));
    assert_eq!(drawn(vec![[0., 0.], [0.05, 0.], [3., 0.]], 1.), 6);
    assert_eq!(drawn(vec![[0., 0.], [3., 0.], [1., 0.]], 1.), 12, "a line back over itself");
    assert_eq!(drawn(vec![[0., 0.], [3., 0.], [3., 3.], [0., 0.]], 1.), 18);
    // Half a circle of 60 points stays round.
    let few = drawn((0..60).map(|i| (PI * i as f64 / 59.).sin_cos()).map(|(s, c)| [4. * c, 4. * s]).collect(), 1.) / 6;
    assert!((6..=10).contains(&few), "{few}");
}

#[test]
#[ignore = "real Blood library and KB_TEST_BOARD: prints what a picture's vertices are for"]
fn where_the_vertices_go() {
    let path = std::path::PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
    let scene = crate::engine::Document::open(&path).unwrap().scene().unwrap();
    let [l, u, r, d] = scene.bounds.unwrap();
    let size = [716., 660.];
    let fit = (size[0] / (r - l)).min(size[1] / (d - u)) * 0.9;
    std::thread::scope(|threads| {
        for zoom in [1., 1.25, 2., 3., 5., 7.45] {
            let scene = &scene;
            threads.spawn(move || {
                let scale = fit * zoom;
                let t = Transform { scale, offset: [size[0] * 0.5 - (l + r) * 0.5 * scale, size[1] * 0.5 - (u + d) * 0.5 * scale] };
                let mut all = std::collections::BTreeMap::<String, (usize, usize)>::new();
                for (i, item) in scene.items.iter().enumerate() {
                    let mut batch = Batch::default();
                    let frame = [-MARGIN, -MARGIN, size[0] + MARGIN, size[1] + MARGIN];
                    geometry(&mut batch, scene, t, frame, false, std::iter::once((item, scene.boxes[i])));
                    batch.flush();
                    let wide = |w: f64| if w * scale > 1.5 { "wide" } else { "thin" };
                    let kind = match &item.shape {
                        Shape::Line(_, _, w) => format!("line {}", wide(*w)),
                        Shape::Circle(_, r, w) if *w <= 0. => format!("disk {}", if r * scale < 1.5 { "small" } else { "large" }),
                        Shape::Circle(..) => "ring".into(),
                        Shape::Arc(..) => "arc".into(),
                        Shape::Rect(_, _, _, r) => format!("pad {}", if *r > 0. { "round" } else { "square" }),
                        Shape::Text(..) => "text".into(),
                        Shape::Strokes(_, w, ..) => format!("letters {}", wide(*w)),
                        Shape::Polygon(_, w) if *w > 0. => format!("outline {}", wide(*w)),
                        Shape::Polygon(..) => "area".into(),
                    };
                    let n = batch.vertices();
                    if n > 0 {
                        let sum = all.entry(kind).or_default();
                        *sum = (sum.0 + 1, sum.1 + n);
                    }
                }
                let total: usize = all.values().map(|v| v.1).sum();
                eprintln!("zoom {zoom}: {total} vertices {all:?}");
            });
        }
    });
}
