//! Bridge between KiCad PCB geometry, the built-in instant 3D rasterizer, and SexyRendr (`backplane-sexcrandr`).
//!
//! Zero wxWidgets:
//! - Instant 3D preview synthesizes a shaded 3D PCB (FR4 substrate, soldermask, ENIG copper pads/tracks,
//!   drilled vias, and 3D component body boxes) in pure Rust into a BGRA framebuffer ready for GPUI `RenderImage`.
//! - Photorealistic 3D mode invokes Backplane's native `wgpu` `backplane-sexcrandr` binary (realtime PBR or
//!   path-traced + OIDN) on a cached `scene.json` and decodes the resulting PNG into BGRA for GPUI.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::editors::sexpr::{self, Sexpr};
use super::camera::{
    dot, normalize, CameraBasis, CameraShot, MaskColor, OrbitCamera, RenderMode, StudioBackdrop,
};

/// Live multi-actor region lease badge displayed in the 3D viewer during concurrent co-editing.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorLease3d {
    pub actor: String,
    pub color_rgb: [u8; 3],
    pub bounds_mm: [f32; 4],
}

/// Coalesces burst multi-actor PCB deltas into a single debounced SexyRendr GPU re-render
/// without resetting the camera or interrupting an active user orbit/pan drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeltaDebouncer {
    pub debounce_ms: u64,
    generation: u64,
    last_fired: u64,
    pending_after_drag: bool,
}

impl Default for DeltaDebouncer {
    fn default() -> Self {
        Self::new(250)
    }
}

impl DeltaDebouncer {
    pub fn new(debounce_ms: u64) -> Self {
        Self {
            debounce_ms,
            generation: 0,
            last_fired: 0,
            pending_after_drag: false,
        }
    }

    /// Record an incoming live board delta and return the new generation token.
    pub fn note_delta(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    /// Check whether a scheduled debounce timer for `generation` should trigger SexyRendr now.
    /// Returns `false` if a newer delta arrived or if the user is actively dragging (in which case
    /// `pending_after_drag` is latched so `on_mouse_up` triggers one clean render).
    pub fn should_fire(&mut self, generation: u64, dragging: bool) -> bool {
        if generation != self.generation || generation == self.last_fired {
            return false;
        }
        if dragging {
            self.pending_after_drag = true;
            return false;
        }
        self.last_fired = generation;
        self.pending_after_drag = false;
        true
    }

    /// Returns `true` if a live delta arrived while the user was orbiting/panning and now needs
    /// one debounced SexyRendr sync after mouse-up.
    pub fn take_pending_after_drag(&mut self) -> bool {
        if self.pending_after_drag && self.generation != self.last_fired {
            self.pending_after_drag = false;
            self.last_fired = self.generation;
            true
        } else {
            self.pending_after_drag = false;
            false
        }
    }
}

/// Minimal 3D component body extruded on the top or bottom of the PCB.
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentBox3d {
    pub reference: String,
    /// Center `(x_mm, y_mm)` in KiCad board coordinates.
    pub center_mm: [f32; 2],
    /// Size `(width_mm, depth_mm, height_mm)`.
    pub size_mm: [f32; 3],
    /// Rotation in degrees around Z.
    pub angle_deg: f32,
    /// `true` for F.Cu (top), `false` for B.Cu (bottom).
    pub top: bool,
    /// Body base RGB in `0.0..=1.0`.
    pub color: [f32; 3],
}

/// 3D copper pad on top or bottom surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pad3d {
    pub center_mm: [f32; 2],
    pub size_mm: [f32; 2],
    pub top: bool,
    pub through_hole: bool,
}

/// 3D copper trace segment on top or bottom surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track3d {
    pub start_mm: [f32; 2],
    pub end_mm: [f32; 2],
    pub width_mm: f32,
    pub top: bool,
}

/// Self-contained 3D PCB description populated either from Blood FFI or directly from a `.kicad_pcb` file.
#[derive(Debug, Clone)]
pub struct Board3dSummary {
    pub name: String,
    pub source_path: Option<PathBuf>,
    /// Board outline bounding box `[min_x, min_y, max_x, max_y]` in mm.
    pub bounds_mm: [f32; 4],
    /// Closed outer board contour polygon in KiCad board coordinates (mm), extracted from `Edge.Cuts`.
    /// Empty falls back to `bounds_mm` rectangle.
    pub outline_mm: Vec<[f32; 2]>,
    /// Board thickness in mm (standard 1.6 mm).
    pub thickness_mm: f32,
    pub mask_color: MaskColor,
    pub pads: Vec<Pad3d>,
    pub tracks: Vec<Track3d>,
    pub components: Vec<ComponentBox3d>,
}

impl Default for Board3dSummary {
    fn default() -> Self {
        Self::demo_board()
    }
}

impl Board3dSummary {
    /// Center of the board in 3D world space (mm).
    pub fn center_mm(&self) -> [f32; 3] {
        [
            (self.bounds_mm[0] + self.bounds_mm[2]) * 0.5,
            -(self.bounds_mm[1] + self.bounds_mm[3]) * 0.5,
            0.0,
        ]
    }

    /// Board width and height in mm.
    pub fn dimensions_mm(&self) -> [f32; 2] {
        [
            (self.bounds_mm[2] - self.bounds_mm[0]).abs().max(1.0),
            (self.bounds_mm[3] - self.bounds_mm[1]).abs().max(1.0),
        ]
    }

    /// Bounding sphere radius in mm.
    pub fn radius_mm(&self) -> f32 {
        let [w, h] = self.dimensions_mm();
        0.5 * (w * w + h * h).sqrt().max(10.0)
    }

    /// Clean synthetic demo board when no project is open yet.
    pub fn demo_board() -> Self {
        let mut pads = Vec::new();
        for i in 0..8 {
            let x = 22.0 + (i as f32) * 2.54;
            pads.push(Pad3d {
                center_mm: [x, 12.0],
                size_mm: [1.5, 1.5],
                top: true,
                through_hole: true,
            });
            pads.push(Pad3d {
                center_mm: [x, 58.0],
                size_mm: [1.5, 1.5],
                top: true,
                through_hole: true,
            });
        }
        Self {
            name: "Demo PCB".into(),
            source_path: None,
            bounds_mm: [0.0, 0.0, 80.0, 65.0],
            outline_mm: Vec::new(),
            thickness_mm: 1.6,
            mask_color: MaskColor::Green,
            pads,
            tracks: vec![
                Track3d {
                    start_mm: [22.0, 12.0],
                    end_mm: [40.0, 32.0],
                    width_mm: 0.45,
                    top: true,
                },
                Track3d {
                    start_mm: [40.0, 32.0],
                    end_mm: [60.0, 32.0],
                    width_mm: 0.45,
                    top: true,
                },
                Track3d {
                    start_mm: [60.0, 32.0],
                    end_mm: [60.0, 52.0],
                    width_mm: 0.45,
                    top: true,
                },
            ],
            components: vec![
                ComponentBox3d {
                    reference: "U1".into(),
                    center_mm: [40.0, 32.0],
                    size_mm: [14.0, 14.0, 2.2],
                    angle_deg: 0.0,
                    top: true,
                    color: [0.13, 0.14, 0.16],
                },
                ComponentBox3d {
                    reference: "J1".into(),
                    center_mm: [8.0, 32.0],
                    size_mm: [9.0, 12.0, 4.2],
                    angle_deg: 0.0,
                    top: true,
                    color: [0.74, 0.76, 0.79],
                },
                ComponentBox3d {
                    reference: "L1".into(),
                    center_mm: [62.0, 24.0],
                    size_mm: [7.0, 7.0, 3.6],
                    angle_deg: 0.0,
                    top: true,
                    color: [0.22, 0.23, 0.26],
                },
                ComponentBox3d {
                    reference: "C1".into(),
                    center_mm: [56.0, 42.0],
                    size_mm: [3.2, 1.6, 1.4],
                    angle_deg: 0.0,
                    top: true,
                    color: [0.68, 0.48, 0.24],
                },
            ],
        }
    }

