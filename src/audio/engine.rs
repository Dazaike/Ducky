use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::com;
use super::coordinator::SharedDuckingCoordinator;
use super::monitor::{notifier, MonitorEvent, PeakMonitor};
use super::sessions;
use super::watcher::WatchEvent;
use crate::config::{DuckingSettings, TargetProfile};
use crate::log;

const DIAGNOSTIC_INTERVAL: Duration = Duration::from_secs(5);
const RESTORE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuckingState {
    Idle,
    Pending,
    Ducking,
}

impl std::fmt::Display for DuckingState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

pub type Coordinator = Arc<Mutex<SharedDuckingCoordinator>>;
pub type StateCallback = Arc<dyn Fn() + Send + Sync>;

enum Msg {
    Watch(WatchEvent),
    SetEnabled(bool),
    ForceRestore(Sender<()>),
    Snapshot,
    Stop,
}

/// Owner-side handle to a running per-profile engine thread.
pub struct EngineHandle {
    pub profile: TargetProfile,
    tx: Sender<Msg>,
    state: Arc<Mutex<DuckingState>>,
    thread: Option<JoinHandle<()>>,
}

impl EngineHandle {
    pub fn spawn(
        settings: DuckingSettings,
        profile: TargetProfile,
        coordinator: Coordinator,
        on_state_changed: StateCallback,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let state = Arc::new(Mutex::new(DuckingState::Idle));

        let watch_tx = tx.clone();
        let notify = notifier(move |event| {
            let _ = watch_tx.send(Msg::Watch(event));
        });

        let thread_state = state.clone();
        let thread = std::thread::Builder::new()
            .name(format!("ducky-engine-{}", profile.id))
            .spawn(move || {
                com::ensure();
                let mut engine = Engine::new(settings, coordinator, thread_state, on_state_changed, notify);
                engine.run(rx);
            })
            .expect("failed to spawn engine thread");

        Self { profile, tx, state, thread: Some(thread) }
    }

    pub fn state(&self) -> DuckingState {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.tx.send(Msg::SetEnabled(enabled));
    }

    pub fn write_diagnostic_snapshot(&self) {
        let _ = self.tx.send(Msg::Snapshot);
    }

    /// Releases any ducking this engine holds and waits for it to finish.
    pub fn force_restore(&self) {
        let (reply_tx, reply_rx) = mpsc::channel();
        if self.tx.send(Msg::ForceRestore(reply_tx)).is_ok() {
            let _ = reply_rx.recv_timeout(RESTORE_TIMEOUT);
        }
    }

