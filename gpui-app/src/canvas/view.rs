use gpui::{Pixels, Point};
use std::{cell::Cell, rc::Rc};

pub type XY = [f64; 2];
pub type Rect = [f64; 4];

/// Measurements are shared with the deferred GPUI canvas prepaint callback.
/// Screen coordinates are window-relative logical pixels, model coordinates
/// are millimetres in KiCad's +Y down convention.
#[derive(Clone, Debug)]
pub struct Viewport {
    pub(super) cache: Rc<std::cell::RefCell<Option<super::paint::Cache>>>,
    /// The shapes of a review, apart, so that asking for one does not redraw the document.
    pub(super) review: Rc<std::cell::RefCell<Option<super::paint::Cache>>>,
    pub(super) stats: Rc<Cell<FrameStats>>,
    /// The pictures handed to the graphics card for this view.
    pub(super) prints: Rc<std::cell::RefCell<Vec<std::sync::Arc<gpui::RenderImage>>>>,
    frame: Rc<Cell<Rect>>,
    center: XY,
    scale: f64,
    auto_fit: Option<Rect>,
    pub grid_mm: f64,
    pub mil: bool,
    pub lines: bool,
    pub cursor: Option<XY>,
    pub origin: XY,
    /// Where the grid starts and where drill files count from, on a board.
    pub grid_at: XY,
    pub drill_at: XY,
    /// Where a click goes when that is not the nearest grid point.
    pub magnet: Option<XY>,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            cache: Default::default(),
            review: Default::default(),
            stats: Default::default(),
            prints: Default::default(),
            frame: Rc::new(Cell::new([0.; 4])),
            center: [0.; 2],
            scale: 8.,
            auto_fit: None,
            grid_mm: 0.5,
            mil: false,
            lines: false,
            cursor: None,
            origin: [0.; 2],
            grid_at: [0.; 2],
            drill_at: [0.; 2],
            magnet: None,
        }
    }
}

fn xy(p: Point<Pixels>) -> XY {
    [f32::from(p.x) as f64, f32::from(p.y) as f64]
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Transform {
    pub scale: f64,
    pub offset: XY,
}

impl Transform {
    pub fn project(self, [x, y]: XY) -> XY {
        [
            x * self.scale + self.offset[0],
            y * self.scale + self.offset[1],
        ]
    }
    pub fn inverse(self, [x, y]: XY) -> XY {
        [
            (x - self.offset[0]) / self.scale,
            (y - self.offset[1]) / self.scale,
        ]
    }
}

/// Monotonic times for a single viewport. GPUI invokes after_present after
/// its platform present/flush, which does not measure physical scan-out.
/// An idle gap is part of the interval; sample it only during active gestures.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    pub submitted: Option<std::time::Instant>,
    pub last_presented: Option<std::time::Instant>,
    /// First complete display list presented since viewport creation.
    pub first_complete: Option<std::time::Instant>,
    pub present_interval: Option<std::time::Duration>,
    /// Number of the most recent submitted frame to reach present.
    pub presented_frame: u64,
    pub paint_time: std::time::Duration,
    pub complete: bool,
    pub frames: u64,
    pub items: usize,
}
impl FrameStats {
    pub(super) fn record_present(&mut self, frame: u64, at: std::time::Instant) {
        // A later draw can supersede an unpresented one. GPUI drains both
        // callbacks on the same present, so only the newest draw counts.
        if frame != self.frames || frame <= self.presented_frame {
            return;
        }
        self.presented_frame = frame;
        self.present_interval = self
            .last_presented
            .map(|prev| at.saturating_duration_since(prev));
        self.last_presented = Some(at);
        if self.complete {
            self.first_complete.get_or_insert(at);
        }
    }
}

pub(super) fn valid_camera(center: XY, scale: f64) -> bool {
    center.iter().all(|v| v.is_finite() && v.abs() <= 1e9) && (0.001..=100000.).contains(&scale)
}

