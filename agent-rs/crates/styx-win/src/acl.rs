//! Ownership and DACL for the agent's state directory (holds the agent token).
//!
//! Standard users may create folders under `%ProgramData%`, and a creator owns what it creates
//! (owners can always rewrite the DACL). So we never adopt a directory we did not make: one that
//! is a reparse point or is owned by anyone but SYSTEM/Administrators is moved aside and replaced
//! by a fresh directory created atomically with the final owner + DACL. A trusted directory gets
//! owner + DACL applied through the one handle we validated (no path races).
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, HANDLE, HLOCAL, LUID, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetSecurityInfo,
};
use windows::Win32::Security::{
    ACL, ACL_SIZE_INFORMATION, AclSizeInformation, AdjustTokenPrivileges,
    DACL_SECURITY_INFORMATION, GetAclInformation, GetSecurityDescriptorControl,
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, IsWellKnownSid, LookupPrivilegeValueW,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SE_DACL_PROTECTED, SE_PRIVILEGE_ENABLED, SECURITY_ATTRIBUTES, TOKEN_ADJUST_PRIVILEGES,
    TOKEN_PRIVILEGES, WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFileInformationByHandle, MoveFileExW, OPEN_EXISTING, READ_CONTROL, WRITE_DAC, WRITE_OWNER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PCWSTR, w};

/// Owner SYSTEM; SYSTEM + Administrators full control, inherited, nothing inherited *from* the parent.
const SDDL: PCWSTR = w!("O:SYG:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Keeps the Win32 error code so callers can match `raw_os_error()`.
fn err(e: windows::core::Error) -> io::Error {
    let c = e.code().0 as u32;
    if c >> 16 == 0x8007 {
        io::Error::from_raw_os_error((c & 0xFFFF) as i32)
    } else {
        io::Error::other(e)
    }
}

/// Best effort: assigning another SID as owner needs SeRestorePrivilege and opening foreign
/// directories needs SeBackupPrivilege (SYSTEM has both enabled; an elevated admin has them off).
fn enable_privileges() {
    let mut token = HANDLE::default();
    // SAFETY: valid out pointer; closed below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) }
        .is_err()
    {
        return;
    }
    for name in [
        w!("SeRestorePrivilege"),
        w!("SeBackupPrivilege"),
        w!("SeTakeOwnershipPrivilege"),
    ] {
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
        let _ = CloseHandle(token);
    }
}

struct Sd(PSECURITY_DESCRIPTOR);
impl Drop for Sd {
    fn drop(&mut self) {
        // SAFETY: LocalAlloc'd by the Convert*/Get*SecurityInfo call that produced it.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Open the directory itself (a reparse point is opened, not followed).
fn open_dir(dir: &Path) -> io::Result<Handle> {
    let path = wide(dir);
    // SAFETY: NUL-terminated path; no security attributes.
    unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            READ_CONTROL.0 | WRITE_DAC.0 | WRITE_OWNER.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map(Handle)
    .map_err(err)
}

/// Security descriptor of an open handle plus pointers into it.
struct Info {
    sd: Sd,
    owner: PSID,
    dacl: *mut ACL,
}

fn security_info(h: &Handle) -> io::Result<Info> {
    let mut owner = PSID::default();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: live handle, valid out pointers; the descriptor is freed by `Sd`.
    let rc = unsafe {
        GetSecurityInfo(
            h.0,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut dacl),
            None,
            Some(&mut sd),
        )
    };
    if rc.0 != 0 {
        return Err(io::Error::from_raw_os_error(rc.0 as i32));
    }
    Ok(Info {
        sd: Sd(sd),
        owner,
        dacl,
    })
}

fn owner_trusted(owner: PSID) -> bool {
    // SAFETY: `owner` points into a live descriptor.
    unsafe {
        IsWellKnownSid(owner, WinLocalSystemSid).as_bool()
            || IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool()
    }
}

fn ace_count(dacl: *mut ACL) -> Option<u32> {
    let mut ai = ACL_SIZE_INFORMATION::default();
    // SAFETY: `dacl` points into a live descriptor; `ai` is a correctly sized out buffer.
    unsafe {
        GetAclInformation(
            dacl,
            (&mut ai as *mut ACL_SIZE_INFORMATION).cast(),
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    }
    .ok()
    .map(|()| ai.AceCount)
}

fn dacl_protected(info: &Info) -> io::Result<bool> {
    let mut control = 0u16;
    let mut rev = 0u32;
    // SAFETY: descriptor from `security_info`.
    unsafe { GetSecurityDescriptorControl(info.sd.0, &mut control, &mut rev) }.map_err(err)?;
    Ok(control & SE_DACL_PROTECTED.0 != 0)
}

/// One we made: a real directory, trusted owner, protected DACL with exactly our two ACEs.
/// An admin-owned directory with inherited `%ProgramData%` ACLs is *not* ours (users may
/// have planted children in it), so it is replaced rather than adopted.
fn trusted(h: &Handle) -> io::Result<bool> {
    let mut fi = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: live handle, valid out pointer.
    unsafe { GetFileInformationByHandle(h.0, &mut fi) }.map_err(err)?;
    let a = fi.dwFileAttributes;
    if a & FILE_ATTRIBUTE_DIRECTORY == 0 || a & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Ok(false);
    }
    let info = security_info(h)?;
    Ok(owner_trusted(info.owner) && dacl_protected(&info)? && ace_count(info.dacl) == Some(2))
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Create `dir` with the final owner + DACL in one call. An existing entry is an error (never adopted).
fn create_fresh(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: SDDL is a valid literal; `sd` receives a LocalAlloc'd descriptor owned by `Sd`.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(SDDL, SDDL_REVISION_1, &mut sd, None)
    }
    .map_err(err)?;
    let sd = Sd(sd);
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0.0,
        bInheritHandle: false.into(),
    };
    let path = wide(dir);
    // SAFETY: NUL-terminated path; `sa` points at the live descriptor.
    unsafe { CreateDirectoryW(PCWSTR(path.as_ptr()), Some(&sa)) }.map_err(|e| {
        if e.code() == ERROR_ALREADY_EXISTS.to_hresult() {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "{} appeared while securing it; refusing to adopt",
                    dir.display()
                ),
            )
        } else {
            err(e)
        }
    })
}

