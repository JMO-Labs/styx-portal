//! Upload mover. The engine runs as SYSTEM, so it never writes into a folder the console user
//! controls: its uploads land in a SYSTEM-only staging folder (`%ProgramData%\Styx\uploads`),
//! and this thread moves each finished file into the console user's Downloads while
//! impersonating that user. Windows then applies the user's own rights to every directory and
//! file created, so a junction, hard link or ACL the user set up there grants nothing extra.
use crate::files::user_downloads;
use crate::session::{Owned, console_user_token};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Security::{ImpersonateLoggedOnUser, RevertToSelf};

/// Name prefix of the engine's in-progress upload files; they are renamed when complete.
const PARTIAL_PREFIX: &str = ".selkies-upload-";

/// The engine's upload folder: inside the protected state dir, so only SYSTEM/Administrators.
pub fn staging_dir() -> PathBuf {
    crate::platform::state_dir().join("uploads")
}

/// Move finished uploads once a second, for the life of the service.
pub fn spawn() {
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if let Err(e) = sweep(&staging_dir()) {
                tracing::warn!("upload move: {e}");
            }
        }
    });
}

fn sweep(staging: &Path) -> io::Result<()> {
    let files = finished(staging, staging)?;
    if files.is_empty() {
        return Ok(());
    }
    // No one signed in: leave them staged until someone is.
    let (Some(token), Some(root)) = (console_user_token(), user_downloads()) else {
        return Ok(());
    };
    for (src, rel) in files {
        match move_as_user(&src, &root, &rel, &token) {
            Ok(dst) => tracing::info!("upload moved to {}", dst.display()),
            Err(e) => tracing::warn!("upload {} not moved: {e}", rel.display()),
        }
    }
    Ok(())
}

/// Finished files under `dir` with their path relative to `base`. Symlinks and junctions are
/// skipped; only SYSTEM can create entries here, so none are expected.
fn finished(base: &Path, dir: &Path) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        r => r?,
    };
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            out.extend(finished(base, &path)?);
        } else if kind.is_file()
            && !entry
                .file_name()
                .to_string_lossy()
                .starts_with(PARTIAL_PREFIX)
        {
            let rel = path
                .strip_prefix(base)
                .map_err(io::Error::other)?
                .to_path_buf();
            out.push((path, rel));
        }
    }
    Ok(out)
}

/// Copy `src` (opened as SYSTEM) to a new file under `root` created as the user, then delete it.
fn move_as_user(src: &Path, root: &Path, rel: &Path, token: &Owned) -> io::Result<PathBuf> {
    let mut input = File::open(src)?;
    let dst = {
        let _as_user = Impersonation::begin(token)?;
        let dst = unique_target(&root.join(rel));
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = OpenOptions::new().write(true).create_new(true).open(&dst)?;
        io::copy(&mut input, &mut out)?;
        dst
    };
    drop(input);
    fs::remove_file(src)?;
    Ok(dst)
}

/// `name.ext`, else `name (1).ext`, `name (2).ext`, … : never overwrite what the user has.
fn unique_target(want: &Path) -> PathBuf {
    if !want.exists() {
        return want.to_path_buf();
    }
    let stem = want.file_stem().unwrap_or_default().to_string_lossy();
    let ext = want
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()));
    (1..)
        .map(|n| want.with_file_name(format!("{stem} ({n}){}", ext.as_deref().unwrap_or(""))))
        .find(|p| !p.exists())
        .expect("unbounded")
}

/// This thread acts as the user until dropped.
struct Impersonation;
impl Impersonation {
    fn begin(token: &Owned) -> io::Result<Self> {
        // SAFETY: valid token handle owned by the caller for the guard's lifetime.
        unsafe { ImpersonateLoggedOnUser(token.0) }.map_err(io::Error::other)?;
        Ok(Impersonation)
    }
}
impl Drop for Impersonation {
    fn drop(&mut self) {
        // SAFETY: no arguments. Failing to revert would leave SYSTEM work running as the user.
        if unsafe { RevertToSelf() }.is_err() {
            std::process::abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_uploads_wait_and_finished_ones_keep_their_folders() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("photos")).unwrap();
        fs::write(d.path().join("photos").join("a.jpg"), b"x").unwrap();
        fs::write(d.path().join(".selkies-upload-0123.part"), b"x").unwrap();
        let got: Vec<PathBuf> = finished(d.path(), d.path())
            .unwrap()
            .into_iter()
            .map(|(_, r)| r)
            .collect();
        assert_eq!(got, [Path::new("photos").join("a.jpg")]);
        assert!(
            finished(&d.path().join("gone"), &d.path().join("gone"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let want = d.path().join("r.txt");
        assert_eq!(unique_target(&want), want);
        fs::write(&want, b"mine").unwrap();
        fs::write(d.path().join("r (1).txt"), b"mine too").unwrap();
        assert_eq!(unique_target(&want), d.path().join("r (2).txt"));
    }
}
