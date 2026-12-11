//! BetterRGB daemon library: headless lighting engine, hardware bridge, HTTP API and tray.

pub mod api;
pub mod canvas;
pub mod config;
pub mod engine;
pub mod hardware;
pub mod log;
pub mod model;
pub mod paths;
pub mod tray;
pub mod util;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
