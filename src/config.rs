use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{paths, stats, store};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TargetProfile {
    pub id: String,
    pub display_name: String,
    pub target_process: String,
    pub duration_threshold_ms: i32,
    pub peak_threshold: f32,
    pub enabled: bool,
}

impl Default for TargetProfile {
    fn default() -> Self {
        Self {
            id: "beeper".into(),
            display_name: "Beeper".into(),
            target_process: "beeper".into(),
            duration_threshold_ms: 452,
            peak_threshold: 0.01,
            enabled: true,
        }
    }
}

impl std::fmt::Display for TargetProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.display_name, self.target_process)
    }
}

/// Per-profile view of the settings the engine works with.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DuckingSettings {
    pub target_process: String,
    pub duration_threshold_ms: i32,
    pub peak_threshold: f32,
    pub hang_time_ms: i32,
    pub ducking_mode: String,
    pub duck_ratio: f32,
    pub duck_fade_ms: i32,
    pub excluded_processes: Vec<String>,
    pub enabled: bool,
    /// Only duck when audio is actively playing on the background device.
    pub require_background_audio: bool,
    /// Comma-separated substrings matched against device friendly names; empty = default output.
    pub background_audio_device_pattern: String,
    /// Only affect sessions currently outputting audio above `peak_threshold`.
    pub only_duck_active_sessions: bool,
    pub idle_poll_interval_ms: i32,
    pub active_poll_interval_ms: i32,
}

impl Default for DuckingSettings {
    fn default() -> Self {
        Self {
            target_process: "beeper".into(),
            duration_threshold_ms: 1000,
            peak_threshold: 0.01,
            hang_time_ms: 300,
            ducking_mode: "Mute".into(),
            duck_ratio: 0.15,
            duck_fade_ms: 300,
            excluded_processes: Vec::new(),
            enabled: true,
            require_background_audio: true,
            background_audio_device_pattern: String::new(),
            only_duck_active_sessions: true,
            idle_poll_interval_ms: 300,
            active_poll_interval_ms: 30,
        }
    }
}

impl DuckingSettings {
    pub fn is_duck_mode(&self) -> bool {
        self.ducking_mode.eq_ignore_ascii_case("Duck")
    }

    pub fn is_pause_mode(&self) -> bool {
        self.ducking_mode.eq_ignore_ascii_case("Pause")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DuckAppSettings {
    pub enabled: bool,
    pub profiles: Vec<TargetProfile>,
    pub hang_time_ms: i32,
    pub ducking_mode: String,
    pub duck_ratio: f32,
    pub duck_fade_ms: i32,
    pub excluded_processes: Vec<String>,
    pub require_background_audio: bool,
    pub background_audio_device_pattern: String,
    pub only_duck_active_sessions: bool,
    pub idle_poll_interval_ms: i32,
    pub active_poll_interval_ms: i32,
    pub trace_enabled: bool,
}

impl Default for DuckAppSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            profiles: Self::default_profiles(),
            hang_time_ms: 300,
            ducking_mode: "Mute".into(),
            duck_ratio: 0.15,
            duck_fade_ms: 300,
            excluded_processes: Vec::new(),
            require_background_audio: true,
            background_audio_device_pattern: String::new(),
            only_duck_active_sessions: true,
            idle_poll_interval_ms: 300,
            active_poll_interval_ms: 30,
            trace_enabled: false,
        }
    }
}

impl DuckAppSettings {
    pub fn default_profiles() -> Vec<TargetProfile> {
        vec![
            TargetProfile {
                id: "beeper".into(),
                display_name: "Beeper".into(),
                target_process: "beeper".into(),
                duration_threshold_ms: 452,
                peak_threshold: 0.01,
                enabled: true,
            },
            TargetProfile {
                id: "discord".into(),
                display_name: "Discord".into(),
                target_process: "Discord".into(),
                duration_threshold_ms: 1000,
                peak_threshold: 0.01,
                enabled: true,
            },
        ]
    }

    pub fn to_engine_settings(&self, profile: &TargetProfile) -> DuckingSettings {
        DuckingSettings {
            target_process: profile.target_process.clone(),
            duration_threshold_ms: profile.duration_threshold_ms,
            peak_threshold: profile.peak_threshold,
            enabled: self.enabled && profile.enabled,
            hang_time_ms: self.hang_time_ms,
            ducking_mode: self.ducking_mode.clone(),
            duck_ratio: self.duck_ratio,
            duck_fade_ms: self.duck_fade_ms,
            excluded_processes: self.excluded_processes.clone(),
            require_background_audio: self.require_background_audio,
            background_audio_device_pattern: self.background_audio_device_pattern.clone(),
            only_duck_active_sessions: self.only_duck_active_sessions,
            idle_poll_interval_ms: self.idle_poll_interval_ms,
            active_poll_interval_ms: self.active_poll_interval_ms,
        }
    }

    pub fn apply_calibration(profile: &mut TargetProfile, calibration: &CalibrationData) {
        profile.target_process = calibration.target_process.clone();
        profile.peak_threshold = calibration.peak_threshold;

        profile.duration_threshold_ms = if calibration.events.is_empty() {
            calibration.suggested_threshold_ms
        } else {
            let durations: Vec<f64> = calibration.events.iter().map(|e| e.duration_ms).collect();
            stats::compute(&durations, calibration.headroom_ms).suggested_threshold_ms
        };
    }

    pub fn load_calibrations_from_disk(&mut self) {
        for profile in &mut self.profiles {
            if let Some(calibration) = store::load_calibration(&paths::calibration_path_for_profile(&profile.id)) {
                Self::apply_calibration(profile, &calibration);
            }
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CalibrationData {
    pub target_process: String,
    pub peak_threshold: f32,
    pub headroom_ms: i32,
    pub suggested_threshold_ms: i32,
    pub max_duration_ms: i32,
    pub min_duration_ms: i32,
    pub average_duration_ms: f64,
    pub p95_duration_ms: f64,
    pub event_count: i32,
    pub exported_at_utc: DateTime<Utc>,
    pub events: Vec<CalibrationEventRecord>,
}

impl Default for CalibrationData {
    fn default() -> Self {
        Self {
            target_process: "beeper".into(),
            peak_threshold: 0.01,
            headroom_ms: 150,
            suggested_threshold_ms: 0,
            max_duration_ms: 0,
            min_duration_ms: 0,
            average_duration_ms: 0.0,
            p95_duration_ms: 0.0,
            event_count: 0,
            exported_at_utc: Utc::now(),
            events: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CalibrationEventRecord {
    pub start_utc: DateTime<Utc>,
    pub end_utc: DateTime<Utc>,
    pub duration_ms: f64,
    pub peak_max: f32,
}
