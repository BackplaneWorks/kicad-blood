//! Native GPUI Gerber & Excellon Drill Viewer (GerbView parity).
//!
//! Supports RS-274X / Gerber X2 (`.gbr`, `.gtl`, `.gbl`, `.gts`, `.gbs`, `.gto`, `.gbo`,
//! `.gtp`, `.gbp`, `.gm1`, `.gko`), KiCad `.gbrjob` job files (multi-layer auto-load),
//! and Excellon drill/slot files (`.drl`, `.xln`), rendered directly onto the GPUI 2D
//! `canvas::Scene` / `Viewport`.

use crate::{
    canvas::{self, Item, Rect, Scene, Shape, Viewport, XY},
    theme::Theme,
    ui::{Icon, icon, tooltip},
};
use gpui::{
    App, Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, ScrollDelta, ScrollWheelEvent, SharedString, UTF16Selection, Window, div,
    prelude::*, px, size,
};
use i_overlay::{
    core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule},
    i_float::int::point::IntPoint,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    f64::consts::PI,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GerbViewEvent {
    Open { path: PathBuf, beside: bool },
}

/// Returns true if `path` has a Gerber, Gerber Job, or Excellon Drill extension.
pub fn is_gerber_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let e = ext.to_ascii_lowercase();
    if matches!(
        e.as_str(),
        "gbr"
            | "gbrjob"
            | "gtl"
            | "gbl"
            | "gts"
            | "gbs"
            | "gto"
            | "gbo"
            | "gtp"
            | "gbp"
            | "gko"
            | "drl"
            | "xln"
    ) {
        return true;
    }
    if let Some(rest) = e.strip_prefix("gm").or_else(|| e.strip_prefix('g')) {
        return !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_digit())
            && rest.parse::<u32>().is_ok_and(|n| n >= 1);
    }
    false
}

#[derive(Clone, Debug, PartialEq)]
pub enum Aperture {
    Circle(f64, f64),
    Rect(f64, f64, f64),
    Obround(f64, f64, f64),
    Polygon(f64, usize, f64, f64),
    Macro(Vec<GerbPrimitive>),
    Block(Vec<GerbPrimitive>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MirrorMode {
    #[default]
    None,
    X,
    Y,
    XY,
}

/// Active Gerber aperture transformation state (`%LM`, `%LR`, `%LS`).
/// Per Gerber spec §4.9, transforms apply in order: Mirror -> Rotate (CCW) -> Scale -> Translate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApertureTransform {
    pub mirror: MirrorMode,
    pub rotation_deg: f64,
    pub scale: f64,
}

impl Default for ApertureTransform {
    fn default() -> Self {
        Self {
            mirror: MirrorMode::None,
            rotation_deg: 0.0,
            scale: 1.0,
        }
    }
}

impl ApertureTransform {
    fn is_identity(&self) -> bool {
        self.mirror == MirrorMode::None
            && (self.rotation_deg.rem_euclid(360.0)).abs() < 1e-6
            && (self.scale - 1.0).abs() < 1e-9
    }

    fn has_rotation(&self) -> bool {
        let a = self.rotation_deg.rem_euclid(360.0);
        a > 1e-6 && (360.0 - a) > 1e-6
    }

