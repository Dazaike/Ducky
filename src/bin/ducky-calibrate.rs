#![windows_subsystem = "windows"]

use ducky_core::{log, ui};

fn main() {
    log::install_panic_hook();
    let initial_target = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    if let Err(e) = ui::calibrate::run(initial_target) {
        log::crash(&format!("calibration tool failed: {e}"));
        std::process::exit(1);
    }
}