impl Viewport {
    pub fn frame_stats(&self) -> FrameStats {
        self.stats.get()
    }

    pub(crate) fn measure(&self, frame: Rect) {
        // Minimized windows and collapsed docks have no drawable surface.
        // Retain the last usable measurement until layout supplies a new one.
        if frame[2] > 1. && frame[3] > 1. && frame.iter().all(|v| v.is_finite()) {
            self.frame.set(frame);
        }
    }

    pub fn size_px(&self) -> Option<XY> {
        let [_, _, w, h] = self.frame.get();
        (w > 1. && h > 1.).then_some([w, h])
    }
    /// Apply an absolute remote camera atomically. Invalid inputs leave
    /// auto-fit and the local pointer unchanged.
    pub fn set_camera(&mut self, center: XY, scale: f64) -> bool {
        if !valid_camera(center, scale) {
            return false;
        }
        self.auto_fit = None;
        self.center = center;
        self.scale = scale;
        self.cursor = None;
        true
    }
    /// It shows a whole area, however large the canvas is.
    pub fn is_fitted(&self) -> bool {
        self.auto_fit.is_some()
    }
    pub fn camera(&self) -> (XY, f64) {
        if let Some([x, y, r, b]) = self.auto_fit {
            let center = [(x + r) * 0.5, (y + b) * 0.5];
            let Some([w, h]) = self.size_px() else {
                return (center, self.scale);
            };
            let scale = 0.9 * (w / (r - x).abs().max(0.01)).min(h / (b - y).abs().max(0.01));
            (center, scale.clamp(0.001, 100000.))
        } else {
            (self.center, self.scale)
        }
    }
    pub(super) fn transform(&self) -> Transform {
        let [x, y, w, h] = self.frame.get();
        let ([cx, cy], scale) = self.camera();
        Transform {
            scale,
            offset: [x + w * 0.5 - cx * scale, y + h * 0.5 - cy * scale],
        }
    }
    /// Where a point of the document is drawn, from the top left of the view.
    pub fn seen_at(&self, p: XY) -> XY {
        let ([x, y, ..], q) = (self.frame.get(), self.transform().project(p));
        [q[0] - x, q[1] - y]
    }
    pub fn px_per_mm(&self) -> f64 {
        self.camera().1
    }
    pub fn world(&self, p: Point<Pixels>) -> XY {
        self.transform().inverse(xy(p))
    }
    pub fn pointer(&mut self, p: Point<Pixels>) -> XY {
        let q = self.world(p);
        self.cursor = Some(q);
        q
    }
    pub fn snap(&self, p: XY) -> XY {
        self.snap_to(p, 1.)
    }
    /// On this part of the grid: 0.5 also takes the points halfway.
    pub fn snap_to(&self, p: XY, part: f64) -> XY {
        let g = self.grid_mm * part;
        if g.is_finite() && g > 0. {
            std::array::from_fn(|i| ((p[i] - self.grid_at[i]) / g).round() * g + self.grid_at[i])
        } else {
            p
        }
    }
    pub fn fit(&mut self, bounds: Rect) {
        if bounds.iter().all(|v| v.is_finite()) {
            self.auto_fit = Some(bounds);
            self.cursor = None;
        }
    }
    pub fn pan(&mut self, [dx, dy]: XY) {
        let ([x, y], s) = self.camera();
        self.auto_fit = None;
        self.scale = s;
        self.center = [x - dx / s, y - dy / s];
    }
    pub fn zoom(&mut self, p: Point<Pixels>, factor: f64) {
        if !factor.is_finite() || factor <= 0. {
            return;
        }
        let anchor = self.world(p);
        let (c, s) = self.camera();
        self.auto_fit = None;
        self.scale = (s * factor).clamp(0.001, 100000.);
        self.center = std::array::from_fn(|i| anchor[i] + (c[i] - anchor[i]) * s / self.scale);
        self.cursor = Some(anchor);
    }
    pub fn status(&self) -> String {
        let (unit, k) = if self.mil {
            ("mil", 1. / 0.0254)
        } else {
            ("mm", 1.)
        };
        let [x, y] = self.cursor.unwrap_or(self.origin);
        format!(
            "X {:.3}   Y {:.3}    ΔX {:.3}   ΔY {:.3}    Grid {:.4} {}",
            x * k,
            y * k,
            (x - self.origin[0]) * k,
            (y - self.origin[1]) * k,
            self.grid_mm * k,
            unit
        )
    }
    // Keep the displayed lattice nested in the actual snap grid at any zoom.
    pub(super) fn grid_step(&self) -> Option<f64> {
        let mut step = self.grid_mm * self.px_per_mm();
        if !step.is_finite() || step <= 0. {
            return None;
        }
        while step < 14. {
            step *= if self.mil { 2. } else { 5. };
        }
        Some(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px};
    #[test]
    fn fit_before_layout_then_zoom_and_pan() {
        let mut v = Viewport::default();
        v.fit([-5., 30., 35., 50.]);
        v.clone().measure([200., 100., 800., 600.]);
        assert_eq!(v.world(point(px(600.), px(400.))), [15., 40.]);
        assert_eq!(v.px_per_mm(), 18.);
        let p = point(px(330.), px(202.));
        let q = v.world(p);
        v.zoom(p, 2.);
        v.pan([36., -72.]);
        assert_eq!(v.world(point(px(366.), px(130.))), q);
    }
    #[test]
    fn collapsed_frame_never_fits_to_one_pixel() {
        let mut view = Viewport::default();
        view.fit([0., 0., 600., 420.]);
        view.measure([0., 0., 1., 1.]);
        assert_eq!(view.size_px(), None);
        assert_eq!(view.camera(), ([300., 210.], 8.));
        view.measure([0., 0., 600., 500.]);
        assert_eq!(view.px_per_mm(), 0.9);
        view.measure([0., 0., 0., 300.]);
        assert_eq!(view.px_per_mm(), 0.9);
        view.measure([0., 0., 300., 500.]);
        assert_eq!(view.px_per_mm(), 0.45);
    }

    #[test]
    fn negative_snap_and_units() {
        let mut v = Viewport::default();
        assert_eq!(v.snap([-1.26, 0.25]), [-1.5, 0.5]);
        assert_eq!(v.grid_step(), Some(20.));
        v.grid_at = [0.1, -0.2];
        assert_eq!(v.snap([-1.26, 0.25]), [-1.4, 0.3]);
        v.mil = true;
        v.grid_mm = 0.254;
        assert!(v.status().contains("10.0000 mil"));
        v.grid_mm = 0.;
        assert_eq!(v.grid_step(), None);
    }
}

#[test]
fn remote_camera_validates_before_replacing() {
    let mut view = Viewport::default();
    assert!(view.set_camera([-17., 0.1], 3.));
    assert!(!view.set_camera([f64::NAN, 0.], 11.));
    assert!(!view.set_camera([0., 1.], 0.));
    assert_eq!(view.camera(), ([-17., 0.1], 3.));
}

#[test]
fn presentation_skips_superseded_and_incomplete_draws() {
    use std::time::{Duration, Instant};
    let t = Instant::now();
    let mut stats = FrameStats {
        frames: 2,
        ..Default::default()
    };
    stats.record_present(1, t);
    assert_eq!(stats.last_presented, None);
    stats.record_present(2, t);
    assert_eq!(stats.last_presented, Some(t));
    assert_eq!(stats.first_complete, None);
    let dt = Duration::from_millis(8);
    stats.frames = 3;
    stats.complete = true;
    stats.record_present(3, t + dt);
    assert_eq!(stats.present_interval, Some(dt));
    stats.frames = 4;
    stats.record_present(4, t + dt * 2);
    assert_eq!(stats.first_complete, Some(t + dt));
    assert_eq!(stats.presented_frame, 4);
}
