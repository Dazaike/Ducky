//! Best-effort diagnostic trace log and crash log under `%AppData%\Ducky`.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::paths;

static ENABLED: AtomicBool = AtomicBool::new(false);
static FILE_LOCK: Mutex<()> = Mutex::new(());

fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

fn append(path: &Path, text: &str) {
    let _guard = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

pub fn trace_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn set_trace_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    if enabled {
        trace("trace", "Diagnostic logging enabled");
    }
}

pub fn trace(source: &str, message: &str) {
    if !trace_enabled() {
        return;
    }
    append(&paths::trace_log_path(), &format!("{} [{source}] {message}\n", stamp()));
}

pub fn trace_snapshot(source: &str, target: &str, peak: f32, available: bool, extra: &str) {
    if !trace_enabled() {
        return;
    }
    let suffix = if extra.is_empty() { String::new() } else { format!(" | {extra}") };
    trace(source, &format!("target={target} peak={peak:.4} available={available}{suffix}"));
}

pub fn crash(text: &str) {
    append(&paths::crash_log_path(), &format!("{}\n{text}\n---\n", stamp()));
}

/// Routes panics into `crash.log` before the process aborts.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        crash(&format!("panic in thread {:?}: {info}", thread.name().unwrap_or("?")));
    }));
}