fn move_aside(dir: &Path) -> io::Result<PathBuf> {
    let mut name = dir.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".untrusted-{}", now_unix()));
    let to = dir.with_file_name(name);
    let (from, dest) = (wide(dir), wide(&to));
    // SAFETY: NUL-terminated paths. MoveFileEx renames a junction/symlink itself, never its target.
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(dest.as_ptr()),
            windows::Win32::Storage::FileSystem::MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(err)?;
    Ok(to)
}

/// Owner + protected DACL from the SDDL, applied through `h`.
fn apply(h: &Handle) -> io::Result<()> {
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: valid literal and out pointer.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(SDDL, SDDL_REVISION_1, &mut sd, None)
    }
    .map_err(err)?;
    let sd = Sd(sd);
    let (mut present, mut defaulted) = (false.into(), false.into());
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut owner = PSID::default();
    // SAFETY: valid descriptor and out params; results point into `sd`, alive for this function.
    unsafe {
        GetSecurityDescriptorDacl(sd.0, &mut present, &mut dacl, &mut defaulted).map_err(err)?;
        GetSecurityDescriptorOwner(sd.0, &mut owner, &mut defaulted).map_err(err)?;
    }
    // SAFETY: live handle opened with WRITE_DAC|WRITE_OWNER; pointers into `sd`.
    let rc = unsafe {
        SetSecurityInfo(
            h.0,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            Some(owner),
            None,
            Some(dacl),
            None,
        )
    };
    if rc.0 != 0 {
        return Err(io::Error::from_raw_os_error(rc.0 as i32));
    }
    Ok(())
}

/// Re-open and check: ours, owned by SYSTEM.
fn verify(dir: &Path) -> io::Result<()> {
    let h = open_dir(dir)?;
    let info = security_info(&h)?;
    // SAFETY: `owner` points into the descriptor.
    let system = unsafe { IsWellKnownSid(info.owner, WinLocalSystemSid) }.as_bool();
    if !trusted(&h)? || !system {
        return Err(io::Error::other(format!(
            "{} is not secured as expected",
            dir.display()
        )));
    }
    Ok(())
}

/// Make `dir` exist, owned by SYSTEM, readable only by SYSTEM + Administrators.
/// Anything untrusted already at that path is moved aside to `<dir>.untrusted-<ts>`.
pub fn secure_state_dir(dir: &Path) -> io::Result<()> {
    secure_once(dir, true)
}

