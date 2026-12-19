//! `GET /api/agent/update-manifest` (contract §9.5) and download verification.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub version: String,
    pub files: Vec<ManifestFile>,
    #[serde(default)]
    pub deps: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestFile {
    pub remote: String,
    pub local: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub url: Option<String>,
}

impl ManifestFile {
    /// Where to download from: `url` when the portal gave one, else `/api/enroll/<remote>`.
    pub fn source(&self) -> String {
        match self.url.as_deref().filter(|u| !u.is_empty()) {
            Some(u) => u.to_string(),
            None => format!("/api/enroll/{}", self.remote),
        }
    }
}

/// `local` becomes a file name inside the install dir: a single plain segment only.
pub fn validate_local(local: &str) -> Result<(), String> {
    let bad = local.is_empty()
        || local.contains(['/', '\\', ':', '\0'])
        || local.contains("..")
        || Path::new(local).is_absolute();
    if bad {
        Err(format!("unsafe manifest path: {local:?}"))
    } else {
        Ok(())
    }
}

/// Size and SHA-256 (hex, any case) of the file on disk.
pub fn verify(path: &Path, sha256_hex: &str, size: u64) -> Result<(), String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let (mut total, mut buf) = (0u64, [0u8; 64 * 1024]);
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        h.update(&buf[..n]);
    }
    if total == size && format!("{:x}", h.finalize()).eq_ignore_ascii_case(sha256_hex) {
        Ok(())
    } else {
        Err("sha256/size mismatch".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(url: Option<&str>) -> ManifestFile {
        ManifestFile {
            remote: "a.msi".into(),
            local: "a.msi".into(),
            sha256: String::new(),
            size: 0,
            url: url.map(String::from),
        }
    }

    #[test]
    fn source_prefers_url() {
        assert_eq!(file(None).source(), "/api/enroll/a.msi");
        assert_eq!(file(Some("")).source(), "/api/enroll/a.msi");
        assert_eq!(
            file(Some("/api/enroll/artifacts/a.msi")).source(),
            "/api/enroll/artifacts/a.msi"
        );
    }

    #[test]
    fn local_validation() {
        assert!(validate_local("styx-agent.exe").is_ok());
        for bad in [
            "", "../evil", "a/b", "a\\b", "..", "/abs", "C:evil", "a..b", "a\0b",
        ] {
            assert!(validate_local(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn verify_rows() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        std::fs::write(&p, b"hello").unwrap();
        let sha = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        assert!(verify(&p, sha, 5).is_ok());
        assert!(verify(&p, &sha.to_uppercase(), 5).is_ok());
        assert!(verify(&p, sha, 6).is_err());
        assert!(verify(&p, &"0".repeat(64), 5).is_err());
        assert!(verify(&d.path().join("missing"), sha, 5).is_err());
    }

    #[test]
    fn parses_python_manifest_shape() {
        let m: Manifest = serde_json::from_str(
            r#"{"version":"1","files":[{"remote":"r","local":"l","sha256":"x","size":3}]}"#,
        )
        .unwrap();
        assert!(m.deps.is_empty() && m.files[0].url.is_none());
    }
}
