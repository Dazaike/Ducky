//! Ducky core: configuration, WASAPI session handling and the ducking engine.

pub mod audio;
pub mod config;
pub mod log;
pub mod paths;
pub mod stats;
pub mod store;

pub const APP_NAME: &str = "Ducky";
pub const CALIBRATE_APP_NAME: &str = "Ducky Calibrate";
pub const APP_DATA_FOLDER: &str = "Ducky";
pub const LEGACY_APP_DATA_FOLDER: &str = "SoundObfuscator";

/// Resource id of the icon embedded by `build.rs`.
pub const ICON_RESOURCE_ID: usize = 1;
pub mod ui;