    /// Lightweight board geometry extractor directly from a `.kicad_pcb` S-expression file.
    /// Used when inspecting a real board on disk before or alongside Blood FFI scene sync.
    pub fn from_kicad_pcb(path: &Path) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("board");
        Self::from_text_named(name, &text, Some(path.to_path_buf()))
            .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg))
    }

    /// Parse board 3D geometry directly from an in-memory `.kicad_pcb` S-expression string
    /// (e.g. `Document::text()` from Blood FFI), so unsaved human and agent edits render live
    /// in 3D without touching disk.
    pub fn from_text(text: &str) -> Result<Self, String> {
        Self::from_text_named("board", text, None)
    }

    /// Like [`Self::from_text`], preserving a display name and optional source path (used to
    /// locate cached SexyRendr `scene.json` assets).
    pub fn from_text_named(
        name: &str,
        text: &str,
        source_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        let root = sexpr::parse(text).map_err(|e| format!("kicad_pcb parse error: {e}"))?;
        if root.key() != "kicad_pcb" {
            return Err("not a kicad_pcb S-expression".to_string());
        }

        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut edge_segments: Vec<([f32; 2], [f32; 2])> = Vec::new();
        let mut tracks = Vec::new();
        let mut pads = Vec::new();
        let mut components = Vec::new();
        let mut thickness_mm = 1.6_f32;

        for node in root.items().iter().skip(1) {
            match node.key() {
                "general" => {
                    if let Some(t) = node.get("thickness").and_then(|n| n.num(0)) {
                        if t > 0.1 && t < 20.0 {
                            thickness_mm = t as f32;
                        }
                    }
                }
                "gr_line" if node_layer(node) == "Edge.Cuts" => {
                    if let (Some(s), Some(e)) = (node.xy("start"), node.xy("end")) {
                        edge_segments.push(([s[0] as f32, s[1] as f32], [e[0] as f32, e[1] as f32]));
                    }
                }
                "gr_arc" if node_layer(node) == "Edge.Cuts" => {
                    if let (Some(s), Some(m), Some(e)) =
                        (node.xy("start"), node.xy("mid"), node.xy("end"))
                    {
                        sample_arc_segments(
                            [s[0] as f32, s[1] as f32],
                            [m[0] as f32, m[1] as f32],
                            [e[0] as f32, e[1] as f32],
                            10,
                            &mut edge_segments,
                        );
                    }
                }
                "gr_rect" if node_layer(node) == "Edge.Cuts" => {
                    if let (Some(s), Some(e)) = (node.xy("start"), node.xy("end")) {
                        let p0 = [s[0] as f32, s[1] as f32];
                        let p1 = [e[0] as f32, s[1] as f32];
                        let p2 = [e[0] as f32, e[1] as f32];
                        let p3 = [s[0] as f32, e[1] as f32];
                        edge_segments.push((p0, p1));
                        edge_segments.push((p1, p2));
                        edge_segments.push((p2, p3));
                        edge_segments.push((p3, p0));
                    }
                }
                "gr_poly" if node_layer(node) == "Edge.Cuts" => {
                    if let Some(pts) = node.get("pts") {
                        let verts: Vec<[f32; 2]> = pts
                            .all("xy")
                            .filter_map(|p| Some([p.num(0)? as f32, p.num(1)? as f32]))
                            .collect();
                        for pair in verts.windows(2) {
                            edge_segments.push((pair[0], pair[1]));
                        }
                        if verts.len() >= 3 {
                            edge_segments.push((verts[verts.len() - 1], verts[0]));
                        }
                    }
                }
                "segment" => {
                    if let (Some(s), Some(e)) = (node.xy("start"), node.xy("end")) {
                        let width = node
                            .get("width")
                            .and_then(|n| n.num(0))
                            .unwrap_or(0.25) as f32;
                        let layer = node_layer(node);
                        let top = layer != "B.Cu";
                        let sp = [s[0] as f32, s[1] as f32];
                        let ep = [e[0] as f32, e[1] as f32];
                        tracks.push(Track3d {
                            start_mm: sp,
                            end_mm: ep,
                            width_mm: width,
                            top,
                        });
                        expand_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, sp);
                        expand_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, ep);
                    }
                }
                "via" => {
                    if let Some((pos, _)) = node_pose(node) {
                        let sz = node.get("size").and_then(|n| n.num(0)).unwrap_or(0.6) as f32;
                        pads.push(Pad3d {
                            center_mm: pos,
                            size_mm: [sz, sz],
                            top: true,
                            through_hole: true,
                        });
                    }
                }
                "footprint" => {
                    parse_footprint_node(
                        node,
                        &mut pads,
                        &mut components,
                        &mut min_x,
                        &mut min_y,
                        &mut max_x,
                        &mut max_y,
                    );
                }
                _ => {}
            }
        }

        let outline_mm = chain_largest_loop(&edge_segments);
        if !edge_segments.is_empty() {
            min_x = f32::INFINITY;
            min_y = f32::INFINITY;
            max_x = f32::NEG_INFINITY;
            max_y = f32::NEG_INFINITY;
            for &(a, b) in &edge_segments {
                expand_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, a);
                expand_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, b);
            }
        }
        if !min_x.is_finite() || !max_x.is_finite() {
            min_x = 0.0;
            min_y = 0.0;
            max_x = 80.0;
            max_y = 60.0;
        }

        Ok(Self {
            name: name.to_string(),
            source_path,
            bounds_mm: [min_x, min_y, max_x, max_y],
            outline_mm,
            thickness_mm,
            mask_color: MaskColor::Green,
            pads,
            tracks,
            components,
        })
    }
}

fn node_layer(node: &Sexpr) -> String {
    node.get("layer").map(|n| n.arg(0)).unwrap_or_default()
}

/// Extract `(pos_mm, angle_deg)` from either KiCad 6-9 `(at x y [angle])`
/// or KiCad 10 `(transform (translate x y) (rotate angle))`.
fn node_pose(node: &Sexpr) -> Option<([f32; 2], f32)> {
    if let Some(at) = node.get("at") {
        let x = at.num(0)? as f32;
        let y = at.num(1)? as f32;
        let ang = at.num(2).unwrap_or(0.0) as f32;
        return Some(([x, y], ang));
    }
    if let Some(tr) = node.get("transform") {
        let pos = tr
            .get("translate")
            .and_then(|t| Some([t.num(0)? as f32, t.num(1)? as f32]))
            .unwrap_or([0.0, 0.0]);
        let ang = tr
            .get("rotate")
            .and_then(|r| r.num(0))
            .unwrap_or(0.0) as f32;
        return Some((pos, ang));
    }
    None
}

