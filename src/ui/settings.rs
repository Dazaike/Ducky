use std::cell::{Cell, RefCell};
use std::rc::Rc;

use native_windows_gui as nwg;
use nwg::CheckBoxState;

use super::common::{self, float_value, int_value, set_float_value, set_int_value};
use crate::audio::sessions::normalize_process_name;
use crate::config::{DuckAppSettings, TargetProfile};
use crate::APP_NAME;

const MODES: [&str; 3] = ["Mute", "Duck", "Pause"];
const FADE_MIN: usize = 50;
const FADE_MAX: usize = 1500;
const SIZE: (i32, i32) = (540, 680);
const LABEL_W: i32 = 170;
const FIELD_X: i32 = 190;
const FIELD_W: i32 = 320;

#[derive(Default)]
pub struct SettingsWindow {
    window: nwg::Window,
    labels: Vec<nwg::Label>,
    profile_list: nwg::ListBox<String>,
    display_name: nwg::TextInput,
    target_process: nwg::TextInput,
    duration_threshold: nwg::NumberSelect,
    peak_threshold: nwg::NumberSelect,
    profile_enabled: nwg::CheckBox,
    hang_time: nwg::NumberSelect,
    ducking_mode: nwg::ComboBox<&'static str>,
    duck_ratio: nwg::NumberSelect,
    duck_fade: nwg::TrackBar,
    duck_fade_label: nwg::Label,
    excluded: nwg::TextInput,
    background_devices: nwg::TextInput,
    require_background: nwg::CheckBox,
    only_active: nwg::CheckBox,
    ok: nwg::Button,
    cancel: nwg::Button,

    working: RefCell<DuckAppSettings>,
    selected: Cell<Option<usize>>,
    on_ok: RefCell<Option<Box<dyn Fn(DuckAppSettings)>>>,
    on_closed: RefCell<Option<Box<dyn Fn()>>>,
    handler: RefCell<Option<nwg::EventHandler>>,
}

fn int_select(parent: &nwg::Window, out: &mut nwg::NumberSelect, y: i32, value: i64, max: i64, step: i64) {
    nwg::NumberSelect::builder()
        .parent(parent)
        .position((FIELD_X, y))
        .size((130, 26))
        .value_int(value.clamp(0, max))
        .min_int(0)
        .max_int(max)
        .step_int(step)
        .build(out)
        .expect("number select");
}

fn float_select(parent: &nwg::Window, out: &mut nwg::NumberSelect, y: i32, value: f64, step: f64, decimals: u8) {
    nwg::NumberSelect::builder()
        .parent(parent)
        .position((FIELD_X, y))
        .size((130, 26))
        .value_float(value.clamp(0.0, 1.0))
        .min_float(0.0)
        .max_float(1.0)
        .step_float(step)
        .decimals(decimals)
        .build(out)
        .expect("number select");
}

fn text_input(parent: &nwg::Window, out: &mut nwg::TextInput, y: i32, text: &str, placeholder: Option<&str>) {
    nwg::TextInput::builder()
        .parent(parent)
        .position((FIELD_X, y))
        .size((FIELD_W, 26))
        .text(text)
        .placeholder_text(placeholder)
        .build(out)
        .expect("text input");
}

fn check_box(parent: &nwg::Window, out: &mut nwg::CheckBox, y: i32, text: &str, checked: bool) {
    nwg::CheckBox::builder()
        .parent(parent)
        .position((FIELD_X, y))
        .size((FIELD_W, 24))
        .text(text)
        .check_state(if checked { CheckBoxState::Checked } else { CheckBoxState::Unchecked })
        .build(out)
        .expect("check box");
}

