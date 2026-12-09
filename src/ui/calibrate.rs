use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use native_windows_gui as nwg;

use super::common::{self, int_value};
use crate::audio::{MonitorEvent, MonitorThread, PlaybackEvent};
use crate::config::{CalibrationData, CalibrationEventRecord, DuckAppSettings};
use crate::{paths, stats, store, APP_NAME, CALIBRATE_APP_NAME};

const MAX_EVENTS: usize = 200;
const TARGETS: [&str; 2] = ["beeper", "Discord"];
const SIZE: (i32, i32) = (720, 600);

#[derive(Default)]
struct CalibrateApp {
    window: nwg::Window,
    tray: nwg::TrayNotification,
    tray_menu: nwg::Menu,
    show_item: nwg::MenuItem,
    exit_item: nwg::MenuItem,
    notice: nwg::Notice,
    timer: nwg::AnimationTimer,

    target_label: nwg::Label,
    target_selector: nwg::ComboBox<&'static str>,
    profile_label: nwg::Label,
    profile_id: nwg::TextInput,
    status_label: nwg::Label,
    stats_label: nwg::Label,
    suggested_label: nwg::Label,
    headroom_label: nwg::Label,
    headroom: nwg::NumberSelect,
    event_list: nwg::ListBox<String>,
    export_button: nwg::Button,
    clear_button: nwg::Button,
    list_font: nwg::Font,

    icon: Option<nwg::Icon>,
    target: RefCell<String>,
    events: RefCell<Vec<PlaybackEvent>>,
    shown_headroom: Cell<i32>,
    pending: Arc<Mutex<Vec<PlaybackEvent>>>,
    monitor: RefCell<Option<MonitorThread>>,
    handler: RefCell<Option<nwg::EventHandler>>,
}

