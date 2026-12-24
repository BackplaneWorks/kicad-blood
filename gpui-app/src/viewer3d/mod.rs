//! Native SexyRendr viewport. Scene preparation and capture run off the UI thread.
pub mod bridge;
pub mod camera;
mod native;
pub mod view;
pub use bridge::{Board3dSummary, CaptureReport, RenderRequest, SexcrandrBridge, capture_3d_png};
pub use camera::{CameraShot, OrbitCamera, RenderMode, StudioBackdrop};
pub use view::Viewer3dView;
