//! The Styx virtual display driver (`drivers/styxvda`) on this machine, installed without a paid
//! code-signing certificate.
//!
//! The MSI carries the driver package unsigned, beside `sign-install.ps1`. [`ensure`] copies it
//! to a fixed directory in the state dir and has the script sign its catalog with a certificate
//! made for this machine alone: trusted as a root and a publisher, its private key deleted once
//! the catalog is signed, so nothing else can ever be signed with it. Secure Boot stays on: a
//! package signed by a trusted publisher installs like any other. The script adds the package
//! to the driver store; the root-enumerated device is then created here, as `devcon install`
//! would. [`remove`] undoes all of it.
use crate::devio::Dev;
use crate::styxvda::INTERFACE;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DICD_GENERATE_ID, DICS_FLAG_CONFIGSPECIFIC, DICS_PROPCHANGE, DIF_PROPERTYCHANGE,
    DIF_REGISTERDEVICE, DIF_REMOVE, DIGCF_ALLCLASSES, DIGCF_PRESENT, GUID_DEVCLASS_DISPLAY,
    HDEVINFO, INSTALLFLAG_FORCE, SP_CLASSINSTALL_HEADER, SP_DEVINFO_DATA, SP_PROPCHANGE_PARAMS,
    SPDRP_HARDWAREID, SUOI_FORCEDELETE, SetupDiCallClassInstaller, SetupDiCreateDeviceInfoList,
    SetupDiCreateDeviceInfoW, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
    SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW, SetupDiSetClassInstallParamsW,
    SetupDiSetDeviceRegistryPropertyW, SetupUninstallOEMInfW, UpdateDriverForPlugAndPlayDevicesW,
};
use windows::core::{HSTRING, PCWSTR, w};

const HARDWARE_ID: &str = "Root\\Styx\\StyxVDA";
const INF: &str = "StyxVDA.inf";
const FILES: [&str; 3] = [INF, "StyxVDA.dll", "styxvda.cat"];
const SCRIPT: &str = "sign-install.ps1";
const START_TIMEOUT: Duration = Duration::from_secs(15);

/// Install the package in `pkg` unless this machine already runs it: `Ok(false)` when the copy
/// in `<state>\driver` matches it and the device answers, `Ok(true)` after installing.
pub fn ensure(pkg: &Path, state: &Path) -> Result<bool, String> {
    // The catalog signed here is trusted machine-wide: stage it only where SYSTEM and
    // Administrators alone can write.
    crate::acl::secure_state_dir(state).map_err(|e| format!("secure {}: {e}", state.display()))?;
    let dest = state.join("driver");
    // The catalog is compared by neither copy: ours is signed.
    let same = FILES[..2].iter().all(
        |f| matches!((fs::read(pkg.join(f)), fs::read(dest.join(f))), (Ok(a), Ok(b)) if a == b),
    );
    if same && Dev::open(&INTERFACE).is_some() {
        return Ok(false);
    }
    let r = install(pkg, &dest);
    if r.is_err() {
        // A half-done copy must not pass for an installed driver on the next start.
        let _ = fs::remove_dir_all(&dest);
    }
    r.map(|()| true)
}

