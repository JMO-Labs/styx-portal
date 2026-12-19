//! Directory-swap installer (Linux dev build and tests): backup, swap, prune, rollback.
use super::runner::{Installer, StagedFile};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const KEEP_BACKUPS: usize = 3;

type RestartFn = Box<dyn Fn() -> Result<(), String> + Send + Sync>;

pub struct DirSwapInstaller {
    pub install_dir: PathBuf,
    pub from: String,
    pub restart: RestartFn,
    backup: Mutex<Option<PathBuf>>,
}

impl DirSwapInstaller {
    pub fn new(install_dir: PathBuf, from: &str, restart: RestartFn) -> Self {
        Self {
            install_dir,
            from: from.into(),
            restart,
            backup: Mutex::new(None),
        }
    }
}

/// `YYYYmmddHHMMSS` in UTC (civil-from-days, no calendar crate).
pub fn timestamp(secs: u64) -> String {
    let (days, rem) = ((secs / 86400) as i64, secs % 86400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Keep the newest `KEEP_BACKUPS` directories by name.
pub fn prune(backups: &Path) {
    let Ok(rd) = fs::read_dir(backups) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    let excess = dirs.len().saturating_sub(KEEP_BACKUPS);
    for d in &dirs[..excess] {
        let _ = fs::remove_dir_all(d);
    }
}

/// Copy `src` over `dest` via `<dest><suffix>` + rename, keeping `dest`'s mode bits.
fn replace_file(src: &Path, dest: &Path, suffix: &str) -> Result<(), String> {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    let tmp = dest.with_file_name(name);
    fs::copy(src, &tmp).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    if let Ok(meta) = fs::metadata(dest) {
        let _ = fs::set_permissions(&tmp, meta.permissions());
    }
    fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

impl Installer for DirSwapInstaller {
    fn install(&self, staged: &[StagedFile]) -> Result<(), String> {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let backups = self.install_dir.join("backups");
        let dir = backups.join(format!("{}-{}", timestamp(secs), self.from));
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for f in staged {
            let cur = self.install_dir.join(&f.local);
            if cur.exists() {
                fs::copy(&cur, dir.join(&f.local)).map_err(|e| e.to_string())?;
            }
        }
        *self.backup.lock().unwrap() = Some(dir);
        prune(&backups);
        for f in staged {
            replace_file(&f.path, &self.install_dir.join(&f.local), ".new")?;
        }
        Ok(())
    }

    fn restart_agent(&self) -> Result<(), String> {
        (self.restart)()
    }

    fn rollback(&self) -> Result<(), String> {
        let dir = self
            .backup
            .lock()
            .unwrap()
            .clone()
            .ok_or("no backup to restore")?;
        for e in fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
            replace_file(&e.path(), &self.install_dir.join(e.file_name()), ".restore")?;
        }
        Ok(())
    }

    fn diagnostics(&self) -> String {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_known_values() {
        assert_eq!(timestamp(0), "19700101000000");
        assert_eq!(timestamp(1_760_000_000), "20251009085320");
        assert_eq!(timestamp(951_782_400), "20000229000000");
    }

    #[test]
    fn v11_17_prune_backups() {
        let d = tempfile::tempdir().unwrap();
        for n in 0..5 {
            fs::create_dir(d.path().join(format!("2026010100000{n}-0.9.{n}"))).unwrap();
        }
        prune(d.path());
        let mut left: Vec<String> = fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "20260101000002-0.9.2",
                "20260101000003-0.9.3",
                "20260101000004-0.9.4"
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn v11_17_swap_keeps_exec_bit() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let (inst, stage) = (d.path().join("i"), d.path().join("s"));
        fs::create_dir_all(&inst).unwrap();
        fs::create_dir_all(&stage).unwrap();
        fs::write(inst.join("bin"), "old").unwrap();
        fs::set_permissions(inst.join("bin"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(stage.join("bin"), "new").unwrap();
        let i = DirSwapInstaller::new(inst.clone(), "0.1.0", Box::new(|| Ok(())));
        let staged = [StagedFile {
            local: "bin".into(),
            path: stage.join("bin"),
        }];
        i.install(&staged).unwrap();
        assert_eq!(fs::read_to_string(inst.join("bin")).unwrap(), "new");
        let mode = fs::metadata(inst.join("bin")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        i.rollback().unwrap();
        assert_eq!(fs::read_to_string(inst.join("bin")).unwrap(), "old");
    }
}