fn parse_footprint_node(
    node: &Sexpr,
    pads: &mut Vec<Pad3d>,
    components: &mut Vec<ComponentBox3d>,
    min_x: &mut f32,
    min_y: &mut f32,
    max_x: &mut f32,
    max_y: &mut f32,
) {
    let Some((pos, ang)) = node_pose(node) else {
        return;
    };
    let top = node_layer(node) != "B.Cu";
    expand_bounds(min_x, min_y, max_x, max_y, pos);

    let mut reference = String::new();
    let mut fab_bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    let mut crtyd_bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    let mut pad_bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    let mut pad_count = 0usize;

    let rad = ang.to_radians();
    let (cos_a, sin_a) = (rad.cos(), rad.sin());
    let local_to_world = |lx: f32, ly: f32| -> [f32; 2] {
        // KiCad footprint local Y is Y-down, rotation is CCW in KiCad screen coords (negated Y).
        [pos[0] + lx * cos_a + ly * sin_a, pos[1] - lx * sin_a + ly * cos_a]
    };

    for child in node.items().iter().skip(1) {
        match child.key() {
            "property" if child.arg(0) == "Reference" => {
                reference = child.arg(1);
            }
            "fp_line" | "fp_rect" | "fp_arc" | "fp_poly" | "fp_circle" => {
                let layer = node_layer(child);
                let target = if layer == "F.Fab" || layer == "B.Fab" {
                    Some(&mut fab_bounds)
                } else if layer == "F.CrtYd" || layer == "B.CrtYd" {
                    Some(&mut crtyd_bounds)
                } else {
                    None
                };
                if let Some(b) = target {
                    accumulate_fp_graphic(child, b);
                }
            }
            "pad" => {
                if let Some((rel, _)) = node_pose(child) {
                    let sz = child
                        .xy("size")
                        .map(|s| [s[0] as f32, s[1] as f32])
                        .unwrap_or([1.0, 1.0]);
                    let kind = child.arg(1);
                    let tht = kind == "thru_hole" || kind == "np_thru_hole";
                    let wp = local_to_world(rel[0], rel[1]);
                    if kind != "np_thru_hole" {
                        pads.push(Pad3d {
                            center_mm: wp,
                            size_mm: sz,
                            top,
                            through_hole: tht,
                        });
                    }
                    pad_count += 1;
                    let hx = sz[0] * 0.5;
                    let hy = sz[1] * 0.5;
                    expand_rect(&mut pad_bounds, [rel[0] - hx, rel[1] - hy]);
                    expand_rect(&mut pad_bounds, [rel[0] + hx, rel[1] + hy]);
                }
            }
            _ => {}
        }
    }

    // Skip non-populated mechanical/silkscreen/fiducial/mounting-hole footprints.
    let prefix: String = reference
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    let fp_name = node.arg(0);
    if matches!(prefix.as_str(), "H" | "MH" | "FID" | "TP" | "G" | "LOGO" | "REF")
        || fp_name.contains("MountingHole")
        || fp_name.contains("Fiducial")
        || fp_name.contains("TestPoint")
        || (pad_count == 0 && !fab_bounds[0].is_finite())
    {
        return;
    }

    // Prefer F.Fab/B.Fab body bounds, fall back to courtyard (inset 15%), then pads.
    let body_local = if rect_valid(fab_bounds) {
        fab_bounds
    } else if rect_valid(crtyd_bounds) {
        let cx = (crtyd_bounds[0] + crtyd_bounds[2]) * 0.5;
        let cy = (crtyd_bounds[1] + crtyd_bounds[3]) * 0.5;
        let hw = (crtyd_bounds[2] - crtyd_bounds[0]) * 0.42;
        let hh = (crtyd_bounds[3] - crtyd_bounds[1]) * 0.42;
        [cx - hw, cy - hh, cx + hw, cy + hh]
    } else if rect_valid(pad_bounds) {
        pad_bounds
    } else {
        return;
    };

    let w = (body_local[2] - body_local[0]).clamp(0.4, 24.0);
    let d = (body_local[3] - body_local[1]).clamp(0.4, 24.0);
    let lcx = (body_local[0] + body_local[2]) * 0.5;
    let lcy = (body_local[1] + body_local[3]) * 0.5;
    let world_center = local_to_world(lcx, lcy);

    let (height, color) = component_height_and_color(&prefix, w, d);
    components.push(ComponentBox3d {
        reference,
        center_mm: world_center,
        size_mm: [w, d, height],
        angle_deg: ang,
        top,
        color,
    });
}

fn component_height_and_color(prefix: &str, w: f32, d: f32) -> (f32, [f32; 3]) {
    let min_dim = w.min(d);
    let max_dim = w.max(d);
    match prefix {
        "J" | "P" | "CN" | "USB" => ((min_dim * 0.45).clamp(2.4, 4.2), [0.74, 0.76, 0.79]),
        "U" | "IC" => ((min_dim * 0.28).clamp(0.8, 2.2), [0.13, 0.14, 0.16]),
        "L" => ((min_dim * 0.55).clamp(1.2, 3.6), [0.22, 0.23, 0.26]),
        "C" => ((min_dim * 0.65).clamp(0.45, 2.2), [0.68, 0.49, 0.25]),
        "R" => ((min_dim * 0.42).clamp(0.35, 1.0), [0.16, 0.18, 0.22]),
        "F" => ((min_dim * 0.45).clamp(0.6, 1.4), [0.78, 0.78, 0.74]),
        "D" | "LED" => ((min_dim * 0.50).clamp(0.55, 1.6), [0.20, 0.24, 0.28]),
        "SW" | "S" => ((min_dim * 0.45).clamp(1.5, 3.2), [0.60, 0.63, 0.67]),
        "Q" => ((min_dim * 0.45).clamp(0.7, 1.5), [0.15, 0.16, 0.18]),
        "Y" | "X" => ((min_dim * 0.35).clamp(0.6, 1.4), [0.72, 0.68, 0.54]),
        _ => ((max_dim * 0.25).clamp(0.5, 2.0), [0.22, 0.24, 0.28]),
    }
}

fn accumulate_fp_graphic(node: &Sexpr, rect: &mut [f32; 4]) {
    for key in ["start", "end", "mid", "center"] {
        if let Some(p) = node.xy(key) {
            expand_rect(rect, [p[0] as f32, p[1] as f32]);
        }
    }
    if let Some(pts) = node.get("pts") {
        for xy in pts.all("xy") {
            if let (Some(x), Some(y)) = (xy.num(0), xy.num(1)) {
                expand_rect(rect, [x as f32, y as f32]);
            }
        }
    }
}

fn expand_rect(rect: &mut [f32; 4], p: [f32; 2]) {
    if p[0].is_finite() && p[1].is_finite() {
        rect[0] = rect[0].min(p[0]);
        rect[1] = rect[1].min(p[1]);
        rect[2] = rect[2].max(p[0]);
        rect[3] = rect[3].max(p[1]);
    }
}

fn rect_valid(rect: [f32; 4]) -> bool {
    rect[0].is_finite() && rect[2].is_finite() && (rect[2] - rect[0]) > 0.1 && (rect[3] - rect[1]) > 0.1
}

