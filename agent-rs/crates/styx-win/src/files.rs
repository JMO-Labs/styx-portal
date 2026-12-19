//! The files route is served by a SYSTEM service on behalf of the console user. Without these
//! checks a user could plant a junction/ACL trick in Downloads and read what only SYSTEM can.
//! So: the base must be a real folder inside the user's profile, and every file is checked
//! against the user's own token before it is read.
use crate::session::{Owned, console_user_token};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
use windows::Win32::Security::{
    AccessCheck, DACL_SECURITY_INFORMATION, DuplicateToken, GENERIC_MAPPING,
    GROUP_SECURITY_INFORMATION, MapGenericMask, OWNER_SECURITY_INFORMATION, PRIVILEGE_SET,
    PSECURITY_DESCRIPTOR, SecurityImpersonation,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Downloads, FOLDERID_Profile, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::{GUID, PCWSTR};

const REPARSE: u32 = 0x400;

fn known_folder_for(id: &GUID, token: HANDLE) -> Option<PathBuf> {
    // SAFETY: `token` is live; the returned string is CoTaskMem, copied then freed once.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, Some(token)).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// `true` when `base` or any ancestor up to (not above) `root` is a reparse point.
fn has_reparse_between(base: &Path, root: &Path) -> bool {
    let mut cur = Some(base);
    while let Some(p) = cur {
        match std::fs::symlink_metadata(p) {
            Ok(m) if m.file_attributes() & REPARSE == 0 => {}
            _ => return true,
        }
        if p == root {
            return false;
        }
        cur = p.parent();
    }
    true // never reached the profile root
}

/// The console user's Downloads, or `None` unless it is a real folder under their profile.
pub fn user_downloads() -> Option<PathBuf> {
    let token = console_user_token()?;
    let downloads = known_folder_for(&FOLDERID_Downloads, token.0)?;
    let profile = known_folder_for(&FOLDERID_Profile, token.0)?;
    safe_base(&downloads, &profile)
}

/// Split out for testing: canonical `base` under canonical `profile`, no reparse points between.
pub fn safe_base(base: &Path, profile: &Path) -> Option<PathBuf> {
    let (base, profile) = (base.canonicalize().ok()?, profile.canonicalize().ok()?);
    if !base.starts_with(&profile) || has_reparse_between(&base, &profile) {
        return None;
    }
    Some(base)
}

struct Sd(PSECURITY_DESCRIPTOR);
impl Drop for Sd {
    fn drop(&mut self) {
        // SAFETY: allocated by GetNamedSecurityInfoW with LocalAlloc.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

/// Would the console user (not SYSTEM) be granted read/write on `path`? Any error denies.
pub fn access_ok(path: &Path, write: bool) -> bool {
    check(path, write).unwrap_or(false)
}

fn check(path: &Path, write: bool) -> Option<bool> {
    let primary = console_user_token()?;
    let mut imp = HANDLE::default();
    // SAFETY: live primary token; `imp` receives an impersonation duplicate owned below.
    unsafe { DuplicateToken(primary.0, SecurityImpersonation, &mut imp) }.ok()?;
    let imp = Owned(imp);
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: NUL-terminated path; the self-relative descriptor is freed by `Sd`.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(wide.as_ptr()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            &mut sd,
        )
    };
    if rc.0 != 0 {
        return None;
    }
    let _sd = Sd(sd);
    let mapping = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ.0,
        GenericWrite: FILE_GENERIC_WRITE.0,
        GenericExecute: FILE_GENERIC_EXECUTE.0,
        GenericAll: FILE_ALL_ACCESS.0,
    };
    let mut desired = if write {
        FILE_GENERIC_WRITE.0
    } else {
        FILE_GENERIC_READ.0
    };
    // SAFETY: valid in/out pointers.
    unsafe { MapGenericMask(&mut desired, &mapping) };
    let mut privs = PRIVILEGE_SET::default();
    let mut privs_len = std::mem::size_of::<PRIVILEGE_SET>() as u32;
    let (mut granted, mut status) = (0u32, windows::core::BOOL(0));
    // SAFETY: descriptor and impersonation token are live; out pointers are valid locals.
    unsafe {
        AccessCheck(
            sd,
            imp.0,
            desired,
            &mapping,
            Some(&mut privs),
            &mut privs_len,
            &mut granted,
            &mut status,
        )
    }
    .ok()?;
    Some(status.as_bool())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_must_be_inside_profile() {
        let d = tempfile::tempdir().unwrap();
        let profile = d.path().join("profile");
        let dl = profile.join("Downloads");
        std::fs::create_dir_all(&dl).unwrap();
        assert!(safe_base(&dl, &profile).is_some());
        assert!(
            safe_base(d.path(), &profile).is_none(),
            "outside the profile"
        );
    }

    #[test]
    fn junction_in_the_chain_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let profile = d.path().join("profile");
        let secret = d.path().join("secret");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::create_dir_all(secret.join("x")).unwrap();
        let link = profile.join("Downloads");
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&secret)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok);
        // canonicalize resolves the junction to `secret`, outside the profile
        assert!(safe_base(&link, &profile).is_none());
    }

    /// Needs SYSTEM + a logged-on console user: `PsExec64 -s <test exe> --ignored`.
    #[test]
    #[ignore = "needs SYSTEM and a console user"]
    fn acl_denying_the_user_is_refused() {
        let dl = user_downloads().expect("console user's Downloads");
        let f = dl.join(format!("styx-acl-test-{}.txt", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        assert!(
            access_ok(&f, false),
            "control: user can read their own file"
        );
        let st = std::process::Command::new("icacls")
            .arg(&f)
            .args(["/deny", "Everyone:(R)"])
            .output()
            .unwrap();
        assert!(st.status.success());
        let denied = !access_ok(&f, false);
        let _ = std::process::Command::new("icacls")
            .arg(&f)
            .args(["/reset"])
            .output();
        let _ = std::fs::remove_file(&f);
        assert!(denied, "deny ACE must be honoured");
    }
}
