use std::path::Path;

use native_windows_gui as nwg;
use windows::core::PCWSTR;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::ICON_RESOURCE_ID;

pub fn init() -> Result<(), nwg::NwgError> {
    nwg::init()?;
    let mut font = nwg::Font::default();
    nwg::Font::builder().family("Segoe UI").size(16).build(&mut font)?;
    nwg::Font::set_global_default(Some(font));
    Ok(())
}

/// The icon embedded by `build.rs`, falling back to a stock icon if the resource is missing.
pub fn load_icon() -> Option<nwg::Icon> {
    let mut icon = nwg::Icon::default();
    let embedded = nwg::EmbedResource::load(None).ok().and_then(|embed| {
        nwg::Icon::builder()
            .source_embed(Some(&embed))
            .source_embed_id(ICON_RESOURCE_ID)
            .strict(true)
            .build(&mut icon)
            .ok()
    });
    if embedded.is_some() {
        return Some(icon);
    }
    nwg::Icon::builder().source_system(Some(nwg::OemIcon::Information)).build(&mut icon).ok()?;
    Some(icon)
}

/// Opens a file with its associated application.
pub fn open_path(path: &Path) -> bool {
    let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect();
    let result = unsafe { ShellExecuteW(None, PCWSTR::null(), PCWSTR(wide.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    result.0 as isize > 32
}

pub fn info(parent: impl Into<nwg::ControlHandle>, title: &str, text: &str) {
    nwg::modal_info_message(parent, title, text);
}

pub fn error(parent: impl Into<nwg::ControlHandle>, title: &str, text: &str) {
    nwg::modal_error_message(parent, title, text);
}

pub fn label(parent: &nwg::Window, text: &str, position: (i32, i32), size: (i32, i32)) -> nwg::Label {
    let mut label = nwg::Label::default();
    nwg::Label::builder()
        .text(text)
        .parent(parent)
        .position(position)
        .size(size)
        .build(&mut label)
        .expect("label");
    label
}

pub fn int_value(select: &nwg::NumberSelect) -> i64 {
    match select.data() {
        nwg::NumberSelectData::Int { value, .. } => value,
        nwg::NumberSelectData::Float { value, .. } => value as i64,
    }
}

pub fn float_value(select: &nwg::NumberSelect) -> f64 {
    match select.data() {
        nwg::NumberSelectData::Int { value, .. } => value as f64,
        nwg::NumberSelectData::Float { value, .. } => value,
    }
}

pub fn set_int_value(select: &nwg::NumberSelect, v: i64) {
    if let nwg::NumberSelectData::Int { step, max, min, .. } = select.data() {
        select.set_data(nwg::NumberSelectData::Int { value: v.clamp(min, max), step, max, min });
    }
}

pub fn set_float_value(select: &nwg::NumberSelect, v: f64) {
    if let nwg::NumberSelectData::Float { step, max, min, decimals, .. } = select.data() {
        select.set_data(nwg::NumberSelectData::Float { value: v.clamp(min, max), step, max, min, decimals });
    }
}

pub fn center_position(size: (i32, i32)) -> (i32, i32) {
    ((nwg::Monitor::width() - size.0) / 2, (nwg::Monitor::height() - size.1) / 2)
}

/// Changes the caption of a disabled, plain-text menu item (nwg has no setter for this).
pub fn set_disabled_menu_text(item: &nwg::MenuItem, text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{ModifyMenuW, HMENU, MF_BYCOMMAND, MF_GRAYED, MF_STRING};

    let Some((hmenu, id)) = item.handle.hmenu_item() else { return };
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let _ = unsafe {
        ModifyMenuW(HMENU(hmenu as _), id, MF_BYCOMMAND | MF_STRING | MF_GRAYED, id as usize, PCWSTR(wide.as_ptr()))
    };
}
