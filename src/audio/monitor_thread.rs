use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::com;
use super::monitor::{notifier, MonitorEvent, PeakMonitor};
use super::sessions;
use super::watcher::WatchEvent;

const STATUS_INTERVAL: Duration = Duration::from_millis(200);

/// Live view of the monitored app, refreshed by the monitor thread.
#[derive(Clone, Debug, Default)]
pub struct TargetStatus {
    pub session_pids: Vec<u32>,
    pub running_processes: usize,
    pub available: bool,
    pub peak: f32,
}

enum Msg {
    Watch(WatchEvent),
    SetTarget(String),
    Stop,
}

/// A [`PeakMonitor`] on its own COM thread, reporting events through a callback (calibration tool).
pub struct MonitorThread {
    tx: Sender<Msg>,
    status: Arc<Mutex<TargetStatus>>,
    thread: Option<JoinHandle<()>>,
}

impl MonitorThread {
    pub fn spawn(target: &str, on_event: impl Fn(MonitorEvent) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let status = Arc::new(Mutex::new(TargetStatus::default()));

        let watch_tx = tx.clone();
        let notify = notifier(move |event| {
            let _ = watch_tx.send(Msg::Watch(event));
        });

        let target = target.to_owned();
        let thread_status = status.clone();
        let thread = std::thread::Builder::new()
            .name("ducky-calibrate-monitor".into())
            .spawn(move || {
                com::ensure();
                let mut target = target;
                let mut monitor = PeakMonitor::new(&target, 0.01, notify);
                monitor.start();

                let mut next_tick = Instant::now();
                let mut next_status = Instant::now();
                loop {
                    let wait = next_tick.min(next_status).saturating_duration_since(Instant::now());
                    match rx.recv_timeout(wait) {
                        Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                        Ok(Msg::Watch(event)) => {
                            monitor.on_watch_event(event);
                            next_tick = Instant::now();
                        }
                        Ok(Msg::SetTarget(name)) => {
                            target = name;
                            monitor.set_target(&target);
                            next_tick = Instant::now();
                            next_status = Instant::now();
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                    }

                    let now = Instant::now();
                    if now >= next_tick {
                        let mut events = Vec::new();
                        monitor.poll(&mut events);
                        events.into_iter().for_each(&on_event);
                        next_tick = Instant::now() + monitor.next_interval();
                    }
                    if now >= next_status {
                        let (session_pids, running_processes, peak) = sessions::target_status(&target);
                        let available = !session_pids.is_empty() || running_processes > 0;
                        *thread_status.lock().unwrap_or_else(|e| e.into_inner()) =
                            TargetStatus { session_pids, running_processes, available, peak };
                        next_status = Instant::now() + STATUS_INTERVAL;
                    }
                }
            })
            .expect("failed to spawn monitor thread");

        Self { tx, status, thread: Some(thread) }
    }

    pub fn set_target(&self, target: &str) {
        let _ = self.tx.send(Msg::SetTarget(target.to_owned()));
    }

    pub fn status(&self) -> TargetStatus {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for MonitorThread {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