    /// Transforms a local scene point (where scene Y = -Gerber Y) by LM -> LR -> LS, then translates by (dx, dy).
    fn apply_pt(&self, p: XY, dx: f64, dy: f64) -> XY {
        let (mx, my) = match self.mirror {
            MirrorMode::None => (p[0], p[1]),
            MirrorMode::X => (-p[0], p[1]),
            MirrorMode::Y => (p[0], -p[1]),
            MirrorMode::XY => (-p[0], -p[1]),
        };
        let (rx, ry) = if self.has_rotation() {
            let rad = self.rotation_deg.to_radians();
            let (c, s) = (rad.cos(), rad.sin());
            // CCW rotation in Gerber Y-up maps (sx, sy) -> (sx*cos + sy*sin, -sx*sin + sy*cos) in scene Y-down.
            (mx * c + my * s, -mx * s + my * c)
        } else {
            (mx, my)
        };
        [rx * self.scale + dx, ry * self.scale + dy]
    }
}

impl Aperture {
    fn stroke_width(&self) -> f64 {
        match self {
            Self::Circle(d, _) => d.max(0.0),
            Self::Rect(w, h, _) | Self::Obround(w, h, _) => w.min(*h).max(0.0),
            Self::Polygon(d, _, _, _) => d.max(0.0),
            Self::Macro(_) | Self::Block(_) => 0.2,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GerbMeta {
    pub dcode: u32,
    pub net: Option<String>,
    pub component: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GerbHighlight {
    #[default]
    None,
    Dcode(u32),
    Net(String),
    Component(String),
}

impl GerbHighlight {
    pub fn matches(&self, meta: &GerbMeta) -> bool {
        match self {
            Self::None => true,
            Self::Dcode(d) => meta.dcode == *d,
            Self::Net(n) => meta.net.as_deref() == Some(n.as_str()),
            Self::Component(c) => meta.component.as_deref() == Some(c.as_str()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum GerbPrimitive {
    Stroke { a: XY, b: XY, width: f64, clear: bool },
    Circle { center: XY, radius: f64, clear: bool },
    Rect { center: XY, w: f64, h: f64, clear: bool },
    Polygon { pts: Vec<XY>, clear: bool },
}

impl GerbPrimitive {
    fn is_clear(&self) -> bool {
        match self {
            Self::Stroke { clear, .. }
            | Self::Circle { clear, .. }
            | Self::Rect { clear, .. }
            | Self::Polygon { clear, .. } => *clear,
        }
    }

    fn translated(&self, dx: f64, dy: f64, invert_polarity: bool) -> Self {
        match self {
            Self::Stroke { a, b, width, clear } => Self::Stroke {
                a: [a[0] + dx, a[1] + dy],
                b: [b[0] + dx, b[1] + dy],
                width: *width,
                clear: *clear ^ invert_polarity,
            },
            Self::Circle { center, radius, clear } => Self::Circle {
                center: [center[0] + dx, center[1] + dy],
                radius: *radius,
                clear: *clear ^ invert_polarity,
            },
            Self::Rect { center, w, h, clear } => Self::Rect {
                center: [center[0] + dx, center[1] + dy],
                w: *w,
                h: *h,
                clear: *clear ^ invert_polarity,
            },
            Self::Polygon { pts, clear } => Self::Polygon {
                pts: pts.iter().map(|p| [p[0] + dx, p[1] + dy]).collect(),
                clear: *clear ^ invert_polarity,
            },
        }
    }

    fn transformed(&self, xf: &ApertureTransform, dx: f64, dy: f64, invert_polarity: bool) -> Self {
        if xf.is_identity() {
            return self.translated(dx, dy, invert_polarity);
        }
        let s = xf.scale.max(0.0);
        match self {
            Self::Stroke { a, b, width, clear } => Self::Stroke {
                a: xf.apply_pt(*a, dx, dy),
                b: xf.apply_pt(*b, dx, dy),
                width: *width * s,
                clear: *clear ^ invert_polarity,
            },
            Self::Circle { center, radius, clear } => Self::Circle {
                center: xf.apply_pt(*center, dx, dy),
                radius: *radius * s,
                clear: *clear ^ invert_polarity,
            },
            Self::Rect { center, w, h, clear } => {
                if !xf.has_rotation() {
                    Self::Rect {
                        center: xf.apply_pt(*center, dx, dy),
                        w: *w * s,
                        h: *h * s,
                        clear: *clear ^ invert_polarity,
                    }
                } else {
                    let hw = *w * 0.5;
                    let hh = *h * 0.5;
                    let corners = [
                        [center[0] - hw, center[1] - hh],
                        [center[0] + hw, center[1] - hh],
                        [center[0] + hw, center[1] + hh],
                        [center[0] - hw, center[1] + hh],
                    ];
                    Self::Polygon {
                        pts: corners.into_iter().map(|p| xf.apply_pt(p, dx, dy)).collect(),
                        clear: *clear ^ invert_polarity,
                    }
                }
            }
            Self::Polygon { pts, clear } => Self::Polygon {
                pts: pts.iter().map(|p| xf.apply_pt(*p, dx, dy)).collect(),
                clear: *clear ^ invert_polarity,
            },
        }
    }
}

#[derive(Clone, Debug)]
pub struct GerbLayer {
    pub path: PathBuf,
    pub name: String,
    pub function: String,
    pub color_rgb: u32,
    pub visible: bool,
    pub primitives: Vec<GerbPrimitive>,
    pub meta: Vec<GerbMeta>,
    /// Pre-composited dark/clear polygons when the layer contains `%LPC` clear polarity.
    pub resolved_lpc: Option<Vec<Arc<[XY]>>>,
    /// Lazily cached union of all-dark primitives for uniform single-layer X-Ray opacity.
    pub resolved_xray: std::sync::OnceLock<Vec<Arc<[XY]>>>,
    pub bounds: Option<Rect>,
}

/// Assigns an authentic KiCad layer color (0xRRGGBB) from X2 `%TF.FileFunction` or filename.
pub fn layer_color_rgb(function: &str, filename: &str) -> u32 {
    let f = function.to_ascii_lowercase();
    let n = filename.to_ascii_lowercase();
    if f.contains("copper") && f.contains("top") || n.ends_with(".gtl") || n.contains("f_cu") {
        0xc83434 // F.Cu red
    } else if f.contains("copper") && f.contains("bot") || n.ends_with(".gbl") || n.contains("b_cu")
    {
        0x4d7fc4 // B.Cu blue
    } else if f.contains("copper") && f.contains("inr") || n.contains("in1_cu") || n.ends_with(".g1")
    {
        0x4dbc4d // In1.Cu green
    } else if f.contains("copper") || n.contains("in2_cu") || n.ends_with(".g2") {
        0xd4a62a // In2.Cu gold
    } else if f.contains("soldermask") && f.contains("top")
        || n.ends_with(".gts")
        || n.contains("f_mask")
    {
        0x8b4da8 // F.Mask purple
    } else if f.contains("soldermask") && f.contains("bot")
        || n.ends_with(".gbs")
        || n.contains("b_mask")
    {
        0xb85ca0 // B.Mask magenta
    } else if f.contains("legend") && f.contains("top")
        || n.ends_with(".gto")
        || n.contains("f_silks")
    {
        0xe8c448 // F.SilkS gold
    } else if f.contains("legend") && f.contains("bot")
        || n.ends_with(".gbo")
        || n.contains("b_silks")
    {
        0x48c4d8 // B.SilkS cyan
    } else if f.contains("paste") || n.ends_with(".gtp") || n.ends_with(".gbp") || n.contains("paste")
    {
        0x9aa4b2 // Paste silver
    } else if f.contains("profile")
        || n.ends_with(".gm1")
        || n.ends_with(".gko")
        || n.contains("edge_cuts")
    {
        0xe5d42e // Edge.Cuts yellow
    } else if f.contains("drill") || n.ends_with(".drl") || n.ends_with(".xln") {
        0xf2f4f8 // Drill white
    } else {
        0x76e0c3 // Fallback teal
    }
}

fn union_rect(a: Option<Rect>, b: Rect) -> Option<Rect> {
    Some(match a {
        Some(r) => [r[0].min(b[0]), r[1].min(b[1]), r[2].max(b[2]), r[3].max(b[3])],
        None => b,
    })
}

fn prim_bounds(p: &GerbPrimitive) -> Option<Rect> {
    match p {
        GerbPrimitive::Stroke { a, b, width, .. } => {
            let h = width * 0.5;
            Some([
                a[0].min(b[0]) - h,
                a[1].min(b[1]) - h,
                a[0].max(b[0]) + h,
                a[1].max(b[1]) + h,
            ])
        }
        GerbPrimitive::Circle { center, radius, .. } => Some([
            center[0] - radius,
            center[1] - radius,
            center[0] + radius,
            center[1] + radius,
        ]),
        GerbPrimitive::Rect { center, w, h, .. } => Some([
            center[0] - w * 0.5,
            center[1] - h * 0.5,
            center[0] + w * 0.5,
            center[1] + h * 0.5,
        ]),
        GerbPrimitive::Polygon { pts, .. } => {
            let first = *pts.first()?;
            let mut r = [first[0], first[1], first[0], first[1]];
            for p in &pts[1..] {
                r[0] = r[0].min(p[0]);
                r[1] = r[1].min(p[1]);
                r[2] = r[2].max(p[0]);
                r[3] = r[3].max(p[1]);
            }
            Some(r)
        }
    }
}

fn compute_bounds(prims: &[GerbPrimitive]) -> Option<Rect> {
    let mut acc = None;
    for p in prims {
        if let Some(b) = prim_bounds(p) {
            acc = union_rect(acc, b);
        }
    }
    acc
}

// ---- RS-274X / Gerber X2 parser

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interp {
    Linear,
    Cw,
    Ccw,
}

fn parse_coord(raw: &str, int_digits: u32, dec_digits: u32, trailing_zeros: bool) -> Option<f64> {
    if raw.is_empty() {
        return None;
    }
    if raw.contains('.') {
        return raw.parse::<f64>().ok();
    }
    let (neg, digits) = if let Some(rest) = raw.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = raw.strip_prefix('+') {
        (false, rest)
    } else {
        (false, raw)
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val = if trailing_zeros {
        let total = (int_digits + dec_digits) as usize;
        let mut padded = digits.to_owned();
        while padded.len() < total {
            padded.push('0');
        }
        padded.parse::<f64>().ok()? / 10f64.powi(dec_digits as i32)
    } else {
        digits.parse::<f64>().ok()? / 10f64.powi(dec_digits as i32)
    };
    Some(if neg { -val } else { val })
}

fn take_axis(s: &str, axis: char) -> Option<String> {
    let idx = s.find(axis)?;
    let rest = &s[idx + 1..];
    let mut end = 0;
    for (i, ch) in rest.char_indices() {
        if (i == 0 && (ch == '+' || ch == '-')) || ch.is_ascii_digit() || ch == '.' {
            end = i + ch.len_utf8();
        } else {
            break;
        }
    }
    (end > 0).then(|| rest[..end].to_owned())
}

fn tessellate_arc(
    start: [f64; 2],
    end: [f64; 2],
    ij: [f64; 2],
    cw: bool,
    multi_quad: bool,
) -> Vec<[f64; 2]> {
    let center = if multi_quad {
        [start[0] + ij[0], start[1] + ij[1]]
    } else {
        // Single-quadrant mode (G74): I, J are unsigned; pick the candidate whose
        // radius matches end AND whose directed sweep is within [0, 90° + eps].
        let candidates = [
            [start[0] + ij[0], start[1] + ij[1]],
            [start[0] - ij[0], start[1] + ij[1]],
            [start[0] + ij[0], start[1] - ij[1]],
            [start[0] - ij[0], start[1] - ij[1]],
        ];
        let mut best = candidates[0];
        let mut best_score = (true, f64::INFINITY);
        for c in candidates {
            let r1 = ((start[0] - c[0]).powi(2) + (start[1] - c[1]).powi(2)).sqrt();
            let r2 = ((end[0] - c[0]).powi(2) + (end[1] - c[1]).powi(2)).sqrt();
            let err = (r1 - r2).abs();
            let a0 = (start[1] - c[1]).atan2(start[0] - c[0]);
            let a1 = (end[1] - c[1]).atan2(end[0] - c[0]);
            let mut sweep = if cw { a0 - a1 } else { a1 - a0 };
            if sweep < -1e-9 {
                sweep += 2.0 * PI;
            }
            let over_quadrant = sweep > PI * 0.5 + 1e-2;
            let score = (over_quadrant, err);
            if score.0 < best_score.0 || (score.0 == best_score.0 && score.1 < best_score.1) {
                best_score = score;
                best = c;
            }
        }
        best
    };

    let radius = ((start[0] - center[0]).powi(2) + (start[1] - center[1]).powi(2)).sqrt();
    if radius < 1e-9 {
        return vec![start, end];
    }
    let a0 = (start[1] - center[1]).atan2(start[0] - center[0]);
    let a1 = (end[1] - center[1]).atan2(end[0] - center[0]);
    let mut sweep = if cw { a0 - a1 } else { a1 - a0 };
    if sweep < -1e-9 {
        sweep += 2.0 * PI;
    }
    if sweep.abs() < 1e-9 && multi_quad && ((start[0] - end[0]).abs() + (start[1] - end[1]).abs()) < 1e-6
    {
        sweep = 2.0 * PI;
    }
    let steps = ((sweep / (PI / 18.0)).ceil() as usize).clamp(2, 72);
    let mut pts = Vec::with_capacity(steps + 1);
    pts.push(start);
    for i in 1..steps {
        let t = i as f64 / steps as f64;
        let a = if cw { a0 - sweep * t } else { a0 + sweep * t };
        pts.push([center[0] + radius * a.cos(), center[1] + radius * a.sin()]);
    }
    pts.push(end);
    pts
}

fn rotate_pt_ccw(p: [f64; 2], deg: f64) -> [f64; 2] {
    if deg.abs() < 1e-9 {
        return p;
    }
    let (s, c) = deg.to_radians().sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
}

fn eval_macro_expr(expr: &str, vars: &BTreeMap<usize, f64>) -> f64 {
    let s = expr.trim().replace(['x', 'X'], "*");
    let bytes = s.as_bytes();
    let mut pos = 0usize;

    fn parse_add(bytes: &[u8], pos: &mut usize, vars: &BTreeMap<usize, f64>) -> f64 {
        let mut lhs = parse_mul(bytes, pos, vars);
        loop {
            while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
                *pos += 1;
            }
            if *pos >= bytes.len() {
                break;
            }
            match bytes[*pos] {
                b'+' => {
                    *pos += 1;
                    lhs += parse_mul(bytes, pos, vars);
                }
                b'-' => {
                    *pos += 1;
                    lhs -= parse_mul(bytes, pos, vars);
                }
                _ => break,
            }
        }
        lhs
    }

    fn parse_mul(bytes: &[u8], pos: &mut usize, vars: &BTreeMap<usize, f64>) -> f64 {
        let mut lhs = parse_unary(bytes, pos, vars);
        loop {
            while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
                *pos += 1;
            }
            if *pos >= bytes.len() {
                break;
            }
            match bytes[*pos] {
                b'*' => {
                    *pos += 1;
                    lhs *= parse_unary(bytes, pos, vars);
                }
                b'/' => {
                    *pos += 1;
                    let rhs = parse_unary(bytes, pos, vars);
                    if rhs.abs() > 1e-12 {
                        lhs /= rhs;
                    }
                }
                _ => break,
            }
        }
        lhs
    }

    fn parse_unary(bytes: &[u8], pos: &mut usize, vars: &BTreeMap<usize, f64>) -> f64 {
        while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
            *pos += 1;
        }
        if *pos < bytes.len() && bytes[*pos] == b'-' {
            *pos += 1;
            return -parse_unary(bytes, pos, vars);
        }
        if *pos < bytes.len() && bytes[*pos] == b'+' {
            *pos += 1;
            return parse_unary(bytes, pos, vars);
        }
        if *pos < bytes.len() && bytes[*pos] == b'(' {
            *pos += 1;
            let v = parse_add(bytes, pos, vars);
            while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
                *pos += 1;
            }
            if *pos < bytes.len() && bytes[*pos] == b')' {
                *pos += 1;
            }
            return v;
        }
        if *pos < bytes.len() && bytes[*pos] == b'$' {
            *pos += 1;
            let start = *pos;
            while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
                *pos += 1;
            }
            let idx = std::str::from_utf8(&bytes[start..*pos])
                .ok()
                .and_then(|d| d.parse::<usize>().ok())
                .unwrap_or(0);
            return vars.get(&idx).copied().unwrap_or(0.0);
        }
        let start = *pos;
        while *pos < bytes.len() && (bytes[*pos].is_ascii_digit() || bytes[*pos] == b'.') {
            *pos += 1;
        }
        std::str::from_utf8(&bytes[start..*pos])
            .ok()
            .and_then(|d| d.parse::<f64>().ok())
            .unwrap_or(0.0)
    }

    parse_add(bytes, &mut pos, vars)
}

fn instantiate_macro(lines: &[String], raw_params: &[f64], unit_scale: f64) -> Vec<GerbPrimitive> {
    let mut vars: BTreeMap<usize, f64> = BTreeMap::new();
    for (i, &p) in raw_params.iter().enumerate() {
        vars.insert(i + 1, p);
    }
    let mut out = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('0') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('$') {
            if let Some((lhs, rhs)) = rest.split_once('=') {
                if let Ok(idx) = lhs.trim().parse::<usize>() {
                    let val = eval_macro_expr(rhs, &vars);
                    vars.insert(idx, val);
                }
            }
            continue;
        }
        let parts: Vec<&str> = trimmed.split(',').collect();
        let Ok(code) = parts[0].trim().parse::<u32>() else { continue };
        let val = |idx: usize| -> f64 {
            parts
                .get(idx)
                .map(|e| eval_macro_expr(e, &vars))
                .unwrap_or(0.0)
        };
        match code {
            // 1: Circle (exposure, dia, cx, cy [, rot])
            1 => {
                let clear = val(1) < 0.5;
                let dia = val(2) * unit_scale;
                let c = rotate_pt_ccw([val(3) * unit_scale, val(4) * unit_scale], val(5));
                out.push(GerbPrimitive::Circle {
                    center: [c[0], -c[1]],
                    radius: (dia * 0.5).max(0.0),
                    clear,
                });
            }
            // 4: Outline polygon (exposure, n_verts, x0, y0, ..., xn, yn, rot)
            4 => {
                let clear = val(1) < 0.5;
                let n = val(2).round().max(0.0) as usize;
                let rot = val(3 + 2 * (n + 1));
                let mut pts = Vec::with_capacity(n + 1);
                for k in 0..=n {
                    let p = rotate_pt_ccw(
                        [val(3 + 2 * k) * unit_scale, val(4 + 2 * k) * unit_scale],
                        rot,
                    );
                    pts.push([p[0], -p[1]]);
                }
                if pts.len() >= 3 {
                    out.push(GerbPrimitive::Polygon { pts, clear });
                }
            }
            // 5: Regular polygon (exposure, n_verts, cx, cy, dia, rot) — rotates about origin
            5 => {
                let clear = val(1) < 0.5;
                let n = (val(2).round() as usize).max(3);
                let cx = val(3) * unit_scale;
                let cy = val(4) * unit_scale;
                let r = (val(5) * unit_scale * 0.5).max(0.0);
                let rot_deg = val(6);
                let pts = (0..n)
                    .map(|k| {
                        let a = (k as f64) * 2.0 * PI / (n as f64);
                        let p = rotate_pt_ccw([cx + r * a.cos(), cy + r * a.sin()], rot_deg);
                        [p[0], -p[1]]
                    })
                    .collect();
                out.push(GerbPrimitive::Polygon { pts, clear });
            }
            // 20: Vector line (exposure, width, sx, sy, ex, ey, rot) — flat-ended rectangle
            20 => {
                let clear = val(1) < 0.5;
                let half_w = (val(2) * unit_scale * 0.5).max(0.0);
                let sx = val(3) * unit_scale;
                let sy = val(4) * unit_scale;
                let ex = val(5) * unit_scale;
                let ey = val(6) * unit_scale;
                let rot = val(7);
                let dx = ex - sx;
                let dy = ey - sy;
                let len = (dx * dx + dy * dy).sqrt();
                let (nx, ny) = if len > 1e-12 {
                    (-dy / len * half_w, dx / len * half_w)
                } else {
                    (0.0, half_w)
                };
                let corners = [
                    [sx + nx, sy + ny],
                    [ex + nx, ey + ny],
                    [ex - nx, ey - ny],
                    [sx - nx, sy - ny],
                ];
                let pts = corners
                    .into_iter()
                    .map(|p| {
                        let r = rotate_pt_ccw(p, rot);
                        [r[0], -r[1]]
                    })
                    .collect();
                out.push(GerbPrimitive::Polygon { pts, clear });
            }
            // 21: Center line rectangle (exposure, w, h, cx, cy, rot)
            21 => {
                let clear = val(1) < 0.5;
                let w = val(2) * unit_scale;
                let h = val(3) * unit_scale;
                let cx = val(4) * unit_scale;
                let cy = val(5) * unit_scale;
                let rot = val(6);
                let corners = [
                    [cx - w * 0.5, cy - h * 0.5],
                    [cx + w * 0.5, cy - h * 0.5],
                    [cx + w * 0.5, cy + h * 0.5],
                    [cx - w * 0.5, cy + h * 0.5],
                ];
                let pts = corners
                    .into_iter()
                    .map(|p| {
                        let r = rotate_pt_ccw(p, rot);
                        [r[0], -r[1]]
                    })
                    .collect();
                out.push(GerbPrimitive::Polygon { pts, clear });
            }
            // 22: Lower-left rectangle (exposure, w, h, lx, ly, rot)
            22 => {
                let clear = val(1) < 0.5;
                let w = val(2) * unit_scale;
                let h = val(3) * unit_scale;
                let lx = val(4) * unit_scale;
                let ly = val(5) * unit_scale;
                let rot = val(6);
                let corners = [
                    [lx, ly],
                    [lx + w, ly],
                    [lx + w, ly + h],
                    [lx, ly + h],
                ];
                let pts = corners
                    .into_iter()
                    .map(|p| {
                        let r = rotate_pt_ccw(p, rot);
                        [r[0], -r[1]]
                    })
                    .collect();
                out.push(GerbPrimitive::Polygon { pts, clear });
            }
            _ => {}
        }
    }
    if out.iter().any(|p| p.is_clear()) {
        return compose_lpc_polygons(&out, None)
            .into_iter()
            .map(|pts| GerbPrimitive::Polygon {
                pts: pts.to_vec(),
                clear: false,
            })
            .collect();
    }
    out
}

fn carve_aperture_hole(
    outer: GerbPrimitive,
    center: XY,
    hole_dia: f64,
    clear: bool,
) -> Vec<GerbPrimitive> {
    if hole_dia <= 0.0 {
        return vec![outer];
    }
    let Some(outer_c) = prim_to_contour(&outer) else {
        return Vec::new();
    };
    let hole_prim = GerbPrimitive::Circle {
        center,
        radius: hole_dia * 0.5,
        clear: false,
    };
    let Some(hole_c) = prim_to_contour(&hole_prim) else {
        return vec![outer];
    };
    let diff = Overlay::from_subj_and_clip(&[vec![outer_c]], &[vec![hole_c]])
        .overlay(OverlayRule::Difference, FillRule::NonZero);
    let mut out = Vec::with_capacity(diff.len());
    for mut shape in diff {
        if shape.is_empty() {
            continue;
        }
        let ring = shape.remove(0);
        let bridged = bridge_holes(ring, shape);
        let pts: Vec<XY> = bridged.into_iter().map(from_ip).collect();
        if pts.len() >= 3 {
            out.push(GerbPrimitive::Polygon { pts, clear });
        }
    }
    out
}

fn push_flash(
    prims: &mut Vec<GerbPrimitive>,
    metas: &mut Vec<GerbMeta>,
    ap: &Aperture,
    pos: [f64; 2],
    clear: bool,
    xf: &ApertureTransform,
    meta: &GerbMeta,
) {
    let c = [pos[0], -pos[1]];
    let origin = [0.0, 0.0];
    let before = prims.len();
    match ap {
        Aperture::Circle(d, hole) => {
            let outer = GerbPrimitive::Circle {
                center: origin,
                radius: (d * 0.5).max(0.0),
                clear: false,
            };
            for p in carve_aperture_hole(outer, origin, *hole, false) {
                prims.push(p.transformed(xf, c[0], c[1], clear));
            }
        }
        Aperture::Rect(w, h, hole) => {
            let outer = GerbPrimitive::Rect {
                center: origin,
                w: *w,
                h: *h,
                clear: false,
            };
            for p in carve_aperture_hole(outer, origin, *hole, false) {
                prims.push(p.transformed(xf, c[0], c[1], clear));
            }
        }
        Aperture::Obround(w, h, hole) => {
            let outer = if (w - h).abs() < 1e-6 {
                GerbPrimitive::Circle {
                    center: origin,
                    radius: (w * 0.5).max(0.0),
                    clear: false,
                }
            } else if w > h {
                let half = (w - h) * 0.5;
                GerbPrimitive::Stroke {
                    a: [-half, 0.0],
                    b: [half, 0.0],
                    width: h.max(0.0),
                    clear: false,
                }
            } else {
                let half = (h - w) * 0.5;
                GerbPrimitive::Stroke {
                    a: [0.0, -half],
                    b: [0.0, half],
                    width: w.max(0.0),
                    clear: false,
                }
            };
            for p in carve_aperture_hole(outer, origin, *hole, false) {
                prims.push(p.transformed(xf, c[0], c[1], clear));
            }
        }
        Aperture::Polygon(od, sides, rot_deg, hole) => {
            let n = (*sides).max(3);
            let r = (od * 0.5).max(0.0);
            let base = rot_deg.to_radians();
            let pts = (0..n)
                .map(|i| {
                    let a = base + (i as f64) * 2.0 * PI / (n as f64);
                    [r * a.cos(), -(r * a.sin())]
                })
                .collect();
            let outer = GerbPrimitive::Polygon { pts, clear: false };
            for p in carve_aperture_hole(outer, origin, *hole, false) {
                prims.push(p.transformed(xf, c[0], c[1], clear));
            }
        }
        Aperture::Macro(sub) | Aperture::Block(sub) => {
            for p in sub {
                prims.push(p.transformed(xf, c[0], c[1], clear));
            }
        }
    }
    for _ in before..prims.len() {
        metas.push(meta.clone());
    }
}

struct BlockFrame {
    code: u32,
    prims: Vec<GerbPrimitive>,
    metas: Vec<GerbMeta>,
    clear: bool,
    xf: ApertureTransform,
    in_region: bool,
    region_pts: Vec<[f64; 2]>,
    step_repeat: Option<StepRepeat>,
}

#[derive(Clone, Copy, Debug)]
struct StepRepeat {
    nx: usize,
    ny: usize,
    dx: f64,
    dy: f64,
    start_idx: usize,
}

fn flush_step_repeat(
    sr: &mut Option<StepRepeat>,
    prims: &mut Vec<GerbPrimitive>,
    metas: &mut Vec<GerbMeta>,
) {
    let Some(s) = sr.take() else { return };
    if s.nx <= 1 && s.ny <= 1 {
        return;
    }
    let orig_prims: Vec<GerbPrimitive> = prims[s.start_idx..].to_vec();
    let orig_metas: Vec<GerbMeta> = metas[s.start_idx..].to_vec();
    for ix in 0..s.nx {
        for iy in 0..s.ny {
            if ix == 0 && iy == 0 {
                continue;
            }
            let ox = ix as f64 * s.dx;
            let oy = -(iy as f64 * s.dy);
            for (p, m) in orig_prims.iter().zip(orig_metas.iter()) {
                prims.push(p.translated(ox, oy, false));
                metas.push(m.clone());
            }
        }
    }
}

/// Parses an RS-274X / Gerber X2 document into a [`GerbLayer`].
pub fn parse_gerber(path: PathBuf, text: &str) -> Result<GerbLayer, String> {
    let mut int_digits = 4u32;
    let mut dec_digits = 6u32;
    let mut trailing_zeros = false;
    let mut unit_scale = 1.0f64; // mm default
    let mut clear = false;
    let mut xf = ApertureTransform::default();
    let mut block_stack: Vec<BlockFrame> = Vec::new();
    let mut interp = Interp::Linear;
    let mut multi_quad = true;
    let mut in_region = false;
    let mut region_pts: Vec<[f64; 2]> = Vec::new();
    let mut macros: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut apertures: BTreeMap<u32, Aperture> = BTreeMap::new();
    let mut current_ap: Option<u32> = None;
    let mut cur = [0.0f64, 0.0f64];
    let mut modal_draw = false;
    let mut function = String::new();
    let mut cur_net: Option<String> = None;
    let mut cur_comp: Option<String> = None;
    let mut step_repeat: Option<StepRepeat> = None;
    let mut prims: Vec<GerbPrimitive> = Vec::new();
    let mut metas: Vec<GerbMeta> = Vec::new();

    // Split into extended commands (%...%) and normal commands (...*).
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'%' {
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != b'%' {
                i += 1;
            }
            let block = &text[start..i];
            if i < bytes.len() {
                i += 1;
            }
            let trimmed_block = block.trim();
            if let Some(rest) = trimmed_block.strip_prefix("AM") {
                let mut parts = rest.split('*');
                if let Some(name) = parts.next().map(str::trim).filter(|n| !n.is_empty()) {
                    let body: Vec<String> = parts
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect();
                    macros.insert(name.to_owned(), body);
                }
                continue;
            }
            for raw in block.split('*') {
                let cmd = raw.trim();
                if cmd.is_empty() {
                    continue;
                }
                if let Some(rest) = cmd.strip_prefix("FS") {
                    trailing_zeros = rest.starts_with('T');
                    if let Some(xpos) = rest.find('X') {
                        let d = &rest[xpos + 1..];
                        if d.len() >= 2 {
                            int_digits = d.as_bytes()[0].saturating_sub(b'0') as u32;
                            dec_digits = d.as_bytes()[1].saturating_sub(b'0') as u32;
                        }
                    }
                } else if cmd == "MOMM" {
                    unit_scale = 1.0;
                } else if cmd == "MOIN" {
                    unit_scale = 25.4;
                } else if cmd == "LPD" {
                    clear = false;
                } else if cmd == "LPC" {
                    clear = true;
                } else if let Some(rest) = cmd.strip_prefix("LM") {
                    xf.mirror = match rest.trim() {
                        "X" => MirrorMode::X,
                        "Y" => MirrorMode::Y,
                        "XY" => MirrorMode::XY,
                        _ => MirrorMode::None,
                    };
                } else if let Some(rest) = cmd.strip_prefix("LR") {
                    if let Ok(deg) = rest.trim().parse::<f64>() {
                        if deg.is_finite() {
                            xf.rotation_deg = deg;
                        }
                    }
                } else if let Some(rest) = cmd.strip_prefix("LS") {
                    if let Ok(scale) = rest.trim().parse::<f64>() {
                        if scale.is_finite() && scale > 0.0 {
                            xf.scale = scale;
                        }
                    }
                } else if let Some(rest) = cmd.strip_prefix("AB") {
                    let rest = rest.trim();
                    if rest.is_empty() {
                        flush_step_repeat(&mut step_repeat, &mut prims, &mut metas);
                        if let Some(frame) = block_stack.pop() {
                            let captured = std::mem::replace(&mut prims, frame.prims);
                            metas = frame.metas;
                            clear = frame.clear;
                            xf = frame.xf;
                            in_region = frame.in_region;
                            region_pts = frame.region_pts;
                            step_repeat = frame.step_repeat;
                            apertures.insert(frame.code, Aperture::Block(captured));
                        }
                    } else if let Some(code_str) = rest.strip_prefix('D') {
                        if let Ok(code) = code_str.parse::<u32>() {
                            block_stack.push(BlockFrame {
                                code,
                                prims: std::mem::take(&mut prims),
                                metas: std::mem::take(&mut metas),
                                clear,
                                xf,
                                in_region,
                                region_pts: std::mem::take(&mut region_pts),
                                step_repeat: step_repeat.take(),
                            });
                            clear = false;
                            xf = ApertureTransform::default();
                            in_region = false;
                        }
                    }
                } else if let Some(rest) = cmd.strip_prefix("SR") {
                    flush_step_repeat(&mut step_repeat, &mut prims, &mut metas);
                    if !rest.is_empty() {
                        let nx = take_axis(rest, 'X')
                            .and_then(|s| s.parse::<usize>().ok())
                            .unwrap_or(1)
                            .max(1);
                        let ny = take_axis(rest, 'Y')
                            .and_then(|s| s.parse::<usize>().ok())
                            .unwrap_or(1)
                            .max(1);
                        let dx = take_axis(rest, 'I')
                            .and_then(|s| s.parse::<f64>().ok())
                            .unwrap_or(0.0)
                            * unit_scale;
                        let dy = take_axis(rest, 'J')
                            .and_then(|s| s.parse::<f64>().ok())
                            .unwrap_or(0.0)
                            * unit_scale;
                        step_repeat = Some(StepRepeat {
                            nx,
                            ny,
                            dx,
                            dy,
                            start_idx: prims.len(),
                        });
                    }
                } else if let Some(rest) = cmd.strip_prefix("TF.FileFunction,") {
                    function = rest.trim().to_owned();
                } else if let Some(rest) = cmd.strip_prefix("TO.N,") {
                    let net = rest.trim();
                    cur_net = (!net.is_empty()).then(|| net.to_owned());
                } else if let Some(rest) = cmd.strip_prefix("TO.C,") {
                    let comp = rest.trim();
                    cur_comp = (!comp.is_empty()).then(|| comp.to_owned());
                } else if let Some(rest) = cmd.strip_prefix("TO.P,") {
                    if let Some((comp, _pin)) = rest.split_once(',') {
                        let comp = comp.trim();
                        if !comp.is_empty() {
                            cur_comp = Some(comp.to_owned());
                        }
                    }
                } else if let Some(rest) = cmd.strip_prefix("TD") {
                    match rest.trim() {
                        "" => {
                            cur_net = None;
                            cur_comp = None;
                        }
                        ".N" => cur_net = None,
                        ".C" | ".P" => cur_comp = None,
                        _ => {}
                    }
                } else if let Some(rest) = cmd.strip_prefix("ADD") {
                    let digits_end = rest
                        .bytes()
                        .take_while(|b| b.is_ascii_digit())
                        .count();
                    if let Ok(code) = rest[..digits_end].parse::<u32>() {
                        let spec = &rest[digits_end..];
                        let (kind, params_str) = spec.split_once(',').unwrap_or((spec, ""));
                        let raw_params: Vec<f64> = params_str
                            .split('X')
                            .filter_map(|p| p.trim().parse::<f64>().ok())
                            .collect();
                        let params: Vec<f64> = raw_params.iter().map(|v| v * unit_scale).collect();
                        let ap = match kind {
                            "C" => Aperture::Circle(
                                params.first().copied().unwrap_or(0.2),
                                params.get(1).copied().unwrap_or(0.0).max(0.0),
                            ),
                            "R" => {
                                let w = params.first().copied().unwrap_or(0.5);
                                let h = params.get(1).copied().unwrap_or(w);
                                let hole = params.get(2).copied().unwrap_or(0.0).max(0.0);
                                Aperture::Rect(w, h, hole)
                            }
                            "O" => {
                                let w = params.first().copied().unwrap_or(0.5);
                                let h = params.get(1).copied().unwrap_or(w);
                                let hole = params.get(2).copied().unwrap_or(0.0).max(0.0);
                                Aperture::Obround(w, h, hole)
                            }
                            "P" => {
                                let od = params.first().copied().unwrap_or(0.5);
                                let raw_sides = params_str
                                    .split('X')
                                    .nth(1)
                                    .and_then(|s| s.trim().parse::<usize>().ok())
                                    .unwrap_or(6);
                                let rot = params_str
                                    .split('X')
                                    .nth(2)
                                    .and_then(|s| s.trim().parse::<f64>().ok())
                                    .unwrap_or(0.0);
                                let hole = params.get(3).copied().unwrap_or(0.0).max(0.0);
                                Aperture::Polygon(od, raw_sides, rot, hole)
                            }
                            other => {
                                if let Some(body) = macros.get(other) {
                                    Aperture::Macro(instantiate_macro(body, &raw_params, unit_scale))
                                } else {
                                    Aperture::Circle(params.first().copied().unwrap_or(0.4), 0.0)
                                }
                            }
                        };
                        apertures.insert(code, ap);
                    }
                }
            }
        } else {
            let start = i;
            while i < bytes.len() && bytes[i] != b'*' && bytes[i] != b'%' {
                i += 1;
            }
            let cmd = text[start..i].trim();
            if i < bytes.len() && bytes[i] == b'*' {
                i += 1;
            }
            if cmd.is_empty() || cmd.starts_with("G04") || cmd == "M02" || cmd == "M00" {
                if cmd == "M02" || cmd == "M00" {
                    flush_step_repeat(&mut step_repeat, &mut prims, &mut metas);
                }
                continue;
            }
            let cur_meta = GerbMeta {
                dcode: current_ap.unwrap_or(0),
                net: cur_net.clone(),
                component: cur_comp.clone(),
            };
            let mut rest = cmd;
            // Handle leading G-codes (e.g. G01X...Y...D01, G36, G37, G74, G75, G54D10).
            while let Some(after_g) = rest.strip_prefix('G') {
                let dlen = after_g.bytes().take_while(|b| b.is_ascii_digit()).count();
                if dlen == 0 {
                    break;
                }
                let gcode: u32 = after_g[..dlen].parse().unwrap_or(999);
                rest = &after_g[dlen..];
                match gcode {
                    1 => interp = Interp::Linear,
                    2 => interp = Interp::Cw,
                    3 => interp = Interp::Ccw,
                    36 => {
                        in_region = true;
                        region_pts.clear();
                    }
                    37 => {
                        if region_pts.len() >= 3 {
                            let pts = region_pts.iter().map(|p| [p[0], -p[1]]).collect();
                            prims.push(GerbPrimitive::Polygon { pts, clear });
                            metas.push(cur_meta.clone());
                        }
                        region_pts.clear();
                        in_region = false;
                    }
                    70 => unit_scale = 25.4,
                    71 => unit_scale = 1.0,
                    74 => multi_quad = false,
                    75 => multi_quad = true,
                    _ => {}
                }
            }

            if rest.is_empty() {
                continue;
            }

            // Aperture selection D10+ without coordinates.
            if let Some(after_d) = rest.strip_prefix('D') {
                if let Ok(code) = after_d.parse::<u32>() {
                    if code >= 10 {
                        current_ap = Some(code);
                        continue;
                    }
                }
            }

            let nx = take_axis(rest, 'X')
                .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                .map(|v| v * unit_scale);
            let ny = take_axis(rest, 'Y')
                .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                .map(|v| v * unit_scale);
            let ni = take_axis(rest, 'I')
                .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                .map(|v| v * unit_scale)
                .unwrap_or(0.0);
            let nj = take_axis(rest, 'J')
                .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                .map(|v| v * unit_scale)
                .unwrap_or(0.0);
            let dcode = take_axis(rest, 'D').and_then(|s| s.parse::<u32>().ok());

            if let Some(code) = dcode {
                if code >= 10 {
                    current_ap = Some(code);
                    continue;
                }
            }

            let next = [nx.unwrap_or(cur[0]), ny.unwrap_or(cur[1])];
            let op = dcode.unwrap_or(if modal_draw { 1 } else { 2 });

            match op {
                1 => {
                    modal_draw = true;
                    if in_region {
                        if region_pts.is_empty() {
                            region_pts.push(cur);
                        }
                        match interp {
                            Interp::Linear => region_pts.push(next),
                            Interp::Cw | Interp::Ccw => {
                                let arc = tessellate_arc(
                                    cur,
                                    next,
                                    [ni, nj],
                                    interp == Interp::Cw,
                                    multi_quad,
                                );
                                region_pts.extend(arc.into_iter().skip(1));
                            }
                        }
                    } else {
                        let width = current_ap
                            .and_then(|c| apertures.get(&c))
                            .map(Aperture::stroke_width)
                            .unwrap_or(0.15)
                            * xf.scale;
                        match interp {
                            Interp::Linear => {
                                prims.push(GerbPrimitive::Stroke {
                                    a: [cur[0], -cur[1]],
                                    b: [next[0], -next[1]],
                                    width,
                                    clear,
                                });
                                metas.push(cur_meta.clone());
                            }
                            Interp::Cw | Interp::Ccw => {
                                let arc = tessellate_arc(
                                    cur,
                                    next,
                                    [ni, nj],
                                    interp == Interp::Cw,
                                    multi_quad,
                                );
                                for w in arc.windows(2) {
                                    prims.push(GerbPrimitive::Stroke {
                                        a: [w[0][0], -w[0][1]],
                                        b: [w[1][0], -w[1][1]],
                                        width,
                                        clear,
                                    });
                                    metas.push(cur_meta.clone());
                                }
                            }
                        }
                    }
                }
                2 => {
                    modal_draw = false;
                    if in_region && region_pts.len() >= 3 {
                        let pts = region_pts.iter().map(|p| [p[0], -p[1]]).collect();
                        prims.push(GerbPrimitive::Polygon { pts, clear });
                        metas.push(cur_meta.clone());
                        region_pts.clear();
                    }
                    if in_region {
                        region_pts.clear();
                        region_pts.push(next);
                    }
                }
                3 => {
                    modal_draw = false;
                    if let Some(ap) = current_ap.and_then(|c| apertures.get(&c)) {
                        push_flash(&mut prims, &mut metas, ap, next, clear, &xf, &cur_meta);
                    }
                }
                _ => {}
            }
            cur = next;
        }
    }
    flush_step_repeat(&mut step_repeat, &mut prims, &mut metas);

    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Layer".into());
    let color_rgb = layer_color_rgb(&function, &name);
    let bounds = compute_bounds(&prims);
    let resolved_lpc = prims
        .iter()
        .any(GerbPrimitive::is_clear)
        .then(|| compose_lpc_polygons(&prims, None));
    Ok(GerbLayer {
        path,
        name,
        function,
        color_rgb,
        visible: true,
        primitives: prims,
        meta: metas,
        resolved_lpc,
        resolved_xray: std::sync::OnceLock::new(),
        bounds,
    })
}

// ---- per-layer `%LPC` boolean compositing via `i_overlay`

const LPC_SCALE: f64 = 10_000.0; // 0.1 µm integer grid

fn to_ip(p: XY) -> IntPoint<i32> {
    IntPoint::new(
        (p[0] * LPC_SCALE).round().clamp(i32::MIN as f64 / 2.0, i32::MAX as f64 / 2.0) as i32,
        (p[1] * LPC_SCALE).round().clamp(i32::MIN as f64 / 2.0, i32::MAX as f64 / 2.0) as i32,
    )
}

fn from_ip(p: IntPoint<i32>) -> XY {
    [p.x as f64 / LPC_SCALE, p.y as f64 / LPC_SCALE]
}

fn signed_area_ip(ring: &[IntPoint<i32>]) -> i128 {
    (0..ring.len())
        .map(|i| {
            let a = ring[i];
            let b = ring[(i + 1) % ring.len()];
            i128::from(a.x) * i128::from(b.y) - i128::from(b.x) * i128::from(a.y)
        })
        .sum()
}

fn ensure_ccw(mut ring: Vec<IntPoint<i32>>) -> Option<Vec<IntPoint<i32>>> {
    ring.dedup();
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    if ring.len() < 3 {
        return None;
    }
    if signed_area_ip(&ring) < 0 {
        ring.reverse();
    }
    Some(ring)
}

/// Full-circle segment count targeting `<= 0.002 mm` chord error up to the 256-side cap
/// (exact to ~26.5 mm radius before 0.1 µm grid rounding), rounded up to a multiple of 4
/// so cardinal extrema stay exact vertices while small flashes remain cheap.
fn circle_steps(radius: f64) -> usize {
    const MAX_CHORD_ERR: f64 = 0.002;
    if radius <= MAX_CHORD_ERR {
        return 24;
    }
    let cos_half = (1.0 - MAX_CHORD_ERR / radius).clamp(-1.0, 1.0);
    let raw = (PI / cos_half.acos()).ceil() as usize;
    raw.div_ceil(4).saturating_mul(4).clamp(24, 256)
}

fn prim_to_contour(prim: &GerbPrimitive) -> Option<Vec<IntPoint<i32>>> {
    match prim {
        GerbPrimitive::Circle { center, radius, .. } => {
            if *radius <= 0.0 {
                return None;
            }
            let n = circle_steps(*radius);
            let pts: Vec<_> = (0..n)
                .map(|i| {
                    let a = (i as f64) * 2.0 * PI / (n as f64);
                    to_ip([center[0] + radius * a.cos(), center[1] + radius * a.sin()])
                })
                .collect();
            ensure_ccw(pts)
        }
        GerbPrimitive::Rect { center, w, h, .. } => {
            if *w <= 0.0 || *h <= 0.0 {
                return None;
            }
            let hw = w * 0.5;
            let hh = h * 0.5;
            ensure_ccw(vec![
                to_ip([center[0] - hw, center[1] - hh]),
                to_ip([center[0] + hw, center[1] - hh]),
                to_ip([center[0] + hw, center[1] + hh]),
                to_ip([center[0] - hw, center[1] + hh]),
            ])
        }
        GerbPrimitive::Polygon { pts, .. } => ensure_ccw(pts.iter().copied().map(to_ip).collect()),
        GerbPrimitive::Stroke { a, b, width, .. } => {
            let r = (width * 0.5).max(0.0);
            if r <= 0.0 {
                return None;
            }
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let len = (dx * dx + dy * dy).sqrt();
            if len < 1e-6 {
                return prim_to_contour(&GerbPrimitive::Circle {
                    center: *a,
                    radius: r,
                    clear: false,
                });
            }
            let base = dy.atan2(dx);
            let steps = circle_steps(r) / 2;
            let mut pts = Vec::with_capacity((steps + 1) * 2);
            for i in 0..=steps {
                let ang = base - PI * 0.5 + (i as f64) * PI / (steps as f64);
                pts.push(to_ip([b[0] + r * ang.cos(), b[1] + r * ang.sin()]));
            }
            for i in 0..=steps {
                let ang = base + PI * 0.5 + (i as f64) * PI / (steps as f64);
                pts.push(to_ip([a[0] + r * ang.cos(), a[1] + r * ang.sin()]));
            }
            ensure_ccw(pts)
        }
    }
}

/// Bridges holes into an outer contour via horizontal left-ray cuts so a single `Shape::Polygon`
/// renders the exact pierced region without overpainting lower layers.
fn bridge_holes(mut outer: Vec<IntPoint<i32>>, mut holes: Vec<Vec<IntPoint<i32>>>) -> Vec<IntPoint<i32>> {
    if holes.is_empty() {
        return outer;
    }
    for h in &mut holes {
        let left = (0..h.len())
            .min_by_key(|&i| (h[i].x, h[i].y))
            .unwrap_or(0);
        h.rotate_left(left);
    }
    holes.sort_by_key(|h| (h[0].x, h[0].y));
    for h in holes {
        let p = h[0];
        let mut best: Option<(f64, usize)> = None;
        for i in 0..outer.len() {
            let a = outer[i];
            let b = outer[(i + 1) % outer.len()];
            let (lo, hi) = if a.y <= b.y { (a, b) } else { (b, a) };
            if p.y < lo.y || p.y > hi.y || lo.y == hi.y {
                continue;
            }
            let t = (p.y - lo.y) as f64 / (hi.y - lo.y) as f64;
            let ix = lo.x as f64 + t * (hi.x - lo.x) as f64;
            if ix <= p.x as f64 + 0.5 {
                if best.is_none_or(|(bx, _)| ix > bx) {
                    best = Some((ix, (i + 1) % outer.len()));
                }
            }
        }
        if let Some((ix, insert_at)) = best {
            let join = IntPoint::new(ix.round() as i32, p.y);
            let mut splice = Vec::with_capacity(h.len() + 3);
            splice.push(join);
            splice.extend_from_slice(&h);
            splice.push(p);
            splice.push(join);
            let idx = if insert_at == 0 { outer.len() } else { insert_at };
            outer.splice(idx..idx, splice);
        }
    }
    outer
}

/// Evaluates dark/clear polarity runs in file order using `i_overlay`, returning pierced polygons.
/// When `dark_mask` is `Some`, only dark primitives where `dark_mask[i]` is true are unioned
/// (clear primitives always subtract).
pub fn compose_lpc_polygons(
    prims: &[GerbPrimitive],
    dark_mask: Option<&[bool]>,
) -> Vec<Arc<[XY]>> {
    let mut acc: Vec<Vec<Vec<IntPoint<i32>>>> = Vec::new();
    let mut i = 0;
    while i < prims.len() {
        let is_clear = prims[i].is_clear();
        let mut run: Vec<Vec<Vec<IntPoint<i32>>>> = Vec::new();
        while i < prims.len() && prims[i].is_clear() == is_clear {
            if is_clear || dark_mask.is_none_or(|m| m.get(i).copied().unwrap_or(false)) {
                if let Some(contour) = prim_to_contour(&prims[i]) {
                    run.push(vec![contour]);
                }
            }
            i += 1;
        }
        if run.is_empty() {
            continue;
        }
        if is_clear {
            if !acc.is_empty() {
                acc = Overlay::from_subj_and_clip(&acc, &run)
                    .overlay(OverlayRule::Difference, FillRule::NonZero);
            }
        } else {
            acc = Overlay::from_subj_and_clip(&acc, &run)
                .overlay(OverlayRule::Union, FillRule::NonZero);
        }
    }
    let mut out = Vec::with_capacity(acc.len());
    for mut shape in acc {
        if shape.is_empty() {
            continue;
        }
        let outer = shape.remove(0);
        let bridged = bridge_holes(outer, shape);
        let pts: Vec<XY> = bridged.into_iter().map(from_ip).collect();
        if pts.len() >= 3 {
            out.push(Arc::from(pts));
        }
    }
    out
}

// ---- Excellon drill parser

/// Parses an Excellon `.drl` / `.xln` drill file into a [`GerbLayer`].
pub fn parse_excellon(path: PathBuf, text: &str) -> Result<GerbLayer, String> {
    let mut unit_scale = 1.0f64;
    let mut int_digits = 3u32;
    let mut dec_digits = 3u32;
    let mut explicit_format = false;
    let mut trailing_zeros = false;
    let mut tools: BTreeMap<u32, f64> = BTreeMap::new();
    let mut cur_tool: Option<u32> = None;
    let mut cur = [0.0f64, 0.0f64];
    let mut prims: Vec<GerbPrimitive> = Vec::new();
    let mut metas: Vec<GerbMeta> = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line == "%" || line == "M48" || line == "M30" {
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if let Some(rest) = upper.strip_prefix(";FILE_FORMAT=") {
            if let Some((a, b)) = rest.split_once(':') {
                if let (Ok(id), Ok(dd)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) {
                    int_digits = id;
                    dec_digits = dd;
                    explicit_format = true;
                }
            }
            continue;
        }
        if upper.starts_with(';') {
            continue;
        }
        if upper.starts_with("METRIC") {
            unit_scale = 1.0;
            if !explicit_format {
                int_digits = 3;
                dec_digits = 3;
                if upper.contains("0000.00") {
                    int_digits = 4;
                    dec_digits = 2;
                } else if upper.contains("00.0000") {
                    int_digits = 2;
                    dec_digits = 4;
                }
            }
            trailing_zeros = upper.contains("LZ");
            continue;
        }
        if upper.starts_with("INCH") {
            unit_scale = 25.4;
            if !explicit_format {
                int_digits = 2;
                dec_digits = 4;
            }
            trailing_zeros = upper.contains("LZ");
            continue;
        }
        if let Some(after_t) = upper.strip_prefix('T') {
            let dlen = after_t.bytes().take_while(|b| b.is_ascii_digit()).count();
            if let Ok(tnum) = after_t[..dlen].parse::<u32>() {
                if let Some(cpos) = after_t.find('C') {
                    let dia_str = &after_t[cpos + 1..];
                    let dia_end = dia_str
                        .bytes()
                        .take_while(|b| b.is_ascii_digit() || *b == b'.')
                        .count();
                    if let Ok(dia) = dia_str[..dia_end].parse::<f64>() {
                        tools.insert(tnum, dia * unit_scale);
                    }
                } else {
                    cur_tool = Some(tnum);
                }
                continue;
            }
        }
        if upper.contains('X') || upper.contains('Y') {
            let tcode = cur_tool.unwrap_or(0);
            let dia = cur_tool
                .and_then(|t| tools.get(&t).copied())
                .unwrap_or(0.8)
                .max(0.01);
            let meta = GerbMeta { dcode: tcode, net: None, component: None };
            if let Some((left, right)) = upper.split_once("G85") {
                let x1 = take_axis(left, 'X')
                    .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                    .map(|v| v * unit_scale)
                    .unwrap_or(cur[0]);
                let y1 = take_axis(left, 'Y')
                    .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                    .map(|v| v * unit_scale)
                    .unwrap_or(cur[1]);
                let x2 = take_axis(right, 'X')
                    .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                    .map(|v| v * unit_scale)
                    .unwrap_or(x1);
                let y2 = take_axis(right, 'Y')
                    .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                    .map(|v| v * unit_scale)
                    .unwrap_or(y1);
                prims.push(GerbPrimitive::Stroke {
                    a: [x1, -y1],
                    b: [x2, -y2],
                    width: dia,
                    clear: false,
                });
                metas.push(meta);
                cur = [x2, y2];
            } else {
                let x = take_axis(&upper, 'X')
                    .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                    .map(|v| v * unit_scale)
                    .unwrap_or(cur[0]);
                let y = take_axis(&upper, 'Y')
                    .and_then(|s| parse_coord(&s, int_digits, dec_digits, trailing_zeros))
                    .map(|v| v * unit_scale)
                    .unwrap_or(cur[1]);
                prims.push(GerbPrimitive::Circle {
                    center: [x, -y],
                    radius: dia * 0.5,
                    clear: false,
                });
                metas.push(meta);
                cur = [x, y];
            }
        }
    }

    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Drill".into());
    let bounds = compute_bounds(&prims);
    Ok(GerbLayer {
        path,
        name,
        function: "Drill".into(),
        color_rgb: 0xf2f4f8,
        visible: true,
        primitives: prims,
        meta: metas,
        resolved_lpc: None,
        resolved_xray: std::sync::OnceLock::new(),
        bounds,
    })
}

/// Loads one Gerber, Excellon drill, or `.gbrjob` multi-layer job file from disk.
/// Returns an error if any file referenced by a `.gbrjob` is missing or unreadable.
pub fn load_gerber_path(path: &Path) -> Result<Vec<GerbLayer>, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "gbrjob" {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let val: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid .gbrjob JSON in {}: {e}", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        let mut layers = Vec::new();
        let mut missing = Vec::new();
        let Some(files) = val.get("FilesAttributes").and_then(|v| v.as_array()) else {
            return Err(format!(
                "Invalid .gbrjob in {}: missing FilesAttributes array",
                path.display()
            ));
        };
        for (idx, entry) in files.iter().enumerate() {
            let Some(rel) = entry
                .get("Path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            else {
                return Err(format!(
                    "Invalid .gbrjob in {}: FilesAttributes[{idx}] is missing a string Path",
                    path.display()
                ));
            };
            let child = dir.join(rel);
            if !child.is_file() {
                missing.push(rel.to_owned());
                continue;
            }
            let mut loaded = load_gerber_path(&child)?;
            if let Some(func) = entry.get("FileFunction").and_then(|v| v.as_str()) {
                for l in &mut loaded {
                    if l.function.is_empty() {
                        l.function = func.to_owned();
                        l.color_rgb = layer_color_rgb(func, &l.name);
                    }
                }
            }
            layers.extend(loaded);
        }
        if !missing.is_empty() {
            return Err(format!(
                "Missing Gerber job member(s): {}",
                missing.join(", ")
            ));
        }
        return Ok(layers);
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if ext == "drl" || ext == "xln" {
        Ok(vec![parse_excellon(path.to_path_buf(), &text)?])
    } else {
        Ok(vec![parse_gerber(path.to_path_buf(), &text)?])
    }
}

/// Reloads the root file (or `.gbrjob`) and any explicitly added sibling layers from disk,
/// preserving per-layer `visible` toggles. Layers removed from a `.gbrjob` are dropped rather
/// than retained from `existing`. On error, returns `Err` so the caller can keep the previous
/// intact layers.
pub fn reload_gerber_layers(
    path: &Path,
    extra_paths: &[PathBuf],
    existing: &[GerbLayer],
) -> Result<Vec<GerbLayer>, String> {
    let vis_map: BTreeMap<PathBuf, bool> = existing
        .iter()
        .map(|l| (l.path.clone(), l.visible))
        .collect();
    let mut fresh = load_gerber_path(path)?;
    let mut seen: BTreeSet<PathBuf> = fresh.iter().map(|l| l.path.clone()).collect();
    for extra in extra_paths {
        if seen.contains(extra) {
            continue;
        }
        let reloaded = load_gerber_path(extra)?;
        for l in reloaded {
            if seen.insert(l.path.clone()) {
                fresh.push(l);
            }
        }
    }
    for l in &mut fresh {
        if let Some(&vis) = vis_map.get(&l.path) {
            l.visible = vis;
        }
    }
    Ok(fresh)
}

/// Builds a GPUI `canvas::Scene` from visible Gerber layers.
pub fn build_scene(layers: &[GerbLayer], xray: bool, bg_rgb: u32) -> Scene {
    build_scene_highlighted(layers, xray, bg_rgb, &GerbHighlight::None)
}

/// Builds a GPUI `canvas::Scene` with optional D-code, Net, or Component highlight filtering.
pub fn build_scene_highlighted(
    layers: &[GerbLayer],
    xray: bool,
    bg_rgb: u32,
    highlight: &GerbHighlight,
) -> Scene {
    let base_alpha = if xray { 0x99u32 } else { 0xe6u32 };
    let filtering = *highlight != GerbHighlight::None;
    let clear_color = (bg_rgb << 8) | if xray { 0x99u32 } else { 0xffu32 };
    let mut items = Vec::new();
    let mut next_id = 1u64;

    for (layer_idx, layer) in layers.iter().enumerate() {
        if !layer.visible {
            continue;
        }
        let z = layer_idx as i32;
        let resolved = if let Some(r) = &layer.resolved_lpc {
            Some(r.as_slice())
        } else if xray {
            Some(
                layer
                    .resolved_xray
                    .get_or_init(|| compose_lpc_polygons(&layer.primitives, None))
                    .as_slice(),
            )
        } else {
            None
        };
        if let Some(resolved) = resolved {
            if !filtering {
                let fg = (layer.color_rgb << 8) | base_alpha;
                for pts in resolved {
                    items.push(Item {
                        id: next_id,
                        layer: z,
                        color: fg,
                        shape: Shape::Polygon(pts.clone(), 0.0),
                    });
                    next_id += 1;
                }
                continue;
            }
            let mask: Vec<bool> = (0..layer.primitives.len())
                .map(|p_idx| layer.meta.get(p_idx).is_some_and(|m| highlight.matches(m)))
                .collect();
            if !mask.iter().all(|&m| m) {
                let dimmed_color = (layer.color_rgb << 8) | 0x28;
                for pts in resolved {
                    items.push(Item {
                        id: next_id,
                        layer: z,
                        color: dimmed_color,
                        shape: Shape::Polygon(pts.clone(), 0.0),
                    });
                    next_id += 1;
                }
            }
            for pts in compose_lpc_polygons(&layer.primitives, Some(&mask)) {
                items.push(Item {
                    id: next_id,
                    layer: z,
                    color: 0xfff066ff,
                    shape: Shape::Polygon(pts, 0.0),
                });
                next_id += 1;
            }
            continue;
        }
        for (p_idx, prim) in layer.primitives.iter().enumerate() {
            let matched = !filtering
                || layer
                    .meta
                    .get(p_idx)
                    .is_some_and(|m| highlight.matches(m));
            let fg = if filtering && matched {
                0xfff066ff // bright highlight yellow, full opacity
            } else if filtering {
                (layer.color_rgb << 8) | 0x28 // dimmed non-matching background
            } else {
                (layer.color_rgb << 8) | base_alpha
            };
            let (color, shape) = match prim {
                GerbPrimitive::Stroke { a, b, width, clear } => (
                    if *clear { clear_color } else { fg },
                    Shape::Line(*a, *b, *width),
                ),
                GerbPrimitive::Circle { center, radius, clear } => (
                    if *clear { clear_color } else { fg },
                    Shape::Circle(*center, *radius, 0.0),
                ),
                GerbPrimitive::Rect { center, w, h, clear } => (
                    if *clear { clear_color } else { fg },
                    Shape::Rect(*center, [*w, *h], 0.0, 0.0),
                ),
                GerbPrimitive::Polygon { pts, clear } => (
                    if *clear { clear_color } else { fg },
                    Shape::Polygon(Arc::from(pts.as_slice()), 0.0),
                ),
            };
            items.push(Item {
                id: next_id,
                layer: z,
                color,
                shape,
            });
            next_id += 1;
        }
    }
    Scene::new(items)
}

pub fn combined_bounds(layers: &[GerbLayer]) -> Option<Rect> {
    let mut acc = None;
    for l in layers.iter().filter(|l| l.visible) {
        if let Some(b) = l.bounds {
            acc = union_rect(acc, b);
        }
    }
    acc
}

/// Returns true when at least one visible layer has a highlightable net, component, or D-code.
pub fn has_visible_highlight_attrs(layers: &[GerbLayer]) -> bool {
    layers.iter().filter(|l| l.visible).any(|l| {
        l.meta
            .iter()
            .any(|m| m.net.is_some() || m.component.is_some() || m.dcode >= 10)
    })
}

/// Collects highlightable X2 nets, components, and D-codes from visible layers, filtered
/// case-insensitively by `query` (all whitespace-separated terms must match), and returns
/// `(visible_chips, total_matching, any_attributes_exist)`.
pub fn collect_highlight_targets(
    layers: &[GerbLayer],
    query: &str,
    limit: usize,
) -> (Vec<(String, GerbHighlight)>, usize, bool) {
    let mut nets = BTreeSet::new();
    let mut comps = BTreeSet::new();
    let mut dcodes = BTreeSet::new();
    for l in layers.iter().filter(|l| l.visible) {
        for m in &l.meta {
            if let Some(n) = &m.net {
                nets.insert(n.clone());
            }
            if let Some(c) = &m.component {
                comps.insert(c.clone());
            }
            if m.dcode >= 10 {
                dcodes.insert(m.dcode);
            }
        }
    }
    let has_attrs = !nets.is_empty() || !comps.is_empty() || !dcodes.is_empty();
    let trimmed = query.trim();
    let trimmed_lower = trimmed.to_ascii_lowercase();
    let terms: Vec<String> = trimmed
        .split_whitespace()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let rank_match = |raw: &str, label: &str| -> Option<u8> {
        if terms.is_empty() {
            return Some(3);
        }
        let lower_label = label.to_ascii_lowercase();
        if !terms.iter().all(|t| lower_label.contains(t.as_str())) {
            return None;
        }
        if raw == trimmed || label == trimmed {
            Some(0)
        } else if raw.eq_ignore_ascii_case(trimmed) || lower_label == trimmed_lower {
            Some(1)
        } else if raw.to_ascii_lowercase().starts_with(&trimmed_lower)
            || lower_label.starts_with(&trimmed_lower)
        {
            Some(2)
        } else {
            Some(3)
        }
    };
    let mut ranked: Vec<(u8, String, GerbHighlight)> = nets
        .into_iter()
        .filter_map(|n| {
            let label = format!("Net:{n}");
            rank_match(&n, &label).map(|r| (r, label, GerbHighlight::Net(n)))
        })
        .chain(comps.into_iter().filter_map(|c| {
            let label = format!("Comp:{c}");
            rank_match(&c, &label).map(|r| (r, label, GerbHighlight::Component(c)))
        }))
        .chain(dcodes.into_iter().filter_map(|d| {
            let label = format!("D{d}");
            rank_match(&label, &label).map(|r| (r, label, GerbHighlight::Dcode(d)))
        }))
        .collect();
    ranked.sort_by_key(|(rank, _, _)| *rank);
    let total = ranked.len();
    let out = ranked
        .into_iter()
        .take(limit)
        .map(|(_, label, target)| (label, target))
        .collect();
    (out, total, has_attrs)
}

// ---- Measure / Ruler tool & Export to PCBNew (`.kicad_pcb`)

const MEASURE_IDS: [u64; 5] = [
    u64::MAX - 5,
    u64::MAX - 4,
    u64::MAX - 3,
    u64::MAX - 2,
    u64::MAX - 1,
];

/// Computes `(dx, dy_gerber, distance_mm, angle_deg)` between two scene-space points.
pub fn measure_delta(a: XY, b: XY) -> (f64, f64, f64, f64) {
    let dx = b[0] - a[0];
    let dy = -(b[1] - a[1]); // Gerber Y-up
    let dist = dx.hypot(dy);
    let angle = dy.atan2(dx).to_degrees();
    (dx, dy, dist, angle)
}

fn measure_overlay_items(pts: Option<(XY, XY)>, px_per_mm: f64) -> Vec<Item> {
    let Some((a, b)) = pts else {
        return Vec::new();
    };
    let ppm = px_per_mm.max(0.1);
    let main_w = (2.0 / ppm).clamp(0.02, 5.0);
    let guide_w = (1.0 / ppm).clamp(0.01, 2.5);
    let mark_r = (4.5 / ppm).clamp(0.05, 10.0);
    let corner = [b[0], a[1]];
    vec![
        Item {
            id: MEASURE_IDS[0],
            layer: i32::MAX,
            color: 0xffe066ff,
            shape: Shape::Line(a, b, main_w),
        },
        Item {
            id: MEASURE_IDS[1],
            layer: i32::MAX,
            color: 0x66d9efaa,
            shape: Shape::Line(a, corner, guide_w),
        },
        Item {
            id: MEASURE_IDS[2],
            layer: i32::MAX,
            color: 0x66d9efaa,
            shape: Shape::Line(corner, b, guide_w),
        },
        Item {
            id: MEASURE_IDS[3],
            layer: i32::MAX,
            color: 0xffe066ff,
            shape: Shape::Circle(a, mark_r, guide_w),
        },
        Item {
            id: MEASURE_IDS[4],
            layer: i32::MAX,
            color: 0xffe066ff,
            shape: Shape::Circle(b, mark_r, guide_w),
        },
    ]
}

/// Maps a Gerber X2 `%TF.FileFunction` or filename to a canonical KiCad `.kicad_pcb` layer name.
pub fn gerber_to_kicad_layer(function: &str, filename: &str) -> &'static str {
    let f = function.to_ascii_lowercase();
    let n = filename.to_ascii_lowercase();
    if f.contains("profile") || n.ends_with(".gm1") || n.ends_with(".gko") || n.contains("edge_cuts") || n.contains("edge.cuts") {
        return "Edge.Cuts";
    }
    if f.contains("copper") {
        if f.contains("top") || f.contains(",l1,") {
            return "F.Cu";
        }
        if f.contains("bot") {
            return "B.Cu";
        }
        // Inner copper L2..L31 -> In1.Cu..In30.Cu
        if let Some(pos) = f.find(",l") {
            let digits: String = f[pos + 2..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(num) = digits.parse::<usize>() {
                if (2..=31).contains(&num) {
                    const INNER: [&str; 30] = [
                        "In1.Cu", "In2.Cu", "In3.Cu", "In4.Cu", "In5.Cu", "In6.Cu", "In7.Cu",
                        "In8.Cu", "In9.Cu", "In10.Cu", "In11.Cu", "In12.Cu", "In13.Cu", "In14.Cu",
                        "In15.Cu", "In16.Cu", "In17.Cu", "In18.Cu", "In19.Cu", "In20.Cu", "In21.Cu",
                        "In22.Cu", "In23.Cu", "In24.Cu", "In25.Cu", "In26.Cu", "In27.Cu", "In28.Cu",
                        "In29.Cu", "In30.Cu",
                    ];
                    return INNER[num - 2];
                }
            }
        }
        return "In1.Cu";
    }
    if f.contains("soldermask") || n.ends_with(".gts") || n.ends_with(".gbs") || n.contains("_mask") {
        return if f.contains("bot") || n.ends_with(".gbs") || n.contains("b_mask") {
            "B.Mask"
        } else {
            "F.Mask"
        };
    }
    if f.contains("paste") || n.ends_with(".gtp") || n.ends_with(".gbp") || n.contains("_paste") {
        return if f.contains("bot") || n.ends_with(".gbp") || n.contains("b_paste") {
            "B.Paste"
        } else {
            "F.Paste"
        };
    }
    if f.contains("legend") || n.ends_with(".gto") || n.ends_with(".gbo") || n.contains("silk") {
        return if f.contains("bot") || n.ends_with(".gbo") || n.contains("b_silk") {
            "B.SilkS"
        } else {
            "F.SilkS"
        };
    }
    if f.contains("assembly") || n.contains("_fab") {
        return if f.contains("bot") || n.contains("b_fab") {
            "B.Fab"
        } else {
            "F.Fab"
        };
    }
    if n.ends_with(".gtl") || n.contains("f_cu") {
        return "F.Cu";
    }
    if n.ends_with(".gbl") || n.contains("b_cu") {
        return "B.Cu";
    }
    if n.ends_with(".g1") || n.contains("in1_cu") {
        return "In1.Cu";
    }
    if n.ends_with(".g2") || n.contains("in2_cu") {
        return "In2.Cu";
    }
    if n.ends_with(".g3") || n.contains("in3_cu") {
        return "In3.Cu";
    }
    if n.ends_with(".g4") || n.contains("in4_cu") {
        return "In4.Cu";
    }
    "User.Drawings"
}

/// Returns true when a [`GerbLayer`] represents an Excellon drill layer.
pub fn is_drill_layer(layer: &GerbLayer) -> bool {
    let f = layer.function.to_ascii_lowercase();
    let n = layer.name.to_ascii_lowercase();
    f.contains("plated")
        || n.ends_with(".drl")
        || n.ends_with(".xln")
        || n.ends_with(".exc")
}

/// Exports visible Gerber and Excellon drill layers to a KiCad `.kicad_pcb` S-expression document.
/// Returns `(pcb_text, exported_item_count)`.
pub fn export_to_kicad_pcb(layers: &[GerbLayer]) -> (String, usize) {
    let mut inner_copper: BTreeSet<&'static str> = BTreeSet::new();
    for layer in layers.iter().filter(|l| l.visible && !is_drill_layer(l)) {
        let klayer = gerber_to_kicad_layer(&layer.function, &layer.name);
        if klayer.starts_with("In") && klayer.ends_with(".Cu") {
            inner_copper.insert(klayer);
        }
    }

    let mut out = String::from(
        "(kicad_pcb\n\
\t(version 20241229)\n\
\t(generator \"kicad-blood-gerbview\")\n\
\t(generator_version \"10.0\")\n\
\t(general\n\
\t\t(thickness 1.6)\n\
\t\t(legacy_teardrops no)\n\
\t)\n\
\t(paper \"A4\")\n\
\t(layers\n\
\t\t(0 \"F.Cu\" signal)\n",
    );
    for (idx, name) in inner_copper.iter().enumerate() {
        out.push_str(&format!("\t\t({} \"{name}\" signal)\n", idx + 1));
    }
    out.push_str(
        "\t\t(31 \"B.Cu\" signal)\n\
\t\t(32 \"B.Adhes\" user \"B.Adhesive\")\n\
\t\t(33 \"F.Adhes\" user \"F.Adhesive\")\n\
\t\t(34 \"B.Paste\" user)\n\
\t\t(35 \"F.Paste\" user)\n\
\t\t(36 \"B.SilkS\" user \"B.Silkscreen\")\n\
\t\t(37 \"F.SilkS\" user \"F.Silkscreen\")\n\
\t\t(38 \"B.Mask\" user)\n\
\t\t(39 \"F.Mask\" user)\n\
\t\t(40 \"Dwgs.User\" user \"User.Drawings\")\n\
\t\t(44 \"Edge.Cuts\" user)\n\
\t\t(48 \"B.Fab\" user)\n\
\t\t(49 \"F.Fab\" user)\n\
\t)\n\
\t(setup\n\
\t\t(pad_to_mask_clearance 0)\n\
\t)\n\
\t(net 0 \"\")\n",
    );

    let mut count = 0usize;
    let mut uid = 1u64;
    let mut next_uuid = || {
        let id = uid;
        uid += 1;
        format!("00000000-0000-4000-8000-{id:012x}")
    };

    for layer in layers.iter().filter(|l| l.visible) {
        if is_drill_layer(layer) {
            let plated = !layer.function.to_ascii_lowercase().contains("nonplated")
                && !layer.name.to_ascii_lowercase().contains("npth");
            for prim in &layer.primitives {
                match prim {
                    GerbPrimitive::Circle { center, radius, clear: false } if *radius > 0.0 => {
                        let d = radius * 2.0;
                        let (kind, size, layers_str) = if plated {
                            ("thru_hole", d + 0.4, "\"*.Cu\" \"*.Mask\"")
                        } else {
                            ("np_thru_hole", d, "\"*.Cu\" \"*.Mask\"")
                        };
                        let fp_uuid = next_uuid();
                        let pad_uuid = next_uuid();
                        out.push_str(&format!(
                            "\t(footprint \"GerbView:Drill\"\n\
\t\t(layer \"F.Cu\")\n\
\t\t(uuid \"{fp_uuid}\")\n\
\t\t(at {:.6} {:.6})\n\
\t\t(pad \"\" {kind} circle\n\
\t\t\t(at 0 0)\n\
\t\t\t(size {size:.6} {size:.6})\n\
\t\t\t(drill {d:.6})\n\
\t\t\t(layers {layers_str})\n\
\t\t\t(uuid \"{pad_uuid}\")\n\
\t\t)\n\
\t)\n",
                            center[0], center[1]
                        ));
                        count += 1;
                    }
                    GerbPrimitive::Stroke { a, b, width, clear: false } if *width > 0.0 => {
                        let cx = (a[0] + b[0]) * 0.5;
                        let cy = (a[1] + b[1]) * 0.5;
                        let len = (b[0] - a[0]).hypot(b[1] - a[1]) + width;
                        let ang = -(b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
                        let fp_uuid = next_uuid();
                        let pad_uuid = next_uuid();
                        out.push_str(&format!(
                            "\t(footprint \"GerbView:Slot\"\n\
\t\t(layer \"F.Cu\")\n\
\t\t(uuid \"{fp_uuid}\")\n\
\t\t(at {cx:.6} {cy:.6} {ang:.4})\n\
\t\t(pad \"\" np_thru_hole oval\n\
\t\t\t(at 0 0)\n\
\t\t\t(size {len:.6} {width:.6})\n\
\t\t\t(drill oval {len:.6} {width:.6})\n\
\t\t\t(layers \"*.Cu\" \"*.Mask\")\n\
\t\t\t(uuid \"{pad_uuid}\")\n\
\t\t)\n\
\t)\n"
                        ));
                        count += 1;
                    }
                    _ => {}
                }
            }
            continue;
        }

        let klayer = gerber_to_kicad_layer(&layer.function, &layer.name);
        let is_copper = klayer.ends_with(".Cu");

        if let Some(resolved) = &layer.resolved_lpc {
            for poly in resolved {
                if poly.len() < 3 {
                    continue;
                }
                let u = next_uuid();
                out.push_str("\t(gr_poly\n\t\t(pts");
                for p in poly.iter() {
                    out.push_str(&format!(" (xy {:.6} {:.6})", p[0], p[1]));
                }
                out.push_str(&format!(
                    ")\n\t\t(stroke (width 0) (type solid))\n\t\t(fill yes)\n\t\t(layer \"{klayer}\")\n\t\t(uuid \"{u}\")\n\t)\n"
                ));
                count += 1;
            }
            continue;
        }

        for prim in &layer.primitives {
            if prim.is_clear() {
                continue;
            }
            match prim {
                GerbPrimitive::Stroke { a, b, width, .. } => {
                    let u = next_uuid();
                    let w = width.max(0.01);
                    if is_copper {
                        out.push_str(&format!(
                            "\t(segment (start {:.6} {:.6}) (end {:.6} {:.6}) (width {w:.6}) (layer \"{klayer}\") (net 0) (uuid \"{u}\"))\n",
                            a[0], a[1], b[0], b[1]
                        ));
                    } else {
                        out.push_str(&format!(
                            "\t(gr_line (start {:.6} {:.6}) (end {:.6} {:.6}) (stroke (width {w:.6}) (type solid)) (layer \"{klayer}\") (uuid \"{u}\"))\n",
                            a[0], a[1], b[0], b[1]
                        ));
                    }
                    count += 1;
                }
                GerbPrimitive::Circle { center, radius, .. } if *radius > 0.0 => {
                    let d = radius * 2.0;
                    if is_copper && (klayer == "F.Cu" || klayer == "B.Cu") {
                        let fp_u = next_uuid();
                        let pad_u = next_uuid();
                        out.push_str(&format!(
                            "\t(footprint \"GerbView:Pad\"\n\t\t(layer \"{klayer}\")\n\t\t(uuid \"{fp_u}\")\n\t\t(at {:.6} {:.6})\n\t\t(pad \"\" smd circle (at 0 0) (size {d:.6} {d:.6}) (layers \"{klayer}\") (uuid \"{pad_u}\"))\n\t)\n",
                            center[0], center[1]
                        ));
                    } else {
                        let u = next_uuid();
                        out.push_str(&format!(
                            "\t(gr_circle (center {:.6} {:.6}) (end {:.6} {:.6}) (stroke (width 0) (type solid)) (fill yes) (layer \"{klayer}\") (uuid \"{u}\"))\n",
                            center[0], center[1], center[0] + radius, center[1]
                        ));
                    }
                    count += 1;
                }
                GerbPrimitive::Rect { center, w, h, .. } if *w > 0.0 && *h > 0.0 => {
                    if is_copper && (klayer == "F.Cu" || klayer == "B.Cu") {
                        let fp_u = next_uuid();
                        let pad_u = next_uuid();
                        out.push_str(&format!(
                            "\t(footprint \"GerbView:Pad\"\n\t\t(layer \"{klayer}\")\n\t\t(uuid \"{fp_u}\")\n\t\t(at {:.6} {:.6})\n\t\t(pad \"\" smd rect (at 0 0) (size {w:.6} {h:.6}) (layers \"{klayer}\") (uuid \"{pad_u}\"))\n\t)\n",
                            center[0], center[1]
                        ));
                    } else {
                        let u = next_uuid();
                        let x0 = center[0] - w * 0.5;
                        let y0 = center[1] - h * 0.5;
                        let x1 = center[0] + w * 0.5;
                        let y1 = center[1] + h * 0.5;
                        out.push_str(&format!(
                            "\t(gr_rect (start {x0:.6} {y0:.6}) (end {x1:.6} {y1:.6}) (stroke (width 0) (type solid)) (fill yes) (layer \"{klayer}\") (uuid \"{u}\"))\n"
                        ));
                    }
                    count += 1;
                }
                GerbPrimitive::Polygon { pts, .. } if pts.len() >= 3 => {
                    let u = next_uuid();
                    out.push_str("\t(gr_poly\n\t\t(pts");
                    for p in pts {
                        out.push_str(&format!(" (xy {:.6} {:.6})", p[0], p[1]));
                    }
                    out.push_str(&format!(
                        ")\n\t\t(stroke (width 0) (type solid))\n\t\t(fill yes)\n\t\t(layer \"{klayer}\")\n\t\t(uuid \"{u}\")\n\t)\n"
                    ));
                    count += 1;
                }
                _ => {}
            }
        }
    }

    out.push_str(")\n");
    (out, count)
}

/// Writes visible Gerber/drill layers to a new `.kicad_pcb` file without clobbering existing files.
pub fn export_gerbers_to_pcb_file(layers: &[GerbLayer], out_path: &Path) -> Result<usize, String> {
    let (pcb, count) = export_to_kicad_pcb(layers);
    if count == 0 {
        return Err("No visible geometry to export".into());
    }
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out_path)
        .map_err(|e| format!("{}: {e}", out_path.display()))?;
    use std::io::Write;
    file.write_all(pcb.as_bytes())
        .map_err(|e| format!("{}: {e}", out_path.display()))?;
    Ok(count)
}

fn next_export_pcb_path(base_path: &Path) -> PathBuf {
    let dir = base_path.parent().unwrap_or(Path::new("."));
    let stem = base_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("gerbview");
    let first = dir.join(format!("{stem}-gerbview.kicad_pcb"));
    if !first.exists() {
        return first;
    }
    for n in 2..=999 {
        let candidate = dir.join(format!("{stem}-gerbview-{n}.kicad_pcb"));
        if !candidate.exists() {
            return candidate;
        }
    }
    first
}

// ---- GPUI Interactive Gerber Viewer

pub struct GerbView {
    path: PathBuf,
    extra_paths: Vec<PathBuf>,
    layers: Vec<GerbLayer>,
    scene: Scene,
    viewport: Viewport,
    theme: Theme,
    focus: FocusHandle,
    xray: bool,
    highlight: GerbHighlight,
    highlight_query: String,
    searching_highlight: bool,
    ime_marked_utf16: usize,
    measuring: bool,
    measure_pts: Option<(XY, XY)>,
    measure_locked: bool,
    dragging: Option<[f64; 2]>,
    message: Option<String>,
}

impl EventEmitter<GerbViewEvent> for GerbView {}

impl Focusable for GerbView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl GerbView {
    /// Opens a `.gbr`, `.gbrjob`, or `.drl` file as a standalone or embedded GPUI view.
    pub fn open(path: PathBuf, cx: &mut Context<Self>) -> Result<Self, String> {
        let layers = load_gerber_path(&path)?;
        Ok(Self::from_layers(path, layers, cx))
    }

    /// Opens a Gerber/drill file directly as a GPUI `Entity`, parsing the file once.
    pub fn open_entity(path: PathBuf, cx: &mut App) -> Result<gpui::Entity<Self>, String> {
        let layers = load_gerber_path(&path)?;
        Ok(cx.new(|cx| Self::from_layers(path, layers, cx)))
    }

    fn from_layers(path: PathBuf, layers: Vec<GerbLayer>, cx: &mut Context<Self>) -> Self {
        let theme = Theme::default();
        let scene = build_scene(&layers, true, theme.canvas_bg);
        let mut viewport = Viewport::default();
        if let Some(b) = combined_bounds(&layers) {
            viewport.fit(b);
        }
        Self {
            path,
            extra_paths: Vec::new(),
            layers,
            scene,
            viewport,
            theme,
            focus: cx.focus_handle(),
            xray: true,
            highlight: GerbHighlight::None,
            highlight_query: String::new(),
            searching_highlight: false,
            ime_marked_utf16: 0,
            measuring: false,
            measure_pts: None,
            measure_locked: false,
            dragging: None,
            message: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn title(&self) -> String {
        self.path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "GerbView".into())
    }

    pub fn is_unsaved(&self) -> bool {
        false
    }

    pub fn save(&mut self, _cx: &mut Context<Self>) -> Result<(), String> {
        Ok(())
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.rebuild();
        cx.notify();
    }

    pub fn layers(&self) -> &[GerbLayer] {
        &self.layers
    }

    fn rebuild(&mut self) {
        self.scene = build_scene_highlighted(
            &self.layers,
            self.xray,
            self.theme.canvas_bg,
            &self.highlight,
        );
        self.sync_measure_overlay();
    }

    fn sync_measure_overlay(&mut self) {
        let items = measure_overlay_items(self.measure_pts, self.viewport.px_per_mm());
        self.scene.apply_delta(&MEASURE_IDS, items);
    }

    pub fn toggle_measure(&mut self, cx: &mut Context<Self>) {
        self.measuring = !self.measuring;
        if !self.measuring {
            self.measure_pts = None;
            self.measure_locked = false;
            self.sync_measure_overlay();
        }
        cx.notify();
    }

    pub fn export_pcb(&mut self, cx: &mut Context<Self>) {
        let out_path = next_export_pcb_path(&self.path);
        match export_gerbers_to_pcb_file(&self.layers, &out_path) {
            Ok(count) => {
                let name = out_path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| out_path.display().to_string());
                self.message = Some(format!("Exported {count} item(s) to {name}"));
            }
            Err(why) => {
                self.message = Some(format!("Export PCB failed: {why}"));
            }
        }
        cx.notify();
    }

    pub fn set_highlight(&mut self, highlight: GerbHighlight, cx: &mut Context<Self>) {
        self.highlight = if self.highlight == highlight {
            GerbHighlight::None
        } else {
            highlight
        };
        self.rebuild();
        cx.notify();
    }

    pub fn fit(&mut self, cx: &mut Context<Self>) {
        if let Some(b) = combined_bounds(&self.layers) {
            self.viewport.fit(b);
        }
        cx.notify();
    }

    pub fn toggle_layer(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(l) = self.layers.get_mut(idx) {
            l.visible = !l.visible;
            self.rebuild();
            cx.notify();
        }
    }

    pub fn solo_layer(&mut self, idx: usize, cx: &mut Context<Self>) {
        for (i, l) in self.layers.iter_mut().enumerate() {
            l.visible = i == idx;
        }
        self.rebuild();
        cx.notify();
    }

    pub fn set_all_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        for l in &mut self.layers {
            l.visible = visible;
        }
        self.rebuild();
        cx.notify();
    }

    /// Loads all sibling Gerber & Excellon files in the same directory that are not yet loaded.
    pub fn load_siblings(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.path.parent() else { return };
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && is_gerber_file(p)
                    && !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gbrjob"))
            })
            .collect();
        paths.sort();
        let mut added = 0usize;
        for p in paths {
            if self.layers.iter().any(|l| l.path == p) {
                continue;
            }
            if let Ok(loaded) = load_gerber_path(&p) {
                added += loaded.len();
                if !self.extra_paths.contains(&p) {
                    self.extra_paths.push(p);
                }
                self.layers.extend(loaded);
            }
        }
        self.rebuild();
        if added > 0 {
            if let Some(b) = combined_bounds(&self.layers) {
                self.viewport.fit(b);
            }
            self.message = Some(format!("Loaded {added} sibling layer(s)"));
        } else {
            self.message = Some("All sibling Gerber/drill layers are already loaded".into());
        }
        cx.notify();
    }