impl SettingsWindow {
    pub fn open(
        settings: &DuckAppSettings,
        icon: Option<&nwg::Icon>,
        on_ok: impl Fn(DuckAppSettings) + 'static,
        on_closed: impl Fn() + 'static,
    ) -> Result<Rc<Self>, nwg::NwgError> {
        let mut ui = SettingsWindow::default();
        *ui.working.get_mut() = settings.clone();

        nwg::Window::builder()
            .flags(nwg::WindowFlags::WINDOW | nwg::WindowFlags::VISIBLE)
            .size(SIZE)
            .position(common::center_position(SIZE))
            .title(&format!("{APP_NAME} \u{2014} Settings"))
            .icon(icon)
            .build(&mut ui.window)?;

        let mut y = 12;
        let add_label = |labels: &mut Vec<nwg::Label>, window: &nwg::Window, text: &str, y: i32| {
            labels.push(common::label(window, text, (12, y + 3), (LABEL_W, 22)));
        };

        add_label(&mut ui.labels, &ui.window, "Messaging apps", y);
        nwg::ListBox::builder()
            .parent(&ui.window)
            .position((FIELD_X, y))
            .size((FIELD_W, 84))
            .build(&mut ui.profile_list)?;
        y += 94;

        add_label(&mut ui.labels, &ui.window, "Display name", y);
        text_input(&ui.window, &mut ui.display_name, y, "", None);
        y += 34;

        add_label(&mut ui.labels, &ui.window, "Process name", y);
        text_input(&ui.window, &mut ui.target_process, y, "", None);
        y += 34;

        add_label(&mut ui.labels, &ui.window, "Duration threshold (ms)", y);
        int_select(&ui.window, &mut ui.duration_threshold, y, 452, 60_000, 10);
        y += 34;

        add_label(&mut ui.labels, &ui.window, "Peak threshold", y);
        float_select(&ui.window, &mut ui.peak_threshold, y, 0.01, 0.001, 3);
        y += 34;

        check_box(&ui.window, &mut ui.profile_enabled, y, "Profile enabled", true);
        y += 34;

        let w = &settings;
        add_label(&mut ui.labels, &ui.window, "Hang time (ms)", y);
        int_select(&ui.window, &mut ui.hang_time, y, i64::from(w.hang_time_ms), 10_000, 50);
        y += 34;

        add_label(&mut ui.labels, &ui.window, "Background action", y);
        let mode_index = MODES.iter().position(|m| m.eq_ignore_ascii_case(&w.ducking_mode)).unwrap_or(0);
        nwg::ComboBox::builder()
            .parent(&ui.window)
            .position((FIELD_X, y))
            .size((130, 26))
            .collection(MODES.to_vec())
            .selected_index(Some(mode_index))
            .build(&mut ui.ducking_mode)?;
        y += 34;

        add_label(&mut ui.labels, &ui.window, "Duck ratio", y);
        float_select(&ui.window, &mut ui.duck_ratio, y, f64::from(w.duck_ratio), 0.05, 2);
        y += 34;

        add_label(&mut ui.labels, &ui.window, "Duck fade speed", y);
        let fade = (w.duck_fade_ms.max(0) as usize).clamp(FADE_MIN, FADE_MAX);
        nwg::TrackBar::builder()
            .parent(&ui.window)
            .position((FIELD_X, y))
            .size((FIELD_W - 70, 30))
            .range(Some(FADE_MIN..FADE_MAX + 1))
            .pos(Some(fade))
            .build(&mut ui.duck_fade)?;
        nwg::Label::builder()
            .parent(&ui.window)
            .position((FIELD_X + FIELD_W - 62, y + 5))
            .size((62, 22))
            .text(&format!("{fade} ms"))
            .build(&mut ui.duck_fade_label)?;
        y += 38;

        add_label(&mut ui.labels, &ui.window, "Excluded processes", y);
        text_input(&ui.window, &mut ui.excluded, y, &w.excluded_processes.join(", "), None);
        y += 34;

        add_label(&mut ui.labels, &ui.window, "Background devices", y);
        text_input(
            &ui.window,
            &mut ui.background_devices,
            y,
            &w.background_audio_device_pattern,
            Some("e.g. Sonar - Media, Sonar - Aux"),
        );
        y += 34;

        check_box(&ui.window, &mut ui.require_background, y, "Only when background audio is playing", w.require_background_audio);
        y += 30;
        check_box(&ui.window, &mut ui.only_active, y, "Only affect apps actively playing audio", w.only_duck_active_sessions);

        nwg::Button::builder()
            .parent(&ui.window)
            .position((SIZE.0 - 190, SIZE.1 - 50))
            .size((80, 30))
            .text("OK")
            .build(&mut ui.ok)?;
        nwg::Button::builder()
            .parent(&ui.window)
            .position((SIZE.0 - 100, SIZE.1 - 50))
            .size((80, 30))
            .text("Cancel")
            .build(&mut ui.cancel)?;

        *ui.on_ok.get_mut() = Some(Box::new(on_ok));
        *ui.on_closed.get_mut() = Some(Box::new(on_closed));

        let ui = Rc::new(ui);
        ui.refresh_list(None);
        if !ui.working.borrow().profiles.is_empty() {
            ui.refresh_list(Some(0));
            ui.selected.set(Some(0));
            ui.load_selected();
        }
        ui.update_fade_controls();

        let weak = Rc::downgrade(&ui);
        let handler = nwg::full_bind_event_handler(&ui.window.handle, move |event, data, handle| {
            use nwg::Event as E;
            let Some(ui) = weak.upgrade() else { return };
            match event {
                E::OnButtonClick if handle == ui.ok.handle => ui.accept(),
                E::OnButtonClick if handle == ui.cancel.handle => ui.close(),
                E::OnWindowClose if handle == ui.window.handle => {
                    if let nwg::EventData::OnWindowClose(close) = data {
                        close.close(false);
                    }
                    ui.close();
                }
                E::OnListBoxSelect if handle == ui.profile_list.handle => ui.on_profile_selected(),
                E::OnComboxBoxSelection if handle == ui.ducking_mode.handle => ui.update_fade_controls(),
                E::OnHorizontalScroll if handle == ui.duck_fade.handle => ui.update_fade_label(),
                _ => {}
            }
        });
        *ui.handler.borrow_mut() = Some(handler);

        Ok(ui)
    }

