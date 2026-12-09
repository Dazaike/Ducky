use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_MEDIA_PLAY_PAUSE};

/// Sends the system media play/pause key to whichever app Windows treats as the current media session.
pub fn send_media_play_pause() {
    let vk = VK_MEDIA_PLAY_PAUSE.0 as u8;
    unsafe {
        keybd_event(vk, 0, KEYBD_EVENT_FLAGS(0), 0);
        keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
    }
}
