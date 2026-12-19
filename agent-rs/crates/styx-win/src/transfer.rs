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

/// Names sweeps skip: the engine's in-progress uploads (renamed when complete), a file being
/// moved, and one whose move failed (quarantined, never retried: a full disk or missing rights
/// would otherwise be retried every second, each try leaving another copy behind).
const PARTIAL_PREFIX: &str = ".selkies-upload-";
const MOVING_PREFIX: &str = ".styx-moving-";
const FAILED_PREFIX: &str = ".styx-failed-";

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
        } else if kind.is_file() && !skipped(&entry.file_name().to_string_lossy()) {
            let rel = path
                .strip_prefix(base)
                .map_err(io::Error::other)?
                .to_path_buf();
            out.push((path, rel));
        }
    }
    Ok(out)
}

/// Whether `dir` holds a finished upload or one being moved: the listing waits for these so an
/// upload shows up as soon as the dashboard refreshes. Partial and quarantined files do not count.
pub fn pending(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| match e.file_type() {
        Ok(k) if k.is_dir() => pending(&e.path()),
        Ok(k) if k.is_file() => {
            let name = e.file_name().to_string_lossy().to_string();
            !name.starts_with(PARTIAL_PREFIX) && !name.starts_with(FAILED_PREFIX)
        }
        _ => false,
    })
}

fn skipped(name: &str) -> bool {
    [PARTIAL_PREFIX, MOVING_PREFIX, FAILED_PREFIX]
        .iter()
        .any(|p| name.starts_with(p))
}

/// `src` renamed in place with a skip prefix.
fn renamed(src: &Path, prefix: &str) -> PathBuf {
    let name = src.file_name().unwrap_or_default().to_string_lossy();
    src.with_file_name(format!("{prefix}{name}"))
}

/// Claim `src`, copy it into `root` as the user, then delete it. Each source is tried once.
fn move_as_user(src: &Path, root: &Path, rel: &Path, token: &Owned) -> io::Result<PathBuf> {
    let claimed = renamed(src, MOVING_PREFIX);
    fs::rename(src, &claimed)?;
    match copy_as_user(&claimed, &root.join(rel), token) {
        Ok(dst) => {
            // A claim left behind by a failed delete is skipped, never copied again.
            let _ = fs::remove_file(&claimed);
            Ok(dst)
        }
        Err(e) => {
            let _ = fs::rename(&claimed, renamed(src, FAILED_PREFIX));
            Err(e)
        }
    }
}

/// Copy `src` (opened as SYSTEM) to a new file near `want`, created as the user. A partial copy
/// is deleted.
fn copy_as_user(src: &Path, want: &Path, token: &Owned) -> io::Result<PathBuf> {
    let mut input = File::open(src)?;
    let _as_user = Impersonation::begin(token)?;
    let dst = unique_target(want);
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out = OpenOptions::new().write(true).create_new(true).open(&dst)?;
    let copied = io::copy(&mut input, &mut out).and_then(|_| out.sync_all());
    drop(out);
    if let Err(e) = copied {
        let _ = fs::remove_file(&dst);
        return Err(e);
    }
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
    fn only_finished_or_moving_uploads_are_pending() {
        let d = tempfile::tempdir().unwrap();
        assert!(!pending(&d.path().join("missing")));
        fs::create_dir_all(d.path().join("sub")).unwrap();
        fs::write(d.path().join(".selkies-upload-1.part"), b"x").unwrap();
        fs::write(d.path().join("sub").join(".styx-failed-a.txt"), b"x").unwrap();
        assert!(!pending(d.path()));
        fs::write(d.path().join("sub").join(".styx-moving-b.txt"), b"x").unwrap();
        assert!(pending(d.path()));
    }

    #[test]
    fn partial_uploads_wait_and_finished_ones_keep_their_folders() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("photos")).unwrap();
        fs::write(d.path().join("photos").join("a.jpg"), b"x").unwrap();
        fs::write(d.path().join(".selkies-upload-0123.part"), b"x").unwrap();
        fs::write(d.path().join(".styx-moving-b.txt"), b"x").unwrap();
        fs::write(d.path().join(".styx-failed-c.txt"), b"x").unwrap();
        fs::write(d.path().join(".gitignore"), b"x").unwrap();
        let got: Vec<PathBuf> = finished(d.path(), d.path())
            .unwrap()
            .into_iter()
            .map(|(_, r)| r)
            .collect();
        let mut got = got;
        got.sort();
        assert_eq!(
            got,
            [
                PathBuf::from(".gitignore"),
                Path::new("photos").join("a.jpg")
            ]
        );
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