    /// Reloads all loaded Gerber/drill layers from disk while keeping the current viewport and
    /// per-layer visibility intact. On error, keeps the previous layers and shows the error.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        match reload_gerber_layers(&self.path, &self.extra_paths, &self.layers) {
            Ok(fresh) => {
                let count = fresh.len();
                self.layers = fresh;
                self.rebuild();
                self.message = Some(format!("Reloaded {count} layer(s)"));
            }
            Err(why) => {
                self.message = Some(format!("Reload failed (kept previous view): {why}"));
            }
        }
        cx.notify();
    }

    fn insert_search_text(&mut self, text: &str) -> bool {
        if !self.searching_highlight {
            return false;
        }
        let clean = filter_gerb_search_input(text);
        if clean.is_empty() {
            return false;
        }
        self.highlight_query.push_str(&clean);
        true
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        if self.searching_highlight {
            let ctrl = m.secondary();
            match e.keystroke.key.as_str() {
                "escape" => {
                    self.ime_marked_utf16 = 0;
                    if !self.highlight_query.is_empty() {
                        self.highlight_query.clear();
                    } else {
                        self.searching_highlight = false;
                    }
                }
                "enter" => {
                    self.ime_marked_utf16 = 0;
                    self.searching_highlight = false;
                }
                "backspace" => {
                    self.highlight_query.pop();
                }
                "v" if ctrl => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.highlight_query.push_str(&filter_gerb_search_input(t.trim()));
                    }
                }
                _ if !m.control && !m.alt && !m.platform && !m.function => {
                    if let Some(ch) = e.keystroke.key_char.as_deref() {
                        self.highlight_query.push_str(&filter_gerb_search_input(ch));
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        match e.keystroke.key.as_str() {
            "/" => {
                if !has_visible_highlight_attrs(&self.layers) {
                    return;
                }
                self.searching_highlight = true;
                cx.notify();
            }
            "home" | "f" => self.fit(cx),
            "x" => {
                self.xray = !self.xray;
                self.rebuild();
                cx.notify();
            }
            "m" => self.toggle_measure(cx),
            "escape" if self.measuring || self.measure_pts.is_some() => {
                if self.measure_pts.is_some() {
                    self.measure_pts = None;
                    self.measure_locked = false;
                    self.sync_measure_overlay();
                } else {
                    self.measuring = false;
                }
                cx.notify();
            }
            "f5" => self.reload(cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn filter_gerb_search_input(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

impl EntityInputHandler for GerbView {
    fn text_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        self.searching_highlight
            .then_some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        (self.searching_highlight && self.ime_marked_utf16 > 0).then(|| 0..self.ime_marked_utf16)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.ime_marked_utf16 != 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_mark = self.ime_marked_utf16 != 0;
        self.ime_marked_utf16 = 0;
        if self.insert_search_text(text) || had_mark {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.searching_highlight {
            self.ime_marked_utf16 = text.encode_utf16().count();
            cx.notify();
        } else if self.ime_marked_utf16 != 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(element_bounds.origin, size(px(1.), px(16.))))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for GerbView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let title = self.title();
        let dims = combined_bounds(&self.layers)
            .map(|b| format!("{:.2} × {:.2} mm", (b[2] - b[0]).abs(), (b[3] - b[1]).abs()))
            .unwrap_or_else(|| "empty".into());
        let cursor_str = self
            .viewport
            .cursor
            .map(|[x, y]| format!("X {:.3}  Y {:.3} mm", x, -y))
            .unwrap_or_default();

        let tool_btn = |id: &'static str, glyph: Icon, label: &'static str, tip: &'static str| {
            div()
                .id(id)
                .px_2()
                .py(px(3.))
                .flex()
                .items_center()
                .gap(px(4.))
                .flex_shrink_0()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(t.raise())
                .border_1()
                .border_color(t.line())
                .text_size(px(11.))
                .text_color(t.text())
                .hover(move |s| s.bg(t.hover()))
                .tooltip(tooltip(tip, None, t))
                .child(icon(glyph).size(px(13.)).text_color(t.accent()))
                .child(label)
        };

        let layer_rows: Vec<_> = self
            .layers
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let swatch = gpui::rgb(l.color_rgb);
                let meta = if l.function.is_empty() {
                    format!("{} prims", l.primitives.len())
                } else {
                    format!("{} · {} prims", l.function, l.primitives.len())
                };
                div()
                    .id(("gerb-layer", i))
                    .w_full()
                    .px_2()
                    .py(px(5.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .cursor_pointer()
                    .bg(if l.visible { t.bg() } else { t.panel() })
                    .border_b_1()
                    .border_color(t.line())
                    .hover(move |s| s.bg(t.hover()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window);
                        this.toggle_layer(i, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .w(px(10.))
                                    .h(px(10.))
                                    .flex_shrink_0()
                                    .bg(if l.visible { swatch } else { t.line() })
                                    .border_1()
                                    .border_color(swatch),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(if l.visible { t.text() } else { t.faint() })
                                            .child(SharedString::from(l.name.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(t.faint())
                                            .child(SharedString::from(meta)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id(("gerb-solo", i))
                            .px(px(5.))
                            .py(px(1.))
                            .bg(t.raise())
                            .border_1()
                            .border_color(t.line())
                            .text_size(px(9.))
                            .text_color(t.dim())
                            .hover(move |s| s.bg(t.hover()))
                            .child("Solo")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.solo_layer(i, cx);
                            })),
                    )
            })
            .collect();

        let (matched_targets, total_targets, has_attrs) =
            collect_highlight_targets(&self.layers, &self.highlight_query, 120);
        let hidden_targets = total_targets.saturating_sub(matched_targets.len());
        let highlight_chips: Vec<_> = matched_targets
            .into_iter()
            .enumerate()
            .map(|(i, (label, target))| {
                let active = self.highlight == target;
                div()
                    .id(("gv-hl", i))
                    .px(px(5.))
                    .py(px(2.))
                    .cursor_pointer()
                    .bg(if active { t.active() } else { t.raise() })
                    .border_1()
                    .border_color(if active { t.accent() } else { t.line() })
                    .text_size(px(10.))
                    .text_color(if active { t.accent() } else { t.dim() })
                    .child(SharedString::from(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.searching_highlight = false;
                        this.set_highlight(target.clone(), cx);
                    }))
            })
            .collect();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg())
            .text_color(t.text())
            .text_size(px(12.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .bg(t.panel())
                    .border_b_1()
                    .border_color(t.line())
                    .child(icon(Icon::Plot).size(px(14.)).text_color(t.accent()))
                    .child(SharedString::from(format!("GerbView — {title}")))
                    .child(div().flex_1())
                    .child(
                        tool_btn("gv-reload", Icon::Refresh, "Reload", "Reload layers from disk (F5)")
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    )
                    .child(
                        tool_btn("gv-fit", Icon::Refresh, "Fit", "Fit board to view (Home / F)")
                            .on_click(cx.listener(|this, _, _, cx| this.fit(cx))),
                    )
                    .child(
                        tool_btn(
                            "gv-xray",
                            Icon::View3d,
                            if self.xray { "X-Ray: On" } else { "X-Ray: Off" },
                            "Toggle translucent layer overlay (X)",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.xray = !this.xray;
                            this.rebuild();
                            cx.notify();
                        })),
                    )
                    .child(
                        tool_btn(
                            "gv-measure",
                            Icon::Measure,
                            if self.measuring { "Measure: On" } else { "Measure" },
                            "Point-to-point ruler tool (M, Esc to clear)",
                        )
                        .when(self.measuring, |d| d.bg(t.active()).border_color(t.accent()))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_measure(cx))),
                    )
                    .child(
                        tool_btn(
                            "gv-export-pcb",
                            Icon::Export,
                            "Export PCB",
                            "Export visible Gerber/drill layers to a KiCad .kicad_pcb file",
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.export_pcb(cx))),
                    )
                    .child(
                        tool_btn(
                            "gv-siblings",
                            Icon::Folder,
                            "Load Folder",
                            "Load all sibling Gerber and drill files in this folder",
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.load_siblings(cx))),
                    )
                    .child(
                        tool_btn("gv-all", Icon::Check, "All", "Show all layers")
                            .on_click(cx.listener(|this, _, _, cx| this.set_all_visible(true, cx))),
                    )
                    .child(
                        tool_btn("gv-none", Icon::Close, "None", "Hide all layers")
                            .on_click(cx.listener(|this, _, _, cx| this.set_all_visible(false, cx))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .id("gerb-canvas")
                            .flex_1()
                            .min_w_0()
                            .size_full()
                            .on_scroll_wheel(cx.listener(
                                |this, e: &ScrollWheelEvent, _, cx| {
                                    let dy = match e.delta {
                                        ScrollDelta::Pixels(p) => f32::from(p.y) as f64,
                                        ScrollDelta::Lines(l) => (l.y as f64) * 24.0,
                                    };
                                    let factor = if dy > 0.0 { 1.15 } else { 1.0 / 1.15 };
                                    this.viewport.zoom(e.position, factor);
                                    if this.measure_pts.is_some() {
                                        this.sync_measure_overlay();
                                    }
                                    cx.notify();
                                },
                            ))
                            .on_mouse_down(
                                MouseButton::Middle,
                                cx.listener(|this, e: &MouseDownEvent, window, _| {
                                    this.focus.focus(window);
                                    this.dragging =
                                        Some([f32::from(e.position.x) as f64, f32::from(e.position.y) as f64]);
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                                    this.focus.focus(window);
                                    if this.searching_highlight {
                                        this.searching_highlight = false;
                                        cx.notify();
                                    }
                                    if this.measuring {
                                        this.viewport.pointer(e.position);
                                        if let Some(pt) = this.viewport.cursor {
                                            match (this.measure_pts, this.measure_locked) {
                                                (Some((start, _)), false) => {
                                                    this.measure_pts = Some((start, pt));
                                                    this.measure_locked = true;
                                                }
                                                _ => {
                                                    this.measure_pts = Some((pt, pt));
                                                    this.measure_locked = false;
                                                }
                                            }
                                            this.message = None;
                                            this.sync_measure_overlay();
                                            cx.notify();
                                        }
                                        return;
                                    }
                                    this.dragging =
                                        Some([f32::from(e.position.x) as f64, f32::from(e.position.y) as f64]);
                                }),
                            )
                            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                                let cur =
                                    [f32::from(e.position.x) as f64, f32::from(e.position.y) as f64];
                                this.viewport.pointer(e.position);
                                if let Some(prev) = this.dragging {
                                    this.viewport.pan([cur[0] - prev[0], cur[1] - prev[1]]);
                                    this.dragging = Some(cur);
                                } else if this.measuring && !this.measure_locked {
                                    if let (Some((start, _)), Some(pt)) =
                                        (this.measure_pts, this.viewport.cursor)
                                    {
                                        this.measure_pts = Some((start, pt));
                                        this.sync_measure_overlay();
                                    }
                                }
                                cx.notify();
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseUpEvent, _, _| {
                                    this.dragging = None;
                                }),
                            )
                            .on_mouse_up(
                                MouseButton::Middle,
                                cx.listener(|this, _: &MouseUpEvent, _, _| {
                                    this.dragging = None;
                                }),
                            )
                            .child(canvas::render_themed(&self.viewport, &self.scene, &self.theme)),
                    )
                    .child(
                        div()
                            .w(px(260.))
                            .min_h_0()
                            .overflow_hidden()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .bg(t.bg())
                            .border_l_1()
                            .border_color(t.line())
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py(px(5.))
                                    .bg(t.panel())
                                    .border_b_1()
                                    .border_color(t.line())
                                    .text_size(px(10.))
                                    .text_color(t.faint())
                                    .child(SharedString::from(format!(
                                        "LAYERS ({})",
                                        self.layers.len()
                                    ))),
                            )
                            .child(
                                div()
                                    .id("gerb-layers-list")
                                    .flex_1()
                                    .min_h(px(140.))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .children(layer_rows),
                            )
                            .when(
                                has_attrs
                                    || self.searching_highlight
                                    || !self.highlight_query.is_empty(),
                                |d| {
                                d.child(
                                    div()
                                        .flex_shrink()
                                        .min_h_0()
                                        .h(px(260.))
                                        .p_2()
                                        .bg(t.panel())
                                        .border_t_1()
                                        .border_color(t.line())
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .text_color(t.faint())
                                                        .child("HIGHLIGHT (X2 / D-CODE)"),
                                                )
                                                .when(
                                                    self.highlight != GerbHighlight::None
                                                        || !self.highlight_query.is_empty(),
                                                    |b| {
                                                        b.child(
                                                            div()
                                                                .id("gv-hl-clear")
                                                                .px(px(4.))
                                                                .cursor_pointer()
                                                                .text_size(px(10.))
                                                                .text_color(t.warn())
                                                                .child("Clear")
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.highlight = GerbHighlight::None;
                                                                    this.highlight_query.clear();
                                                                    this.searching_highlight = false;
                                                                    this.rebuild();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                    },
                                                ),
                                        )
                                        .child({
                                            let ime_focus = self.focus.clone();
                                            let ime_entity = cx.entity();
                                            div()
                                                .id("gv-hl-search")
                                                .relative()
                                                .flex_shrink_0()
                                                .px(px(6.))
                                                .py(px(3.))
                                                .cursor_text()
                                                .bg(t.bg())
                                                .border_1()
                                                .border_color(if self.searching_highlight {
                                                    t.accent()
                                                } else {
                                                    t.line()
                                                })
                                                .text_size(px(10.))
                                                .text_color(if self.highlight_query.is_empty() {
                                                    t.faint()
                                                } else {
                                                    t.text()
                                                })
                                                .child(SharedString::from(
                                                    if self.highlight_query.is_empty() {
                                                        if self.searching_highlight {
                                                            "Type to filter nets, parts, D-codes…".to_owned()
                                                        } else {
                                                            "Filter nets, parts, D-codes (/)…".to_owned()
                                                        }
                                                    } else if self.searching_highlight {
                                                        format!("{}|", self.highlight_query)
                                                    } else {
                                                        self.highlight_query.clone()
                                                    },
                                                ))
                                                .when(self.searching_highlight, |d| {
                                                    d.child(
                                                        gpui::canvas(
                                                            |_, _, _| {},
                                                            move |bounds, _, window, cx| {
                                                                window.handle_input(
                                                                    &ime_focus,
                                                                    ElementInputHandler::new(bounds, ime_entity.clone()),
                                                                    cx,
                                                                );
                                                            },
                                                        )
                                                        .absolute()
                                                        .inset_0(),
                                                    )
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.focus.focus(window);
                                                    this.searching_highlight = true;
                                                    this.ime_marked_utf16 = 0;
                                                    cx.notify();
                                                }))
                                        })
                                        .child(
                                            div()
                                                .id("gerb-highlight-list")
                                                .flex_1()
                                                .min_h_0()
                                                .overflow_y_scroll()
                                                .flex()
                                                .flex_wrap()
                                                .content_start()
                                                .gap_1()
                                                .children(highlight_chips)
                                                .when(
                                                    !self.highlight_query.is_empty()
                                                        && total_targets == 0,
                                                    |d| {
                                                        d.child(
                                                            div()
                                                                .w_full()
                                                                .pt(px(2.))
                                                                .text_size(px(10.))
                                                                .text_color(t.faint())
                                                                .child("No matches"),
                                                        )
                                                    },
                                                )
                                                .when(hidden_targets > 0, |d| {
                                                    d.child(
                                                        div()
                                                            .w_full()
                                                            .pt(px(2.))
                                                            .text_size(px(10.))
                                                            .text_color(t.faint())
                                                            .child(SharedString::from(format!(
                                                                "+{hidden_targets} more — type to filter"
                                                            ))),
                                                    )
                                                }),
                                        ),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(t.panel())
                    .border_t_1()
                    .border_color(t.line())
                    .text_size(px(11.))
                    .text_color(t.dim())
                    .child(SharedString::from(format!("Bounds: {dims}")))
                    .child(SharedString::from(
                        if let Some((a, b)) = self.measure_pts {
                            let (dx, dy, dist, ang) = measure_delta(a, b);
                            format!(
                                "Measure: ΔX {dx:+.3}  ΔY {dy:+.3}  Dist {dist:.3} mm  ∠ {ang:.2}°"
                            )
                        } else if self.measuring {
                            format!("Measure: click start point  {cursor_str}")
                        } else {
                            self.message.clone().unwrap_or(cursor_str)
                        },
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_GERBER: &str = r#"G04 Sample RS-274X / Gerber X2*
%FSLAX46Y46*%
%MOMM*%
%TF.FileFunction,Copper,L1,Top*%
%ADD10C,0.250000*%
%ADD11R,1.200000X0.800000*%
%ADD12O,1.600000X0.800000*%
%ADD13P,1.000000X6X0*%
%LPD*%
D10*
G01*
X0Y0D02*
X10000000Y0D01*
G75*
G03*
X10000000Y10000000I0J5000000D01*
G01*
D11*
X5000000Y5000000D03*
D12*
X2000000Y5000000D03*
D13*
X8000000Y5000000D03*
G36*
X0Y0D02*
X4000000Y0D01*
X4000000Y4000000D01*
X0Y4000000D01*
X0Y0D01*
G37*
%LPC*%
D10*
X2000000Y2000000D03*
M02*
"#;

    const SAMPLE_EXCELLON: &str = r#"M48
; DRILL FILE
METRIC,TZ
T1C0.800
T2C1.000
%
T1
X10.0Y20.0
X15.0Y20.0
T2
X20.0Y20.0G85X25.0Y20.0
M30
"#;

    #[test]
    fn parses_rs274x_apertures_arcs_regions_and_clear_polarity() {
        let layer = parse_gerber(PathBuf::from("board-F_Cu.gbr"), SAMPLE_GERBER).unwrap();
        assert_eq!(layer.function, "Copper,L1,Top");
        assert_eq!(layer.color_rgb, 0xc83434);
        assert!(layer.primitives.iter().any(|p| matches!(p, GerbPrimitive::Stroke { clear: false, .. })));
        assert!(layer.primitives.iter().any(|p| matches!(p, GerbPrimitive::Rect { .. })));
        assert!(layer.primitives.iter().any(|p| matches!(p, GerbPrimitive::Polygon { .. })));
        assert!(layer.primitives.iter().any(|p| matches!(p, GerbPrimitive::Circle { clear: true, .. })));
        let b = layer.bounds.unwrap();
        assert!(b[2] - b[0] >= 10.0);
        assert!(b[3] - b[1] >= 10.0);
    }

    /// Far from the origin, as boards lie on their sheet.
    #[test]
    fn shapes_are_drawn_where_and_as_large_as_the_file_says() {
        let p = [150.0, -100.0];
        let primitives = vec![
            GerbPrimitive::Rect { center: p, w: 3.0, h: 2.0, clear: false },
            GerbPrimitive::Circle { center: p, radius: 1.0, clear: false },
            GerbPrimitive::Stroke { a: p, b: [152.0, -100.0], width: 0.5, clear: false },
        ];
        for prim in primitives {
            let want = prim_bounds(&prim).unwrap();
            let layer = GerbLayer {
                path: PathBuf::from("a.gtl"),
                name: "a".into(),
                function: String::new(),
                color_rgb: 0xc83434,
                visible: true,
                bounds: Some(want),
                meta: vec![],
                resolved_lpc: None,
                resolved_xray: std::sync::OnceLock::new(),
                primitives: vec![prim],
            };
            let got = build_scene(&[layer], true, 0).bounds();
            assert!(want.iter().zip(got).all(|(a, b)| (a - b).abs() < 1e-6), "{want:?} drawn as {got:?}");
        }
    }

    #[test]
    fn parses_excellon_drills_and_routed_slots() {
        let layer = parse_excellon(PathBuf::from("board-PTH.drl"), SAMPLE_EXCELLON).unwrap();
        assert_eq!(layer.function, "Drill");
        let circles = layer
            .primitives
            .iter()
            .filter(|p| matches!(p, GerbPrimitive::Circle { .. }))
            .count();
        let slots = layer
            .primitives
            .iter()
            .filter(|p| matches!(p, GerbPrimitive::Stroke { .. }))
            .count();
        assert_eq!((circles, slots), (2, 1));
    }

    #[test]
    fn gbrjob_loads_multiple_layers_and_visibility_controls_scene() {
        let dir = std::env::temp_dir().join(format!("kb-gerbview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("top.gbr"), SAMPLE_GERBER).unwrap();
        std::fs::write(dir.join("drill.drl"), SAMPLE_EXCELLON).unwrap();
        let job_path = dir.join("board.gbrjob");
        std::fs::write(
            &job_path,
            r#"{
              "FilesAttributes": [
                {"Path": "top.gbr", "FileFunction": "Copper,L1,Top"},
                {"Path": "drill.drl", "FileFunction": "Drill"}
              ]
            }"#,
        )
        .unwrap();

        let mut layers = load_gerber_path(&job_path).unwrap();
        assert_eq!(layers.len(), 2);
        let full = build_scene(&layers, true, 0x10161e);
        assert!(!full.items().is_empty());

        layers[0].visible = false;
        let drill_only = build_scene(&layers, false, 0x10161e);
        assert_eq!(drill_only.items().len(), 3);
        assert!(is_gerber_file(&job_path));
        assert!(is_gerber_file(Path::new("board.gtl")));
        assert!(is_gerber_file(Path::new("board.g7")));
        assert!(is_gerber_file(Path::new("board.G8")));
        assert!(is_gerber_file(Path::new("board.gm12")));
        assert!(!is_gerber_file(Path::new("board.gif")));
        assert!(!is_gerber_file(Path::new("board.kicad_pcb")));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parses_aperture_macros_step_repeat_x2_attributes_and_inch_excellon() {
        let gerber = r#"%FSLAX46Y46*%
%MOMM*%
%AMROUNDRECT*
21,1,$1,$2,0,0,0*
1,1,$2,-$1/2,0*
1,1,$2,$1/2,0*%
%ADD15ROUNDRECT,2.0X0.8*%
%TO.N,GND*%
%TO.C,U1*%
%SRX3Y2I5.0J4.0*%
D15*
X1000000Y2000000D03*
%SR*%
%TD*%
M02*
"#;
        let layer = parse_gerber(PathBuf::from("panel.gbr"), gerber).unwrap();
        // 3 primitives per macro flash × (3 × 2) step-and-repeat = 18 primitives.
        assert_eq!(layer.primitives.len(), 18);
        assert_eq!(layer.meta.len(), 18);
        assert_eq!(layer.meta[0].dcode, 15);
        assert_eq!(layer.meta[0].net.as_deref(), Some("GND"));
        assert_eq!(layer.meta[0].component.as_deref(), Some("U1"));

        // Highlighting GND boosts all 18 items to highlight yellow; non-matching net dims them.
        let hl_hit = build_scene_highlighted(
            std::slice::from_ref(&layer),
            true,
            0x10161e,
            &GerbHighlight::Net("GND".into()),
        );
        assert!(hl_hit.items().iter().all(|it| it.color == 0xfff066ff));
        let hl_miss = build_scene_highlighted(
            std::slice::from_ref(&layer),
            true,
            0x10161e,
            &GerbHighlight::Net("VCC".into()),
        );
        assert!(hl_miss.items().iter().all(|it| (it.color & 0xff) == 0x28));

        // Excellon INCH,TZ without decimal points: X010000Y020000 = 1.0 in × 2.0 in = 25.4 × 50.8 mm.
        let inch_drl = "M48\nINCH,TZ\nT1C0.0315\n%\nT1\nX010000Y020000\nM30\n";
        let drill = parse_excellon(PathBuf::from("board.drl"), inch_drl).unwrap();
        assert_eq!(drill.primitives.len(), 1);
        match drill.primitives[0] {
            GerbPrimitive::Circle { center, radius, .. } => {
                assert!((center[0] - 25.4).abs() < 1e-4);
                assert!((center[1] - (-50.8)).abs() < 1e-4);
                assert!((radius * 2.0 - 0.8001).abs() < 1e-3);
            }
            _ => panic!("expected drill circle"),
        }
    }

    #[test]
    fn g74_arc_macro_rotation_flat_vector_line_and_excellon_lz_file_format() {
        // G74 CW (0,0) -> (2,0) with unsigned I=1, J=1 must pick center (1,-1) for a 90° CW arc (y >= 0).
        let pts = tessellate_arc([0.0, 0.0], [2.0, 0.0], [1.0, 1.0], true, false);
        assert!(pts.len() >= 3);
        let mid = pts[pts.len() / 2];
        assert!(mid[1] > 0.0, "G74 CW arc should bulge +Y (center (1,-1)), got {mid:?}");

        // Macro 5 rotates center around origin; Macro 20 is a flat-ended rectangle with X in [0, 2].
        let macro_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%AMPOLY5*\n5,1,4,2,0,1,90*%\n%AMVLINE*\n20,1,1,0,0,2,0,0*%\n%ADD10POLY5*%\n%ADD11VLINE*%\nD10*\nX0Y0D03*\nD11*\nX0Y0D03*\nM02*\n";
        let mlayer = parse_gerber(PathBuf::from("macros.gbr"), macro_gbr).unwrap();
        assert_eq!(mlayer.primitives.len(), 2);
        let b0 = prim_bounds(&mlayer.primitives[0]).unwrap();
        let cx0 = 0.5 * (b0[0] + b0[2]);
        let cy0 = 0.5 * (b0[1] + b0[3]);
        assert!(cx0.abs() < 1e-5 && (cy0 - (-2.0)).abs() < 1e-5, "macro 5 center ({cx0}, {cy0})");
        let b1 = prim_bounds(&mlayer.primitives[1]).unwrap();
        assert!(b1[0].abs() < 1e-5 && (b1[2] - 2.0).abs() < 1e-5, "macro 20 flat X bounds {b1:?}");

        // Excellon INCH,LZ 2:4 pads X01Y02 -> 25.4 / 50.8 mm, keeps 0.003 in = 0.0762 mm drill, and respects ;FILE_FORMAT=2:5.
        let lz = "M48\nINCH,LZ\nT1C0.003\n%\nT1\nX01Y02\nX01Y02G85X02Y02\nM30\n";
        let dlz = parse_excellon(PathBuf::from("lz.drl"), lz).unwrap();
        match dlz.primitives[0] {
            GerbPrimitive::Circle { center, radius, .. } => {
                assert!((center[0] - 25.4).abs() < 1e-4);
                assert!((center[1] - (-50.8)).abs() < 1e-4);
                assert!((radius * 2.0 - 0.0762).abs() < 1e-4);
            }
            _ => panic!("expected microvia circle"),
        }
        match dlz.primitives[1] {
            GerbPrimitive::Stroke { a, b, width, .. } => {
                assert!((a[0] - 25.4).abs() < 1e-4 && (b[0] - 50.8).abs() < 1e-4);
                assert!((width - 0.0762).abs() < 1e-4);
            }
            _ => panic!("expected routed slot"),
        }

        let ff25 = "M48\n;FILE_FORMAT=2:5\nINCH,TZ\nT1C0.02\n%\nT1\nX100000Y0\nM30\n";
        let d25 = parse_excellon(PathBuf::from("ff25.drl"), ff25).unwrap();
        match d25.primitives[0] {
            GerbPrimitive::Circle { center, .. } => assert!((center[0] - 25.4).abs() < 1e-4),
            _ => panic!("expected 2:5 drill circle"),
        }
    }

    fn point_in_poly(p: XY, pts: &[XY]) -> bool {
        let mut inside = false;
        let n = pts.len();
        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let x_int = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                if p[0] < x_int {
                    inside = !inside;
                }
            }
        }
        inside
    }

    #[test]
    fn lpc_boolean_cutout_leaves_hole_transparent_and_later_dark_refills_it() {
        // Dark disk r=5 at (0,0), then LPC clear disk r=2 at (0,0).
        let ring_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,10.0*%\n%ADD11C,4.0*%\n%LPD*%\nD10*\nX0Y0D03*\n%LPC*%\nD11*\nX0Y0D03*\nM02*\n";
        let layer = parse_gerber(PathBuf::from("ring.gbr"), ring_gbr).unwrap();
        let polys = layer.resolved_lpc.as_ref().expect("LPC layer should be composited");
        assert!(!polys.is_empty());
        // Center (0,0) is carved out (transparent to lower layers); rim (3.5,0) is solid copper.
        assert!(!polys.iter().any(|p| point_in_poly([0.0, 0.0], p)));
        assert!(polys.iter().any(|p| point_in_poly([3.5, 0.0], p)));

        // Scene emits only foreground copper polygons (zero opaque background overpaint).
        let scene = build_scene(std::slice::from_ref(&layer), true, 0x10161e);
        assert!(scene.items().iter().all(|it| (it.color >> 8) == layer.color_rgb));

        // Adding a later dark flash r=0.5 at (0,0) after LPC refills the center.
        let refilled_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,10.0*%\n%ADD11C,4.0*%\n%ADD12C,1.0*%\n%LPD*%\nD10*\nX0Y0D03*\n%LPC*%\nD11*\nX0Y0D03*\n%LPD*%\nD12*\nX0Y0D03*\nM02*\n";
        let refilled = parse_gerber(PathBuf::from("refilled.gbr"), refilled_gbr).unwrap();
        let rpolys = refilled.resolved_lpc.as_ref().unwrap();
        assert!(rpolys.iter().any(|p| point_in_poly([0.0, 0.0], p)));
        assert!(!rpolys.iter().any(|p| point_in_poly([1.2, 0.0], p)));
        assert!(rpolys.iter().any(|p| point_in_poly([3.5, 0.0], p)));
    }

    #[test]
    fn reload_updates_changed_flash_preserves_visibility_and_errors_on_missing_job_member() {
        let dir = std::env::temp_dir().join(format!("kb-gerbview-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let top = dir.join("top.gbr");
        let bot = dir.join("bot.gbr");
        let job = dir.join("board.gbrjob");
        std::fs::write(&top, "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,1.0*%\nD10*\nX1000000Y0D03*\nM02*\n").unwrap();
        std::fs::write(&bot, "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,1.0*%\nD10*\nX2000000Y0D03*\nM02*\n").unwrap();
        std::fs::write(
            &job,
            r#"{"FilesAttributes":[{"Path":"top.gbr","FileFunction":"Copper,L1,Top"},{"Path":"bot.gbr","FileFunction":"Copper,L2,Bot"}]}"#,
        )
        .unwrap();

        let mut layers = load_gerber_path(&job).unwrap();
        assert_eq!(layers.len(), 2);
        layers[1].visible = false;

        // Move flash in top.gbr from X=1 to X=5 and reload: new coords appear, bot stays hidden.
        std::fs::write(&top, "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,1.0*%\nD10*\nX5000000Y0D03*\nM02*\n").unwrap();
        let reloaded = reload_gerber_layers(&job, &[], &layers).unwrap();
        assert_eq!(reloaded.len(), 2);
        assert!(reloaded[0].visible);
        assert!(!reloaded[1].visible);
        match reloaded[0].primitives[0] {
            GerbPrimitive::Circle { center, .. } => assert!((center[0] - 5.0).abs() < 1e-4),
            _ => panic!("expected moved flash circle"),
        }

        // Explicitly add a drill sibling, hide it, regenerate job as [top] only, and reload:
        // obsolete bot.gbr is dropped even while still on disk AND after deletion; drill remains hidden.
        let drill = dir.join("holes.drl");
        std::fs::write(&drill, "M48\nMETRIC,TZ\nT1C0.8\n%\nT1\nX1000Y2000\nM30\n").unwrap();
        let mut with_drill = reloaded;
        let mut drill_layer = load_gerber_path(&drill).unwrap().pop().unwrap();
        drill_layer.visible = false;
        with_drill.push(drill_layer);
        let extras = vec![drill.clone()];
        std::fs::write(
            &job,
            r#"{"FilesAttributes":[{"Path":"top.gbr","FileFunction":"Copper,L1,Top"}]}"#,
        )
        .unwrap();
        let after_trim = reload_gerber_layers(&job, &extras, &with_drill).unwrap();
        assert_eq!(
            after_trim.iter().map(|l| l.path.clone()).collect::<Vec<_>>(),
            vec![top.clone(), drill.clone()]
        );
        assert!(after_trim[0].visible);
        assert!(!after_trim[1].visible);

        // Deleting obsolete bot.gbr does not block reload once removed from the job.
        std::fs::remove_file(&bot).unwrap();
        let after_delete = reload_gerber_layers(&job, &extras, &after_trim).unwrap();
        assert_eq!(
            after_delete.iter().map(|l| l.path.clone()).collect::<Vec<_>>(),
            vec![top.clone(), drill.clone()]
        );
        assert!(!after_delete[1].visible);

        // Referencing missing bot.gbr in the job still fails with its name.
        std::fs::write(
            &job,
            r#"{"FilesAttributes":[{"Path":"top.gbr","FileFunction":"Copper,L1,Top"},{"Path":"bot.gbr","FileFunction":"Copper,L2,Bot"}]}"#,
        )
        .unwrap();
        let err = reload_gerber_layers(&job, &extras, &after_delete).unwrap_err();
        assert!(err.contains("bot.gbr"), "expected missing member name in error, got: {err}");

        // A FilesAttributes entry without a string Path is rejected instead of silently skipped.
        std::fs::write(
            &job,
            r#"{"FilesAttributes":[{"Path":"top.gbr","FileFunction":"Copper,L1,Top"},{"FileFunction":"Copper,L2,Bot"}]}"#,
        )
        .unwrap();
        let bad_err = load_gerber_path(&job).unwrap_err();
        assert!(bad_err.contains("FilesAttributes[1]"), "expected bad entry error, got: {bad_err}");

        // Missing or null FilesAttributes is rejected, while an explicit empty array succeeds.
        std::fs::write(&job, "{}").unwrap();
        assert!(load_gerber_path(&job).unwrap_err().contains("FilesAttributes"));
        std::fs::write(&job, r#"{"FilesAttributes":null}"#).unwrap();
        assert!(load_gerber_path(&job).unwrap_err().contains("FilesAttributes"));
        std::fs::write(&job, r#"{"FilesAttributes":[]}"#).unwrap();
        assert!(load_gerber_path(&job).unwrap().is_empty());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fine_apertures_preserve_exact_mm_bounds_and_gaps() {
        // Single 0.020 mm circle flash at X=100 mm: exact bounds 99.990..=100.010 mm.
        let fine_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,0.020*%\nD10*\nX100000000Y0D03*\nM02*\n";
        let fine = parse_gerber(PathBuf::from("fine.gbr"), fine_gbr).unwrap();
        let b = fine.bounds.unwrap();
        assert!((b[0] - 99.990).abs() < 1e-6, "min x = {}", b[0]);
        assert!((b[2] - 100.010).abs() < 1e-6, "max x = {}", b[2]);

        // Two 0.030 mm flashes 0.040 mm apart keep a 0.010 mm gap (not merged by a 0.05 mm floor).
        let gap_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,0.030*%\n%LPD*%\nD10*\nX0Y0D03*\nX40000Y0D03*\n%LPC*%\nD10*\nX1000000Y0D03*\nM02*\n";
        let gap = parse_gerber(PathBuf::from("gap.gbr"), gap_gbr).unwrap();
        let polys = gap.resolved_lpc.as_ref().unwrap();
        assert!(polys.iter().any(|p| point_in_poly([0.0, 0.0], p)));
        assert!(polys.iter().any(|p| point_in_poly([0.040, 0.0], p)));
        assert!(
            !polys.iter().any(|p| point_in_poly([0.020, 0.0], p)),
            "midpoint of 0.010 mm gap must stay clear"
        );

        // 0.020 mm clear flash removes only r=0.010 mm, leaving copper at 0.015 mm intact.
        let clear_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,1.0*%\n%ADD11C,0.020*%\n%LPD*%\nD10*\nX0Y0D03*\n%LPC*%\nD11*\nX0Y0D03*\nM02*\n";
        let cleared = parse_gerber(PathBuf::from("clear.gbr"), clear_gbr).unwrap();
        let cpolys = cleared.resolved_lpc.as_ref().unwrap();
        assert!(!cpolys.iter().any(|p| point_in_poly([0.0, 0.0], p)));
        assert!(
            cpolys.iter().any(|p| point_in_poly([0.015, 0.0], p)),
            "0.020 mm clear flash must not carve out to 0.025 mm"
        );
    }

    #[test]
    fn aperture_hole_carves_local_ring_leaving_earlier_copper_visible() {
        // Draw a 0.1 mm horizontal track through (0,0), then flash a C,1.000X0.500 ring at (0,0).
        let gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,0.100*%\n%ADD11C,1.000X0.500*%\nG01*\nD10*\nX-1000000Y0D02*\nX1000000Y0D01*\nD11*\nX0Y0D03*\nM02*\n";
        let layer = parse_gerber(PathBuf::from("ring_over_track.gbr"), gbr).unwrap();
        assert_eq!(layer.primitives.len(), 2);
        // Primitive 0 is the earlier track (still intact through (0,0)).
        assert!(matches!(layer.primitives[0], GerbPrimitive::Stroke { width, .. } if (width - 0.1).abs() < 1e-6));
        // Primitive 1 is the locally pierced ring polygon: solid at (0.35, 0), open at (0, 0).
        match &layer.primitives[1] {
            GerbPrimitive::Polygon { pts, clear } => {
                assert!(!clear);
                assert!(point_in_poly([0.35, 0.0], pts));
                assert!(!point_in_poly([0.0, 0.0], pts), "ring hole must not overpaint earlier track");
            }
            other => panic!("expected pierced ring polygon, got {other:?}"),
        }

        // Mixed-exposure macro equivalent (%AMRING) resolves locally too: track stays visible
        // through the hole, and under %LPC on an empty layer no dark center is synthesized.
        let macro_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%AMRING*1,1,1.000,0,0*1,0,0.500,0,0*%\n%ADD10C,0.100*%\n%ADD11RING*%\nG01*\nD10*\nX-1000000Y0D02*\nX1000000Y0D01*\nD11*\nX0Y0D03*\nM02*\n";
        let mlayer = parse_gerber(PathBuf::from("macro_ring_over_track.gbr"), macro_gbr).unwrap();
        assert_eq!(mlayer.primitives.len(), 2);
        assert!(mlayer.resolved_lpc.is_none(), "locally resolved macro should not emit file-scope clear");
        match &mlayer.primitives[1] {
            GerbPrimitive::Polygon { pts, clear } => {
                assert!(!clear);
                assert!(point_in_poly([0.35, 0.0], pts));
                assert!(!point_in_poly([0.0, 0.0], pts), "macro ring hole must not erase earlier track");
            }
            other => panic!("expected pierced macro ring polygon, got {other:?}"),
        }
        let lpc_empty_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%AMRING*1,1,1.000,0,0*1,0,0.500,0,0*%\n%ADD11RING*%\n%LPC*%\nD11*\nX0Y0D03*\nM02*\n";
        let lpc_empty = parse_gerber(PathBuf::from("macro_lpc_empty.gbr"), lpc_empty_gbr).unwrap();
        assert!(
            lpc_empty.resolved_lpc.as_deref().unwrap_or(&[]).is_empty(),
            "LPC macro flash on empty layer must not synthesize a dark center"
        );
    }

    #[test]
    fn xray_unions_all_dark_layer_once_without_self_overlap() {
        // Two overlapping dark circles on one all-dark layer.
        let gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,2.0*%\nD10*\nX0Y0D03*\nX1000000Y0D03*\nM02*\n";
        let layer = parse_gerber(PathBuf::from("overlap.gbr"), gbr).unwrap();
        assert!(layer.resolved_lpc.is_none());
        assert!(layer.resolved_xray.get().is_none());

        // Normal (non-X-Ray) build leaves resolved_xray untouched and keeps both raw primitives.
        let normal = build_scene(std::slice::from_ref(&layer), false, 0x10161e);
        assert_eq!(normal.items().len(), 2);
        assert!(layer.resolved_xray.get().is_none());

        // X-Ray build unions both overlapping circles into a single non-overlapping polygon and caches it.
        let xray_scene = build_scene(std::slice::from_ref(&layer), true, 0x10161e);
        assert_eq!(xray_scene.items().len(), 1);
        assert!(layer.resolved_xray.get().is_some());

        // Large 5 mm flash and stroke cap keep chord error <= 0.002 mm (so r=2.490 at 7.5 deg stays inside).
        let pad_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,5.0*%\nD10*\nX0Y0D03*\nM02*\n";
        let pad = parse_gerber(PathBuf::from("big_pad.gbr"), pad_gbr).unwrap();
        let _ = build_scene(std::slice::from_ref(&pad), true, 0x10161e);
        let polys = pad.resolved_xray.get().unwrap();
        let ang = 7.5f64.to_radians();
        assert!(
            polys.iter().any(|p| point_in_poly([2.490 * ang.cos(), 2.490 * ang.sin()], p)),
            "point at r=2.490 mm on 5 mm pad must lie inside X-Ray contour"
        );
        let cap_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,5.0*%\nG01*\nD10*\nX0Y0D02*\nX5000000Y0D01*\nM02*\n";
        let cap = parse_gerber(PathBuf::from("big_cap.gbr"), cap_gbr).unwrap();
        let _ = build_scene(std::slice::from_ref(&cap), true, 0x10161e);
        let cpolys = cap.resolved_xray.get().unwrap();
        let cap_ang = 11.25f64.to_radians();
        assert!(
            cpolys.iter().any(|p| point_in_poly([5.0 + 2.490 * cap_ang.cos(), 2.490 * cap_ang.sin()], p)),
            "point at r=2.490 mm on 5 mm stroke cap must lie inside X-Ray contour"
        );
    }

    #[test]
    fn highlight_filter_reaches_nets_parts_and_dcodes_past_32() {
        let mut gbr = String::from("%FSLAX46Y46*%\n%MOMM*%\n");
        for d in 10..=42 {
            gbr.push_str(&format!("%ADD{d}C,0.5*%\n"));
        }
        for i in 1..=33 {
            let d = 9 + i;
            let net = if i == 33 { "GND".to_owned() } else { format!("A_NET_{i:02}") };
            let comp = format!("U{i:02}");
            gbr.push_str(&format!("%TO.N,{net}*%\n%TO.C,{comp}*%\nD{d}*\nX{}Y0D03*\n", i * 1_000_000));
        }
        gbr.push_str("M02*\n");
        let layer = parse_gerber(PathBuf::from("many.gtl"), &gbr).unwrap();

        let (gnd, gnd_total, has) = collect_highlight_targets(std::slice::from_ref(&layer), "gnd", 120);
        assert!(has);
        assert_eq!(gnd_total, 1);
        assert_eq!(gnd, vec![("Net:GND".to_owned(), GerbHighlight::Net("GND".into()))]);

        let (d42, d42_total, _) = collect_highlight_targets(std::slice::from_ref(&layer), "d42", 120);
        assert_eq!(d42_total, 1);
        assert_eq!(d42, vec![("D42".to_owned(), GerbHighlight::Dcode(42))]);

        let (u33, u33_total, _) = collect_highlight_targets(std::slice::from_ref(&layer), "u33", 120);
        assert_eq!(u33_total, 1);
        assert_eq!(u33, vec![("Comp:U33".to_owned(), GerbHighlight::Component("U33".into()))]);

        // Exact raw-name / D-code matches outrank earlier-sorted hierarchical nets across categories.
        let cross_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD42C,0.5*%\n%TO.N,/CH001/D42*%\nD42*\nX0Y0D03*\n%TO.N,/CH002/D42*%\nX1000000Y0D03*\n%TO.N,/CH001/GND*%\nX2000000Y0D03*\n%TO.N,GND*%\nX3000000Y0D03*\nM02*\n";
        let cross = parse_gerber(PathBuf::from("cross.gtl"), cross_gbr).unwrap();
        let (top_d42, d42_all, _) = collect_highlight_targets(std::slice::from_ref(&cross), "D42", 1);
        assert_eq!(d42_all, 3);
        assert_eq!(top_d42, vec![("D42".to_owned(), GerbHighlight::Dcode(42))]);
        let (top_gnd, gnd_all, _) = collect_highlight_targets(std::slice::from_ref(&cross), "gnd", 1);
        assert_eq!(gnd_all, 2);
        assert_eq!(top_gnd, vec![("Net:GND".to_owned(), GerbHighlight::Net("GND".into()))]);

        // Hidden layers report no visible highlight attributes so '/' will not trap keystrokes.
        assert!(has_visible_highlight_attrs(std::slice::from_ref(&cross)));
        let mut hidden = cross;
        hidden.visible = false;
        assert!(!has_visible_highlight_attrs(std::slice::from_ref(&hidden)));
    }

    #[test]
    fn aperture_blocks_and_lm_lr_ls_transforms() {
        let gbr = r#"%FSLAX46Y46*%
%MOMM*%
%ADD10R,2.0X1.0*%
%ADD11C,0.5*%
%ABD20*%
%LPD*%
D10*
X1000000Y0D03*
%LPC*%
D11*
X1000000Y0D03*
%AB*%
%ABD21*%
D20*
X0Y0D03*
%LMX*%
X0Y0D03*
%LMN*%
%AB*%
%LPD*%
%LR90*%
%LS2.0*%
D21*
X10000000Y20000000D03*
%LPC*%
%LR0*%
%LS1.0*%
D20*
X0Y0D03*
M02*
"#;
        let layer = parse_gerber(PathBuf::from("blocks.gtl"), gbr).unwrap();
        // D21 contains 2 flashes of D20 (each has 1 dark rect + 1 clear circle = 2 prims -> 4 prims total).
        // Second flash is D20 under %LPC (2 prims with inverted polarity: 1 clear rect + 1 dark circle).
        assert_eq!(layer.primitives.len(), 6);
        // First block flash: D20 had center at (+1, 0) in Gerber -> rotated 90° CCW to (0, +1) -> scaled 2x to (0, +2)
        // -> translated to (10, 20) -> Gerber (10, 22) -> scene (10, -22).
        match &layer.primitives[0] {
            GerbPrimitive::Polygon { pts, clear } => {
                assert!(!clear, "dark rect inside D20 flashed under LPD stays dark");
                assert_eq!(pts.len(), 4);
                let cx = pts.iter().map(|p| p[0]).sum::<f64>() / 4.0;
                let cy = pts.iter().map(|p| p[1]).sum::<f64>() / 4.0;
                assert!((cx - 10.0).abs() < 1e-4 && (cy - (-22.0)).abs() < 1e-4, "center=({cx},{cy})");
            }
            other => panic!("expected rotated rect polygon, got {other:?}"),
        }
        // Clear circle inside D20 under LPD stays clear and scaled 2x (r = 0.25 * 2 = 0.5).
        match &layer.primitives[1] {
            GerbPrimitive::Circle { center, radius, clear } => {
                assert!(*clear);
                assert!((radius - 0.5).abs() < 1e-6);
                assert!((center[0] - 10.0).abs() < 1e-4 && (center[1] - (-22.0)).abs() < 1e-4);
            }
            other => panic!("expected circle, got {other:?}"),
        }
        // Mirrored copy in D21: (-1, 0) -> rotated 90° CCW to (0, -1) -> scaled 2x to (0, -2) -> Gerber (10, 18) -> scene (10, -18).
        match &layer.primitives[3] {
            GerbPrimitive::Circle { center, radius, clear } => {
                assert!(*clear);
                assert!((radius - 0.5).abs() < 1e-6);
                assert!((center[0] - 10.0).abs() < 1e-4 && (center[1] - (-18.0)).abs() < 1e-4);
            }
            other => panic!("expected mirrored+rotated circle, got {other:?}"),
        }
        // D20 flashed under %LPC inverts both polarities: dark rect becomes clear, clear circle becomes dark.
        assert!(layer.primitives[4].is_clear());
        assert!(!layer.primitives[5].is_clear());

        // %LS scales both D01 stroke width and D03 flash diameter while leaving path coordinates unchanged.
        let ls_gbr = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,0.200*%\n%LPD*%\nD10*\n%LS2.0*%\nX0Y0D02*\nX10000000Y0D01*\nX10000000Y0D03*\n%LS1.0*%\nX20000000Y0D01*\nM02*\n";
        let ls_layer = parse_gerber(PathBuf::from("ls.gtl"), ls_gbr).unwrap();
        assert_eq!(ls_layer.primitives.len(), 3);
        match &ls_layer.primitives[0] {
            GerbPrimitive::Stroke { a, b, width, .. } => {
                assert!((a[0] - 0.0).abs() < 1e-6 && (b[0] - 10.0).abs() < 1e-6);
                assert!((width - 0.4).abs() < 1e-6, "expected 0.4 mm scaled stroke, got {width}");
            }
            other => panic!("expected scaled stroke, got {other:?}"),
        }
        match &ls_layer.primitives[1] {
            GerbPrimitive::Circle { radius, .. } => {
                assert!((radius - 0.2).abs() < 1e-6, "expected 0.2 mm radius (0.4 mm dia), got {radius}");
            }
            other => panic!("expected scaled circle flash, got {other:?}"),
        }
        match &ls_layer.primitives[2] {
            GerbPrimitive::Stroke { a, b, width, .. } => {
                assert!((a[0] - 10.0).abs() < 1e-6 && (b[0] - 20.0).abs() < 1e-6);
                assert!((width - 0.2).abs() < 1e-6, "expected 0.2 mm unscaled stroke after %LS1.0, got {width}");
            }
            other => panic!("expected unscaled stroke, got {other:?}"),
        }
    }

    #[test]
    fn measure_delta_and_overlay_items() {
        // Scene (0, 0) to (3, -4) represents Gerber (0, 0) to (3, +4): ΔX=+3, ΔY=+4, dist=5, angle=atan2(4,3)
        let (dx, dy, dist, ang) = measure_delta([0.0, 0.0], [3.0, -4.0]);
        assert!((dx - 3.0).abs() < 1e-9);
        assert!((dy - 4.0).abs() < 1e-9);
        assert!((dist - 5.0).abs() < 1e-9);
        assert!((ang - 53.130102354).abs() < 1e-4);

        let items = measure_overlay_items(Some(([0.0, 0.0], [3.0, -4.0])), 10.0);
        assert_eq!(items.len(), 5);
        assert_eq!(items[0].id, MEASURE_IDS[0]);
        assert!(measure_overlay_items(None, 10.0).is_empty());
    }

    #[test]
    fn export_to_kicad_pcb_maps_layers_and_emits_valid_sexpr() {
        assert_eq!(gerber_to_kicad_layer("Copper,L1,Top", "a.gbr"), "F.Cu");
        assert_eq!(gerber_to_kicad_layer("Copper,L2,Inr", "a.gbr"), "In1.Cu");
        assert_eq!(gerber_to_kicad_layer("Copper,L4,Bot", "a.gbr"), "B.Cu");
        assert_eq!(gerber_to_kicad_layer("Profile,NP", "a.gm1"), "Edge.Cuts");
        assert_eq!(gerber_to_kicad_layer("Legend,Top", "a.gto"), "F.SilkS");

        let cu = parse_gerber(PathBuf::from("demo-F_Cu.gtl"), SAMPLE_GERBER).unwrap();
        let drl = parse_excellon(PathBuf::from("demo-PTH.drl"), SAMPLE_EXCELLON).unwrap();
        let mut hidden = parse_gerber(PathBuf::from("demo-B_Cu.gbl"), SAMPLE_GERBER).unwrap();
        hidden.visible = false;

        let (pcb, count) = export_to_kicad_pcb(&[cu.clone(), drl.clone(), hidden]);
        assert!(count > 0);
        assert!(pcb.starts_with("(kicad_pcb\n"));
        assert!(pcb.contains("(layer \"F.Cu\")"));
        assert!(pcb.contains("(footprint \"GerbView:Drill\""));
        assert!(pcb.contains("(footprint \"GerbView:Slot\""));
        assert!(!pcb.contains("(layer \"B.Cu\")"), "hidden layer must be skipped");

        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out.kicad_pcb");
        let n = export_gerbers_to_pcb_file(&[cu.clone(), drl.clone()], &out).unwrap();
        assert_eq!(n, count);
        assert!(out.exists());
        // Second write to same path must refuse to clobber.
        assert!(export_gerbers_to_pcb_file(&[cu, drl], &out).is_err());
    }

    #[test]
    fn gerbview_ime_search_filter_strips_controls_and_preserves_unicode() {
        assert_eq!(filter_gerb_search_input("GND\r\n\t/Net_日本語"), "GND/Net_日本語");
        assert_eq!(filter_gerb_search_input("\x08\x1b"), "");
    }
}
