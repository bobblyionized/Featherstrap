//! Multi-instance. Roblox decides it is "the" client by owning a named mutex; if another
//! process already holds that name, each client carries on without closing the others.
//! This is the same unofficial trick Bloxstrap and MultiBloxy use. Nothing inside Roblox
//! is touched: we only create a named object of our own before it starts.

use crate::wide;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;

/// Checked against the live client (Dec 2026): Roblox creates a mutex with this name, and
/// with it already held two windows stay open; without it the second launch replaces the
/// first. Roblox also has an event called ROBLOX_singletonEvent, which we leave alone.
const NAMES: [&str; 1] = ["ROBLOX_singletonMutex"];

pub struct SingletonHold(Vec<HANDLE>);

impl SingletonHold {
    pub fn count(&self) -> usize {
        self.0.len()
    }
}

impl Drop for SingletonHold {
    fn drop(&mut self) {
        for h in &self.0 {
            unsafe {
                let _ = CloseHandle(*h);
            }
        }
    }
}

/// A named mutex of our own. `claim` returns None when another process already has it,
/// which is how the first watcher becomes the one that owns the Windows session changes.
pub struct Claim(HANDLE);

impl Drop for Claim {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn claim(name: &str) -> Option<Claim> {
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    let w = wide(name);
    unsafe {
        let h = CreateMutexW(None, false, PCWSTR(w.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return None;
        }
        Some(Claim(h))
    }
}

/// Call before Roblox starts and keep the result alive for as long as it runs.
pub fn hold() -> SingletonHold {
    let mut handles = Vec::new();
    for name in NAMES {
        let w = wide(name);
        if let Ok(h) = unsafe { CreateMutexW(None, true, PCWSTR(w.as_ptr())) } {
            handles.push(h);
        }
    }
    SingletonHold(handles)
}
