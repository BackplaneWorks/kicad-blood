//! 3D orbit camera, shot presets, studio backdrops, and projection math for the KiCad 3D viewer.
//!
//! Pure Rust with no GPUI dependency so unit tests and headless renderers can drive it directly.

/// Standard KiCad / SexyRendr camera shot presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CameraShot {
    Hero,
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
    Closeup,
    Corner,
    Edge,
}

impl CameraShot {
    pub const TOOLBAR_PRESETS: &'static [CameraShot] = &[
        CameraShot::Hero,
        CameraShot::Top,
        CameraShot::Bottom,
        CameraShot::Front,
        CameraShot::Back,
        CameraShot::Left,
        CameraShot::Right,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hero => "Hero",
            Self::Top => "Top",
            Self::Bottom => "Bot",
            Self::Front => "Front",
            Self::Back => "Back",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Closeup => "Close",
            Self::Corner => "Corner",
            Self::Edge => "Edge",
        }
    }

    pub fn cli_name(self) -> &'static str {
        match self {
            Self::Hero => "hero",
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Front => "front",
            Self::Back => "back",
            Self::Left => "left",
            Self::Right => "right",
            Self::Closeup => "closeup",
            Self::Corner => "corner",
            Self::Edge => "edge",
        }
    }

    /// Default `(yaw_deg, pitch_deg, distance_factor)` for this shot.
    pub fn default_angles(self) -> (f32, f32, f32) {
        match self {
            Self::Hero => (35.0, 38.0, 1.85),
            Self::Top => (0.0, 89.0, 1.65),
            Self::Bottom => (0.0, -89.0, 1.65),
            Self::Front => (0.0, 6.0, 1.80),
            Self::Back => (180.0, 6.0, 1.80),
            Self::Left => (-90.0, 6.0, 1.80),
            Self::Right => (90.0, 6.0, 1.80),
            Self::Closeup => (28.0, 26.0, 1.15),
            Self::Corner => (45.0, 32.0, 1.45),
            Self::Edge => (12.0, 12.0, 1.55),
        }
    }
}

/// Studio backdrop theme matching `backplane-sexcrandr --studio`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StudioBackdrop {
    Dark,
    Light,
    Kicad,
    Transparent,
}

impl StudioBackdrop {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::Kicad => "KiCad",
            Self::Transparent => "Clear",
        }
    }

    pub fn cli_name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Kicad => "kicad",
            Self::Transparent => "transparent",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Kicad,
            Self::Kicad => Self::Dark,
            Self::Transparent => Self::Dark,
        }
    }

    /// Top and bottom vertical gradient colors in `[R, G, B]` (0..=255) for the built-in 3D preview.
    pub fn gradient_rgb(self) -> ([u8; 3], [u8; 3]) {
        match self {
            Self::Dark => ([20, 23, 30], [11, 13, 18]),
            Self::Light => ([236, 239, 244], [208, 214, 224]),
            Self::Kicad => ([46, 56, 72], [24, 30, 40]),
            Self::Transparent => ([18, 20, 26], [18, 20, 26]),
        }
    }
}

/// Rendering backend mode for the 3D pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderMode {
    /// Instant pure-Rust interactive 3D preview from board geometry (60fps, zero startup latency).
    Instant,
    /// SexyRendr wgpu deferred PBR (`backplane-sexcrandr --headless --realtime`).
    SexcrandrRealtime,
    /// SexyRendr wgpu compute path tracer + OIDN (`backplane-sexcrandr --headless --pathtrace --oidn`).
    SexcrandrPathTrace,
}

impl RenderMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Instant => "Instant 3D",
            Self::SexcrandrRealtime => "SexyRendr PBR",
            Self::SexcrandrPathTrace => "Path Trace",
        }
    }
}

/// Soldermask finish preset for the built-in 3D PCB preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaskColor {
    Green,
    MatteBlack,
    Blue,
    Red,
    White,
    Purple,
}

