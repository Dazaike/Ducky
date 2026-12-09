use super::controller::DuckingController;
use super::media_key;
use crate::config::DuckingSettings;

/// Ensures only one mute/pause is applied even when several target apps duck at once.
#[derive(Default)]
pub struct SharedDuckingCoordinator {
    controller: DuckingController,
    depth: u32,
    pause_active: bool,
}

impl SharedDuckingCoordinator {
    pub fn try_acquire(&mut self, settings: &DuckingSettings, self_pid: u32) -> bool {
        if self.depth == 0 {
            if settings.is_pause_mode() {
                media_key::send_media_play_pause();
                self.pause_active = true;
            } else {
                self.controller.apply_ducking(&settings.target_process, self_pid, settings);
                if !self.controller.is_ducked() {
                    return false;
                }
            }
        }
        self.depth += 1;
        true
    }

    pub fn release(&mut self) {
        if self.depth == 0 {
            return;
        }
        self.depth -= 1;
        if self.depth > 0 {
            return;
        }

        if self.pause_active {
            media_key::send_media_play_pause();
            self.pause_active = false;
        } else {
            self.controller.restore_all();
        }
    }

    pub fn force_restore_all(&mut self, settings: &DuckingSettings, self_pid: u32) {
        self.depth = 0;
        if self.pause_active {
            media_key::send_media_play_pause();
            self.pause_active = false;
        }
        self.controller.force_restore(settings, self_pid);
    }
}
