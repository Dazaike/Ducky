mod com;
mod controller;
mod coordinator;
mod engine;
mod fader;
mod manager;
mod media_key;
mod monitor;
mod monitor_thread;
pub mod sessions;
mod watcher;

pub use controller::{DuckingController, SavedSessionState};
pub use coordinator::SharedDuckingCoordinator;
pub use engine::{DuckingState, EngineHandle};
pub use manager::DuckingEngineManager;
pub use monitor::{MonitorEvent, PeakMonitor, PlaybackEvent};
pub use monitor_thread::{MonitorThread, TargetStatus};
pub use watcher::WatchEvent;

/// Runs `f` on a fresh COM-initialised (MTA) thread so UI threads never touch WASAPI objects.
pub use com::on_mta_thread;
