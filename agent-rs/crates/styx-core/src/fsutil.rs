//! Small filesystem helpers shared by every state file writer.
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

fn write_tmp(path: &Path, data: &[u8], private: bool, sync: bool) -> io::Result<PathBuf> {
    let tmp = tmp_path(path);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut f = opts.open(&tmp)?;
    f.write_all(data)?;
    if sync {
        f.sync_all()?;
    }
    Ok(tmp)
}

/// Write `<name>.tmp` then rename over `path`.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    std::fs::rename(write_tmp(path, data, false, true)?, path)
}

/// Like [`write_atomic`] without waiting for the disk: for a status file rewritten all the time,
/// which nobody needs after a power cut.
pub fn write_atomic_unsynced(path: &Path, data: &[u8]) -> io::Result<()> {
    std::fs::rename(write_tmp(path, data, false, false)?, path)
}

/// Like [`write_atomic`] but the file is owner-only (0600) on unix. On Windows there is no
/// per-file mode: privacy comes from the protected DACL on the state directory
/// (`styx_win::acl::secure_state_dir`), which new files inherit.
pub fn write_atomic_private(path: &Path, data: &[u8]) -> io::Result<()> {
    std::fs::rename(write_tmp(path, data, true, true)?, path)
}

/// Seconds since the Unix epoch.
pub fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_and_leaves_no_tmp() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.json");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        assert!(!d.path().join("a.json.tmp").exists());
    }

    #[cfg(unix)]
    #[test]
    fn private_write_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s");
        write_atomic_private(&p, b"x").unwrap();
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn now_is_recent() {
        assert!(now_unix() > 1.7e9);
    }
}