    pub fn focus(&self) {
        self.window.set_visible(true);
        self.window.set_focus();
    }

    fn close(&self) {
        if let Some(handler) = self.handler.borrow_mut().take() {
            nwg::unbind_event_handler(&handler);
        }
        self.window.set_visible(false);
        if let Some(on_closed) = self.on_closed.borrow().as_ref() {
            on_closed();
        }
    }

    fn accept(&self) {
        let settings = self.build_settings();
        if let Some(on_ok) = self.on_ok.borrow().as_ref() {
            on_ok(settings);
        }
        self.close();
    }

    fn build_settings(&self) -> DuckAppSettings {
        self.save_selected();
        let mut settings = self.working.borrow().clone();
        settings.hang_time_ms = int_value(&self.hang_time) as i32;
        settings.ducking_mode = self.ducking_mode.selection_string().unwrap_or_else(|| "Mute".into());
        settings.duck_ratio = float_value(&self.duck_ratio) as f32;
        settings.duck_fade_ms = self.duck_fade.pos() as i32;
        settings.excluded_processes = self
            .excluded
            .text()
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| normalize_process_name(p).to_owned())
            .collect();
        settings.require_background_audio = self.require_background.check_state() == CheckBoxState::Checked;
        settings.background_audio_device_pattern = self.background_devices.text().trim().to_owned();
        settings.only_duck_active_sessions = self.only_active.check_state() == CheckBoxState::Checked;
        settings
    }

    fn refresh_list(&self, selection: Option<usize>) {
        let names: Vec<String> = self.working.borrow().profiles.iter().map(TargetProfile::to_string).collect();
        self.profile_list.set_collection(names);
        self.profile_list.set_selection(selection);
    }

    fn on_profile_selected(&self) {
        let new = self.profile_list.selection();
        self.save_selected();
        self.selected.set(new);
        self.refresh_list(new);
        self.load_selected();
    }

    fn load_selected(&self) {
        let Some(index) = self.selected.get() else { return };
        let working = self.working.borrow();
        let Some(profile) = working.profiles.get(index) else { return };

        self.display_name.set_text(&profile.display_name);
        self.target_process.set_text(&profile.target_process);
        set_int_value(&self.duration_threshold, i64::from(profile.duration_threshold_ms));
        set_float_value(&self.peak_threshold, f64::from(profile.peak_threshold));
        self.profile_enabled.set_check_state(if profile.enabled { CheckBoxState::Checked } else { CheckBoxState::Unchecked });
    }

    fn save_selected(&self) {
        let Some(index) = self.selected.get() else { return };
        let mut working = self.working.borrow_mut();
        let Some(profile) = working.profiles.get_mut(index) else { return };

        profile.display_name = self.display_name.text().trim().to_owned();
        profile.target_process = normalize_process_name(self.target_process.text().trim()).to_owned();
        profile.duration_threshold_ms = int_value(&self.duration_threshold) as i32;
        profile.peak_threshold = float_value(&self.peak_threshold) as f32;
        profile.enabled = self.profile_enabled.check_state() == CheckBoxState::Checked;
    }

    fn update_fade_label(&self) {
        self.duck_fade_label.set_text(&format!("{} ms", self.duck_fade.pos()));
    }

    fn update_fade_controls(&self) {
        let duck = self.ducking_mode.selection_string().is_some_and(|m| m.eq_ignore_ascii_case("Duck"));
        self.duck_fade.set_enabled(duck);
        self.duck_fade_label.set_enabled(duck);
        self.duck_ratio.set_enabled(duck);
    }
}
