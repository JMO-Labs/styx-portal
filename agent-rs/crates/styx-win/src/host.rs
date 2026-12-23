//! Host facts for registration: hostname, OS from the registry, GPUs from DXGI.
use crate::fmt::{self, Gpu};
use serde_json::{Value, json};
use std::path::PathBuf;
use styx_core::platform::HostInfo;
use windows::Win32::Foundation::{ERROR_SUCCESS, FILETIME, HANDLE};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::SystemInformation::{
    ComputerNameDnsHostname, GetComputerNameExW, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::Shell::{FOLDERID_ProgramData, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{GUID, PCWSTR, PWSTR, w};

const NT_KEY: PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");

pub fn hostname() -> String {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is writable for `len` u16s; the API updates `len` to the chars written.
    let ok = unsafe {
        GetComputerNameExW(
            ComputerNameDnsHostname,
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    match ok {
        Ok(()) => String::from_utf16_lossy(&buf[..len as usize]),
        Err(_) => std::env::var("COMPUTERNAME").unwrap_or_default(),
    }
}

/// The `(idle, total)` time of all processors since boot, in 100 ns.
pub fn cpu_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = <(FILETIME, FILETIME, FILETIME)>::default();
    // SAFETY: three writable FILETIMEs.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some((ticks(idle), ticks(kernel) + ticks(user))) // the kernel's time counts the idle time
}

/// Physical memory in use, in percent.
pub fn mem_used_pct() -> Option<u32> {
    let mut m = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `dwLength` tells the call the size of the struct it fills.
    unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
    Some(m.dwMemoryLoad)
}

fn reg_string(name: PCWSTR) -> String {
    let mut buf = [0u16; 256];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    // SAFETY: `buf` is valid for `bytes` bytes; RegGetValueW NUL-terminates REG_SZ results.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            NT_KEY,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if r != ERROR_SUCCESS {
        return String::new();
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn reg_dword(name: PCWSTR) -> u32 {
    let mut v = 0u32;
    let mut bytes = 4u32;
    // SAFETY: `v` is a valid 4-byte out buffer for a REG_DWORD.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            NT_KEY,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut v as *mut u32).cast()),
            Some(&mut bytes),
        )
    };
    if r == ERROR_SUCCESS { v } else { 0 }
}

pub fn os_info() -> Value {
    let build: u32 = reg_string(w!("CurrentBuild")).parse().unwrap_or(0);
    let ubr = reg_dword(w!("UBR"));
    let mut version = reg_string(w!("DisplayVersion"));
    if version.is_empty() {
        version = reg_string(w!("ReleaseId"));
    }
    let product = fmt::product_name(&reg_string(w!("ProductName")), build);
    json!({
        "name": "Windows",
        "pretty_name": fmt::pretty_name(&product, &version, build, ubr),
        "version_id": version,
        "kernel": build.to_string(),
        "arch": std::env::consts::ARCH,
    })
}

/// Hardware adapters (software ones such as "Microsoft Basic Render Driver" excluded).
pub fn gpus() -> Vec<Gpu> {
    // SAFETY: plain COM factory creation; the interface wrappers release on drop.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return vec![];
    };
    let mut out = vec![];
    for i in 0.. {
        // SAFETY: `factory` is a live COM object; enumeration ends with DXGI_ERROR_NOT_FOUND.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else {
            break;
        };
        // SAFETY: `adapter` is a live COM object.
        let Ok(d) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if !fmt::is_real_gpu(d.VendorId, d.Flags) {
            continue;
        }
        let n = d
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(d.Description.len());
        out.push(Gpu {
            name: String::from_utf16_lossy(&d.Description[..n]),
            vendor_id: d.VendorId,
            vram_mb: (d.DedicatedVideoMemory / (1024 * 1024)) as u64,
        });
    }
    out
}

pub fn host_info() -> HostInfo {
    HostInfo {
        hostname: hostname(),
        os_info: os_info(),
        gpu_info: fmt::gpu_json(&gpus()),
    }
}

/// A shell known folder as a path (SYSTEM-safe: no token).
pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: returns a CoTaskMem string we copy and free exactly once.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, Some(HANDLE::default())).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

pub fn program_data() -> PathBuf {
    known_folder(&FOLDERID_ProgramData).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_facts_are_populated() {
        let h = host_info();
        assert!(!h.hostname.is_empty());
        let pn = h.os_info["pretty_name"].as_str().unwrap();
        assert!(pn.starts_with("Windows "), "{pn}");
        assert!(pn.contains("(build "), "{pn}");
        assert!(h.gpu_info["gpus"].is_array());
    }

    #[test]
    fn resource_use_is_read() {
        let (idle, total) = cpu_times().unwrap();
        assert!(total >= idle && total > 0, "{idle} of {total}");
        assert!((1..=100).contains(&mem_used_pct().unwrap()));
    }

    #[test]
    fn program_data_exists() {
        assert!(program_data().is_dir());
    }
}
