//! Ownership and DACL for the agent's state directory (holds the agent token).
//!
//! Standard users may create folders under `%ProgramData%`, and a creator owns what it creates
//! (owners can always rewrite the DACL). So the directory must be created by us with the final
//! owner + DACL atomically, or, if something already sits there, be taken over: refuse reparse
//! points, set owner SYSTEM + protected DACL, and reset every child to inherit from it.
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, HANDLE, HLOCAL, LUID, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, PROG_INVOKE_SETTING, ProgressInvokeNever,
    SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW, TreeResetNamedSecurityInfoW,
};
use windows::Win32::Security::{
    ACL, AdjustTokenPrivileges, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
    GetSecurityDescriptorOwner, LookupPrivilegeValueW, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_PRIVILEGE_ENABLED,
    SECURITY_ATTRIBUTES, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
};
use windows::Win32::Storage::FileSystem::CreateDirectoryW;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PCWSTR, w};

/// Owner SYSTEM; SYSTEM + Administrators full control, inherited, nothing inherited *from* the parent.
const SDDL: PCWSTR = w!("O:SYG:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn err(e: windows::core::Error) -> io::Error {
    io::Error::other(e)
}

/// Best effort: assigning another SID as owner needs SeRestorePrivilege (SYSTEM has it enabled;
/// an elevated admin has it disabled). SeTakeOwnership/SeSecurity cover taking over a foreign dir.
fn enable_privileges() {
    let mut token = HANDLE::default();
    // SAFETY: valid out pointer; the token is closed below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) }
        .is_err()
    {
        return;
    }
    for name in [w!("SeRestorePrivilege"), w!("SeTakeOwnershipPrivilege")] {
        let mut luid = LUID::default();
        // SAFETY: literal NUL-terminated name, valid out pointer.
        if unsafe { LookupPrivilegeValueW(PCWSTR::null(), name, &mut luid) }.is_err() {
            continue;
        }
        let mut tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        tp.Privileges[0].Luid = luid;
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        // SAFETY: `tp` is a valid one-entry TOKEN_PRIVILEGES.
        let _ = unsafe { AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None) };
    }
    // SAFETY: token opened above.
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(token);
    }
}

