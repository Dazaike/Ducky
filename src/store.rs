use std::path::Path;

use chrono::Utc;

use crate::config::{CalibrationData, DuckAppSettings, DuckingSettings, TargetProfile};
use crate::paths;

pub fn load_app_settings() -> DuckAppSettings {
    paths::ensure_app_data_migrated();
    try_load_app_settings().unwrap_or_default()
}

fn try_load_app_settings() -> Option<DuckAppSettings> {
    let path = paths::settings_path();
    if !path.exists() {
        let mut defaults = DuckAppSettings::default();
        migrate_legacy_calibration(&mut defaults);
        return Some(defaults);
    }

    let json = std::fs::read_to_string(path).ok()?;
    let node: serde_json::Value = serde_json::from_str(&json).ok()?;
    if node.get("profiles").is_none() {
        return Some(migrate_legacy_settings(&json));
    }

    let mut settings: DuckAppSettings = serde_json::from_value(node).ok()?;
    settings.load_calibrations_from_disk();
    Some(settings)
}

pub fn save_app_settings(settings: &DuckAppSettings) -> std::io::Result<()> {
    std::fs::create_dir_all(paths::app_data_dir())?;
    let json = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    std::fs::write(paths::settings_path(), json)
}

pub fn load_calibration(path: &Path) -> Option<CalibrationData> {
    let json = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&json).ok()
}

pub fn save_calibration(data: &mut CalibrationData, path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    data.exported_at_utc = Utc::now();
    let json = serde_json::to_string_pretty(data).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}

pub fn save_calibration_for_profile(data: &mut CalibrationData, profile_id: &str) -> std::io::Result<()> {
    save_calibration(data, &paths::calibration_path_for_profile(profile_id))
}

/// Settings written before multi-app profiles existed: one flat engine config.
fn migrate_legacy_settings(json: &str) -> DuckAppSettings {
    let legacy: DuckingSettings = serde_json::from_str(json).unwrap_or_default();
    let mut app = DuckAppSettings {
        enabled: legacy.enabled,
        hang_time_ms: legacy.hang_time_ms,
        ducking_mode: legacy.ducking_mode,
        duck_ratio: legacy.duck_ratio,
        excluded_processes: legacy.excluded_processes,
        require_background_audio: legacy.require_background_audio,
        background_audio_device_pattern: legacy.background_audio_device_pattern,
        only_duck_active_sessions: legacy.only_duck_active_sessions,
        idle_poll_interval_ms: legacy.idle_poll_interval_ms,
        active_poll_interval_ms: legacy.active_poll_interval_ms,
        profiles: vec![TargetProfile {
            id: "beeper".into(),
            display_name: "Beeper".into(),
            target_process: legacy.target_process,
            duration_threshold_ms: legacy.duration_threshold_ms,
            peak_threshold: legacy.peak_threshold,
            enabled: true,
        }],
        ..DuckAppSettings::default()
    };
    migrate_legacy_calibration(&mut app);
    app
}

fn migrate_legacy_calibration(app: &mut DuckAppSettings) {
    let legacy_path = paths::default_calibration_path();
    if !legacy_path.exists() {
        app.load_calibrations_from_disk();
        return;
    }

    let Some(mut calibration) = load_calibration(&legacy_path) else {
        return;
    };
    if let Some(beeper) = app.profiles.iter_mut().find(|p| p.id == "beeper") {
        DuckAppSettings::apply_calibration(beeper, &calibration);
        let _ = save_calibration_for_profile(&mut calibration, "beeper");
    }
}
