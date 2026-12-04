//! What kind of PC this is, for the "This PC" card.

use serde::Serialize;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use winreg::enums::*;
use winreg::RegKey;

#[derive(Serialize)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PcInfo {
    pub cpu: String,
    pub gpu: String,
    pub ram_gb: f64,
    pub on_battery: bool,
    pub screen: Screen,
}

fn cpu_name() -> String {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0")
        .and_then(|k| k.get_value::<String, _>("ProcessorNameString"))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "Unknown processor".into())
}

fn gpu_name() -> String {
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return "Unknown graphics".into() };
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let Ok(desc) = adapter.GetDesc1() else { continue };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            return String::from_utf16_lossy(&desc.Description[..len]);
        }
    }
    "Unknown graphics".into()
}

pub fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).is_ok() && s.ACLineStatus == 0 }
}

pub fn read() -> PcInfo {
    let mut mem = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let ram_gb = unsafe {
        if GlobalMemoryStatusEx(&mut mem).is_ok() {
            ((mem.ullTotalPhys as f64 / 1_073_741_824.0) * 10.0).round() / 10.0
        } else {
            0.0
        }
    };
    let (width, height, refresh) = crate::session::current_resolution().unwrap_or((0, 0, 0));
    PcInfo { cpu: cpu_name(), gpu: gpu_name(), ram_gb, on_battery: on_battery(), screen: Screen { width, height, refresh } }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_something_sensible() {
        let pc = super::read();
        assert!(pc.ram_gb > 0.5);
        assert!(!pc.cpu.is_empty());
        assert!(!pc.gpu.is_empty());
        assert!(pc.screen.width >= 640);
    }
}
