//! Protected DACL for the agent's state directory (holds the agent token).
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT,
    SetNamedSecurityInfoW,
};
use windows::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR,
};
use windows::core::{PCWSTR, w};

/// SYSTEM + Administrators full control, inherited by files and subdirs, no inheritance from the parent.
const SDDL: PCWSTR = w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn err(e: windows::core::Error) -> io::Error {
    io::Error::other(e)
}

/// Create `dir` (and parents) and lock it to SYSTEM + Administrators.
/// Standard users can then neither list nor read anything inside.
pub fn secure_state_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: SDDL is a valid NUL-terminated literal; `sd` receives a LocalAlloc'd descriptor freed below.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(SDDL, SDDL_REVISION_1, &mut sd, None)
    }
    .map_err(err)?;
    let result = (|| {
        let mut present = false.into();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut defaulted = false.into();
        // SAFETY: `sd` is the valid descriptor from above; out params are valid locals.
        unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) }
            .map_err(err)?;
        let path = wide(dir);
        // SAFETY: `path` is NUL-terminated and outlives the call; `dacl` points into `sd`, still alive.
        let rc = unsafe {
            SetNamedSecurityInfoW(
                PCWSTR(path.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(dacl),
                None,
            )
        };
        if rc.0 != 0 {
            return Err(io::Error::from_raw_os_error(rc.0 as i32));
        }
        Ok(())
    })();
    // SAFETY: `sd` was allocated by the convert call with LocalAlloc.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sd.0)));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::Authorization::GetNamedSecurityInfoW;
    use windows::Win32::Security::{
        ACL_SIZE_INFORMATION, AclSizeInformation, GetAclInformation, GetSecurityDescriptorControl,
        SE_DACL_PROTECTED,
    };

    #[test]
    fn dir_gets_protected_two_ace_dacl() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("state").join("nested");
        secure_state_dir(&dir).unwrap();
        let path = wide(&dir);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: valid NUL-terminated path; out pointers are valid locals; `sd` freed below.
        let rc = unsafe {
            GetNamedSecurityInfoW(
                PCWSTR(path.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut dacl),
                None,
                &mut sd,
            )
        };
        assert_eq!(rc.0, 0);
        let mut control = 0u16;
        let mut rev = 0u32;
        // SAFETY: `sd` is valid from the call above.
        unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut rev) }.unwrap();
        assert_ne!(control & SE_DACL_PROTECTED.0, 0, "DACL not protected");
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
        assert_eq!(info.AceCount, 2);
        // SAFETY: allocated by GetNamedSecurityInfoW with LocalAlloc.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
    }
}
