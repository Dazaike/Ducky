use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, Utc};

use super::sessions;
use super::watcher::{Notify, SessionWatcher, WatchEvent};
use crate::log;

const START_CONSECUTIVE_POLLS: u32 = 2;
const END_DEBOUNCE: Duration = Duration::from_millis(100);
const WAKE_HOLD: Duration = Duration::from_secs(3);
const HEALTH_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub struct PlaybackEvent {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub duration_ms: f64,
    pub peak_max: f32,
}

impl fmt::Display for PlaybackEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}  {:.0} ms  peak {:.3}",
            self.start.with_timezone(&Local).format("%H:%M:%S%.3f"),
            self.duration_ms,
            self.peak_max
        )
    }
}

#[derive(Debug)]
pub enum MonitorEvent {
    Started,
    Completed(PlaybackEvent),
}

/// Detects sustained playback in the target app by polling its session peak meter.
///
/// Owned and driven by a single thread: call [`poll`](Self::poll) every
/// [`next_interval`](Self::next_interval) and on every [`WatchEvent`].
pub struct PeakMonitor {
    target: String,
    pub peak_threshold: f32,
    idle_interval: Duration,
    active_interval: Duration,
    fast_polling: bool,
    wake_until: Option<Instant>,
    watcher: SessionWatcher,
    last_health: Instant,

    is_playing: bool,
    consecutive_above: u32,
    silence_start: Option<Instant>,
    event_start: Instant,
    event_start_utc: DateTime<Utc>,
    event_peak_max: f32,

    target_available: bool,
    last_peak: f32,
}

impl PeakMonitor {
    pub fn new(target: &str, peak_threshold: f32, notify: Notify) -> Self {
        Self {
            target: target.to_owned(),
            peak_threshold,
            idle_interval: Duration::from_millis(300),
            active_interval: Duration::from_millis(30),
            fast_polling: false,
            wake_until: None,
            watcher: SessionWatcher::new(target, notify),
            last_health: Instant::now(),
            is_playing: false,
            consecutive_above: 0,
            silence_start: None,
            event_start: Instant::now(),
            event_start_utc: Utc::now(),
            event_peak_max: 0.0,
            target_available: false,
            last_peak: 0.0,
        }
    }

    pub fn start(&mut self) {
        self.watcher.resubscribe();
        self.last_health = Instant::now();
    }

    pub fn set_target(&mut self, target: &str) {
        self.target = target.to_owned();
        self.watcher.set_target(target);
    }

    pub fn set_poll_intervals(&mut self, idle_ms: i32, active_ms: i32) {
        self.idle_interval = Duration::from_millis(idle_ms.max(1) as u64);
        self.active_interval = Duration::from_millis(active_ms.max(1) as u64);
    }

    pub fn set_fast_polling(&mut self, enabled: bool) {
        self.fast_polling = enabled;
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing
    }

    pub fn target_available(&self) -> bool {
        self.target_available
    }

    pub fn last_peak(&self) -> f32 {
        self.last_peak
    }

    pub fn registered_session_handlers(&self) -> usize {
        self.watcher.registered_count()
    }

    pub fn current_event_start(&self) -> Option<Instant> {
        self.is_playing.then_some(self.event_start)
    }

    pub fn next_interval(&self) -> Duration {
        if self.fast_polling || self.is_playing {
            self.active_interval
        } else {
            self.idle_interval
        }
    }

    /// Session events fire before the peak meter rises, so hold fast polling open briefly.
    pub fn on_watch_event(&mut self, event: WatchEvent) {
        if self.watcher.handle(event) {
            self.wake_until = Some(Instant::now() + WAKE_HOLD);
            if !self.is_playing {
                self.fast_polling = true;
            }
        }
    }

    pub fn poll(&mut self, events: &mut Vec<MonitorEvent>) {
        let now = Instant::now();
        if now.duration_since(self.last_health) >= HEALTH_INTERVAL {
            self.last_health = now;
            self.watcher.resubscribe();
        }

        let snapshot = sessions::target_snapshot(&self.target);
        self.target_available = snapshot.has_session || !sessions::find_all_process_ids(&self.target).is_empty();
        self.last_peak = snapshot.peak;

        if !self.target_available {
            log::trace(&self.target, "Poll: target unavailable");
            if self.is_playing {
                self.complete_event(now, events);
            }
            return;
        }

        let peak = snapshot.peak;
        if peak > self.peak_threshold {
            self.fast_polling = true;
            self.consecutive_above += 1;
            self.silence_start = None;

            if !self.is_playing && self.consecutive_above >= START_CONSECUTIVE_POLLS {
                self.is_playing = true;
                self.event_start = now;
                self.event_start_utc = Utc::now();
                self.event_peak_max = peak;
                log::trace(&self.target, &format!("Playback started peak={peak:.4}"));
                events.push(MonitorEvent::Started);
            } else if self.is_playing {
                self.event_peak_max = self.event_peak_max.max(peak);
            }
        } else {
            self.consecutive_above = 0;

            if self.is_playing {
                let silence_start = *self.silence_start.get_or_insert(now);
                if now.duration_since(silence_start) >= END_DEBOUNCE {
                    self.complete_event(now, events);
                }
            } else if self.fast_polling && !self.wake_active(now) {
                self.fast_polling = false;
            }
        }
    }

    fn wake_active(&self, now: Instant) -> bool {
        self.wake_until.is_some_and(|until| now < until)
    }

    fn complete_event(&mut self, now: Instant, events: &mut Vec<MonitorEvent>) {
        if !self.is_playing {
            return;
        }

        self.is_playing = false;
        self.consecutive_above = 0;
        self.silence_start = None;
        self.fast_polling = false;

        let duration_ms = now.duration_since(self.event_start).as_secs_f64() * 1000.0;
        let event = PlaybackEvent {
            start: self.event_start_utc,
            end: Utc::now(),
            duration_ms,
            peak_max: self.event_peak_max,
        };
        log::trace(
            &self.target,
            &format!("Playback completed duration={duration_ms:.0}ms peakMax={:.4}", self.event_peak_max),
        );
        events.push(MonitorEvent::Completed(event));
    }
}

/// Convenience for owners that forward watcher events into their own channel.
pub fn notifier(f: impl Fn(WatchEvent) + Send + Sync + 'static) -> Notify {
    Arc::new(f)
}