fn install(pkg: &Path, dest: &Path) -> Result<(), String> {
    let _ = fs::remove_dir_all(dest);
    fs::create_dir_all(dest).map_err(|e| format!("create {}: {e}", dest.display()))?;
    for f in FILES {
        fs::copy(pkg.join(f), dest.join(f)).map_err(|e| format!("copy {f}: {e}"))?;
    }
    script(&pkg.join(SCRIPT), &["-Pkg", &dest.to_string_lossy()])?;
    if !devices(|_, _| ())? {
        create_device(&dest.join(INF))?;
    }
    let end = Instant::now() + START_TIMEOUT;
    while Dev::open(&INTERFACE).is_none() {
        if Instant::now() >= end {
            return Err("the Styx virtual display device did not start".into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

/// Remove the device, the package from the driver store, this machine's Styx certificates, and
/// the state dir's copy. Every step runs; the first failure is returned.
pub fn remove(script_dir: &Path, state: &Path) -> Result<(), String> {
    crate::acl::secure_state_dir(state).map_err(|e| format!("secure {}: {e}", state.display()))?;
    let mut first = None;
    let mut note = |r: Result<(), String>| {
        if let Err(e) = r {
            first.get_or_insert(e);
        }
    };
    note(
        devices(|set, d| {
            // SAFETY: `d` is a member of the live set `set`.
            let _ = unsafe { SetupDiCallClassInstaller(DIF_REMOVE, set, Some(d)) };
        })
        .map(|_| ()),
    );
    note(published_infs().and_then(|infs| {
        for inf in infs {
            // SAFETY: a NUL-terminated file name; no reserved argument.
            if !unsafe {
                SetupUninstallOEMInfW(&HSTRING::from(inf.as_os_str()), SUOI_FORCEDELETE, None)
            }
            .as_bool()
            {
                return Err(format!("remove {} from the driver store", inf.display()));
            }
        }
        Ok(())
    }));
    note(script(&script_dir.join(SCRIPT), &["-Remove"]));
    let _ = fs::remove_dir_all(state.join("driver"));
    first.map_or(Ok(()), Err)
}

fn script(path: &Path, args: &[&str]) -> Result<(), String> {
    let ps = crate::privacy::system_dir()?.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let out = std::process::Command::new(ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(path)
        .args(args)
        .output()
        .map_err(|e| format!("start {SCRIPT}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let why = err
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("no details");
    Err(format!("{SCRIPT} exited {}: {why}", out.status))
}

/// Restart our device, as `devcon restart` would: Windows stops restarting a driver host that
/// crashed several times in a row and leaves the device failed until something restarts it.
/// Touches only devices with our hardware id; whether there was one.
pub fn restart() -> Result<bool, String> {
    let mut err = None;
    let found = devices(|set, d| {
        let params = SP_PROPCHANGE_PARAMS {
            ClassInstallHeader: SP_CLASSINSTALL_HEADER {
                cbSize: size_of::<SP_CLASSINSTALL_HEADER>() as u32,
                InstallFunction: DIF_PROPERTYCHANGE,
            },
            StateChange: DICS_PROPCHANGE,
            Scope: DICS_FLAG_CONFIGSPECIFIC,
            HwProfile: 0,
        };
        // SAFETY: `d` is a member of the live set `set`; `params` outlives both calls and its
        // header heads a struct of the size given.
        let r = unsafe {
            SetupDiSetClassInstallParamsW(
                set,
                Some(d),
                Some(&params.ClassInstallHeader),
                size_of::<SP_PROPCHANGE_PARAMS>() as u32,
            )
            .and_then(|()| SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, set, Some(d)))
        };
        if let Err(e) = r {
            err.get_or_insert(e.to_string());
        }
    })?;
    err.map_or(Ok(found), Err)
}

/// Call `f` on every present device with our hardware id; whether there was one.
fn devices(mut f: impl FnMut(HDEVINFO, &SP_DEVINFO_DATA)) -> Result<bool, String> {
    // SAFETY: all classes, present devices; destroyed below.
    let set = unsafe {
        SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_ALLCLASSES | DIGCF_PRESENT)
    }
    .map_err(|e| e.to_string())?;
    let mut found = false;
    for i in 0.. {
        let mut d = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: live set, `cbSize` set.
        if unsafe { SetupDiEnumDeviceInfo(set, i, &mut d) }.is_err() {
            break;
        }
        let mut buf = [0u8; 1024];
        // SAFETY: `d` belongs to `set`; `buf` is writable for its length.
        if unsafe {
            SetupDiGetDeviceRegistryPropertyW(set, &d, SPDRP_HARDWAREID, None, Some(&mut buf), None)
        }
        .is_err()
        {
            continue;
        }
        let wide: Vec<u16> = buf
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        if multi_sz_has(&wide, HARDWARE_ID) {
            found = true;
            f(set, &d);
        }
    }
    // SAFETY: created above, destroyed once.
    let _ = unsafe { SetupDiDestroyDeviceInfoList(set) };
    Ok(found)
}

fn multi_sz_has(wide: &[u16], id: &str) -> bool {
    wide.split(|&c| c == 0)
        .take_while(|s| !s.is_empty())
        .any(|s| String::from_utf16_lossy(s).eq_ignore_ascii_case(id))
}

/// Create the root-enumerated device and bind the package's driver to it.
fn create_device(inf: &Path) -> Result<(), String> {
    // SAFETY: a list for one new device of the display class; destroyed below.
    let set = unsafe { SetupDiCreateDeviceInfoList(Some(&GUID_DEVCLASS_DISPLAY), None) }
        .map_err(|e| e.to_string())?;
    let mut d = SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    };
    let ids: Vec<u8> = HARDWARE_ID
        .encode_utf16()
        .chain([0, 0])
        .flat_map(u16::to_le_bytes)
        .collect();
    // SAFETY: `set` is live, `d.cbSize` is set, `ids` is a double-NUL-terminated multi-string.
    let made = unsafe {
        SetupDiCreateDeviceInfoW(
            set,
            w!("Display"),
            &GUID_DEVCLASS_DISPLAY,
            PCWSTR::null(),
            None,
            DICD_GENERATE_ID,
            Some(&mut d),
        )
        .and_then(|()| SetupDiSetDeviceRegistryPropertyW(set, &mut d, SPDRP_HARDWAREID, Some(&ids)))
        .and_then(|()| SetupDiCallClassInstaller(DIF_REGISTERDEVICE, set, Some(&d)))
    };
    // SAFETY: created above, destroyed once.
    let _ = unsafe { SetupDiDestroyDeviceInfoList(set) };
    made.map_err(|e| format!("create the device: {e}"))?;
    // SAFETY: NUL-terminated strings that outlive the call.
    unsafe {
        UpdateDriverForPlugAndPlayDevicesW(
            None,
            &HSTRING::from(HARDWARE_ID),
            &HSTRING::from(inf.as_os_str()),
            INSTALLFLAG_FORCE,
            None,
        )
    }
    .map_err(|e| format!("bind the driver: {e}"))
}

/// The driver store's copies of our INF (`%windir%\INF\oem*.inf` naming our hardware id).
fn published_infs() -> Result<Vec<PathBuf>, String> {
    let dir = crate::privacy::system_dir()?
        .parent()
        .map(|w| w.join("INF"))
        .ok_or("no Windows directory")?;
    let needle: Vec<u16> = HARDWARE_ID.to_ascii_lowercase().encode_utf16().collect();
    let mut out = Vec::new();
    for e in fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if !(name.starts_with("oem") && name.ends_with(".inf")) {
            continue;
        }
        let Ok(bytes) = fs::read(e.path()) else {
            continue;
        };
        // Published INFs keep the package's encoding: ours is UTF-16 LE.
        let wide: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                let u = u16::from_le_bytes(*c);
                u8::try_from(u).map_or(u, |b| b.to_ascii_lowercase().into())
            })
            .collect();
        if wide.windows(needle.len()).any(|w| w == needle) {
            out.push(PathBuf::from(e.file_name()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_ids_match_in_a_multi_string_ignoring_case() {
        let w: Vec<u16> = "Foo\0root\\styx\\styxvda\0\0".encode_utf16().collect();
        assert!(multi_sz_has(&w, HARDWARE_ID));
        let w: Vec<u16> = "Root\\Styx\\StyxVDA2\0\0".encode_utf16().collect();
        assert!(!multi_sz_has(&w, HARDWARE_ID));
    }
}