/// Sample a 3-point circular arc `(start, mid, end)` into `steps` chord segments.
fn sample_arc_segments(
    s: [f32; 2],
    m: [f32; 2],
    e: [f32; 2],
    steps: usize,
    out: &mut Vec<([f32; 2], [f32; 2])>,
) {
    let ax = s[0] as f64;
    let ay = s[1] as f64;
    let bx = m[0] as f64;
    let by = m[1] as f64;
    let cx = e[0] as f64;
    let cy = e[1] as f64;
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if d.abs() < 1e-6 {
        out.push((s, m));
        out.push((m, e));
        return;
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;
    let r = ((ax - ux).powi(2) + (ay - uy).powi(2)).sqrt();
    let a0 = (ay - uy).atan2(ax - ux);
    let am = (by - uy).atan2(bx - ux);
    let a1 = (cy - uy).atan2(cx - ux);

    let norm_pos = |ang: f64| -> f64 { ang.rem_euclid(std::f64::consts::TAU) };
    let dm_ccw = norm_pos(am - a0);
    let d1_ccw = norm_pos(a1 - a0);
    let sweep = if dm_ccw <= d1_ccw {
        d1_ccw
    } else {
        d1_ccw - std::f64::consts::TAU
    };

    let n = steps.max(2);
    let mut prev = s;
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let a = a0 + sweep * t;
        let pt = if i == n {
            e
        } else {
            [(ux + r * a.cos()) as f32, (uy + r * a.sin()) as f32]
        };
        out.push((prev, pt));
        prev = pt;
    }
}

/// Chain `Edge.Cuts` segments into closed loops and return the largest-area outer loop.
fn chain_largest_loop(segments: &[([f32; 2], [f32; 2])]) -> Vec<[f32; 2]> {
    if segments.len() < 3 {
        return Vec::new();
    }
    let mut used = vec![false; segments.len()];
    let mut best_loop: Vec<[f32; 2]> = Vec::new();
    let mut best_area = 0.0_f32;
    let eps2 = 0.15_f32 * 0.15_f32;

    for start_idx in 0..segments.len() {
        if used[start_idx] {
            continue;
        }
        used[start_idx] = true;
        let mut poly = vec![segments[start_idx].0, segments[start_idx].1];
        loop {
            let cur = *poly.last().unwrap();
            let mut found = None;
            let mut best_d2 = eps2;
            for (i, &(a, b)) in segments.iter().enumerate() {
                if used[i] {
                    continue;
                }
                let da = dist2(cur, a);
                if da < best_d2 {
                    best_d2 = da;
                    found = Some((i, b));
                }
                let db = dist2(cur, b);
                if db < best_d2 {
                    best_d2 = db;
                    found = Some((i, a));
                }
            }
            match found {
                Some((i, next_pt)) => {
                    used[i] = true;
                    if dist2(next_pt, poly[0]) < eps2 {
                        break;
                    }
                    poly.push(next_pt);
                }
                None => break,
            }
        }
        if poly.len() >= 3 {
            let area = polygon_signed_area(&poly).abs();
            if area > best_area {
                best_area = area;
                best_loop = poly;
            }
        }
    }
    best_loop
}

fn dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

fn polygon_signed_area(pts: &[[f32; 2]]) -> f32 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum * 0.5
}

fn expand_bounds(min_x: &mut f32, min_y: &mut f32, max_x: &mut f32, max_y: &mut f32, p: [f32; 2]) {
    if p[0].is_finite() && p[1].is_finite() {
        *min_x = min_x.min(p[0]);
        *min_y = min_y.min(p[1]);
        *max_x = max_x.max(p[0]);
        *max_y = max_y.max(p[1]);
    }
}

/// Request parameters for rendering a 3D frame.
#[derive(Debug, Clone)]
pub struct RenderRequest {
    pub width: u32,
    pub height: u32,
    pub camera: OrbitCamera,
    pub studio: StudioBackdrop,
    pub mode: RenderMode,
    pub samples: u32,
    pub scene_json: Option<PathBuf>,
}

/// Metadata returned by programmatic 3D PNG capture (for 10x IPC and Export -> 3D Render).
#[derive(Debug, Clone)]
pub struct CaptureReport {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub elapsed_ms: f64,
    pub backend: &'static str,
}

/// Capture a 3D PCB render directly to a PNG file on disk (for 10x IPC `capture_3d` and Export).
/// Uses SexyRendr `wgpu` when `req.mode != Instant` and both binary + `scene.json` are available;
/// otherwise renders and saves the pure-Rust Instant 3D frame so capture always succeeds.
pub fn capture_3d_png(
    board: &Board3dSummary,
    bridge: &SexcrandrBridge,
    req: &RenderRequest,
    out_png: &Path,
) -> Result<CaptureReport, String> {
    if let Some(parent) = out_png.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create output dir {}: {e}", parent.display()))?;
        }
    }
    let frame = if req.mode != RenderMode::Instant
        && bridge.is_available()
        && req.scene_json.is_some()
    {
        bridge.render_headless(req)?
    } else {
        rasterize_board_bgra(board, &req.camera, req.studio, req.width, req.height)
    };

    let mut rgba = frame.bgra;
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2); // BGRA -> RGBA for PNG output
    }
    let img = image::RgbaImage::from_raw(frame.width, frame.height, rgba)
        .ok_or_else(|| "invalid 3D framebuffer dimensions".to_string())?;
    img.save(out_png)
        .map_err(|e| format!("failed to write 3D PNG {}: {e}", out_png.display()))?;

    Ok(CaptureReport {
        path: out_png.to_path_buf(),
        width: frame.width,
        height: frame.height,
        elapsed_ms: frame.elapsed.as_secs_f64() * 1000.0,
        backend: frame.backend,
    })
}

/// Decoded BGRA framebuffer ready for `gpui::RenderImage`.
#[derive(Debug, Clone)]
pub struct RenderedFrame {
    pub width: u32,
    pub height: u32,
    /// BGRA8 pixel buffer (`width * height * 4` bytes), matching GPUI's `RenderImage` convention.
    pub bgra: Vec<u8>,
    pub elapsed: Duration,
    pub backend: &'static str,
}

/// Discovery & invocation helper for Backplane's native `wgpu` SexyRendr (`backplane-sexcrandr`).
#[derive(Debug, Clone, Default)]
pub struct SexcrandrBridge {
    pub binary_path: Option<PathBuf>,
}

impl SexcrandrBridge {
    /// Locate `backplane-sexcrandr` without touching live user state.
    pub fn discover() -> Self {
        let binary_path = Self::find_binary();
        Self { binary_path }
    }

    pub fn is_available(&self) -> bool {
        self.binary_path.is_some()
    }

