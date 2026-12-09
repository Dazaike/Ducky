//! Subscribes to WASAPI session events for the target process so the monitor can wake on
//! activity instead of relying on slow idle polling alone.
//!
//! COM callbacks only forward a [`WatchEvent`]; the owner thread applies it via [`SessionWatcher::handle`].

use std::collections::HashSet;
use std::sync::Arc;

use windows::core::{implement, Interface, Ref, Result, BOOL, GUID, PCWSTR};

use windows::Win32::Media::Audio::{
    AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateActive, AudioSessionStateInactive,
    IAudioSessionControl, IAudioSessionControl2, IAudioSessionEvents, IAudioSessionEvents_Impl,
    IAudioSessionManager2, IAudioSessionNotification, IAudioSessionNotification_Impl,
};
use windows::Win32::System::Com::CLSCTX_ALL;

use super::sessions;
use crate::log;

pub enum WatchEvent {
    Activity,
    SessionCreated { control: IAudioSessionControl, device_id: String },
    SessionGone(String),
}

pub type Notify = Arc<dyn Fn(WatchEvent) + Send + Sync>;

#[implement(IAudioSessionEvents)]
struct SessionEvents {
    notify: Notify,
    key: String,
}

impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnStateChanged(&self, state: AudioSessionState) -> Result<()> {
        if state == AudioSessionStateActive || state == AudioSessionStateInactive {
            (self.notify)(WatchEvent::Activity);
        }
        Ok(())
    }

    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        (self.notify)(WatchEvent::SessionGone(self.key.clone()));
        Ok(())
    }
}

#[implement(IAudioSessionNotification)]
struct SessionCreated {
    notify: Notify,
    device_id: String,
}

impl IAudioSessionNotification_Impl for SessionCreated_Impl {
    fn OnSessionCreated(&self, new_session: Ref<IAudioSessionControl>) -> Result<()> {
        if let Some(control) = new_session.as_ref() {
            (self.notify)(WatchEvent::SessionCreated { control: control.clone(), device_id: self.device_id.clone() });
        }
        Ok(())
    }
}

struct DeviceListener {
    manager: IAudioSessionManager2,
    notification: IAudioSessionNotification,
}

struct Registered {
    control: IAudioSessionControl,
    events: IAudioSessionEvents,
    key: String,
}

pub struct SessionWatcher {
    target: String,
    notify: Notify,
    listeners: Vec<DeviceListener>,
    registered: Vec<Registered>,
    keys: HashSet<String>,
}

impl SessionWatcher {
    pub fn new(target: &str, notify: Notify) -> Self {
        Self {
            target: target.to_owned(),
            notify,
            listeners: Vec::new(),
            registered: Vec::new(),
            keys: HashSet::new(),
        }
    }

    pub fn registered_count(&self) -> usize {
        self.registered.len()
    }

    pub fn set_target(&mut self, target: &str) {
        if !self.target.eq_ignore_ascii_case(target) {
            self.target = target.to_owned();
            self.resubscribe();
        }
    }

    /// Re-registers everything; also picks up devices that appeared since the last call.
    pub fn resubscribe(&mut self) {
        self.unsubscribe_all();

        for device in sessions::active_render_devices() {
            let Ok(manager) = (unsafe { device.imm.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }) else {
                continue;
            };

            let notification: IAudioSessionNotification =
                SessionCreated { notify: self.notify.clone(), device_id: device.id.clone() }.into();
            if let Err(e) = unsafe { manager.RegisterSessionNotification(&notification) } {
                log::trace(&self.target, &format!("Device subscribe failed: {e}"));
                continue;
            }

            if let Ok(enumerator) = unsafe { manager.GetSessionEnumerator() } {
                let count = unsafe { enumerator.GetCount() }.unwrap_or(0);
                for i in 0..count {
                    if let Ok(control) = unsafe { enumerator.GetSession(i) } {
                        self.try_register(control, &device.id);
                    }
                }
            }

            self.listeners.push(DeviceListener { manager, notification });
        }

        log::trace(
            &self.target,
            &format!("Resubscribed on {} device(s), {} session handler(s)", self.listeners.len(), self.registered.len()),
        );
    }

    /// Applies an event delivered by a COM callback; returns true when the monitor should poll now.
    pub fn handle(&mut self, event: WatchEvent) -> bool {
        match event {
            WatchEvent::Activity => {
                log::trace(&self.target, "Session state changed");
            }
            WatchEvent::SessionCreated { control, device_id } => {
                self.try_register(control, &device_id);
            }
            WatchEvent::SessionGone(key) => {
                self.keys.remove(&key);
                if let Some(pos) = self.registered.iter().position(|r| r.key == key) {
                    let removed = self.registered.remove(pos);
                    unsafe {
                        let _ = removed.control.UnregisterAudioSessionNotification(&removed.events);
                    }
                }
                log::trace(&self.target, &format!("Session disconnected, removed handler key={key}"));
            }
        }
        true
    }

    fn try_register(&mut self, control: IAudioSessionControl, device_id: &str) {
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else { return };
        let pid = unsafe { control2.GetProcessId() }.unwrap_or(0);
        if pid == 0 {
            return;
        }

        let target = sessions::normalize_process_name(&self.target);
        if !sessions::process_name(pid).eq_ignore_ascii_case(target) {
            return;
        }

        let session_id = unsafe { control2.GetSessionIdentifier() }.map(super::com::take_pwstr).unwrap_or_default();
        let key = if session_id.is_empty() { format!("{device_id}:pid:{pid}") } else { format!("{device_id}:{session_id}") };
        if !self.keys.insert(key.clone()) {
            return;
        }

        let events: IAudioSessionEvents = SessionEvents { notify: self.notify.clone(), key: key.clone() }.into();
        match unsafe { control.RegisterAudioSessionNotification(&events) } {
            Ok(()) => {
                log::trace(&self.target, &format!("Registered session handler key={key} pid={pid}"));
                self.registered.push(Registered { control, events, key });
            }
            Err(e) => {
                self.keys.remove(&key);
                log::trace(&self.target, &format!("Register session failed: {e}"));
            }
        }
    }

    fn unsubscribe_all(&mut self) {
        for listener in self.listeners.drain(..) {
            unsafe {
                let _ = listener.manager.UnregisterSessionNotification(&listener.notification);
            }
        }
        for registered in self.registered.drain(..) {
            unsafe {
                let _ = registered.control.UnregisterAudioSessionNotification(&registered.events);
            }
        }
        self.keys.clear();
    }
}

impl Drop for SessionWatcher {
    fn drop(&mut self) {
        self.unsubscribe_all();
    }
}

// SAFETY: see `FadeTarget`; callbacks and owners all live in the MTA.
unsafe impl Send for WatchEvent {}