impl MaskColor {
    pub fn rgb(self) -> [f32; 3] {
        match self {
            Self::Green => [0.07, 0.34, 0.16],
            Self::MatteBlack => [0.08, 0.09, 0.10],
            Self::Blue => [0.07, 0.20, 0.48],
            Self::Red => [0.52, 0.09, 0.09],
            Self::White => [0.86, 0.87, 0.85],
            Self::Purple => [0.24, 0.11, 0.38],
        }
    }
}

/// Right-handed Z-up orbit camera centered on the PCB (units in millimeters).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitCamera {
    /// Orbit target in mm (`[x, y, z]`, board top is `z = thickness/2`).
    pub target_mm: [f32; 3],
    /// Azimuth around +Z in degrees.
    pub yaw_deg: f32,
    /// Elevation above XY plane in degrees (`-89.5..=89.5`).
    pub pitch_deg: f32,
    /// Distance from eye to target in mm.
    pub distance_mm: f32,
    /// Vertical field of view in degrees.
    pub fov_deg: f32,
    /// Active preset if the camera has not been manually orbited away from it.
    pub shot: Option<CameraShot>,
    /// Orthographic projection toggle.
    pub ortho: bool,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        let (yaw_deg, pitch_deg, _) = CameraShot::Hero.default_angles();
        Self {
            target_mm: [0.0, 0.0, 0.0],
            yaw_deg,
            pitch_deg,
            distance_mm: 140.0,
            fov_deg: 36.0,
            shot: Some(CameraShot::Hero),
            ortho: false,
        }
    }
}

/// Orthonormal camera basis vectors in world space (mm).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraBasis {
    pub eye: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
}

impl OrbitCamera {
    /// Frame a board of bounding radius `radius_mm` centered at `center_mm` using `shot`.
    pub fn frame_shot(&mut self, center_mm: [f32; 3], radius_mm: f32, shot: CameraShot) {
        let (yaw_deg, pitch_deg, factor) = shot.default_angles();
        self.target_mm = center_mm;
        self.yaw_deg = yaw_deg;
        self.pitch_deg = pitch_deg;
        self.distance_mm = (radius_mm.max(5.0) * 2.2 * factor).clamp(12.0, 4000.0);
        self.shot = Some(shot);
    }

    /// Orbit by pointer delta in pixels.
    pub fn orbit(&mut self, dx_px: f32, dy_px: f32) {
        self.yaw_deg = (self.yaw_deg - dx_px * 0.45).rem_euclid(360.0);
        self.pitch_deg = (self.pitch_deg + dy_px * 0.45).clamp(-89.5, 89.5);
        self.shot = None;
    }

    /// Pan target along the camera's screen plane by pointer delta in pixels.
    pub fn pan(&mut self, dx_px: f32, dy_px: f32, viewport_h_px: f32) {
        let basis = self.basis();
        let h = viewport_h_px.max(1.0);
        let world_per_px =
            2.0 * self.distance_mm * (self.fov_deg.to_radians() * 0.5).tan() / h;
        let sx = -dx_px * world_per_px;
        let sy = dy_px * world_per_px;
        for i in 0..3 {
            self.target_mm[i] += basis.right[i] * sx + basis.up[i] * sy;
        }
        self.shot = None;
    }

