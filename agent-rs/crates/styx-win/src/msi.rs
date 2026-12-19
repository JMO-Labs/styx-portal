//! Self-update through a Windows Installer major upgrade, with rollback to the previous MSI.
//!
//! The updater runs as SYSTEM from a protected copy of the exe (see `launch_updater`), so it
//! survives the installer stopping the service. Every file it reads or writes has a fixed path under
//! the secured state dir; the only external input is the staged MSI the update runner has already
//! verified (sha256 + size) inside `<state>\.update-staging`.
use crate::privacy::system_dir;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use styx_core::update::runner::{Installer, StagedFile};
use windows::Win32::System::ApplicationInstallationAndServicing::{
    MsiEnumRelatedProductsW, MsiGetProductInfoW,
};
use windows::core::{PCWSTR, PWSTR, w};

/// Must equal `UpgradeCode` in `installer/Product.wxs` (checked by a test).
pub const UPGRADE_CODE: &str = "{828A6662-4699-4FB5-9802-F13D7E8AFD34}";
const OK_CODES: [i32; 2] = [0, 3010]; // 3010: success, reboot needed (we pass /norestart)

pub struct MsiInstaller {
    state: PathBuf,
}

impl MsiInstaller {
    pub fn new(state_dir: &Path) -> Self {
        MsiInstaller {
            state: state_dir.to_path_buf(),
        }
    }

    fn cache(&self) -> PathBuf {
        self.state.join("msi-cache")
    }
    fn previous(&self) -> PathBuf {
        self.cache().join("previous.msi")
    }
    fn log(&self, name: &str) -> PathBuf {
        self.state.join("logs").join(name)
    }

    fn msiexec(&self, msi: &Path, log: &Path) -> Result<(), String> {
        let exe = system_dir()?.join("msiexec.exe");
        let _ = std::fs::create_dir_all(self.state.join("logs"));
        let st = Command::new(exe)
            .args(["/i"])
            .arg(msi)
            .args(["/qn", "/norestart", "/l*v"])
            .arg(log)
            .status()
            .map_err(|e| format!("cannot run msiexec: {e}"))?;
        match st.code() {
            Some(c) if OK_CODES.contains(&c) => Ok(()),
            Some(c) => Err(format!("msiexec exited {c}")),
            None => Err("msiexec was terminated".into()),
        }
    }
}

/// The installed product's cached package (`C:\Windows\Installer\xxxx.msi`), found by upgrade code.
fn installed_package() -> Option<PathBuf> {
    let upgrade: Vec<u16> = UPGRADE_CODE.encode_utf16().chain(Some(0)).collect();
    let mut code = [0u16; 39];
    // SAFETY: NUL-terminated upgrade code; `code` is the 39-char buffer the API requires.
    if unsafe {
        MsiEnumRelatedProductsW(
            PCWSTR(upgrade.as_ptr()),
            Some(0),
            0,
            PWSTR(code.as_mut_ptr()),
        )
    } != 0
    {
        return None;
    }
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    // SAFETY: `code` is NUL-terminated; `buf`/`len` describe a writable buffer.
    let r = unsafe {
        MsiGetProductInfoW(
            PCWSTR(code.as_ptr()),
            w!("LocalPackage"),
            Some(PWSTR(buf.as_mut_ptr())),
            Some(&mut len),
        )
    };
    (r == 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

/// Msiexec logs are UTF-16 with a BOM on some versions, ANSI on others.
pub fn decode_log(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

pub fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

impl Installer for MsiInstaller {
    fn install(&self, staged: &[StagedFile]) -> Result<(), String> {
        let [f] = staged else {
            return Err("expected exactly one MSI in the update".into());
        };
        if f.path.extension().and_then(|e| e.to_str()) != Some("msi") {
            return Err(format!("{} is not an MSI", f.local));
        }
        // Rollback material: the package the running version was installed from.
        std::fs::create_dir_all(self.cache()).map_err(|e| e.to_string())?;
        let cached =
            installed_package().ok_or("cannot find the installed package to roll back to")?;
        std::fs::copy(&cached, self.previous())
            .map_err(|e| format!("cannot save previous.msi: {e}"))?;
        self.msiexec(&f.path, &self.log("msi-upgrade.log"))
    }

    /// The MSI starts the new service itself.
    fn restart_agent(&self) -> Result<(), String> {
        Ok(())
    }

    /// Reinstall the previous MSI over the new one. Every build's `MajorUpgrade` carries
    /// `AllowDowngrades="yes"`, which is what makes installing an older version legal.
    fn rollback(&self) -> Result<(), String> {
        if !self.previous().is_file() {
            return Err("no previous.msi to roll back to".into());
        }
        self.msiexec(&self.previous(), &self.log("msi-rollback.log"))
    }

    fn diagnostics(&self) -> String {
        std::fs::read(self.log("msi-upgrade.log"))
            .map(|b| last_lines(&decode_log(&b), 20))
            .unwrap_or_else(|e: io::Error| format!("no msi log: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrade_code_matches_the_wxs() {
        let wxs = include_str!("../../../installer/Product.wxs");
        let code = UPGRADE_CODE.trim_matches(['{', '}']);
        assert!(wxs.contains(code), "UpgradeCode drifted from Product.wxs");
    }

    #[test]
    fn log_decoding_and_tail() {
        let mut b = vec![0xFF, 0xFE];
        b.extend(
            "one\ntwo\n\nthree\n"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        assert_eq!(decode_log(&b), "one\ntwo\n\nthree\n");
        assert_eq!(last_lines("a\nb\n\nc\nd", 2), "c\nd");
        assert_eq!(decode_log(b"plain"), "plain");
    }

    #[test]
    fn rollback_without_previous_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        assert!(MsiInstaller::new(d.path()).rollback().is_err());
    }
}
