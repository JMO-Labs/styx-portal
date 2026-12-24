//! Pure formatting/decision helpers (no Win32), kept portable so they are tested on Linux CI too.
use serde_json::{Value, json};

pub const NVIDIA: u32 = 0x10DE;
pub const AMD: u32 = 0x1002;
pub const INTEL: u32 = 0x8086;
/// Microsoft: "Microsoft Basic Render Driver" (WARP). Not a real GPU even when DXGI omits the
/// software flag (seen in VMs).
pub const MICROSOFT: u32 = 0x1414;

pub fn is_real_gpu(vendor_id: u32, flags: u32) -> bool {
    const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;
    flags & DXGI_ADAPTER_FLAG_SOFTWARE == 0 && vendor_id != MICROSOFT
}

/// Windows 11 still reports `ProductName` "Windows 10 …" in the registry; builds >= 22000 are 11.
pub fn product_name(registry_name: &str, build: u32) -> String {
    if build >= 22000 {
        registry_name.replacen("Windows 10", "Windows 11", 1)
    } else {
        registry_name.to_string()
    }
}

/// `"Windows 11 Pro 24H2 (build 26300.1)"`; the display version is skipped when absent.
pub fn pretty_name(product: &str, display_version: &str, build: u32, ubr: u32) -> String {
    let mid = if display_version.is_empty() {
        String::new()
    } else {
        format!(" {display_version}")
    };
    format!("{product}{mid} (build {build}.{ubr})")
}

pub fn vendor_name(vendor_id: u32) -> &'static str {
    match vendor_id {
        NVIDIA => "nvidia",
        AMD => "amd",
        INTEL => "intel",
        _ => "other",
    }
}

pub struct Gpu {
    pub name: String,
    pub vendor_id: u32,
    pub vram_mb: u64,
}

/// Same top-level `vendor`/`model` keys the Linux enroll sends (first GPU), plus the full list.
pub fn gpu_json(gpus: &[Gpu]) -> Value {
    let list: Vec<Value> = gpus
        .iter()
        .map(|g| {
            json!({"name": g.name, "vendor_id": format!("0x{:04x}", g.vendor_id),
                   "vram_mb": g.vram_mb})
        })
        .collect();
    let (vendor, model) = gpus.first().map_or(("unknown", ""), |g| {
        (vendor_name(g.vendor_id), g.name.as_str())
    });
    json!({"vendor": vendor, "model": model, "gpus": list})
}

/// An NVIDIA adapter means NVENC; the engine demotes whatever the card cannot do.
pub fn encoders_for(gpus: &[Gpu]) -> Vec<String> {
    if gpus.iter().any(|g| g.vendor_id == NVIDIA) {
        ["av1enc", "h265enc", "h264enc"].map(String::from).to_vec()
    } else {
        vec![]
    }
}

/// CPU use in percent between two `(idle, total)` readings of the system's times.
pub fn cpu_pct(last: (u64, u64), now: (u64, u64)) -> Option<f64> {
    let total = now.1.checked_sub(last.1).filter(|t| *t > 0)?;
    let idle = now.0.saturating_sub(last.0).min(total);
    Some(((total - idle) as f64 * 1000.0 / total as f64).round() / 10.0)
}

/// The engine a `GPU Engine` counter instance reads (`pid_4_luid_0x0_0x1_phys_0_eng_3_engtype_3D`),
/// without the process: an engine's use is the sum of its processes'.
pub fn gpu_engine(instance: &str) -> &str {
    instance.find("luid_").map_or(instance, |i| &instance[i..])
}

/// A graphics card is as busy as its busiest engine, as Task Manager has it.
pub fn busiest(engines: impl IntoIterator<Item = f64>) -> Option<f64> {
    let max = engines.into_iter().reduce(f64::max)?;
    Some((max.clamp(0.0, 100.0) * 10.0).round() / 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win11_detected_by_build() {
        assert_eq!(product_name("Windows 10 Pro", 26100), "Windows 11 Pro");
        assert_eq!(product_name("Windows 10 Pro", 19045), "Windows 10 Pro");
        assert_eq!(product_name("Windows 11 Pro", 26100), "Windows 11 Pro");
    }

    #[test]
    fn a_gpu_is_as_busy_as_its_busiest_engine() {
        let engine = "luid_0x0_0x1_phys_0_eng_3_engtype_3D";
        assert_eq!(gpu_engine(&format!("pid_4_{engine}")), engine);
        assert_eq!(gpu_engine("odd"), "odd");
        assert_eq!(busiest([12.34, 3.0]), Some(12.3));
        assert_eq!(
            busiest([104.0]),
            Some(100.0),
            "rounding over a short window"
        );
        assert_eq!(busiest([]), None);
    }

    #[test]
    fn warp_is_not_a_gpu() {
        assert!(!is_real_gpu(MICROSOFT, 0));
        assert!(!is_real_gpu(NVIDIA, 2));
        assert!(is_real_gpu(NVIDIA, 0));
    }

    #[test]
    fn cpu_use_between_two_readings() {
        assert_eq!(cpu_pct((900, 1000), (1600, 2000)), Some(30.0));
        assert_eq!(cpu_pct((900, 1000), (900, 1000)), None, "no time passed");
        assert_eq!(
            cpu_pct((900, 1000), (10, 20)),
            None,
            "the clock started over"
        );
        assert_eq!(cpu_pct((0, 0), (11, 10)), Some(0.0), "idle past the total");
    }

    #[test]
    fn pretty() {
        assert_eq!(
            pretty_name("Windows 11 Pro", "24H2", 26300, 1),
            "Windows 11 Pro 24H2 (build 26300.1)"
        );
        assert_eq!(
            pretty_name("Windows 10 Pro", "", 17763, 5),
            "Windows 10 Pro (build 17763.5)"
        );
    }

    #[test]
    fn gpu_shape_and_encoders() {
        let g = [Gpu {
            name: "NVIDIA RTX".into(),
            vendor_id: NVIDIA,
            vram_mb: 8192,
        }];
        let j = gpu_json(&g);
        assert_eq!(j["vendor"], "nvidia");
        assert_eq!(j["model"], "NVIDIA RTX");
        assert_eq!(j["gpus"][0]["vendor_id"], "0x10de");
        assert_eq!(encoders_for(&g), ["av1enc", "h265enc", "h264enc"]);
        let none = gpu_json(&[]);
        assert_eq!(none["vendor"], "unknown");
        assert!(
            encoders_for(&[Gpu {
                name: "x".into(),
                vendor_id: AMD,
                vram_mb: 1
            }])
            .is_empty()
        );
    }
}