    pub fn stop(mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Engine {
    settings: DuckingSettings,
    coordinator: Coordinator,
    monitor: PeakMonitor,
    shared_state: Arc<Mutex<DuckingState>>,
    on_state_changed: StateCallback,
    self_pid: u32,

    enabled: bool,
    state: DuckingState,
    pending_start: Option<Instant>,
    hang_start: Option<Instant>,
    acquired: bool,
    logged_pending_block: bool,
    last_diagnostic: Instant,
}

impl Engine {
    fn new(
        settings: DuckingSettings,
        coordinator: Coordinator,
        shared_state: Arc<Mutex<DuckingState>>,
        on_state_changed: StateCallback,
        notify: super::watcher::Notify,
    ) -> Self {
        let mut monitor = PeakMonitor::new(&settings.target_process, settings.peak_threshold, notify);
        monitor.set_poll_intervals(settings.idle_poll_interval_ms, settings.active_poll_interval_ms);
        Self {
            enabled: settings.enabled,
            settings,
            coordinator,
            monitor,
            shared_state,
            on_state_changed,
            self_pid: std::process::id(),
            state: DuckingState::Idle,
            pending_start: None,
            hang_start: None,
            acquired: false,
            logged_pending_block: false,
            last_diagnostic: Instant::now(),
        }
    }

    fn run(&mut self, rx: mpsc::Receiver<Msg>) {
        self.monitor.start();
        let mut next_tick = Instant::now();

        loop {
            let timeout = next_tick.saturating_duration_since(Instant::now());
            let mut tick_now = false;
            match rx.recv_timeout(timeout) {
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Msg::Watch(event)) => {
                    self.monitor.on_watch_event(event);
                    tick_now = true;
                }
                Ok(Msg::SetEnabled(enabled)) => {
                    self.enabled = enabled;
                    tick_now = true;
                }
                Ok(Msg::ForceRestore(reply)) => {
                    self.force_restore();
                    let _ = reply.send(());
                }
                Ok(Msg::Snapshot) => self.write_diagnostic_snapshot(),
                Err(RecvTimeoutError::Timeout) => tick_now = true,
            }

            if tick_now {
                self.tick();
                next_tick = Instant::now() + self.interval();
            }

            if log::trace_enabled() && self.last_diagnostic.elapsed() >= DIAGNOSTIC_INTERVAL {
                self.write_diagnostic_snapshot();
            }
        }

        self.force_restore();
    }

    fn interval(&self) -> Duration {
        if self.state == DuckingState::Idle {
            self.monitor.next_interval()
        } else {
            Duration::from_millis(self.settings.active_poll_interval_ms.max(1) as u64)
        }
    }

    fn tick(&mut self) {
        let mut events = Vec::new();
        self.monitor.poll(&mut events);
        for event in events {
            match event {
                MonitorEvent::Started => self.on_playback_started(),
                MonitorEvent::Completed(_) => self.on_playback_completed(),
            }
        }
        self.evaluate_state();
    }

    fn on_playback_started(&mut self) {
        if self.state == DuckingState::Ducking {
            return;
        }
        self.monitor.set_fast_polling(true);
        self.hang_start = None;
        self.logged_pending_block = false;
        self.pending_start = Some(self.monitor.current_event_start().unwrap_or_else(Instant::now));
        self.set_state(DuckingState::Pending);
    }

    fn on_playback_completed(&mut self) {
        match self.state {
            DuckingState::Pending => {
                self.pending_start = None;
                self.set_state(DuckingState::Idle);
            }
            DuckingState::Ducking => self.hang_start = Some(Instant::now()),
            DuckingState::Idle => {}
        }
    }

    fn reset_to_idle(&mut self) {
        self.release_background_audio();
        self.pending_start = None;
        self.hang_start = None;
        self.set_state(DuckingState::Idle);
    }

    fn evaluate_state(&mut self) {
        if !self.enabled || !self.monitor.target_available() {
            if self.state != DuckingState::Idle {
                self.reset_to_idle();
            }
            return;
        }

        let target = self.settings.target_process.clone();

        if self.state == DuckingState::Pending {
            if let Some(start) = self.pending_start {
                if self.monitor.is_playing() {
                    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                    if elapsed_ms >= f64::from(self.settings.duration_threshold_ms) {
                        let has_background = sessions::has_active_background_audio(&self.settings, &target, self.self_pid);
                        if !has_background {
                            self.log_pending_block(&target, format!(
                                "Pending blocked at {elapsed_ms:.0}ms: no background audio on '{}'",
                                self.settings.background_audio_device_pattern
                            ));
                        } else if !self.acquire_background_audio() {
                            self.log_pending_block(&target, format!(
                                "Pending blocked at {elapsed_ms:.0}ms: could not mute background sessions"
                            ));
                        } else {
                            self.set_state(DuckingState::Ducking);
                        }
                    }
                } else {
                    log::trace(&target, "Pending cancelled: peak monitor no longer playing");
                    self.pending_start = None;
                    self.set_state(DuckingState::Idle);
                }
            }
        }

        if self.state == DuckingState::Ducking {
            if self.settings.require_background_audio
                && !self.monitor.is_playing()
                && !sessions::has_active_background_audio(&self.settings, &target, self.self_pid)
            {
                self.hang_start = None;
                self.reset_to_idle();
                return;
            }

            if self.monitor.is_playing() {
                self.hang_start = None;
            } else {
                let hang_start = *self.hang_start.get_or_insert_with(Instant::now);
                if hang_start.elapsed().as_secs_f64() * 1000.0 >= f64::from(self.settings.hang_time_ms) {
                    self.reset_to_idle();
                }
            }
        }
    }

    fn log_pending_block(&mut self, target: &str, message: String) {
        if !self.logged_pending_block {
            self.logged_pending_block = true;
            log::trace(target, &message);
        }
    }

    fn acquire_background_audio(&mut self) -> bool {
        if self.acquired {
            return true;
        }
        let mut coordinator = self.coordinator.lock().unwrap_or_else(|e| e.into_inner());
        self.acquired = coordinator.try_acquire(&self.settings, self.self_pid);
        self.acquired
    }

    fn release_background_audio(&mut self) {
        if !self.acquired {
            return;
        }
        self.coordinator.lock().unwrap_or_else(|e| e.into_inner()).release();
        self.acquired = false;
    }

    fn force_restore(&mut self) {
        self.reset_to_idle();
    }

    fn set_state(&mut self, state: DuckingState) {
        if self.state == state {
            return;
        }
        self.state = state;
        *self.shared_state.lock().unwrap_or_else(|e| e.into_inner()) = state;

        log::trace(&self.settings.target_process, &format!("State -> {state}"));
        if state == DuckingState::Idle {
            self.monitor.set_fast_polling(false);
        }
        (self.on_state_changed)();
    }

    fn write_diagnostic_snapshot(&mut self) {
        self.last_diagnostic = Instant::now();
        let snapshot = sessions::target_snapshot(&self.settings.target_process);
        let available = snapshot.has_session || !sessions::find_all_process_ids(&self.settings.target_process).is_empty();
        log::trace_snapshot(
            &self.settings.target_process,
            &self.settings.target_process,
            snapshot.peak,
            available,
            &format!(
                "eventHandlers={} state={} playing={}",
                self.monitor.registered_session_handlers(),
                self.state,
                self.monitor.is_playing()
            ),
        );
    }
}