struct Sd(PSECURITY_DESCRIPTOR);
impl Drop for Sd {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW with LocalAlloc.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

fn is_reparse(dir: &Path) -> io::Result<Option<bool>> {
    // symlink_metadata opens with FILE_FLAG_OPEN_REPARSE_POINT: a junction/symlink is reported, not followed.
    match std::fs::symlink_metadata(dir) {
        Ok(m) => Ok(Some(
            m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0,
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Make `dir` exist, owned by SYSTEM, readable only by SYSTEM + Administrators.
/// Refuses (Err) a directory that is a reparse point (junction / symlink).
pub fn secure_state_dir(dir: &Path) -> io::Result<()> {
    enable_privileges();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: SDDL is a valid literal; `sd` receives a LocalAlloc'd descriptor owned by `Sd`.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(SDDL, SDDL_REVISION_1, &mut sd, None)
    }
    .map_err(err)?;
    let sd = Sd(sd);
    let path = wide(dir);
    match is_reparse(dir)? {
        Some(true) => {
            return Err(io::Error::other(format!(
                "{} is a reparse point; refusing to use it",
                dir.display()
            )));
        }
        Some(false) => {}
        None => {
            if let Some(parent) = dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0.0,
                bInheritHandle: false.into(),
            };
            // SAFETY: NUL-terminated path; `sa` points at the live descriptor.
            match unsafe { CreateDirectoryW(PCWSTR(path.as_ptr()), Some(&sa)) } {
                Ok(()) => return Ok(()),
                Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => {
                    // lost a race with someone else creating it: take it over below, re-checking first
                    if is_reparse(dir)? != Some(false) {
                        return Err(io::Error::other(format!(
                            "{} changed while securing",
                            dir.display()
                        )));
                    }
                }
                Err(e) => return Err(err(e)),
            }
        }
    }
    let mut present = false.into();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut defaulted = false.into();
    // SAFETY: valid descriptor and out params.
    unsafe { GetSecurityDescriptorDacl(sd.0, &mut present, &mut dacl, &mut defaulted) }
        .map_err(err)?;
    let mut owner = PSID::default();
    // SAFETY: valid descriptor and out params; `owner` points into the descriptor.
    unsafe { GetSecurityDescriptorOwner(sd.0, &mut owner, &mut defaulted) }.map_err(err)?;
    let info = OWNER_SECURITY_INFORMATION
        | DACL_SECURITY_INFORMATION
        | PROTECTED_DACL_SECURITY_INFORMATION;
    // SAFETY: NUL-terminated path; owner/dacl point into `sd`, alive until the end of the function.
    let rc = unsafe {
        SetNamedSecurityInfoW(
            PCWSTR(path.as_ptr()),
            SE_FILE_OBJECT,
            info,
            Some(owner),
            None,
            Some(dacl),
            None,
        )
    };
    if rc.0 != 0 {
        return Err(io::Error::from_raw_os_error(rc.0 as i32));
    }
    // Existing children may carry a planted DACL/owner: reset them to inherit from the directory.
    // SAFETY: as above; no progress callback.
    let rc = unsafe {
        TreeResetNamedSecurityInfoW(
            PCWSTR(path.as_ptr()),
            SE_FILE_OBJECT,
            info,
            Some(owner),
            None,
            Some(dacl),
            None,
            false,
            None,
            PROG_INVOKE_SETTING(ProgressInvokeNever.0),
            None,
        )
    };
    if rc.0 != 0 {
        return Err(io::Error::from_raw_os_error(rc.0 as i32));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::Authorization::GetNamedSecurityInfoW;
    use windows::Win32::Security::{
        ACL_SIZE_INFORMATION, AclSizeInformation, GetAclInformation, GetSecurityDescriptorControl,
        IsWellKnownSid, SE_DACL_PROTECTED, WinLocalSystemSid,
    };

    /// (protected, ace_count, owner_is_system)
    fn read_back(dir: &Path) -> (bool, u32, bool) {
        let path = wide(dir);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut owner = PSID::default();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: valid NUL-terminated path; out pointers are valid locals; `sd` freed by `Sd`.
        let rc = unsafe {
            GetNamedSecurityInfoW(
                PCWSTR(path.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                Some(&mut dacl),
                None,
                &mut sd,
            )
        };
        assert_eq!(rc.0, 0);
        let _guard = Sd(sd);
        let mut control = 0u16;
        let mut rev = 0u32;
        // SAFETY: `sd` valid from the call above.
        unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut rev) }.unwrap();
        let mut info = ACL_SIZE_INFORMATION::default();
        // SAFETY: `dacl` points into `sd`; `info` is a correctly sized out buffer.
        unsafe {
            GetAclInformation(
                dacl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        }
        .unwrap();
        // SAFETY: `owner` points into `sd`.
        let sys = unsafe { IsWellKnownSid(owner, WinLocalSystemSid) }.as_bool();
        (control & SE_DACL_PROTECTED.0 != 0, info.AceCount, sys)
    }

    #[test]
    fn new_dir_is_system_owned_with_protected_two_ace_dacl() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("state").join("nested");
        secure_state_dir(&dir).unwrap();
        assert_eq!(read_back(&dir), (true, 2, true));
    }

    #[test]
    fn existing_dir_and_children_are_taken_over() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("pre");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("planted.txt"), "x").unwrap();
        secure_state_dir(&dir).unwrap();
        assert_eq!(read_back(&dir), (true, 2, true));
        let (protected, _, owner_sys) = read_back(&dir.join("planted.txt"));
        assert!(!protected, "children inherit instead of being protected");
        assert!(owner_sys, "child owner reset to SYSTEM");
    }

    #[test]
    fn junction_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let link = tmp.path().join("link");
        let st = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .unwrap();
        assert!(st.status.success(), "mklink failed");
        let e = secure_state_dir(&link).unwrap_err();
        assert!(e.to_string().contains("reparse point"), "{e}");
    }
}
