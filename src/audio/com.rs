use windows::core::PWSTR;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED};

struct ComGuard(bool);

impl ComGuard {
    fn new() -> Self {
        // Fails with RPC_E_CHANGED_MODE on an STA thread; objects then stay bound to that thread.
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

thread_local! {
    static COM: ComGuard = ComGuard::new();
}

/// Initialises COM for the current thread once.
pub fn ensure() {
    COM.with(|_| {});
}

pub fn on_mta_thread<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                ensure();
                f()
            })
            .join()
            .expect("audio worker thread panicked")
    })
}

/// Converts a COM-allocated wide string to `String` and frees it.
pub fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}