    /// Zoom multiplicatively (`factor < 1.0` zooms in, `factor > 1.0` zooms out).
    pub fn zoom(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.distance_mm = (self.distance_mm * factor).clamp(8.0, 5000.0);
        }
    }

    /// Compute eye position and orthonormal `(right, up, forward)` vectors.
    pub fn basis(&self) -> CameraBasis {
        let yaw = self.yaw_deg.to_radians();
        let pitch = self.pitch_deg.to_radians();
        let cp = pitch.cos();
        let sp = pitch.sin();
        let cy = yaw.cos();
        let sy = yaw.sin();

        // Eye offset from target in Z-up coordinates.
        let dir_to_eye = [cp * sy, -cp * cy, sp];
        let eye = [
            self.target_mm[0] + dir_to_eye[0] * self.distance_mm,
            self.target_mm[1] + dir_to_eye[1] * self.distance_mm,
            self.target_mm[2] + dir_to_eye[2] * self.distance_mm,
        ];
        let forward = normalize([-dir_to_eye[0], -dir_to_eye[1], -dir_to_eye[2]]);
        let world_up = [0.0, 0.0, 1.0];
        let mut right = cross(forward, world_up);
        if length(right) < 1e-5 {
            right = [cy, sy, 0.0];
        } else {
            right = normalize(right);
        }
        let up = normalize(cross(right, forward));
        CameraBasis {
            eye,
            right,
            up,
            forward,
        }
    }

    /// Project a 3D world point (mm) into viewport coordinates `(sx, sy, depth_mm)`.
    /// Returns `None` if behind the near clip plane.
    pub fn project(&self, basis: &CameraBasis, p: [f32; 3], w: f32, h: f32) -> Option<[f32; 3]> {
        let rel = [
            p[0] - basis.eye[0],
            p[1] - basis.eye[1],
            p[2] - basis.eye[2],
        ];
        let z = dot(rel, basis.forward);
        if z <= 0.5 {
            return None;
        }
        let x = dot(rel, basis.right);
        let y = dot(rel, basis.up);
        let half_h = h * 0.5;
        let half_w = w * 0.5;
        let scale = if self.ortho {
            half_h / (self.distance_mm * (self.fov_deg.to_radians() * 0.5).tan()).max(1e-4)
        } else {
            half_h / (z * (self.fov_deg.to_radians() * 0.5).tan()).max(1e-4)
        };
        let sx = half_w + x * scale;
        let sy = half_h - y * scale;
        Some([sx, sy, z])
    }
}

#[inline]
pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub(crate) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
pub(crate) fn length(v: [f32; 3]) -> f32 {
    dot(v, v).sqrt()
}

#[inline]
pub(crate) fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = length(v);
    if len > 1e-8 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 0.0, 1.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_shot_sets_angles_and_distance() {
        let mut cam = OrbitCamera::default();
        cam.frame_shot([50.0, 30.0, 0.0], 40.0, CameraShot::Top);
        assert_eq!(cam.target_mm, [50.0, 30.0, 0.0]);
        assert_eq!(cam.shot, Some(CameraShot::Top));
        assert!(cam.pitch_deg > 85.0);
        assert!(cam.distance_mm > 80.0);
    }

    #[test]
    fn orbit_clamps_pitch_and_clears_preset() {
        let mut cam = OrbitCamera::default();
        cam.orbit(100.0, 500.0);
        assert_eq!(cam.shot, None);
        assert!((cam.pitch_deg - 89.5).abs() < 1e-4);
        cam.orbit(0.0, -1000.0);
        assert!((cam.pitch_deg + 89.5).abs() < 1e-4);
    }

    #[test]
    fn basis_is_orthonormal_and_projects_target_to_center() {
        let cam = OrbitCamera::default();
        let b = cam.basis();
        assert!((length(b.right) - 1.0).abs() < 1e-4);
        assert!((length(b.up) - 1.0).abs() < 1e-4);
        assert!((length(b.forward) - 1.0).abs() < 1e-4);
        assert!(dot(b.right, b.up).abs() < 1e-4);
        assert!(dot(b.right, b.forward).abs() < 1e-4);
        assert!(dot(b.up, b.forward).abs() < 1e-4);

        let proj = cam.project(&b, cam.target_mm, 800.0, 600.0).unwrap();
        assert!((proj[0] - 400.0).abs() < 1e-3);
        assert!((proj[1] - 300.0).abs() < 1e-3);
        assert!((proj[2] - cam.distance_mm).abs() < 1e-3);
    }
}