    fn find_binary() -> Option<PathBuf> {
        if let Ok(p) = std::env::var("BACKPLANE_SEXCRANDR_BIN") {
            let pb = PathBuf::from(p);
            if pb.is_file() {
                return Some(pb);
            }
        }
        let exe_name = if cfg!(windows) {
            "backplane-sexcrandr.exe"
        } else {
            "backplane-sexcrandr"
        };
        if let Ok(cur) = std::env::current_exe() {
            if let Some(dir) = cur.parent() {
                let candidate = dir.join(exe_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let dev_direct = PathBuf::from(&home)
                .join(".backplane-gpui-dev")
                .join("sexcrandr")
                .join(exe_name);
            if dev_direct.is_file() {
                return Some(dev_direct);
            }
        }
        None
    }

    /// Find the newest cached SexyRendr `scene.json` for a `.kicad_pcb` or project directory.
    pub fn discover_scene_json(board_or_dir: &Path) -> Option<PathBuf> {
        let base_dir = if board_or_dir.is_file() {
            board_or_dir.parent()?
        } else {
            board_or_dir
        };
        let cache_root = base_dir.join(".kicad-mcp").join("sexcrandr");
        let entries = std::fs::read_dir(cache_root).ok()?;
        let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
        for entry in entries.flatten() {
            let scene = entry.path().join("scene.json");
            if scene.is_file() {
                let mtime = std::fs::metadata(&scene)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                    best = Some((mtime, scene));
                }
            }
        }
        best.map(|(_, p)| p)
    }

    /// Render a photorealistic PNG via `backplane-sexcrandr --headless` and decode it into BGRA.
    pub fn render_headless(&self, req: &RenderRequest) -> Result<RenderedFrame, String> {
        let bin = self
            .binary_path
            .as_ref()
            .ok_or_else(|| "backplane-sexcrandr binary not found".to_string())?;
        let scene = req
            .scene_json
            .as_ref()
            .ok_or_else(|| "no cached SexyRendr scene.json for this board".to_string())?;

        let start = Instant::now();
        let tmp_dir = std::env::var("BP_TMP")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir());
        let out_png = tmp_dir.join(format!(
            "kicad-blood-3d-{}-{}.png",
            std::process::id(),
            start.elapsed().as_nanos()
        ));

        let mut cmd = Command::new(bin);
        cmd.arg("--scene")
            .arg(scene)
            .arg("--headless")
            .arg("--out")
            .arg(&out_png)
            .arg("--width")
            .arg(req.width.max(64).to_string())
            .arg("--height")
            .arg(req.height.max(64).to_string())
            .arg("--studio")
            .arg(req.studio.cli_name());

        if let Some(shot) = req.camera.shot {
            cmd.arg("--shot").arg(shot.cli_name());
        } else {
            cmd.arg("--yaw")
                .arg(format!("{:.2}", req.camera.yaw_deg))
                .arg("--pitch")
                .arg(format!("{:.2}", req.camera.pitch_deg));
        }

        if req.camera.ortho {
            cmd.arg("--ortho");
        }

        match req.mode {
            RenderMode::SexcrandrPathTrace => {
                cmd.arg("--pathtrace")
                    .arg("--oidn")
                    .arg("--samples")
                    .arg(req.samples.max(4).to_string());
            }
            RenderMode::SexcrandrRealtime | RenderMode::Instant => {
                cmd.arg("--realtime");
            }
        }

        // Ensure bundled shared libraries (libwgpu_native, libOpenImageDenoise) resolve cleanly.
        if let Some(bin_dir) = bin.parent() {
            let lib_dir = bin_dir.join("sexcrandr-lib");
            if lib_dir.is_dir() {
                let existing = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
                let joined = if existing.is_empty() {
                    lib_dir.display().to_string()
                } else {
                    format!("{}:{}", lib_dir.display(), existing)
                };
                cmd.env("LD_LIBRARY_PATH", joined);
            }
            let assets_dir = bin_dir.join("sexcrandr-assets");
            if assets_dir.is_dir() {
                cmd.arg("--assets").arg(assets_dir);
            }
        }

        let output = cmd
            .output()
            .map_err(|e| format!("failed to spawn backplane-sexcrandr: {e}"))?;
        if !output.status.success() {
            let _ = std::fs::remove_file(&out_png);
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "backplane-sexcrandr exited {}: {}",
                output.status,
                stderr.trim()
            ));
        }

        let bytes = std::fs::read(&out_png)
            .map_err(|e| format!("failed to read rendered PNG {}: {e}", out_png.display()))?;
        let _ = std::fs::remove_file(&out_png);

        let img = image::load_from_memory(&bytes)
            .map_err(|e| format!("failed to decode SexyRendr PNG: {e}"))?
            .to_rgba8();
        let (w, h) = img.dimensions();
        let mut bgra = img.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2); // RGBA -> BGRA for GPUI RenderImage
        }

        Ok(RenderedFrame {
            width: w,
            height: h,
            bgra,
            elapsed: start.elapsed(),
            backend: match req.mode {
                RenderMode::SexcrandrPathTrace => "SexyRendr PathTrace",
                _ => "SexyRendr wgpu",
            },
        })
    }

    /// Launch SexyRendr in its own interactive GPU window for full 60fps PBR inspection.
    pub fn spawn_interactive(&self, scene_json: &Path, shot: CameraShot, studio: StudioBackdrop) -> Result<(), String> {
        let bin = self
            .binary_path
            .as_ref()
            .ok_or_else(|| "backplane-sexcrandr binary not found".to_string())?;
        let mut cmd = Command::new(bin);
        cmd.arg("--scene")
            .arg(scene_json)
            .arg("--shot")
            .arg(shot.cli_name())
            .arg("--studio")
            .arg(studio.cli_name());
        if let Some(bin_dir) = bin.parent() {
            let lib_dir = bin_dir.join("sexcrandr-lib");
            if lib_dir.is_dir() {
                let existing = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
                let joined = if existing.is_empty() {
                    lib_dir.display().to_string()
                } else {
                    format!("{}:{}", lib_dir.display(), existing)
                };
                cmd.env("LD_LIBRARY_PATH", joined);
            }
        }
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("failed to launch SexyRendr: {e}"))
    }
}

