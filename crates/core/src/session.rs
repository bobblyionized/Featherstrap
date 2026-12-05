//! Windows tuning that lasts only while Roblox runs.
//!
//! Every change is written to restore.json *before* it is made, and undone when Roblox
//! exits. If the watcher dies first, the next Featherstrap start finds the journal and
//! undoes it then. The screen resolution is changed with CDS_FULLSCREEN, which Windows
//! itself reverts when the process that asked for it exits.

use crate::config::{Config, Resolution};
use crate::{paths, process, wide};
use serde::{Deserialize, Serialize};
use std::path::Path;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsW, CDS_FULLSCREEN, CDS_TYPE, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
    DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE,
};
use winreg::enums::*;
use winreg::RegKey;

// The power-mode ("overlay scheme") functions are exported by powrprof.dll but are not in
// the SDK import library, so they are looked up at run time. Missing = feature skipped.
type OverlayFn = unsafe extern "system" fn(*mut GUID) -> u32;

fn powrprof_fn(name: &[u8]) -> Option<OverlayFn> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    let dll = wide("powrprof.dll");
    unsafe {
        let module = LoadLibraryW(PCWSTR(dll.as_ptr())).ok()?;
        let f = GetProcAddress(module, windows::core::PCSTR(name.as_ptr()))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, OverlayFn>(f))
    }
}

#[allow(non_snake_case)]
unsafe fn PowerGetActualOverlayScheme(scheme: *mut GUID) -> u32 {
    match powrprof_fn(b"PowerGetActualOverlayScheme\0") {
        Some(f) => f(scheme),
        None => u32::MAX,
    }
}

#[allow(non_snake_case)]
unsafe fn PowerSetActiveOverlayScheme(scheme: *const GUID) -> u32 {
    match powrprof_fn(b"PowerSetActiveOverlayScheme\0") {
        Some(f) => f(scheme as *mut GUID),
        None => u32::MAX,
    }
}

/// Windows' "Best performance" power mode.
const BEST_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

const FSO_KEY: &str = "Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers";
const GPU_KEY: &str = "Software\\Microsoft\\DirectX\\UserGpuPreferences";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Entry {
    /// The power mode that was active before (as a u128 GUID in hex).
    PowerOverlay { previous: String },
    /// An HKCU string value: its old data, or None if it did not exist.
    RegistryValue { key: String, name: String, previous: Option<String> },
    /// An HKCU number value: its old data, or None if it did not exist.
    RegistryDword { key: String, name: String, previous: Option<u32> },
    /// A background app we slowed down.
    Throttled { pid: u32, created: u64, previous_priority: u32 },
    /// A background app we froze. Written before the freeze, so it is always undone.
    Paused { pid: u32, created: u64 },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Journal {
    pub owner_pid: u32,
    pub entries: Vec<Entry>,
}

impl Journal {
    pub fn load(path: &Path) -> Option<Journal> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, bytes);
        }
    }

    /// Records an entry on disk first, so a crash right after still leaves a trail.
    fn record(&mut self, path: &Path, e: Entry) {
        self.entries.push(e);
        self.save(path);
    }

    /// Undoes everything, newest first, then deletes the journal file.
    pub fn restore(&self, path: &Path) {
        for e in self.entries.iter().rev() {
            match e {
                Entry::PowerOverlay { previous } => {
                    if let Ok(v) = u128::from_str_radix(previous, 16) {
                        let g = GUID::from_u128(v);
                        unsafe {
                            PowerSetActiveOverlayScheme(&g);
                        }
                    }
                }
                Entry::RegistryValue { key, name, previous } => restore_reg(key, name, previous.as_deref()),
                Entry::RegistryDword { key, name, previous } => {
                    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
                    match previous {
                        Some(v) => {
                            if let Ok((k, _)) = hkcu.create_subkey(key) {
                                let _ = k.set_value(name, v);
                            }
                        }
                        None => {
                            if let Ok(k) = hkcu.open_subkey_with_flags(key, KEY_SET_VALUE) {
                                let _ = k.delete_value(name);
                            }
                        }
                    }
                }
                Entry::Throttled { pid, created, previous_priority } => {
                    process::unthrottle(*pid, *created, *previous_priority)
                }
                Entry::Paused { pid, created } => {
                    process::resume(*pid, *created);
                }
            }
        }
        let _ = std::fs::remove_file(path);
    }
}

