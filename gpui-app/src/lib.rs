//! KiCad editor in Rust and GPUI over the Blood engine. No wxWidgets, GTK or Qt.
#![recursion_limit = "256"]
pub mod canvas;
pub mod coedit;
pub mod editors;
pub mod engine;
#[cfg(target_os = "linux")]
pub mod gpus;
pub mod ipc;
#[cfg(any(unix, windows))]
mod nng;
pub mod plan;
pub mod review_focus;
pub mod theme;
pub mod ui;
pub mod viewer3d;
