//! Display topology (CCD): snapshot the active layout, switch to "Parsec display only", restore.
//!
//! `restore` is the safety net of privacy mode, so it is deliberately forgiving: it replays the
//! saved layout and, if Windows refuses (adapter ids change across reboots), falls back to
//! `SDC_TOPOLOGY_EXTEND`, which re-enables every connected display.
//!
//! A layout with a Styx display is saved to the display database (`SDC_SAVE_TO_DATABASE`), so a
//! re-commit Windows makes on its own (a display's mode list changing, a hot plug) brings back
//! the Styx display alone rather than extending onto the physical screens. Windows keys that
//! database by the set of connected displays, and Styx displays exist only while the agent holds
//! the driver open, so the physical screens' own layout is never written: after a crash or a
//! reboot Windows comes back with the user's layout.
use serde::{Deserialize, Serialize};
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ALL_PATHS, QDC_ONLY_ACTIVE_PATHS, QUERY_DISPLAY_CONFIG_FLAGS, QueryDisplayConfig,
    SDC_ALLOW_CHANGES, SDC_APPLY, SDC_SAVE_TO_DATABASE, SDC_TOPOLOGY_EXTEND,
    SDC_USE_SUPPLIED_DISPLAY_CONFIG, SET_DISPLAY_CONFIG_FLAGS, SetDisplayConfig,
};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;

const PATH_ACTIVE: u32 = 0x1;
const MODE_IDX_INVALID: u32 = 0xFFFF_FFFF;

/// Raw `repr(C)` CCD records, hex-encoded: the layout is the OS's own, so replaying the exact
/// bytes is the most faithful restore. Lengths are validated on load.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Topology {
    paths: Vec<String>,
    modes: Vec<String>,
}

