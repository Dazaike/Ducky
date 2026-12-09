//! WASAPI device/session enumeration and the queries the engine builds on.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::com;
use crate::config::DuckingSettings;

const PROCESS_NAME_TTL: Duration = Duration::from_secs(5);
const PROCESS_LIST_TTL: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct Device {
    pub imm: IMMDevice,
    pub id: String,
}

/// A session with only what polling needs; see [`SessionInfo`] for the full record.
#[derive(Clone)]
pub struct RawSession {
    pub control: IAudioSessionControl2,
    pub process_id: u32,
    pub device_id: String,
}

#[derive(Clone)]
pub struct SessionInfo {
    pub control: IAudioSessionControl2,
    pub volume: ISimpleAudioVolume,
    pub meter: Option<IAudioMeterInformation>,
    pub process_id: u32,
    pub process_name: String,
    pub session_id: String,
    pub device_id: String,
    pub is_system_sounds: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TargetSnapshot {
    pub has_session: bool,
    pub peak: f32,
}

pub fn normalize_process_name(name: &str) -> &str {
    match name.len().checked_sub(4) {
        Some(split) if name.is_char_boundary(split) && name[split..].eq_ignore_ascii_case(".exe") => &name[..split],
        _ => name,
    }
}

// ---------------------------------------------------------------- processes

thread_local! {
    static PROCESS_LIST: RefCell<Option<(Instant, Vec<(u32, String)>)>> = const { RefCell::new(None) };
    static PROCESS_NAMES: RefCell<HashMap<u32, (Instant, String)>> = RefCell::new(HashMap::new());
    static DEVICE_NAMES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

fn snapshot_processes() -> Vec<(u32, String)> {
    let mut result = Vec::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return result;
    };

    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
        let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
        result.push((entry.th32ProcessID, normalize_process_name(&exe).to_owned()));
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    result
}

fn with_process_list<R>(f: impl FnOnce(&[(u32, String)]) -> R) -> R {
    PROCESS_LIST.with(|cell| {
        let mut cached = cell.borrow_mut();
        if cached.as_ref().is_none_or(|(at, _)| at.elapsed() > PROCESS_LIST_TTL) {
            *cached = Some((Instant::now(), snapshot_processes()));
        }
        f(&cached.as_ref().expect("just filled").1)
    })
}

pub fn find_all_process_ids(process_name: &str) -> Vec<u32> {
    let name = normalize_process_name(process_name);
    with_process_list(|list| list.iter().filter(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(pid, _)| *pid).collect())
}

fn query_image_name(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(handle);
        ok.ok()?;
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let file = path.rsplit(['\\', '/']).next().unwrap_or(&path);
        Some(normalize_process_name(file).to_owned())
    }
}

pub fn process_name(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }

    let cached = PROCESS_NAMES.with(|cell| {
        cell.borrow().get(&pid).filter(|(at, _)| at.elapsed() < PROCESS_NAME_TTL).map(|(_, n)| n.clone())
    });
    if let Some(name) = cached {
        return name;
    }

    let name = query_image_name(pid)
        .or_else(|| with_process_list(|list| list.iter().find(|(p, _)| *p == pid).map(|(_, n)| n.clone())))
        .unwrap_or_default();
    PROCESS_NAMES.with(|cell| cell.borrow_mut().insert(pid, (Instant::now(), name.clone())));
    name
}

// ------------------------------------------------------------------ devices

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    com::ensure();
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn to_device(imm: IMMDevice) -> Option<Device> {
    let id = com::take_pwstr(unsafe { imm.GetId() }.ok()?);
    Some(Device { imm, id })
}

pub fn default_render_device() -> Option<Device> {
    let imm = unsafe { enumerator().ok()?.GetDefaultAudioEndpoint(eRender, eMultimedia) }.ok()?;
    to_device(imm)
}

pub fn active_render_devices() -> Vec<Device> {
    let Ok(enumerator) = enumerator() else {
        return Vec::new();
    };
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }) else {
        return Vec::new();
    };
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    (0..count).filter_map(|i| unsafe { collection.Item(i) }.ok()).filter_map(to_device).collect()
}

pub fn device_friendly_name(device: &Device) -> String {
    if let Some(name) = DEVICE_NAMES.with(|cell| cell.borrow().get(&device.id).cloned()) {
        return name;
    }

    let name = (|| {
        let store = unsafe { device.imm.OpenPropertyStore(STGM_READ) }.ok()?;
        let value = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }.ok()?;
        Some(value.to_string())
    })();

    match name {
        Some(name) => {
            DEVICE_NAMES.with(|cell| cell.borrow_mut().insert(device.id.clone(), name.clone()));
            name
        }
        None => device.id.clone(),
    }
}

