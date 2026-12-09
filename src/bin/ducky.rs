#![windows_subsystem = "windows"]

use ducky_core::{log, ui};

fn main() {
    log::install_panic_hook();
    if let Err(e) = ui::tray::run() {
        log::crash(&format!("tray application failed: {e}"));
        std::process::exit(1);
    }
}