/// Runs the calibration tool until the user chooses Exit from the tray menu.
pub fn run(initial_target: Option<String>) -> Result<(), nwg::NwgError> {
    common::init()?;

    let mut app = CalibrateApp { icon: common::load_icon(), ..Default::default() };

    nwg::Window::builder()
        .flags(nwg::WindowFlags::WINDOW | nwg::WindowFlags::VISIBLE)
        .size(SIZE)
        .position(common::center_position(SIZE))
        .title(&format!("{APP_NAME} \u{2014} Calibrate"))
        .icon(app.icon.as_ref())
        .build(&mut app.window)?;

    nwg::Notice::builder().parent(&app.window).build(&mut app.notice)?;
    nwg::AnimationTimer::builder()
        .parent(&app.window)
        .interval(Duration::from_millis(200))
        .lifetime(None)
        .active(true)
        .build(&mut app.timer)?;

    nwg::TrayNotification::builder()
        .parent(&app.window)
        .icon(app.icon.as_ref())
        .tip(Some(CALIBRATE_APP_NAME))
        .build(&mut app.tray)?;
    nwg::Menu::builder().popup(true).parent(&app.window).build(&mut app.tray_menu)?;
    nwg::MenuItem::builder().text("Show Window").parent(&app.tray_menu).build(&mut app.show_item)?;
    nwg::MenuItem::builder().text("Exit").parent(&app.tray_menu).build(&mut app.exit_item)?;

    let initial_index = initial_target
        .as_deref()
        .and_then(|t| TARGETS.iter().position(|known| known.eq_ignore_ascii_case(t)))
        .unwrap_or(0);

    nwg::Label::builder().parent(&app.window).text("Target app:").position((8, 12)).size((80, 22)).build(&mut app.target_label)?;
    nwg::ComboBox::builder()
        .parent(&app.window)
        .position((100, 8))
        .size((200, 26))
        .collection(TARGETS.to_vec())
        .selected_index(Some(initial_index))
        .build(&mut app.target_selector)?;
    nwg::Label::builder().parent(&app.window).text("Profile id:").position((8, 44)).size((80, 22)).build(&mut app.profile_label)?;
    nwg::TextInput::builder()
        .parent(&app.window)
        .position((100, 40))
        .size((200, 26))
        .text(TARGETS[initial_index])
        .build(&mut app.profile_id)?;

    nwg::Label::builder()
        .parent(&app.window)
        .text("Select a target app...")
        .position((8, 76))
        .size((SIZE.0 - 16, 22))
        .build(&mut app.status_label)?;
    nwg::Label::builder()
        .parent(&app.window)
        .text("No events recorded yet.")
        .position((8, 104))
        .size((SIZE.0 - 16, 44))
        .build(&mut app.stats_label)?;
    nwg::Label::builder()
        .parent(&app.window)
        .text("Suggested threshold: \u{2014}")
        .position((8, 152))
        .size((SIZE.0 - 16, 22))
        .build(&mut app.suggested_label)?;

    nwg::Label::builder().parent(&app.window).text("Headroom (ms):").position((8, 184)).size((110, 22)).build(&mut app.headroom_label)?;
    nwg::NumberSelect::builder()
        .parent(&app.window)
        .position((124, 180))
        .size((90, 26))
        .value_int(150)
        .min_int(0)
        .max_int(5000)
        .step_int(10)
        .build(&mut app.headroom)?;

    nwg::Font::builder().family("Consolas").size(16).build(&mut app.list_font)?;
    nwg::ListBox::builder()
        .parent(&app.window)
        .position((8, 216))
        .size((SIZE.0 - 28, SIZE.1 - 216 - 64))
        .font(Some(&app.list_font))
        .build(&mut app.event_list)?;

    nwg::Button::builder()
        .parent(&app.window)
        .text("Export calibration")
        .position((SIZE.0 - 28 - 160, SIZE.1 - 52))
        .size((160, 30))
        .enabled(false)
        .build(&mut app.export_button)?;
    nwg::Button::builder()
        .parent(&app.window)
        .text("Clear")
        .position((SIZE.0 - 28 - 160 - 90, SIZE.1 - 52))
        .size((80, 30))
        .build(&mut app.clear_button)?;

    *app.target.get_mut() = TARGETS[initial_index].to_owned();

    let sender = app.notice.sender();
    let pending = app.pending.clone();
    let monitor = MonitorThread::spawn(TARGETS[initial_index], move |event| {
        if let MonitorEvent::Completed(event) = event {
            pending.lock().unwrap_or_else(|e| e.into_inner()).push(event);
            sender.notice();
        }
    });
    *app.monitor.get_mut() = Some(monitor);

    let app = Rc::new(app);
    app.update_status();

    let weak = Rc::downgrade(&app);
    let handler = nwg::full_bind_event_handler(&app.window.handle, move |event, data, handle| {
        use nwg::Event as E;
        let Some(app) = weak.upgrade() else { return };
        match event {
            E::OnWindowClose if handle == app.window.handle => {
                if let nwg::EventData::OnWindowClose(close) = data {
                    close.close(false);
                }
                app.window.set_visible(false);
            }
            E::OnTimerTick if handle == app.timer.handle => {
                app.update_status();
                app.refresh_stats_if_headroom_changed();
            }
            E::OnNotice if handle == app.notice.handle => app.drain_events(),
            E::OnComboxBoxSelection if handle == app.target_selector.handle => app.change_target(),
            E::OnButtonClick if handle == app.export_button.handle => app.export(),
            E::OnButtonClick if handle == app.clear_button.handle => app.clear_events(),
            E::OnContextMenu if handle == app.tray.handle => {
                let (x, y) = nwg::GlobalCursor::position();
                app.tray_menu.popup(x, y);
            }
            E::OnMousePress(nwg::MousePressEvent::MousePressLeftUp) if handle == app.tray.handle => app.show_window(),
            E::OnMenuItemSelected if handle == app.show_item.handle => app.show_window(),
            E::OnMenuItemSelected if handle == app.exit_item.handle => app.exit(),
            _ => {}
        }
    });
    *app.handler.borrow_mut() = Some(handler);

    nwg::dispatch_thread_events();

    if let Some(handler) = app.handler.borrow_mut().take() {
        nwg::unbind_event_handler(&handler);
    }
    app.monitor.borrow_mut().take();
    Ok(())
}

impl CalibrateApp {
    fn show_window(&self) {
        self.window.set_visible(true);
        self.window.set_focus();
    }

    fn exit(&self) {
        self.tray.set_visibility(false);
        nwg::stop_thread_dispatch();
    }

    fn change_target(&self) {
        let Some(target) = self.target_selector.selection_string() else { return };
        self.profile_id.set_text(&target);
        if let Some(monitor) = self.monitor.borrow().as_ref() {
            monitor.set_target(&target);
        }
        *self.target.borrow_mut() = target;
        self.clear_events();
        self.update_status();
    }

    fn drain_events(&self) {
        let new: Vec<PlaybackEvent> = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        if new.is_empty() {
            return;
        }

        {
            let mut events = self.events.borrow_mut();
            for event in new {
                self.event_list.insert(0, event.to_string());
                events.push(event);
                if events.len() > MAX_EVENTS {
                    events.remove(0);
                }
                if self.event_list.len() > MAX_EVENTS {
                    self.event_list.remove(self.event_list.len() - 1);
                }
            }
        }
        self.update_stats();
    }

    fn update_status(&self) {
        let target = self.target.borrow().clone();
        let status = self.monitor.borrow().as_ref().map(MonitorThread::status).unwrap_or_default();

        let text = if !status.available {
            format!("Waiting for {target}.exe \u{2014} start the app and play sounds to measure events.")
        } else {
            let pids = if status.session_pids.is_empty() {
                format!("running (no audio session yet, {} process(es))", status.running_processes)
            } else {
                let list: Vec<String> = status.session_pids.iter().map(u32::to_string).collect();
                format!("audio session PID(s): {}", list.join(", "))
            };
            format!(
                "Monitoring {target}.exe ({pids}) \u{2014} live peak: {:.4} \u{2014} trigger notifications and voice messages.",
                status.peak
            )
        };
        self.status_label.set_text(&text);
    }