/// Drops cached device friendly names (call after the background device pattern changes).
pub fn invalidate_device_cache() {
    DEVICE_NAMES.with(|cell| cell.borrow_mut().clear());
}

pub fn parse_device_patterns(patterns: &str) -> Vec<&str> {
    patterns.split(',').map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// Devices whose friendly name contains any pattern, or the default output when `patterns` is empty.
pub fn find_render_devices_by_patterns(patterns: &str) -> Vec<Device> {
    let parsed = parse_device_patterns(patterns);
    if parsed.is_empty() {
        return default_render_device().into_iter().collect();
    }

    let active = active_render_devices();
    let mut found: Vec<Device> = Vec::new();
    for pattern in parsed {
        let needle = pattern.to_lowercase();
        for device in &active {
            if found.iter().any(|d| d.id == device.id) {
                continue;
            }
            if device_friendly_name(device).to_lowercase().contains(&needle) {
                found.push(device.clone());
            }
        }
    }
    found
}

pub fn device_outputting_audio(device: &Device, peak_threshold: f32) -> bool {
    unsafe {
        device
            .imm
            .Activate::<IAudioMeterInformation>(CLSCTX_ALL, None)
            .and_then(|meter| meter.GetPeakValue())
            .is_ok_and(|peak| peak > peak_threshold)
    }
}

// ----------------------------------------------------------------- sessions

fn raw_sessions_for_device(device: &Device) -> Vec<RawSession> {
    let mut result = Vec::new();
    let Ok(manager) = (unsafe { device.imm.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }) else {
        return result;
    };
    let Ok(sessions) = (unsafe { manager.GetSessionEnumerator() }) else {
        return result;
    };
    let count = unsafe { sessions.GetCount() }.unwrap_or(0);
    for i in 0..count {
        let Ok(control) = (unsafe { sessions.GetSession(i) }) else { continue };
        let Ok(control) = control.cast::<IAudioSessionControl2>() else { continue };
        let process_id = unsafe { control.GetProcessId() }.unwrap_or(0);
        result.push(RawSession { control, process_id, device_id: device.id.clone() });
    }
    result
}

fn raw_sessions_for_devices(devices: &[Device]) -> Vec<RawSession> {
    devices.iter().flat_map(raw_sessions_for_device).collect()
}

fn session_identifier(control: &IAudioSessionControl2) -> String {
    unsafe { control.GetSessionIdentifier() }.map(com::take_pwstr).unwrap_or_default()
}

fn is_system_sounds(control: &IAudioSessionControl2, pid: u32, session_id: &str) -> bool {
    if pid == 0 {
        return true;
    }
    if unsafe { control.IsSystemSoundsSession() } == S_OK {
        return true;
    }
    if session_id.to_lowercase().contains("systemsounds") {
        return true;
    }
    unsafe { control.GetDisplayName() }
        .map(com::take_pwstr)
        .is_ok_and(|name| name.to_lowercase().contains("system sounds"))
}

fn build_info(raw: RawSession) -> Option<SessionInfo> {
    let volume = raw.control.cast::<ISimpleAudioVolume>().ok()?;
    let session_id = session_identifier(&raw.control);
    let is_system_sounds = is_system_sounds(&raw.control, raw.process_id, &session_id);
    Some(SessionInfo {
        meter: raw.control.cast::<IAudioMeterInformation>().ok(),
        volume,
        process_name: process_name(raw.process_id),
        process_id: raw.process_id,
        session_id,
        device_id: raw.device_id,
        is_system_sounds,
        control: raw.control,
    })
}

fn sessions_for_devices(devices: &[Device]) -> Vec<SessionInfo> {
    raw_sessions_for_devices(devices).into_iter().filter_map(build_info).collect()
}

pub fn render_sessions() -> Vec<SessionInfo> {
    sessions_for_devices(&active_render_devices())
}

pub fn sessions_on_devices(patterns: &str) -> Vec<SessionInfo> {
    sessions_for_devices(&find_render_devices_by_patterns(patterns))
}

impl SessionInfo {
    pub fn peak(&self) -> f32 {
        self.meter.as_ref().and_then(|m| unsafe { m.GetPeakValue() }.ok()).unwrap_or(0.0)
    }

    pub fn is_state_active(&self) -> bool {
        unsafe { self.control.GetState() }.is_ok_and(|state| state == AudioSessionStateActive)
    }
}

pub fn is_session_actively_playing(info: &SessionInfo, peak_threshold: f32) -> bool {
    info.peak() > peak_threshold || info.is_state_active()
}

pub fn should_duck_session(info: &SessionInfo, peak_threshold: f32) -> bool {
    if is_session_actively_playing(info, peak_threshold) {
        return true;
    }
    active_render_devices()
        .iter()
        .find(|d| d.id.eq_ignore_ascii_case(&info.device_id))
        .is_some_and(|d| device_outputting_audio(d, peak_threshold))
}

/// `excluded` holds process names already stripped of `.exe`.
pub fn is_skipped_for_ducking(info: &SessionInfo, target_name: &str, self_pid: u32, excluded: &[String]) -> bool {
    if info.is_system_sounds || info.process_id == 0 || info.process_id == self_pid {
        return true;
    }
    let name = info.process_name.as_str();
    if !name.is_empty() && name.eq_ignore_ascii_case(target_name) {
        return true;
    }
    if !name.is_empty() && excluded.iter().any(|e| e.eq_ignore_ascii_case(name)) {
        return true;
    }
    name.eq_ignore_ascii_case("audiodg") || name.eq_ignore_ascii_case("SteelSeriesSonar")
}

pub fn normalized_excluded(settings: &DuckingSettings) -> Vec<String> {
    settings.excluded_processes.iter().map(|p| normalize_process_name(p).to_owned()).collect()
}

pub fn has_active_background_audio(settings: &DuckingSettings, target_process: &str, self_pid: u32) -> bool {
    if !settings.require_background_audio {
        return true;
    }

    let target = normalize_process_name(target_process);
    let excluded = normalized_excluded(settings);
    let devices = find_render_devices_by_patterns(&settings.background_audio_device_pattern);

    for device in &devices {
        if device_outputting_audio(device, settings.peak_threshold)
            && sessions_for_devices(std::slice::from_ref(device))
                .iter()
                .any(|info| !is_skipped_for_ducking(info, target, self_pid, &excluded))
        {
            return true;
        }
    }

    sessions_for_devices(&devices).iter().any(|info| {
        !is_skipped_for_ducking(info, target, self_pid, &excluded)
            && is_session_actively_playing(info, settings.peak_threshold)
    })
}

// ------------------------------------------------------------------- target

fn session_matches(raw: &RawSession, target: &str) -> bool {
    raw.process_id > 0 && process_name(raw.process_id).eq_ignore_ascii_case(target)
}

/// One pass over every active render device: does the target have a session, and how loud is it.
pub fn target_snapshot(process: &str) -> TargetSnapshot {
    let target = normalize_process_name(process);
    let mut snapshot = TargetSnapshot::default();
    for raw in raw_sessions_for_devices(&active_render_devices()) {
        if !session_matches(&raw, target) {
            continue;
        }
        snapshot.has_session = true;
        let peak = raw
            .control
            .cast::<IAudioMeterInformation>()
            .and_then(|m| unsafe { m.GetPeakValue() })
            .unwrap_or(0.0);
        snapshot.peak = snapshot.peak.max(peak);
    }
    snapshot
}

pub fn is_target_available(process: &str) -> bool {
    target_snapshot(process).has_session || !find_all_process_ids(process).is_empty()
}

pub fn find_session_process_ids(process: &str) -> Vec<u32> {
    let target = normalize_process_name(process);
    let mut pids: Vec<u32> = raw_sessions_for_devices(&active_render_devices())
        .iter()
        .filter(|raw| session_matches(raw, target))
        .map(|raw| raw.process_id)
        .collect();
    pids.sort_unstable();
    pids.dedup();
    pids
}

/// Live state for the calibration window: session PIDs, running process count, peak, availability.
pub fn target_status(process: &str) -> (Vec<u32>, usize, f32) {
    let target = normalize_process_name(process);
    let mut pids = Vec::new();
    let mut peak = 0f32;
    for raw in raw_sessions_for_devices(&active_render_devices()) {
        if !session_matches(&raw, target) {
            continue;
        }
        pids.push(raw.process_id);
        let level = raw
            .control
            .cast::<IAudioMeterInformation>()
            .and_then(|m| unsafe { m.GetPeakValue() })
            .unwrap_or(0.0);
        peak = peak.max(level);
    }
    pids.sort_unstable();
    pids.dedup();
    (pids, find_all_process_ids(process).len(), peak)
}

pub fn warm_up() -> usize {
    com::ensure();
    active_render_devices().len()
}
