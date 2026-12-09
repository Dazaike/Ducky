use std::path::PathBuf;

use crate::{APP_DATA_FOLDER, LEGACY_APP_DATA_FOLDER};

fn roaming() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn app_data_dir() -> PathBuf {
    roaming().join(APP_DATA_FOLDER)
}

pub fn settings_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

pub fn calibration_dir() -> PathBuf {
    app_data_dir().join("calibration")
}

pub fn default_calibration_path() -> PathBuf {
    app_data_dir().join("calibration.json")
}

pub fn calibration_path_for_profile(profile_id: &str) -> PathBuf {
    calibration_dir().join(format!("{profile_id}.json"))
}

pub fn crash_log_path() -> PathBuf {
    app_data_dir().join("crash.log")
}

pub fn trace_log_path() -> PathBuf {
    app_data_dir().join("ducky-trace.log")
}

/// Moves the pre-rename `%AppData%\SoundObfuscator` folder to `%AppData%\Ducky`.
pub fn ensure_app_data_migrated() {
    let legacy = roaming().join(LEGACY_APP_DATA_FOLDER);
    let current = app_data_dir();
    if legacy.is_dir() && !current.exists() {
        // Fall back to fresh app data if the move fails.
        let _ = std::fs::rename(legacy, current);
    }
}