/// One pass of [`secure_state_dir`]. A missing dir that another process creates first (the
/// service and a CLI command starting together) is judged again as an existing dir, once.
fn secure_once(dir: &Path, may_retry: bool) -> io::Result<()> {
    enable_privileges();
    match open_dir(dir) {
        Ok(h) => {
            if trusted(&h)? {
                apply(&h)?;
            } else {
                drop(h);
                let to = move_aside(dir)?;
                tracing::warn!(
                    "{} was not trusted; moved to {}",
                    dir.display(),
                    to.display()
                );
                create_fresh(dir)?;
            }
        }
        Err(e) if e.raw_os_error() == Some(2) || e.raw_os_error() == Some(3) => {
            match create_fresh(dir) {
                // Lost the race to create it: judge what is there now like any existing dir
                // (owner check, untrusted moved aside), never adopt it blindly.
                Err(c) if may_retry && c.kind() == io::ErrorKind::AlreadyExists => {
                    return secure_once(dir, false);
                }
                r => r?,
            }
        }
        Err(e) if e.raw_os_error() == Some(5) => {
            // cannot even open it with these rights: someone else controls it
            let to = move_aside(dir)?;
            tracing::warn!(
                "{} was not accessible; moved to {}",
                dir.display(),
                to.display()
            );
            create_fresh(dir)?;
        }
        Err(e) => return Err(e),
    }
    verify(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::Authorization::{ConvertStringSidToSidW, SetNamedSecurityInfoW};

    /// (protected, ace_count, owner_is_system)
    fn read_back(dir: &Path) -> (bool, u32, bool) {
        let h = open_dir(dir).unwrap();
        let info = security_info(&h).unwrap();
        // SAFETY: owner points into the descriptor.
        let sys = unsafe { IsWellKnownSid(info.owner, WinLocalSystemSid) }.as_bool();
        (
            dacl_protected(&info).unwrap(),
            ace_count(info.dacl).unwrap(),
            sys,
        )
    }

    fn untrusted_siblings(parent: &Path, name: &str) -> Vec<PathBuf> {
        std::fs::read_dir(parent)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(&format!("{name}.untrusted-"))
            })
            .collect()
    }

    #[test]
    fn new_dir_is_system_owned_with_protected_two_ace_dacl() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("state").join("nested");
        secure_state_dir(&dir).unwrap();
        assert_eq!(read_back(&dir), (true, 2, true));
        secure_state_dir(&dir).unwrap(); // idempotent on our own dir
        assert_eq!(read_back(&dir), (true, 2, true));
        assert!(untrusted_siblings(dir.parent().unwrap(), "nested").is_empty());
    }

    /// Run elevated: `cargo test -p styx-win -- --ignored` in an Administrator shell.
    #[test]
    #[ignore = "needs an elevated shell (SeRestorePrivilege) to give the dir a user owner"]
    fn user_owned_dir_is_moved_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("pre");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("planted.txt"), "x").unwrap();
        enable_privileges();
        let mut users = PSID::default();
        // SAFETY: literal SID string, valid out pointer (leaked: test only).
        unsafe { ConvertStringSidToSidW(w!("S-1-5-32-545"), &mut users) }.unwrap();
        let path = wide(&dir);
        // SAFETY: valid path; `users` is a valid SID.
        let rc = unsafe {
            SetNamedSecurityInfoW(
                PCWSTR(path.as_ptr()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(users),
                None,
                None,
                None,
            )
        };
        assert_eq!(rc.0, 0, "could not make the dir user-owned (not elevated?)");
        secure_state_dir(&dir).unwrap();
        assert_eq!(read_back(&dir), (true, 2, true));
        assert!(!dir.join("planted.txt").exists());
        let moved = untrusted_siblings(tmp.path(), "pre");
        assert_eq!(moved.len(), 1);
        assert!(moved[0].join("planted.txt").exists());
    }

    /// An admin-created dir inherits ProgramData-style ACLs: not ours, so it is replaced.
    #[test]
    fn admin_owned_dir_with_inherited_dacl_is_moved_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("inh");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("planted.txt"), "x").unwrap();
        secure_state_dir(&dir).unwrap();
        assert_eq!(read_back(&dir), (true, 2, true));
        assert!(!dir.join("planted.txt").exists());
        let moved = untrusted_siblings(tmp.path(), "inh");
        assert_eq!(moved.len(), 1);
        assert!(moved[0].join("planted.txt").exists());
    }

    #[test]
    fn junction_is_moved_aside_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep.txt"), "k").unwrap();
        let before = read_back(&target);
        let link = tmp.path().join("link");
        let st = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .unwrap();
        assert!(st.status.success(), "mklink failed");
        secure_state_dir(&link).unwrap();
        assert_eq!(read_back(&link), (true, 2, true));
        assert!(
            !std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            read_back(&target),
            before,
            "junction target ACL must be untouched"
        );
        assert!(target.join("keep.txt").exists());
        let moved = untrusted_siblings(tmp.path(), "link");
        assert_eq!(moved.len(), 1);
        assert!(
            std::fs::symlink_metadata(&moved[0])
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
}
