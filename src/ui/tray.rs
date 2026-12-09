use std::cell::RefCell;
use std::rc::{Rc, Weak};

use native_windows_gui as nwg;

use super::common;
use super::settings::SettingsWindow;
use crate::audio::{DuckingEngineManager, DuckingState};
use crate::config::DuckAppSettings;
use crate::{log, paths, store, APP_NAME};

#[derive(Default)]
struct TrayApp {
    window: nwg::MessageWindow,
    notice: nwg::Notice,
    tray: nwg::TrayNotification,
    menu: nwg::Menu,
    enabled_item: nwg::MenuItem,
    state_item: nwg::MenuItem,
    trace_item: nwg::MenuItem,
    separator_top: nwg::MenuSeparator,
    open_log_item: nwg::MenuItem,
    snapshot_item: nwg::MenuItem,
    settings_item: nwg::MenuItem,
    import_item: nwg::MenuItem,
    restore_item: nwg::MenuItem,
    separator_bottom: nwg::MenuSeparator,
    exit_item: nwg::MenuItem,

    icon: Option<nwg::Icon>,
    settings: RefCell<DuckAppSettings>,
    manager: RefCell<Option<DuckingEngineManager>>,
    settings_window: RefCell<Option<Rc<SettingsWindow>>>,
    handler: RefCell<Option<nwg::EventHandler>>,
}

fn menu_item(parent: &nwg::Menu, out: &mut nwg::MenuItem, text: &str) -> Result<(), nwg::NwgError> {
    nwg::MenuItem::builder().text(text).parent(parent).build(out)
}

/// Runs the tray application until the user chooses Exit.
pub fn run() -> Result<(), nwg::NwgError> {
    common::init()?;

    let mut app = TrayApp { icon: common::load_icon(), ..Default::default() };
    let settings = store::load_app_settings();

    nwg::MessageWindow::builder().build(&mut app.window)?;
    nwg::Notice::builder().parent(&app.window).build(&mut app.notice)?;

    nwg::TrayNotification::builder()
        .parent(&app.window)
        .icon(app.icon.as_ref())
        .tip(Some(APP_NAME))
        .build(&mut app.tray)?;
    nwg::Menu::builder().popup(true).parent(&app.window).build(&mut app.menu)?;

    menu_item(&app.menu, &mut app.enabled_item, "Enabled")?;
    menu_item(&app.menu, &mut app.state_item, "State: Idle")?;
    menu_item(&app.menu, &mut app.trace_item, "Diagnostic logging")?;
    nwg::MenuSeparator::builder().parent(&app.menu).build(&mut app.separator_top)?;
    menu_item(&app.menu, &mut app.open_log_item, "Open trace log...")?;
    menu_item(&app.menu, &mut app.snapshot_item, "Log snapshot now")?;
    menu_item(&app.menu, &mut app.settings_item, "Settings...")?;
    menu_item(&app.menu, &mut app.import_item, "Import calibration...")?;
    menu_item(&app.menu, &mut app.restore_item, "Restore audio now")?;
    nwg::MenuSeparator::builder().parent(&app.menu).build(&mut app.separator_bottom)?;
    menu_item(&app.menu, &mut app.exit_item, "Exit")?;

    app.state_item.set_enabled(false);
    app.enabled_item.set_checked(settings.enabled);
    app.trace_item.set_checked(settings.trace_enabled);

    let sender = app.notice.sender();
    let mut manager = DuckingEngineManager::new(settings.clone(), move || sender.notice());
    manager.set_trace_enabled(settings.trace_enabled);
    manager.start();

    *app.settings.get_mut() = settings;
    *app.manager.get_mut() = Some(manager);

    let app = Rc::new(app);
    app.update_tray_text();

    let weak = Rc::downgrade(&app);
    let handler = nwg::full_bind_event_handler(&app.window.handle, move |event, _data, handle| {
        use nwg::Event as E;
        let Some(app) = weak.upgrade() else { return };
        match event {
            E::OnContextMenu if handle == app.tray.handle => {
                let (x, y) = nwg::GlobalCursor::position();
                app.menu.popup(x, y);
            }
            E::OnNotice if handle == app.notice.handle => app.update_tray_text(),
            E::OnMenuItemSelected => app.on_menu(&handle, &weak),
            _ => {}
        }
    });
    *app.handler.borrow_mut() = Some(handler);

    nwg::dispatch_thread_events();

    if let Some(handler) = app.handler.borrow_mut().take() {
        nwg::unbind_event_handler(&handler);
    }
    Ok(())
}

impl TrayApp {
    fn on_menu(&self, handle: &nwg::ControlHandle, weak: &Weak<TrayApp>) {
        if *handle == self.enabled_item.handle {
            self.toggle_enabled();
        } else if *handle == self.trace_item.handle {
            self.toggle_trace();
        } else if *handle == self.open_log_item.handle {
            self.open_trace_log();
        } else if *handle == self.snapshot_item.handle {
            self.log_snapshot();
        } else if *handle == self.settings_item.handle {
            self.open_settings(weak.clone());
        } else if *handle == self.import_item.handle {
            self.import_calibration();
        } else if *handle == self.restore_item.handle {
            self.with_manager(|m| m.force_restore_all());
            self.update_tray_text();
        } else if *handle == self.exit_item.handle {
            self.exit();
        }
    }

    fn with_manager<R>(&self, f: impl FnOnce(&mut DuckingEngineManager) -> R) -> Option<R> {
        self.manager.borrow_mut().as_mut().map(f)
    }

    fn save_settings(&self) {
        if let Err(e) = store::save_app_settings(&self.settings.borrow()) {
            log::crash(&format!("failed to save settings: {e}"));
        }
    }

