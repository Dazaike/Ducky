use std::sync::{Arc, Mutex, MutexGuard};

use super::fader::{FadeTarget, Fader};
use super::sessions::{self, SessionInfo};
use crate::config::DuckingSettings;

#[derive(Clone, Debug)]
pub struct SavedSessionState {
    pub process_name: String,
    pub session_id: String,
    pub device_id: String,
    pub process_id: u32,
    pub was_muted: bool,
    pub volume: f32,
}

#[derive(Default)]
struct State {
    saved: Vec<SavedSessionState>,
    is_ducked: bool,
    restore_in_progress: bool,
    active_settings: Option<DuckingSettings>,
}

impl State {
    fn clear(&mut self) {
        self.saved.clear();
        self.is_ducked = false;
        self.restore_in_progress = false;
        self.active_settings = None;
    }
}

/// Mutes or fades other apps' sessions and restores them afterwards.
#[derive(Default)]
pub struct DuckingController {
    state: Arc<Mutex<State>>,
    fader: Fader,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

impl DuckingController {
    pub fn is_ducked(&self) -> bool {
        lock(&self.state).is_ducked
    }

    pub fn force_restore(&self, settings: &DuckingSettings, self_pid: u32) {
        self.fader.cancel();
        let to_restore = {
            let mut state = lock(&self.state);
            let saved = std::mem::take(&mut state.saved);
            state.clear();
            saved
        };
        restore_instant(&to_restore);
        self.emergency_unmute_all(&settings.target_process, self_pid, settings);
    }

    pub fn emergency_unmute_all(&self, target_process: &str, self_pid: u32, settings: &DuckingSettings) {
        self.fader.cancel();
        lock(&self.state).clear();

        let target = sessions::normalize_process_name(target_process);
        let excluded = sessions::normalized_excluded(settings);
        for info in sessions::render_sessions() {
            if !sessions::is_skipped_for_ducking(&info, target, self_pid, &excluded) {
                let _ = unsafe { info.volume.SetMute(false, std::ptr::null()) };
            }
        }
    }

    pub fn apply_ducking(&self, target_process: &str, self_pid: u32, settings: &DuckingSettings) {
        {
            let mut state = lock(&self.state);
            if state.is_ducked && !state.restore_in_progress {
                return;
            }
            self.fader.cancel();
            state.restore_in_progress = false;
            state.saved.clear();
            state.active_settings = Some(settings.clone());
        }

        let duck_mode = settings.is_duck_mode();
        let target = sessions::normalize_process_name(target_process);
        let excluded = sessions::normalized_excluded(settings);

        let candidates = if settings.require_background_audio {
            sessions::sessions_on_devices(&settings.background_audio_device_pattern)
        } else {
            sessions::render_sessions()
        };

        let mut saved = Vec::new();
        let mut fade_targets = Vec::new();

        for info in candidates {
            if sessions::is_skipped_for_ducking(&info, target, self_pid, &excluded) {
                continue;
            }
            if settings.only_duck_active_sessions && !sessions::should_duck_session(&info, settings.peak_threshold) {
                continue;
            }

            // The session may have ended before we could read it.
            let Ok(volume) = (unsafe { info.volume.GetMasterVolume() }) else { continue };
            let Ok(muted) = (unsafe { info.volume.GetMute() }) else { continue };
            let was_muted = muted.as_bool();

            saved.push(SavedSessionState {
                process_name: info.process_name.clone(),
                session_id: info.session_id.clone(),
                device_id: info.device_id.clone(),
                process_id: info.process_id,
                was_muted,
                volume,
            });

            if duck_mode {
                let duck_volume = (volume * settings.duck_ratio).clamp(0.0, 1.0);
                fade_targets.push(FadeTarget { volume: info.volume.clone(), from: volume, to: duck_volume, restore_mute: was_muted });
            } else {
                let _ = unsafe { info.volume.SetMute(true, std::ptr::null()) };
            }
        }

        {
            let mut state = lock(&self.state);
            if saved.is_empty() {
                state.is_ducked = false;
                return;
            }
            state.saved = saved;
            state.is_ducked = true;
        }

        if duck_mode {
            self.fader.fade(fade_targets, settings.duck_fade_ms, None);
        }
    }

    pub fn restore_all(&self) {
        let (to_restore, settings) = {
            let mut state = lock(&self.state);
            if !state.is_ducked {
                return;
            }
            state.restore_in_progress = true;
            (state.saved.clone(), state.active_settings.clone())
        };

        let fade_ms = settings.as_ref().filter(|s| s.is_duck_mode()).map_or(0, |s| s.duck_fade_ms);
        if fade_ms <= 0 {
            self.fader.cancel();
            restore_instant(&to_restore);
            lock(&self.state).clear();
            return;
        }

        let current = sessions::render_sessions();
        let mut fade_targets = Vec::new();
        for saved in &to_restore {
            let Some(session) = find_best_match(&current, saved).or_else(|| find_loose_match(&current, saved)) else {
                continue;
            };
            if let Ok(now) = unsafe { session.volume.GetMasterVolume() } {
                fade_targets.push(FadeTarget {
                    volume: session.volume.clone(),
                    from: now,
                    to: saved.volume,
                    restore_mute: saved.was_muted,
                });
            }
        }

        let state = self.state.clone();
        self.fader.fade(fade_targets, fade_ms, Some(Box::new(move || lock(&state).clear())));
    }
}

fn restore_instant(to_restore: &[SavedSessionState]) {
    if to_restore.is_empty() {
        return;
    }
    let current = sessions::render_sessions();
    for saved in to_restore {
        let Some(session) = find_best_match(&current, saved).or_else(|| find_loose_match(&current, saved)) else {
            continue;
        };
        // Best-effort: the session may no longer exist.
        unsafe {
            let _ = session.volume.SetMasterVolume(saved.volume, std::ptr::null());
            let _ = session.volume.SetMute(saved.was_muted, std::ptr::null());
        }
    }
}

fn find_best_match<'a>(sessions: &'a [SessionInfo], saved: &SavedSessionState) -> Option<&'a SessionInfo> {
    let mut candidate = None;
    for session in sessions {
        let same_device = session.device_id.eq_ignore_ascii_case(&saved.device_id);
        if !saved.session_id.is_empty() && same_device && session.session_id.eq_ignore_ascii_case(&saved.session_id) {
            return Some(session);
        }
        if candidate.is_none()
            && same_device
            && (session.process_id == saved.process_id || session.process_name.eq_ignore_ascii_case(&saved.process_name))
        {
            candidate = Some(session);
        }
    }
    candidate
}

fn find_loose_match<'a>(sessions: &'a [SessionInfo], saved: &SavedSessionState) -> Option<&'a SessionInfo> {
    sessions
        .iter()
        .find(|s| s.process_id == saved.process_id)
        .or_else(|| {
            sessions
                .iter()
                .find(|s| !saved.process_name.is_empty() && s.process_name.eq_ignore_ascii_case(&saved.process_name))
        })
}
