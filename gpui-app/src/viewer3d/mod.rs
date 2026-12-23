//! Integrated 3D PCB Viewer for KiCad Blood+GPUI.
//!
//! Combines:
//! - Instant pure-Rust interactive 3D PCB preview (60fps orbit/pan/zoom, zero startup latency)
//! - Native `wgpu` SexyRendr (`backplane-sexcrandr`) PBR + path-traced OIDN backend
//! - Zero wxWidgets / GTK / Qt dependencies.

pub mod bridge;
pub mod camera;
pub mod view;

pub use bridge::{
    capture_3d_png, rasterize_board_bgra, Board3dSummary, CaptureReport, ComponentBox3d, Pad3d,
    RenderRequest, RenderedFrame, SexcrandrBridge, Track3d,
};
pub use camera::{CameraBasis, CameraShot, MaskColor, OrbitCamera, RenderMode, StudioBackdrop};
pub use view::Viewer3dView;