    fn toggle_enabled(&self) {
        let enabled = !self.settings.borrow().enabled;
        self.settings.borrow_mut().enabled = enabled;
        self.with_manager(|m| m.set_enabled(enabled));
        self.enabled_item.set_checked(enabled);
        self.save_settings();
        self.update_tray_text();
    }

    fn set_trace(&self, enabled: bool) {
        self.settings.borrow_mut().trace_enabled = enabled;
        self.trace_item.set_checked(enabled);
        self.with_manager(|m| m.set_trace_enabled(enabled));
        self.save_settings();
    }

    fn toggle_trace(&self) {
        let enabled = !self.settings.borrow().trace_enabled;
        self.set_trace(enabled);
        if enabled {
            common::info(
                &self.window,
                "Trace logging",
                &format!("Diagnostic logging enabled.\n\nLog file:\n{}", paths::trace_log_path().display()),
            );
        }
    }

    fn open_trace_log(&self) {
        let path = paths::trace_log_path();
        if !path.exists() {
            common::info(
                &self.window,
                "Trace log",
                &format!("No log file yet.\n\nEnable Diagnostic logging first.\n\n{}", path.display()),
            );
        } else if !common::open_path(&path) {
            common::error(&self.window, "Trace log", "Could not open the log file.");
        }
    }

    fn log_snapshot(&self) {
        if !self.settings.borrow().trace_enabled {
            self.set_trace(true);
        }
        self.with_manager(|m| m.write_diagnostic_snapshots());
        common::info(&self.window, "Trace log", &format!("Snapshot written to:\n{}", paths::trace_log_path().display()));
    }

    fn open_settings(&self, weak: Weak<TrayApp>) {
        if let Some(existing) = self.settings_window.borrow().as_ref() {
            existing.focus();
            return;
        }

        let on_ok = {
            let weak = weak.clone();
            move |settings: DuckAppSettings| {
                if let Some(app) = weak.upgrade() {
                    app.apply_settings(settings);
                }
            }
        };
        let on_closed = move || {
            if let Some(app) = weak.upgrade() {
                // The window handler still holds an `Rc` for this call, so the actual drop is deferred until it returns.
                app.settings_window.borrow_mut().take();
            }
        };

        let current = self.settings.borrow().clone();
        match SettingsWindow::open(&current, self.icon.as_ref(), on_ok, on_closed) {
            Ok(window) => *self.settings_window.borrow_mut() = Some(window),
            Err(e) => common::error(&self.window, "Settings", &format!("Could not open settings: {e}")),
        }
    }

    fn apply_settings(&self, settings: DuckAppSettings) {
        *self.settings.borrow_mut() = settings.clone();
        self.save_settings();
        self.with_manager(|m| m.update_settings(&settings));
        self.enabled_item.set_checked(settings.enabled);
        self.update_tray_text();
    }

    fn import_calibration(&self) {
        let mut dialog = nwg::FileDialog::default();
        let _ = std::fs::create_dir_all(paths::calibration_dir());
        let built = nwg::FileDialog::builder()
            .title("Import calibration.json")
            .action(nwg::FileDialogAction::Open)
            .filters("Calibration JSON(*.json)|All files(*.*)")
            .default_folder(paths::calibration_dir().to_string_lossy().to_string())
            .build(&mut dialog);
        if built.is_err() || !dialog.run(Some(&self.window)) {
            return;
        }
        let Ok(file) = dialog.get_selected_item() else { return };

        let Some(mut calibration) = store::load_calibration(std::path::Path::new(&file)) else {
            common::error(&self.window, "Import failed", "Could not read calibration file.");
            return;
        };

        let mut settings = self.settings.borrow().clone();
        let index = settings
            .profiles
            .iter()
            .position(|p| {
                p.target_process.eq_ignore_ascii_case(&calibration.target_process)
                    || p.id.eq_ignore_ascii_case(&calibration.target_process)
            })
            .or(if settings.profiles.is_empty() { None } else { Some(0) });
        let Some(index) = index else {
            common::error(&self.window, "Import failed", "No profile found to apply calibration to.");
            return;
        };

        DuckAppSettings::apply_calibration(&mut settings.profiles[index], &calibration);
        let profile = settings.profiles[index].clone();
        if let Err(e) = store::save_calibration_for_profile(&mut calibration, &profile.id) {
            log::crash(&format!("failed to save calibration: {e}"));
        }
        self.apply_settings(settings);

        common::info(
            &self.window,
            "Calibration imported",
            &format!(
                "Imported calibration for {}.\nDurationThresholdMs set to {}.",
                profile.display_name, calibration.suggested_threshold_ms
            ),
        );
    }

    fn update_tray_text(&self) {
        let enabled = if self.settings.borrow().enabled { "On" } else { "Off" };
        let states = self.with_manager(|m| m.states()).unwrap_or_default();
        let active: Vec<String> = states
            .iter()
            .filter(|(_, state)| *state != DuckingState::Idle)
            .map(|(profile, state)| format!("{}: {state}", profile.display_name))
            .collect();
        let text = if active.is_empty() { "Idle".to_owned() } else { active.join(", ") };

        common::set_disabled_menu_text(&self.state_item, &format!("State: {text}"));
        self.tray.set_tip(&format!("{APP_NAME} ({enabled}) \u{2014} {text}"));
    }

    fn exit(&self) {
        if let Some(mut manager) = self.manager.borrow_mut().take() {
            manager.stop();
        }
        self.tray.set_visibility(false);
        nwg::stop_thread_dispatch();
    }
}
