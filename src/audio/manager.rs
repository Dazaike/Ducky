use std::sync::{Arc, Mutex};

use super::com;
use super::coordinator::SharedDuckingCoordinator;
use super::engine::{Coordinator, DuckingState, EngineHandle, StateCallback};
use crate::config::{DuckAppSettings, TargetProfile};
use crate::log;

/// Runs one engine thread per enabled profile, all sharing one ducking coordinator.
///
/// Safe to call from the UI thread: nothing here touches WASAPI objects on the caller's thread.
pub struct DuckingEngineManager {
    settings: DuckAppSettings,
    coordinator: Coordinator,
    engines: Vec<EngineHandle>,
    on_state_changed: StateCallback,
    started: bool,
}

impl DuckingEngineManager {
    pub fn new(settings: DuckAppSettings, on_state_changed: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            settings,
            coordinator: Arc::new(Mutex::new(SharedDuckingCoordinator::default())),
            engines: Vec::new(),
            on_state_changed: Arc::new(on_state_changed),
            started: false,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.settings.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.settings.enabled = enabled;
        for engine in &self.engines {
            engine.set_enabled(enabled && engine.profile.enabled);
        }
    }

    pub fn set_trace_enabled(&mut self, enabled: bool) {
        self.settings.trace_enabled = enabled;
        log::set_trace_enabled(enabled);
        if enabled {
            self.write_diagnostic_snapshots();
        }
    }

    pub fn write_diagnostic_snapshots(&self) {
        for engine in &self.engines {
            engine.write_diagnostic_snapshot();
        }
    }

    pub fn states(&self) -> Vec<(TargetProfile, DuckingState)> {
        self.engines.iter().map(|e| (e.profile.clone(), e.state())).collect()
    }

    pub fn update_settings(&mut self, settings: &DuckAppSettings) {
        self.stop_engines();
        self.settings = settings.clone();
        self.restore_coordinator();
        if self.started {
            self.spawn_engines();
        }
    }

    pub fn force_restore_all(&self) {
        for engine in &self.engines {
            engine.force_restore();
        }
        self.restore_coordinator();
    }

    pub fn start(&mut self) {
        if self.started {
            return;
        }
        self.restore_coordinator();
        self.spawn_engines();
        self.started = true;
    }

    pub fn stop(&mut self) {
        self.force_restore_all();
        self.stop_engines();
        self.started = false;
    }

    fn stop_engines(&mut self) {
        for engine in self.engines.drain(..) {
            engine.stop();
        }
    }

    fn spawn_engines(&mut self) {
        for profile in self.settings.profiles.iter().filter(|p| p.enabled) {
            self.engines.push(EngineHandle::spawn(
                self.settings.to_engine_settings(profile),
                profile.clone(),
                self.coordinator.clone(),
                self.on_state_changed.clone(),
            ));
        }
    }

    fn restore_coordinator(&self) {
        let Some(profile) = self.settings.profiles.first() else { return };
        let settings = self.settings.to_engine_settings(profile);
        let coordinator = self.coordinator.clone();
        let self_pid = std::process::id();
        com::on_mta_thread(move || {
            coordinator.lock().unwrap_or_else(|e| e.into_inner()).force_restore_all(&settings, self_pid);
        });
    }
}

impl Drop for DuckingEngineManager {
    fn drop(&mut self) {
        if self.started {
            self.stop();
        }
    }
}