    fn refresh_stats_if_headroom_changed(&self) {
        if int_value(&self.headroom) as i32 != self.shown_headroom.get() {
            self.update_stats();
        }
    }

    fn durations(&self) -> Vec<f64> {
        self.events.borrow().iter().map(|e| e.duration_ms).collect()
    }

    fn update_stats(&self) {
        let headroom = int_value(&self.headroom) as i32;
        self.shown_headroom.set(headroom);
        let durations = self.durations();
        if durations.is_empty() {
            self.stats_label.set_text("No events recorded yet.");
            self.suggested_label.set_text("Suggested threshold: \u{2014}");
            self.export_button.set_enabled(false);
            return;
        }

        let s = stats::compute(&durations, headroom);
        self.stats_label.set_text(&format!(
            "Events: {}   Min: {} ms   Max: {} ms   Avg: {:.0} ms   P95: {:.0} ms",
            s.count, s.min_ms, s.max_ms, s.average_ms, s.p95_ms
        ));
        self.suggested_label.set_text(&format!(
            "Suggested threshold: {} ms (max notification + {headroom} ms headroom)",
            s.suggested_threshold_ms
        ));
        self.export_button.set_enabled(true);
    }

    fn clear_events(&self) {
        self.events.borrow_mut().clear();
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.event_list.clear();
        self.update_stats();
    }

    fn export(&self) {
        let durations = self.durations();
        if durations.is_empty() {
            return;
        }

        let target = self.target.borrow().clone();
        let mut profile_id = self.profile_id.text().trim().to_owned();
        if profile_id.is_empty() {
            profile_id = target.clone();
        }

        let headroom = int_value(&self.headroom) as i32;
        let s = stats::compute(&durations, headroom);
        let mut data = CalibrationData {
            target_process: target,
            peak_threshold: 0.01,
            headroom_ms: headroom,
            suggested_threshold_ms: s.suggested_threshold_ms,
            max_duration_ms: s.max_ms,
            min_duration_ms: s.min_ms,
            average_duration_ms: s.average_ms,
            p95_duration_ms: s.p95_ms,
            event_count: s.count as i32,
            events: self
                .events
                .borrow()
                .iter()
                .map(|e| CalibrationEventRecord {
                    start_utc: e.start,
                    end_utc: e.end,
                    duration_ms: e.duration_ms,
                    peak_max: e.peak_max,
                })
                .collect(),
            ..Default::default()
        };

        let default_path = paths::calibration_path_for_profile(&profile_id);
        let _ = std::fs::create_dir_all(paths::calibration_dir());
        let mut dialog = nwg::FileDialog::default();
        let built = nwg::FileDialog::builder()
            .title(format!("Export calibration (suggested file name: {})", file_name(&default_path)))
            .action(nwg::FileDialogAction::Save)
            .filters("JSON files(*.json)|All files(*.*)")
            .default_folder(paths::calibration_dir().to_string_lossy().to_string())
            .build(&mut dialog);
        if built.is_err() || !dialog.run(Some(&self.window)) {
            return;
        }
        let Ok(selected) = dialog.get_selected_item() else { return };
        let mut path = PathBuf::from(selected);
        if path.extension().is_none() {
            path.set_extension("json");
        }

        if let Err(e) = store::save_calibration(&mut data, &path) {
            common::error(&self.window, "Export failed", &format!("Could not save calibration:\n{e}"));
            return;
        }
        if same_file(&path, &default_path) {
            update_duck_settings(&data);
        }

        common::info(
            &self.window,
            "Calibration exported",
            &format!(
                "Exported {} events.\nSuggested DurationThresholdMs: {}\n\nSaved to:\n{}",
                data.event_count,
                data.suggested_threshold_ms,
                path.display()
            ),
        );
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn same_file(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| std::path::absolute(p).map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    norm(a) == norm(b)
}

/// Applies a freshly exported calibration to Ducky's own settings; Calibrate can run without them.
fn update_duck_settings(data: &CalibrationData) {
    let mut settings = store::load_app_settings();
    let index = settings
        .profiles
        .iter()
        .position(|p| p.id.eq_ignore_ascii_case(&data.target_process))
        .or_else(|| settings.profiles.iter().position(|p| p.target_process.eq_ignore_ascii_case(&data.target_process)));
    if let Some(index) = index {
        DuckAppSettings::apply_calibration(&mut settings.profiles[index], data);
        let _ = store::save_app_settings(&settings);
    }
}