fn to_hex<T>(v: &T) -> String {
    let mut b = vec![0u8; std::mem::size_of::<T>()];
    // SAFETY: `v` is a live `T`; the copy is untyped so padding bytes are fine; sizes match.
    unsafe { std::ptr::copy_nonoverlapping((v as *const T).cast::<u8>(), b.as_mut_ptr(), b.len()) };
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `None` unless `s` is exactly `size_of::<T>()` bytes of hex. `T` must be plain-old-data.
fn from_hex<T: Default>(s: &str) -> Option<T> {
    let n = std::mem::size_of::<T>();
    if s.len() != n * 2 || !s.is_ascii() {
        return None;
    }
    let mut out = T::default();
    for i in 0..n {
        let byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
        // SAFETY: `i < size_of::<T>()`; every bit pattern is valid for the CCD POD structs.
        unsafe { (&mut out as *mut T).cast::<u8>().add(i).write(byte) };
    }
    Some(out)
}

type Cfg = (Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>);

fn query(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> Result<Cfg, String> {
    for _ in 0..4 {
        let (mut np, mut nm) = (0u32, 0u32);
        // SAFETY: valid out pointers.
        let e = unsafe { GetDisplayConfigBufferSizes(flags, &mut np, &mut nm) };
        if e.0 != 0 {
            return Err(format!("GetDisplayConfigBufferSizes failed: {}", e.0));
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        // SAFETY: buffers are sized to the counts just queried and the counts are passed in.
        let e = unsafe {
            QueryDisplayConfig(
                flags,
                &mut np,
                paths.as_mut_ptr(),
                &mut nm,
                modes.as_mut_ptr(),
                None,
            )
        };
        if e == ERROR_INSUFFICIENT_BUFFER {
            continue; // the layout changed between the two calls
        }
        if e.0 != 0 {
            return Err(format!("QueryDisplayConfig failed: {}", e.0));
        }
        paths.truncate(np as usize);
        modes.truncate(nm as usize);
        return Ok((paths, modes));
    }
    Err("display layout kept changing while it was queried".into())
}

fn apply(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    modes: &[DISPLAYCONFIG_MODE_INFO],
    save: bool,
) -> Result<(), String> {
    let mut flags: SET_DISPLAY_CONFIG_FLAGS =
        SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES;
    if save {
        flags |= SDC_SAVE_TO_DATABASE;
    }
    // SAFETY: slices are valid for the call; SetDisplayConfig copies them.
    let e = unsafe { SetDisplayConfig(Some(paths), (!modes.is_empty()).then_some(modes), flags) };
    if e != 0 {
        return Err(format!("SetDisplayConfig failed: {e}"));
    }
    Ok(())
}

/// The currently active layout.
pub fn snapshot() -> Result<Topology, String> {
    let (paths, modes) = query(QDC_ONLY_ACTIVE_PATHS)?;
    Ok(Topology {
        paths: paths.iter().map(to_hex).collect(),
        modes: modes.iter().map(to_hex).collect(),
    })
}

/// Device path of the monitor on a path's target (`DISPLAY\PSCCDD0\…` for Parsec).
fn target_device_path(p: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut t = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: p.targetInfo.adapterId,
            id: p.targetInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: `t.header` describes the full packet; the call fills it in place.
    if unsafe { DisplayConfigGetDeviceInfo(&mut t.header) } != 0 {
        return None;
    }
    let end = t.monitorDevicePath.iter().position(|&c| c == 0)?;
    Some(String::from_utf16_lossy(&t.monitorDevicePath[..end]))
}

/// One line per active path: target monitor, source position and size. For diagnostics (`display dump`).
pub fn describe() -> Result<Vec<String>, String> {
    let (paths, modes) = query(QDC_ONLY_ACTIVE_PATHS)?;
    Ok(paths
        .iter()
        .map(|p| {
            // SAFETY: `modeInfoIdx` is the plain u32 view of the union; any bit pattern is valid.
            let idx = unsafe { p.sourceInfo.Anonymous.modeInfoIdx } as usize;
            let src = modes.get(idx).map(|m| {
                // SAFETY: `sourceMode` is the active member for source mode entries.
                let sm = unsafe { m.Anonymous.sourceMode };
                format!(
                    "{}x{} at ({},{})",
                    sm.width, sm.height, sm.position.x, sm.position.y
                )
            });
            format!(
                "{} flags={:#x} src={}",
                target_device_path(p).unwrap_or_default(),
                p.flags,
                src.unwrap_or_else(|| "no mode".into())
            )
        })
        .collect())
}

/// Activate only the display whose monitor device path contains `needle` (case-insensitive);
/// every other output goes dark. Verified by re-querying.
pub fn virtual_only(needle: &str) -> Result<bool, String> {
    let needle = needle.to_ascii_lowercase();
    // Never saved: a display that outlives the agent (Parsec's) would bring a saved layout back
    // with the physical screens dark after the agent is gone.
    only(&format!("{needle:?}"), 1, false, |p, _| {
        target_device_path(p).is_some_and(|d| d.to_ascii_lowercase().contains(&needle))
    })
}

/// Activate only targets `ids` of the adapter `adapter` (`LowPart`, `HighPart`), each on a
/// source of its own (extended, never cloned): the stream's display, and its second screen when
/// one is open. A target is told apart from another of the same model that it replaces.
pub fn targets_only(adapter: (u32, i32), ids: &[u32]) -> Result<bool, String> {
    let at = |p: &DISPLAYCONFIG_PATH_INFO, i: usize| {
        let a = p.targetInfo.adapterId;
        (a.LowPart, a.HighPart) == adapter && p.targetInfo.id == ids[i]
    };
    // Saved: Styx displays exist only while the agent holds the driver, so Windows recalls this
    // layout only while a stream does.
    only(&format!("targets {ids:?}"), ids.len(), true, at)
}

/// Make the displays `matches` picks (one per index below `n`) the only active ones:
/// `Ok(false)` when they already are (nothing applied, no flicker), `Ok(true)` after switching.
fn only(
    what: &str,
    n: usize,
    save: bool,
    matches: impl Fn(&DISPLAYCONFIG_PATH_INFO, usize) -> bool,
) -> Result<bool, String> {
    let exact = |now: &[DISPLAYCONFIG_PATH_INFO]| {
        now.len() == n && (0..n).all(|i| now.iter().any(|p| matches(p, i)))
    };
    let (now, modes) = query(QDC_ONLY_ACTIVE_PATHS)?;
    if exact(&now) {
        return Ok(false);
    }
    // Only turning displays off: the ones that stay are named with their sizes, which Windows
    // would otherwise pick anew and show for a moment.
    if let Some((paths, sources)) = staying(&now, &modes, n, &matches)
        && apply(&paths, &sources, save).is_ok()
        && exact(&query(QDC_ONLY_ACTIVE_PATHS)?.0)
    {
        return Ok(true);
    }
    let (all, _) = query(QDC_ALL_PATHS)?;
    let mut picked: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::with_capacity(n);
    for i in 0..n {
        let mut path = *all
            .iter()
            .filter(|p| p.targetInfo.targetAvailable.as_bool())
            .find(|p| {
                matches(p, i)
                    && picked.iter().all(|q| {
                        let (a, b) = (q.sourceInfo.adapterId, p.sourceInfo.adapterId);
                        (a.LowPart, a.HighPart, q.sourceInfo.id)
                            != (b.LowPart, b.HighPart, p.sourceInfo.id)
                    })
            })
            .ok_or_else(|| format!("no connected display matching {what}"))?;
        path.flags |= PATH_ACTIVE;
        // Mode indexes are only meaningful for the array they came from: let Windows pick modes.
        path.sourceInfo.Anonymous.modeInfoIdx = MODE_IDX_INVALID;
        path.targetInfo.Anonymous.modeInfoIdx = MODE_IDX_INVALID;
        picked.push(path);
    }
    // Saved in the same call: a second one to save it would commit the displays again.
    apply(&picked, &[], save)?;
    let (now, _) = query(QDC_ONLY_ACTIVE_PATHS)?;
    if exact(&now) {
        Ok(true)
    } else {
        Err(format!(
            "topology did not switch ({} active paths)",
            now.len()
        ))
    }
}

/// The active paths `matches` picks (one per index below `n`) and their source modes, or None
/// where one is not active yet.
fn staying(
    now: &[DISPLAYCONFIG_PATH_INFO],
    modes: &[DISPLAYCONFIG_MODE_INFO],
    n: usize,
    matches: &impl Fn(&DISPLAYCONFIG_PATH_INFO, usize) -> bool,
) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>)> {
    let (mut paths, mut sources) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for i in 0..n {
        let mut path = *now.iter().find(|p| matches(p, i))?;
        // SAFETY: the union member QDC fills for a path without virtual-mode support.
        let source = *modes.get(unsafe { path.sourceInfo.Anonymous.modeInfoIdx } as usize)?;
        if source.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
            return None;
        }
        path.sourceInfo.Anonymous.modeInfoIdx = u32::try_from(sources.len()).ok()?;
        path.targetInfo.Anonymous.modeInfoIdx = MODE_IDX_INVALID;
        paths.push(path);
        sources.push(source);
    }
    Some((paths, sources))
}

/// Keep target `first` the primary display (at the desktop origin) while `second` is active
/// beside it. A layout the engine set with `first` at the origin is left alone; otherwise
/// `first` goes to the origin and `second` to its right.
pub fn keep_primary(adapter: (u32, i32), first: u32, second: u32) -> Result<(), String> {
    let (paths, mut modes) = query(QDC_ONLY_ACTIVE_PATHS)?;
    let (Some((_, m1)), Some((_, m2))) = (
        source_of(&paths, &modes, adapter, first),
        source_of(&paths, &modes, adapter, second),
    ) else {
        return Err("a stream display is not active".into());
    };
    // SAFETY: `source_of` only returns source-mode records.
    let s1 = unsafe { modes[m1].Anonymous.sourceMode };
    if (s1.position.x, s1.position.y) == (0, 0) {
        return Ok(());
    }
    // `source_of` only returns source-mode records; writing a union field is safe.
    modes[m1].Anonymous.sourceMode.position = Default::default();
    modes[m2].Anonymous.sourceMode.position.x = s1.width as i32;
    modes[m2].Anonymous.sourceMode.position.y = 0;
    apply(&paths, &modes, true)
}

/// The desktop size of target `id` on `adapter` while it is active.
pub fn target_size(adapter: (u32, i32), id: u32) -> Result<Option<(u32, u32)>, String> {
    let (paths, modes) = query(QDC_ONLY_ACTIVE_PATHS)?;
    Ok(source_of(&paths, &modes, adapter, id).map(|(_, m)| {
        // SAFETY: `source_of` only returns source-mode records.
        let s = unsafe { modes[m].Anonymous.sourceMode };
        (s.width, s.height)
    }))
}

/// Give the active target `id` on `adapter` a `w`x`h` desktop, saved to the display database so
/// a later re-commit (a mode-list update, a hot plug) brings it back at that size.
pub fn set_target_size(adapter: (u32, i32), id: u32, (w, h): (u32, u32)) -> Result<(), String> {
    let (mut paths, mut modes) = query(QDC_ONLY_ACTIVE_PATHS)?;
    let (p, m) = source_of(&paths, &modes, adapter, id)
        .ok_or_else(|| format!("target {id} is not active"))?;
    // `source_of` only returns source-mode records; writing a union field is safe.
    modes[m].Anonymous.sourceMode.width = w;
    modes[m].Anonymous.sourceMode.height = h;
    // The old target timing does not fit the new size: Windows picks one that does.
    paths[p].targetInfo.Anonymous.modeInfoIdx = MODE_IDX_INVALID;
    let flags =
        SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE;
    // SAFETY: slices are valid for the call; SetDisplayConfig copies them.
    let e = unsafe { SetDisplayConfig(Some(&paths), Some(&modes), flags) };
    if e != 0 {
        return Err(format!("SetDisplayConfig({w}x{h}) failed: {e}"));
    }
    Ok(())
}

/// The index of target `id`'s path and of its source mode record.
fn source_of(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    modes: &[DISPLAYCONFIG_MODE_INFO],
    adapter: (u32, i32),
    id: u32,
) -> Option<(usize, usize)> {
    let p = paths.iter().position(|p| {
        let a = p.targetInfo.adapterId;
        (a.LowPart, a.HighPart) == adapter && p.targetInfo.id == id
    })?;
    // SAFETY: the union member QDC fills for a path without virtual-mode support.
    let m = unsafe { paths[p].sourceInfo.Anonymous.modeInfoIdx } as usize;
    modes
        .get(m)
        .filter(|r| r.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE)
        .map(|_| (p, m))
}

/// Put `t` back; if Windows refuses the saved arrays, extend onto every connected display.
pub fn restore(t: &Topology) -> Result<(), String> {
    let paths: Option<Vec<DISPLAYCONFIG_PATH_INFO>> = t.paths.iter().map(|s| from_hex(s)).collect();
    let modes: Option<Vec<DISPLAYCONFIG_MODE_INFO>> = t.modes.iter().map(|s| from_hex(s)).collect();
    let replay = match (paths, modes) {
        (Some(p), Some(m)) if !p.is_empty() => apply(&p, &m, false),
        _ => Err("saved topology is unreadable".into()),
    };
    let Err(first) = replay else { return Ok(()) };
    tracing::warn!("replaying the saved topology failed ({first}); extending onto all displays");
    // SAFETY: topology-only call, no arrays.
    let e = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
    if e == 0 {
        Ok(())
    } else {
        Err(format!("{first}; extend fallback failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip_and_validation() {
        let p = DISPLAYCONFIG_PATH_INFO {
            flags: 5,
            ..Default::default()
        };
        let h = to_hex(&p);
        let back: DISPLAYCONFIG_PATH_INFO = from_hex(&h).unwrap();
        assert_eq!(back.flags, 5);
        assert!(from_hex::<DISPLAYCONFIG_PATH_INFO>(&h[2..]).is_none());
        assert!(from_hex::<DISPLAYCONFIG_PATH_INFO>(&"zz".repeat(h.len() / 2)).is_none());
    }

    /// QueryDisplayConfig needs an interactive session (it fails with 5 in SSH/session 0):
    /// `cargo test -- --ignored` from the desktop.
    #[test]
    #[ignore]
    fn snapshot_serialises() {
        let t = snapshot().expect("snapshot");
        let back: Topology = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(t, back);
    }
}