fn restore_reg(key: &str, name: &str, previous: Option<&str>) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match previous {
        Some(v) => {
            if let Ok((k, _)) = hkcu.create_subkey(key) {
                let _ = k.set_value(name, &v);
            }
        }
        None => {
            if let Ok(k) = hkcu.open_subkey_with_flags(key, KEY_SET_VALUE) {
                let _ = k.delete_value(name);
            }
        }
    }
}

fn set_reg(journal: &mut Journal, path: &Path, key: &str, name: &str, value: &str) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let previous: Option<String> = hkcu.open_subkey(key).ok().and_then(|k| k.get_value(name).ok());
    if previous.as_deref() == Some(value) {
        return;
    }
    journal.record(path, Entry::RegistryValue { key: key.into(), name: name.into(), previous });
    if let Ok((k, _)) = hkcu.create_subkey(key) {
        let _ = k.set_value(name, &value);
    }
}

fn process_alive(pid: u32) -> bool {
    pid != 0 && process::list().iter().any(|p| p.pid == pid)
}

/// Run at every start: if a journal was left behind by a watcher that is gone, undo it.
pub fn recover_if_orphaned() {
    let path = paths::restore_file();
    if let Some(j) = Journal::load(&path) {
        if !process_alive(j.owner_pid) {
            crate::log(format!("restoring {} leftover session change(s)", j.entries.len()));
            j.restore(&path);
        }
    }
}

/// A live session. Dropping it without calling `end` leaves the journal for recovery.
pub struct Session {
    journal: Journal,
    path: std::path::PathBuf,
    resolution_changed: bool,
}

impl Session {
    /// Applies everything the config asks for. `player_exe` is the Roblox exe the
    /// per-program settings are keyed on.
    pub fn begin(config: &Config, player_exe: &Path) -> Session {
        let path = paths::restore_file();
        let mut s = Session {
            journal: Journal { owner_pid: std::process::id(), entries: vec![] },
            path,
            resolution_changed: false,
        };
        s.journal.save(&s.path);
        let exe = player_exe.display().to_string();
        let cfg = &config.session;

        if cfg.disable_fso {
            set_reg(&mut s.journal, &s.path, FSO_KEY, &exe, "~ DISABLEDXMAXIMIZEDWINDOWEDMODE");
        }
        if cfg.high_priority {
            // Harmless on a one-GPU laptop; on a two-GPU machine it picks the fast one.
            // The second setting is Windows' "Optimizations for windowed games" for this
            // one program: it presents windowed Direct3D frames the low-delay way.
            set_reg(&mut s.journal, &s.path, GPU_KEY, &exe, "GpuPreference=2;SwapEffectUpgradeEnable=1;");
        }
        if cfg.game_mode {
            set_reg_dword(&mut s.journal, &s.path, GAME_BAR_KEY, "AutoGameModeEnabled", 1);
            set_reg_dword(&mut s.journal, &s.path, GAME_BAR_KEY, "AllowAutoGameMode", 1);
        }
        if cfg.power_mode {
            let mut current = GUID::zeroed();
            let got = unsafe { PowerGetActualOverlayScheme(&mut current) };
            if got == 0 && current != BEST_PERFORMANCE {
                s.journal.record(&s.path, Entry::PowerOverlay { previous: format!("{:032x}", current.to_u128()) });
                let rc = unsafe { PowerSetActiveOverlayScheme(&BEST_PERFORMANCE) };
                if rc != 0 {
                    crate::log(format!("power mode change refused (code {rc})"));
                }
            }
        }
        if !cfg.eco_apps.is_empty() {
            for t in process::throttle(&cfg.eco_apps) {
                s.journal.record(
                    &s.path,
                    Entry::Throttled { pid: t.pid, created: t.created, previous_priority: t.previous_priority },
                );
            }
        }
        if !cfg.pause_apps.is_empty() {
            let (mut count, mut mb) = (0, 0);
            for t in process::pause_targets(&cfg.pause_apps, &paths::versions()) {
                s.journal.record(&s.path, Entry::Paused { pid: t.pid, created: t.created });
                match process::pause(t.pid, t.created) {
                    Some(held) => {
                        count += 1;
                        mb += held;
                    }
                    None => crate::log(format!("could not pause {} (pid {})", t.name, t.pid)),
                }
            }
            crate::log(format!("paused {count} process(es) holding {mb} MB"));
        }
        if let Some(res) = cfg.lower_resolution {
            match set_resolution(res) {
                Ok(changed) => s.resolution_changed = changed,
                Err(e) => crate::log(format!("resolution change failed: {e}")),
            }
        }
        crate::log(format!("session started with {} journaled change(s)", s.journal.entries.len()));
        s
    }