/// Render an instant pure-Rust 3D shaded PCB frame in BGRA8 format (with Z-buffer).
/// Runs in a few milliseconds at interactive resolution, providing 60fps orbit even without
/// a pre-exported `scene.json`.
pub fn rasterize_board_bgra(
    board: &Board3dSummary,
    camera: &OrbitCamera,
    studio: StudioBackdrop,
    width: u32,
    height: u32,
) -> RenderedFrame {
    let start = Instant::now();
    let w = width.clamp(64, 2048) as usize;
    let h = height.clamp(64, 2048) as usize;
    let mut bgra = vec![0u8; w * h * 4];
    let mut zbuf = vec![f32::INFINITY; w * h];

    // 1. Studio vertical gradient backdrop.
    let (top_rgb, bot_rgb) = studio.gradient_rgb();
    for y in 0..h {
        let t = y as f32 / (h.saturating_sub(1).max(1)) as f32;
        let r = lerp_u8(top_rgb[0], bot_rgb[0], t);
        let g = lerp_u8(top_rgb[1], bot_rgb[1], t);
        let b = lerp_u8(top_rgb[2], bot_rgb[2], t);
        let row = &mut bgra[y * w * 4..(y + 1) * w * 4];
        for px in row.chunks_exact_mut(4) {
            px[0] = b;
            px[1] = g;
            px[2] = r;
            px[3] = 255;
        }
    }

    let basis = camera.basis();
    let wf = w as f32;
    let hf = h as f32;
    let key_light = normalize([0.45, -0.55, 0.72]);
    let fill_light = normalize([-0.6, 0.4, 0.35]);

    // Convert KiCad Y-down board bounds to right-handed Y-up 3D space.
    let [bx0, by0, bx1, by1] = board.bounds_mm;
    let (x0, x1) = (bx0.min(bx1), bx0.max(bx1));
    let (y0, y1) = ((-by1).min(-by0), (-by1).max(-by0));
    let half_t = board.thickness_mm.max(0.4) * 0.5;

    // 2. PCB substrate slab (true Edge.Cuts polygon extrusion with FR4 side walls + soldermask faces,
    // falling back to AABB rectangle if no closed Edge.Cuts loop is present).
    let mask_rgb = board.mask_color.rgb();
    let fr4_rgb = [0.58, 0.54, 0.36];
    if board.outline_mm.len() >= 3 {
        draw_extruded_polygon(
            &board.outline_mm,
            -half_t,
            half_t,
            mask_rgb,
            fr4_rgb,
            camera,
            &basis,
            key_light,
            fill_light,
            w,
            h,
            wf,
            hf,
            &mut bgra,
            &mut zbuf,
        );
    } else {
        draw_box(
            [x0, y0, -half_t],
            [x1, y1, half_t],
            mask_rgb,
            fr4_rgb,
            camera,
            &basis,
            key_light,
            fill_light,
            w,
            h,
            wf,
            hf,
            &mut bgra,
            &mut zbuf,
        );
    }

    // 3. Copper traces (slightly proud of soldermask so they catch specular highlights).
    let copper_rgb = [0.16, 0.52, 0.25];
    for tr in board.tracks.iter().take(1500) {
        let z = if tr.top { half_t + 0.06 } else { -half_t - 0.06 };
        let p0 = [tr.start_mm[0], -tr.start_mm[1], z];
        let p1 = [tr.end_mm[0], -tr.end_mm[1], z];
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.05 {
            continue;
        }
        let hw = (tr.width_mm * 0.5).max(0.18);
        let nx = -dy / len * hw;
        let ny = dx / len * hw;
        let nrm = if tr.top { [0.0, 0.0, 1.0] } else { [0.0, 0.0, -1.0] };
        let quad = [
            [p0[0] - nx, p0[1] - ny, z],
            [p0[0] + nx, p0[1] + ny, z],
            [p1[0] + nx, p1[1] + ny, z],
            [p1[0] - nx, p1[1] - ny, z],
        ];
        draw_quad(quad, nrm, copper_rgb, camera, &basis, key_light, fill_light, w, h, wf, hf, &mut bgra, &mut zbuf);
    }

    // 4. ENIG gold pads.
    let gold_rgb = [0.85, 0.72, 0.34];
    for pad in board.pads.iter().take(2000) {
        let hx = (pad.size_mm[0] * 0.5).max(0.25);
        let hy = (pad.size_mm[1] * 0.5).max(0.25);
        let cx = pad.center_mm[0];
        let cy = -pad.center_mm[1];
        if pad.top || pad.through_hole {
            let z = half_t + 0.09;
            let quad = [
                [cx - hx, cy - hy, z],
                [cx + hx, cy - hy, z],
                [cx + hx, cy + hy, z],
                [cx - hx, cy + hy, z],
            ];
            draw_quad(quad, [0.0, 0.0, 1.0], gold_rgb, camera, &basis, key_light, fill_light, w, h, wf, hf, &mut bgra, &mut zbuf);
        }
        if !pad.top || pad.through_hole {
            let z = -half_t - 0.09;
            let quad = [
                [cx - hx, cy + hy, z],
                [cx + hx, cy + hy, z],
                [cx + hx, cy - hy, z],
                [cx - hx, cy - hy, z],
            ];
            draw_quad(quad, [0.0, 0.0, -1.0], gold_rgb, camera, &basis, key_light, fill_light, w, h, wf, hf, &mut bgra, &mut zbuf);
        }
    }

    // 5. 3D Component bodies (rotated to true footprint orientation).
    for comp in board.components.iter().take(600) {
        let hx = comp.size_mm[0].max(0.4) * 0.5;
        let hy = comp.size_mm[1].max(0.4) * 0.5;
        let ch = comp.size_mm[2].max(0.35);
        let cx = comp.center_mm[0];
        let cy = -comp.center_mm[1];
        let (z0, z1) = if comp.top {
            (half_t + 0.05, half_t + 0.05 + ch)
        } else {
            (-half_t - 0.05 - ch, -half_t - 0.05)
        };
        draw_rotated_box(
            [cx, cy],
            [hx, hy],
            z0,
            z1,
            comp.angle_deg,
            comp.color,
            [comp.color[0] * 0.82, comp.color[1] * 0.82, comp.color[2] * 0.82],
            camera,
            &basis,
            key_light,
            fill_light,
            w,
            h,
            wf,
            hf,
            &mut bgra,
            &mut zbuf,
        );
    }

    RenderedFrame {
        width: w as u32,
        height: h as u32,
        bgra,
        elapsed: start.elapsed(),
        backend: "Instant 3D",
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rotated_box(
    center_xy: [f32; 2],
    half_xy: [f32; 2],
    z0: f32,
    z1: f32,
    angle_deg: f32,
    top_bot_rgb: [f32; 3],
    side_rgb: [f32; 3],
    camera: &OrbitCamera,
    basis: &CameraBasis,
    key_light: [f32; 3],
    fill_light: [f32; 3],
    w: usize,
    h: usize,
    wf: f32,
    hf: f32,
    bgra: &mut [u8],
    zbuf: &mut [f32],
) {
    let rad = angle_deg.to_radians();
    let (c, s) = (rad.cos(), rad.sin());
    let [cx, cy] = center_xy;
    let [hx, hy] = half_xy;
    let rot = |lx: f32, ly: f32| -> [f32; 2] { [cx + lx * c - ly * s, cy + lx * s + ly * c] };
    let p0 = rot(-hx, -hy);
    let p1 = rot(hx, -hy);
    let p2 = rot(hx, hy);
    let p3 = rot(-hx, hy);
    let n_front = [s, -c, 0.0];
    let n_right = [c, s, 0.0];
    let n_back = [-s, c, 0.0];
    let n_left = [-c, -s, 0.0];
    let faces: [([[f32; 3]; 4], [f32; 3], [f32; 3]); 6] = [
        ([[p0[0], p0[1], z1], [p1[0], p1[1], z1], [p2[0], p2[1], z1], [p3[0], p3[1], z1]], [0.0, 0.0, 1.0], top_bot_rgb),
        ([[p3[0], p3[1], z0], [p2[0], p2[1], z0], [p1[0], p1[1], z0], [p0[0], p0[1], z0]], [0.0, 0.0, -1.0], top_bot_rgb),
        ([[p0[0], p0[1], z0], [p1[0], p1[1], z0], [p1[0], p1[1], z1], [p0[0], p0[1], z1]], n_front, side_rgb),
        ([[p1[0], p1[1], z0], [p2[0], p2[1], z0], [p2[0], p2[1], z1], [p1[0], p1[1], z1]], n_right, side_rgb),
        ([[p2[0], p2[1], z0], [p3[0], p3[1], z0], [p3[0], p3[1], z1], [p2[0], p2[1], z1]], n_back, side_rgb),
        ([[p3[0], p3[1], z0], [p0[0], p0[1], z0], [p0[0], p0[1], z1], [p3[0], p3[1], z1]], n_left, side_rgb),
    ];
    for (quad, nrm, rgb) in faces {
        draw_quad(quad, nrm, rgb, camera, basis, key_light, fill_light, w, h, wf, hf, bgra, zbuf);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_extruded_polygon(
    outline_kicad_mm: &[[f32; 2]],
    z0: f32,
    z1: f32,
    cap_rgb: [f32; 3],
    wall_rgb: [f32; 3],
    camera: &OrbitCamera,
    basis: &CameraBasis,
    key_light: [f32; 3],
    fill_light: [f32; 3],
    w: usize,
    h: usize,
    wf: f32,
    hf: f32,
    bgra: &mut [u8],
    zbuf: &mut [f32],
) {
    // Convert KiCad Y-down to 3D Y-up and ensure CCW winding.
    let mut pts: Vec<[f32; 2]> = outline_kicad_mm.iter().map(|p| [p[0], -p[1]]).collect();
    if polygon_signed_area(&pts) < 0.0 {
        pts.reverse();
    }

    // Side walls (FR4 substrate).
    let n = pts.len();
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-4 {
            continue;
        }
        let nrm = [dy / len, -dx / len, 0.0];
        let quad = [
            [a[0], a[1], z0],
            [b[0], b[1], z0],
            [b[0], b[1], z1],
            [a[0], a[1], z1],
        ];
        draw_quad(quad, nrm, wall_rgb, camera, basis, key_light, fill_light, w, h, wf, hf, bgra, zbuf);
    }

    // Top and bottom soldermask caps via ear-clipping triangulation.
    let tris = triangulate_ccw_polygon(&pts);
    for [i0, i1, i2] in tris {
        let a = pts[i0];
        let b = pts[i1];
        let c = pts[i2];
        draw_tri_3d(
            [[a[0], a[1], z1], [b[0], b[1], z1], [c[0], c[1], z1]],
            [0.0, 0.0, 1.0],
            cap_rgb,
            camera,
            basis,
            key_light,
            fill_light,
            w,
            h,
            wf,
            hf,
            bgra,
            zbuf,
        );
        draw_tri_3d(
            [[a[0], a[1], z0], [c[0], c[1], z0], [b[0], b[1], z0]],
            [0.0, 0.0, -1.0],
            cap_rgb,
            camera,
            basis,
            key_light,
            fill_light,
            w,
            h,
            wf,
            hf,
            bgra,
            zbuf,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tri_3d(
    tri: [[f32; 3]; 3],
    normal: [f32; 3],
    base_rgb: [f32; 3],
    camera: &OrbitCamera,
    basis: &CameraBasis,
    key_light: [f32; 3],
    fill_light: [f32; 3],
    w: usize,
    h: usize,
    wf: f32,
    hf: f32,
    bgra: &mut [u8],
    zbuf: &mut [f32],
) {
    let to_eye = normalize([
        basis.eye[0] - tri[0][0],
        basis.eye[1] - tri[0][1],
        basis.eye[2] - tri[0][2],
    ]);
    if dot(normal, to_eye) < -0.05 {
        return;
    }
    let Some(p0) = camera.project(basis, tri[0], wf, hf) else { return };
    let Some(p1) = camera.project(basis, tri[1], wf, hf) else { return };
    let Some(p2) = camera.project(basis, tri[2], wf, hf) else { return };

    let ndl1 = dot(normal, key_light).max(0.0);
    let ndl2 = dot(normal, fill_light).max(0.0);
    let half_vec = normalize([
        key_light[0] + to_eye[0],
        key_light[1] + to_eye[1],
        key_light[2] + to_eye[2],
    ]);
    let spec = dot(normal, half_vec).max(0.0).powi(24) * 0.28;
    let light = 0.24 + ndl1 * 0.68 + ndl2 * 0.22;
    let col = [
        ((base_rgb[0] * light + spec).clamp(0.0, 1.0) * 255.0) as u8,
        ((base_rgb[1] * light + spec).clamp(0.0, 1.0) * 255.0) as u8,
        ((base_rgb[2] * light + spec).clamp(0.0, 1.0) * 255.0) as u8,
    ];
    raster_tri(p0, p1, p2, col, w, h, bgra, zbuf);
}

/// Simple ear-clipping triangulator for a non-self-intersecting CCW 2D polygon (handles cutouts & lobes).
fn triangulate_ccw_polygon(pts: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let mut idx: Vec<usize> = (0..pts.len()).collect();
    let mut out = Vec::with_capacity(pts.len().saturating_sub(2));
    let mut guard = pts.len() * pts.len() + 16;

    while idx.len() > 3 && guard > 0 {
        guard -= 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let i_prev = idx[(i + m - 1) % m];
            let i_curr = idx[i];
            let i_next = idx[(i + 1) % m];
            let a = pts[i_prev];
            let b = pts[i_curr];
            let c = pts[i_next];
            let cross_z = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if cross_z <= 1e-6 {
                continue;
            }
            let mut contains_other = false;
            for &j in &idx {
                if j == i_prev || j == i_curr || j == i_next {
                    continue;
                }
                if point_in_tri_2d(pts[j], a, b, c) {
                    contains_other = true;
                    break;
                }
            }
            if !contains_other {
                out.push([i_prev, i_curr, i_next]);
                idx.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

fn point_in_tri_2d(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let s1 = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let s2 = (c[0] - b[0]) * (p[1] - b[1]) - (c[1] - b[1]) * (p[0] - b[0]);
    let s3 = (a[0] - c[0]) * (p[1] - c[1]) - (a[1] - c[1]) * (p[0] - c[0]);
    s1 >= -1e-5 && s2 >= -1e-5 && s3 >= -1e-5
}

#[allow(clippy::too_many_arguments)]
fn draw_box(
    min_p: [f32; 3],
    max_p: [f32; 3],
    top_bot_rgb: [f32; 3],
    side_rgb: [f32; 3],
    camera: &OrbitCamera,
    basis: &CameraBasis,
    key_light: [f32; 3],
    fill_light: [f32; 3],
    w: usize,
    h: usize,
    wf: f32,
    hf: f32,
    bgra: &mut [u8],
    zbuf: &mut [f32],
) {
    let [x0, y0, z0] = min_p;
    let [x1, y1, z1] = max_p;
    let faces: [([[f32; 3]; 4], [f32; 3], [f32; 3]); 6] = [
        // +Z (top)
        ([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], [0.0, 0.0, 1.0], top_bot_rgb),
        // -Z (bottom)
        ([[x0, y1, z0], [x1, y1, z0], [x1, y0, z0], [x0, y0, z0]], [0.0, 0.0, -1.0], top_bot_rgb),
        // -Y (front)
        ([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], [0.0, -1.0, 0.0], side_rgb),
        // +Y (back)
        ([[x1, y1, z0], [x0, y1, z0], [x0, y1, z1], [x1, y1, z1]], [0.0, 1.0, 0.0], side_rgb),
        // +X (right)
        ([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]], [1.0, 0.0, 0.0], side_rgb),
        // -X (left)
        ([[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]], [-1.0, 0.0, 0.0], side_rgb),
    ];
    for (quad, nrm, rgb) in faces {
        draw_quad(quad, nrm, rgb, camera, basis, key_light, fill_light, w, h, wf, hf, bgra, zbuf);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_quad(
    quad: [[f32; 3]; 4],
    normal: [f32; 3],
    base_rgb: [f32; 3],
    camera: &OrbitCamera,
    basis: &CameraBasis,
    key_light: [f32; 3],
    fill_light: [f32; 3],
    w: usize,
    h: usize,
    wf: f32,
    hf: f32,
    bgra: &mut [u8],
    zbuf: &mut [f32],
) {
    // Simple back-face culling in world space.
    let to_eye = normalize([
        basis.eye[0] - quad[0][0],
        basis.eye[1] - quad[0][1],
        basis.eye[2] - quad[0][2],
    ]);
    if dot(normal, to_eye) < -0.05 {
        return;
    }

    let Some(p0) = camera.project(basis, quad[0], wf, hf) else { return };
    let Some(p1) = camera.project(basis, quad[1], wf, hf) else { return };
    let Some(p2) = camera.project(basis, quad[2], wf, hf) else { return };
    let Some(p3) = camera.project(basis, quad[3], wf, hf) else { return };

    // Lambert + Blinn-Phong specular shading.
    let ndl1 = dot(normal, key_light).max(0.0);
    let ndl2 = dot(normal, fill_light).max(0.0);
    let half_vec = normalize([
        key_light[0] + to_eye[0],
        key_light[1] + to_eye[1],
        key_light[2] + to_eye[2],
    ]);
    let spec = dot(normal, half_vec).max(0.0).powi(24) * 0.28;
    let light = 0.24 + ndl1 * 0.68 + ndl2 * 0.22;
    let col = [
        ((base_rgb[0] * light + spec).clamp(0.0, 1.0) * 255.0) as u8,
        ((base_rgb[1] * light + spec).clamp(0.0, 1.0) * 255.0) as u8,
        ((base_rgb[2] * light + spec).clamp(0.0, 1.0) * 255.0) as u8,
    ];

    raster_tri(p0, p1, p2, col, w, h, bgra, zbuf);
    raster_tri(p0, p2, p3, col, w, h, bgra, zbuf);
}

#[allow(clippy::too_many_arguments)]
fn raster_tri(
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    rgb: [u8; 3],
    w: usize,
    h: usize,
    bgra: &mut [u8],
    zbuf: &mut [f32],
) {
    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
    let max_x = a[0].max(b[0]).max(c[0]).ceil().min((w - 1) as f32) as usize;
    let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
    let max_y = a[1].max(b[1]).max(c[1]).ceil().min((h - 1) as f32) as usize;
    if min_x > max_x || min_y > max_y {
        return;
    }

    let area = edge_fn(a, b, c[0], c[1]);
    if area.abs() < 1e-4 {
        return;
    }
    let inv_area = 1.0 / area;

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        let row_off = y * w;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let w0 = edge_fn(b, c, px, py) * inv_area;
            let w1 = edge_fn(c, a, px, py) * inv_area;
            let w2 = edge_fn(a, b, px, py) * inv_area;
            if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                let idx = row_off + x;
                if z < zbuf[idx] {
                    zbuf[idx] = z;
                    let o = idx * 4;
                    bgra[o] = rgb[2];     // B
                    bgra[o + 1] = rgb[1]; // G
                    bgra[o + 2] = rgb[0]; // R
                    bgra[o + 3] = 255;    // A
                }
            }
        }
    }
}

#[inline]
fn edge_fn(a: [f32; 3], b: [f32; 3], px: f32, py: f32) -> f32 {
    (px - a[0]) * (b[1] - a[1]) - (py - a[1]) * (b[0] - a[0])
}

#[inline]
fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instant_rasterizer_draws_demo_board_pixels() {
        let board = Board3dSummary::demo_board();
        let mut cam = OrbitCamera::default();
        cam.frame_shot(board.center_mm(), board.radius_mm(), CameraShot::Hero);
        let frame = rasterize_board_bgra(&board, &cam, StudioBackdrop::Dark, 320, 200);
        assert_eq!(frame.width, 320);
        assert_eq!(frame.height, 200);
        assert_eq!(frame.bgra.len(), 320 * 200 * 4);
        // Center pixel should be part of the green PCB or U1, not identical to top-left corner backdrop.
        let corner = &frame.bgra[0..4];
        let center_idx = (100 * 320 + 160) * 4;
        let center = &frame.bgra[center_idx..center_idx + 4];
        assert_ne!(corner, center);
    }

    #[test]
    fn kicad_pcb_parser_reads_real_board_if_present() {
        let p = Path::new("/home/user/Documents/i2cjak/usb-test-board/usb-test-board.kicad_pcb");
        if p.is_file() {
            let b = Board3dSummary::from_kicad_pcb(p).expect("parse real kicad_pcb");
            let [w, h] = b.dimensions_mm();
            assert!(w > 50.0 && h > 50.0, "expected full board dims, got {w}x{h}");
            assert!(b.outline_mm.len() >= 12, "expected true Edge.Cuts polygon, got {} pts", b.outline_mm.len());
            assert!(!b.components.is_empty(), "expected footprints on real board");
            for c in &b.components {
                assert!(c.size_mm[2] <= 5.0, "implausible component height {} for {}", c.size_mm[2], c.reference);
            }
            if let Ok(out) = std::env::var("KICAD_3D_TEST_OUT") {
                let mut cam = OrbitCamera::default();
                cam.frame_shot(b.center_mm(), b.radius_mm(), CameraShot::Hero);
                let req = RenderRequest {
                    width: 800,
                    height: 540,
                    camera: cam,
                    studio: StudioBackdrop::Dark,
                    mode: RenderMode::Instant,
                    samples: 1,
                    scene_json: None,
                };
                capture_3d_png(&b, &SexcrandrBridge::default(), &req, Path::new(&out))
                    .expect("capture instant 3d png");
            }
        }
    }

    #[test]
    fn delta_debouncer_coalesces_bursts_and_defers_during_drag() {
        let mut d = DeltaDebouncer::new(250);
        let g1 = d.note_delta();
        let g2 = d.note_delta();
        let g3 = d.note_delta();
        // Earlier generations in a burst are skipped; only latest fires.
        assert!(!d.should_fire(g1, false));
        assert!(!d.should_fire(g2, false));
        // If user is actively orbiting, defer cleanly until mouse-up.
        assert!(!d.should_fire(g3, true));
        assert!(d.take_pending_after_drag());
        // Already fired -> does not fire twice.
        assert!(!d.take_pending_after_drag());
        assert!(!d.should_fire(g3, false));
    }

    #[test]
    fn from_text_parses_live_unsaved_kicad_pcb() {
        let sexp = r#"
(kicad_pcb (version 20241229) (generator "kicad-blood")
  (gr_rect (start 0 0) (end 50 40) (layer "Edge.Cuts"))
  (segment (start 10 10) (end 30 20) (width 0.3) (layer "F.Cu"))
  (footprint "Package_SO:SOIC-8"
    (layer "F.Cu")
    (at 25 20 0)
    (property "Reference" "U1")
    (pad "1" smd roundrect (at -2.5 -1.9) (size 1.5 0.6) (layers "F.Cu"))
  )
)
"#;
        let b = Board3dSummary::from_text(sexp).expect("parse in-memory kicad_pcb");
        assert_eq!(b.bounds_mm, [0.0, 0.0, 50.0, 40.0]);
        assert_eq!(b.tracks.len(), 1);
        assert_eq!(b.components.len(), 1);
        assert_eq!(b.components[0].reference, "U1");
        assert_eq!(b.pads.len(), 1);
        assert!(Board3dSummary::from_text("(kicad_sch)").is_err());
    }
}
