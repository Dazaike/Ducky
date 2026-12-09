use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Media::Audio::ISimpleAudioVolume;

use super::com;

const STEP: Duration = Duration::from_millis(20);

pub struct FadeTarget {
    pub volume: ISimpleAudioVolume,
    pub from: f32,
    pub to: f32,
    pub restore_mute: bool,
}

impl FadeTarget {
    fn set_mute(&self, muted: bool) {
        // The session may have ended; nothing to restore then.
        let _ = unsafe { self.volume.SetMute(muted, std::ptr::null()) };
    }

    fn set_volume(&self, level: f32) {
        let _ = unsafe { self.volume.SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null()) };
    }
}

/// Runs volume fades on a worker thread; a newer fade or [`cancel`](Self::cancel) supersedes the running one.
#[derive(Default)]
pub struct Fader {
    generation: Arc<AtomicU64>,
}

impl Fader {
    pub fn cancel(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn snap(&self, targets: &[FadeTarget]) {
        self.cancel();
        for target in targets {
            target.set_mute(false);
            target.set_volume(target.to);
            target.set_mute(target.restore_mute);
        }
    }

    pub fn fade(
        &self,
        targets: Vec<FadeTarget>,
        duration_ms: i32,
        on_complete: Option<Box<dyn FnOnce() + Send>>,
    ) {
        if targets.is_empty() {
            if let Some(done) = on_complete {
                done();
            }
            return;
        }

        if duration_ms <= 0 {
            self.snap(&targets);
            if let Some(done) = on_complete {
                done();
            }
            return;
        }

        let mine = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let generation = self.generation.clone();
        let steps = (duration_ms / STEP.as_millis() as i32).max(1);

        std::thread::spawn(move || {
            com::ensure();
            for target in &targets {
                target.set_mute(false);
            }

            for step in 1..=steps {
                if generation.load(Ordering::SeqCst) != mine {
                    return; // Superseded by a newer fade or an emergency restore.
                }
                let t = step as f32 / steps as f32;
                for target in &targets {
                    target.set_volume(target.from + (target.to - target.from) * t);
                }
                if step < steps {
                    std::thread::sleep(STEP);
                }
            }

            for target in &targets {
                target.set_mute(target.restore_mute);
            }
            if let Some(done) = on_complete {
                done();
            }
        });
    }
}

// SAFETY: every thread that touches these interfaces is initialised as COM MTA, where WASAPI
// session interfaces are free-threaded.
unsafe impl Send for FadeTarget {}