    pub fn change_count(&self) -> usize {
        self.journal.entries.len()
    }

    pub fn end(self) {
        if self.resolution_changed {
            reset_resolution();
        }
        self.journal.restore(&self.path);
        crate::log("session changes restored");
    }
}

fn current_mode() -> Option<DEVMODEW> {
    let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut dm).as_bool().then_some(dm) }
}

pub fn current_resolution() -> Option<(u32, u32, u32)> {
    current_mode().map(|m| (m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency))
}

/// Resolutions the main screen supports at its current refresh rate and colour depth,
/// largest first. Tiny modes are left out.
pub fn display_modes() -> Vec<Resolution> {
    let Some(cur) = current_mode() else { return vec![] };
    let mut out: Vec<Resolution> = Vec::new();
    let mut i = 0u32;
    loop {
        let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        let ok = unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_DISPLAY_SETTINGS_MODE(i), &mut dm) };
        if !ok.as_bool() {
            break;
        }
        i += 1;
        if dm.dmBitsPerPel != cur.dmBitsPerPel || dm.dmPelsWidth < 1024 || dm.dmPelsHeight < 720 {
            continue;
        }
        let r = Resolution { width: dm.dmPelsWidth, height: dm.dmPelsHeight };
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out.sort_by(|a, b| (b.width * b.height).cmp(&(a.width * a.height)));
    out
}

/// A lower mode for playing: the largest one with the same shape as the current mode and
/// between 40% and 65% of its pixels. None if the screen offers nothing like that.
pub fn recommended_low_resolution() -> Option<Resolution> {
    let (w, h, _) = current_resolution()?;
    pick_low_resolution(w, h, &display_modes())
}

pub fn pick_low_resolution(w: u32, h: u32, modes: &[Resolution]) -> Option<Resolution> {
    pick_in_band(w, h, modes, 0.40..=0.65, true)
}

/// The smallest sensible mode, for Maximum: roughly a quarter to a half of the pixels.
pub fn aggressive_low_resolution() -> Option<Resolution> {
    let (w, h, _) = current_resolution()?;
    pick_aggressive(w, h, &display_modes())
}

pub fn pick_aggressive(w: u32, h: u32, modes: &[Resolution]) -> Option<Resolution> {
    // The smallest same-shape mode in the hard band; if the screen offers none that
    // small, fall back to the gentler pick so Maximum still lowers something.
    pick_in_band(w, h, modes, 0.22..=0.50, false).or_else(|| pick_low_resolution(w, h, modes))
}

fn pick_in_band(
    w: u32,
    h: u32,
    modes: &[Resolution],
    band: std::ops::RangeInclusive<f64>,
    largest: bool,
) -> Option<Resolution> {
    let (pixels, shape) = ((w * h) as f64, w as f64 / h as f64);
    let candidates = modes.iter().filter(|m| ((m.width as f64 / m.height as f64) - shape).abs() < 0.012).filter(|m| {
        let share = (m.width * m.height) as f64 / pixels;
        band.contains(&share)
    });
    if largest {
        candidates.max_by_key(|m| m.width * m.height).copied()
    } else {
        candidates.min_by_key(|m| m.width * m.height).copied()
    }
}

const GAME_BAR_KEY: &str = "Software\\Microsoft\\GameBar";

fn set_reg_dword(journal: &mut Journal, path: &Path, key: &str, name: &str, value: u32) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let previous: Option<u32> = hkcu.open_subkey(key).ok().and_then(|k| k.get_value(name).ok());
    if previous == Some(value) {
        return;
    }
    journal.record(path, Entry::RegistryDword { key: key.into(), name: name.into(), previous });
    if let Ok((k, _)) = hkcu.create_subkey(key) {
        let _ = k.set_value(name, &value);
    }
}

/// Temporarily switches the screen resolution. Ok(false) if it was already that size.
pub fn set_resolution(res: Resolution) -> anyhow::Result<bool> {
    let Some(mut dm) = current_mode() else { anyhow::bail!("could not read the current display mode") };
    if dm.dmPelsWidth == res.width && dm.dmPelsHeight == res.height {
        return Ok(false);
    }
    if !display_modes().contains(&res) {
        anyhow::bail!("{}x{} is not a mode this screen supports", res.width, res.height);
    }
    dm.dmPelsWidth = res.width;
    dm.dmPelsHeight = res.height;
    dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
    let rc = unsafe { ChangeDisplaySettingsExW(PCWSTR::null(), Some(&dm), None, CDS_FULLSCREEN, None) };
    if rc != DISP_CHANGE_SUCCESSFUL {
        anyhow::bail!("Windows refused the display mode (code {})", rc.0);
    }
    Ok(true)
}

pub fn reset_resolution() {
    unsafe {
        let _ = ChangeDisplaySettingsExW(PCWSTR::null(), None, None, CDS_TYPE(0), None);
    }
}

/// Used by tests and diagnostics: the current power mode GUID as hex.
pub fn current_power_overlay() -> Option<String> {
    let mut g = GUID::zeroed();
    (unsafe { PowerGetActualOverlayScheme(&mut g) } == 0).then(|| format!("{:032x}", g.to_u128()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_round_trips_and_restores_registry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("restore.json");
        let key = "Software\\FeatherstrapTest";
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (k, _) = hkcu.create_subkey(key).unwrap();
        k.set_value("existing", &"old").unwrap();

        let mut j = Journal { owner_pid: 1, entries: vec![] };
        set_reg(&mut j, &path, key, "existing", "new");
        set_reg(&mut j, &path, key, "fresh", "value");
        assert_eq!(k.get_value::<String, _>("existing").unwrap(), "new");
        assert_eq!(k.get_value::<String, _>("fresh").unwrap(), "value");

        // What is on disk is what would be recovered after a crash.
        let on_disk = Journal::load(&path).unwrap();
        assert_eq!(on_disk, j);
        assert_eq!(on_disk.entries.len(), 2);

        on_disk.restore(&path);
        assert_eq!(k.get_value::<String, _>("existing").unwrap(), "old");
        assert!(k.get_value::<String, _>("fresh").is_err());
        assert!(!path.exists());
        hkcu.delete_subkey_all(key).unwrap();
    }

    #[test]
    fn low_resolution_keeps_the_screen_shape() {
        let m = |w, h| Resolution { width: w, height: h };
        let modes = [m(2256, 1504), m(1920, 1200), m(1920, 1080), m(1680, 1050), m(1440, 900), m(1280, 800), m(1248, 832), m(1024, 768)];
        // 16:10 at 1920x1200 -> 1440x900 (56%), not 1680x1050 (77%) and not a 3:2 or 4:3 mode.
        assert_eq!(pick_low_resolution(1920, 1200, &modes), Some(m(1440, 900)));
        // 3:2 at 2256x1504 -> nothing in range with that shape except none here (1248x832 is 31%).
        assert_eq!(pick_low_resolution(2256, 1504, &modes), None);
        assert_eq!(pick_low_resolution(1280, 800, &modes), None);
    }

    #[test]
    fn number_values_are_journaled_and_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("restore.json");
        let key = "Software\\FeatherstrapTest3";
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (k, _) = hkcu.create_subkey(key).unwrap();
        k.set_value("mode", &0u32).unwrap();
        let mut j = Journal { owner_pid: 1, entries: vec![] };
        set_reg_dword(&mut j, &path, key, "mode", 1);
        set_reg_dword(&mut j, &path, key, "fresh", 1);
        assert_eq!(k.get_value::<u32, _>("mode").unwrap(), 1);
        Journal::load(&path).unwrap().restore(&path);
        assert_eq!(k.get_value::<u32, _>("mode").unwrap(), 0);
        assert!(k.get_value::<u32, _>("fresh").is_err());
        hkcu.delete_subkey_all(key).unwrap();
    }

    #[test]
    fn setting_the_same_value_is_not_journaled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("restore.json");
        let key = "Software\\FeatherstrapTest2";
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (k, _) = hkcu.create_subkey(key).unwrap();
        k.set_value("v", &"same").unwrap();
        let mut j = Journal::default();
        set_reg(&mut j, &path, key, "v", "same");
        assert!(j.entries.is_empty());
        hkcu.delete_subkey_all(key).unwrap();
    }

    #[test]
    fn display_modes_include_the_current_one() {
        if let Some((w, h, _)) = current_resolution() {
            let modes = display_modes();
            assert!(modes.contains(&Resolution { width: w, height: h }) || modes.is_empty());
            // Asking for the size we already have changes nothing.
            if !modes.is_empty() {
                assert_eq!(set_resolution(Resolution { width: w, height: h }).unwrap(), false);
            }
        }
    }
}
