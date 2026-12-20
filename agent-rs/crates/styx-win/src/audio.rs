//! Audio on the stream only: while privacy mode holds the console, the PC's own speakers are
//! muted. The engine records desktop audio by loopback, which Windows taps before the
//! endpoint's mute, so the stream keeps its sound while the room hears nothing.
//!
//! Every active playback endpoint is muted except the VB-Audio Virtual Cable's: the engine
//! plays the client's microphone into the cable for host apps to record. The previous mute of
//! each endpoint is saved first (`audio-mute.json` in the secured state dir) and put back at
//! the end, or by [`restore`] after a crash; an endpoint the user had muted stays muted.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use windows::Win32::Devices::FunctionDiscovery::PKEY_DeviceInterface_FriendlyName;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::core::PCWSTR;

const RECORD: &str = "audio-mute.json";
/// The adapter name the VB-Audio Virtual Cable driver gives its endpoints.
const CABLE: &str = "VB-Audio Virtual Cable";

/// An endpoint this module muted and whether it was muted before.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Muted {
    id: String,
    was: bool,
}

fn record(state: &Path) -> PathBuf {
    state.join(RECORD)
}

/// Mute the local speakers. A record left by an earlier session is kept: it holds the user's
/// own settings, and muting again over it would save ours as theirs.
pub fn mute_local(state: &Path) -> Result<usize, String> {
    let path = record(state);
    if path.exists() {
        return Ok(0);
    }
    let _com = Com::init();
    let mut saved = Vec::new();
    for (id, device) in speakers()? {
        let Ok(vol) = (unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }) else {
            continue;
        };
        let Ok(was) = (unsafe { vol.GetMute() }) else {
            continue;
        };
        saved.push((
            Muted {
                id,
                was: was.as_bool(),
            },
            vol,
        ));
    }
    // Saved before anything changes: no record, no changes.
    let list: Vec<&Muted> = saved.iter().map(|(m, _)| m).collect();
    let bytes = serde_json::to_vec(&list).map_err(|e| e.to_string())?;
    styx_core::fsutil::write_atomic_private(&path, &bytes).map_err(|e| e.to_string())?;
    let mut n = 0;
    for (_, vol) in &saved {
        // SAFETY: a live endpoint volume interface; no event context.
        n += usize::from(unsafe { vol.SetMute(true, std::ptr::null()) }.is_ok());
    }
    Ok(n)
}

/// Put back each endpoint's mute as it was before [`mute_local`]; nothing to do without a
/// record. An endpoint that has gone away is skipped.
pub fn restore(state: &Path) -> Result<(), String> {
    let path = record(state);
    let Ok(bytes) = std::fs::read(&path) else {
        return Ok(());
    };
    let list: Vec<Muted> = serde_json::from_slice(&bytes).unwrap_or_default();
    let _com = Com::init();
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| format!("audio device enumerator: {e}"))?;
    for m in &list {
        let wide: Vec<u16> = m.id.encode_utf16().chain([0]).collect();
        // SAFETY: a NUL-terminated id that outlives the call.
        let Ok(device) = (unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }) else {
            continue;
        };
        if let Ok(vol) = unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) } {
            // SAFETY: a live endpoint volume interface; no event context.
            let _ = unsafe { vol.SetMute(m.was, std::ptr::null()) };
        }
    }
    let _ = std::fs::remove_file(&path);
    Ok(())
}

/// Active playback endpoints other than the virtual cable's, with their ids.
fn speakers() -> Result<Vec<(String, IMMDevice)>, String> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| format!("audio device enumerator: {e}"))?;
    let all = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
        .map_err(|e| format!("audio endpoints: {e}"))?;
    let count = unsafe { all.GetCount() }.map_err(|e| e.to_string())?;
    Ok((0..count)
        .filter_map(|i| unsafe { all.Item(i) }.ok())
        .filter(|d| !adapter_name(d).is_some_and(|n| n.contains(CABLE)))
        .filter_map(|d| device_id(&d).map(|id| (id, d)))
        .collect())
}

fn device_id(device: &IMMDevice) -> Option<String> {
    let id = unsafe { device.GetId() }.ok()?;
    // SAFETY: GetId returns a NUL-terminated string the caller frees with CoTaskMemFree.
    let text = unsafe { id.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(id.0 as _)) };
    text
}

fn adapter_name(device: &IMMDevice) -> Option<String> {
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let mut value = unsafe { store.GetValue(&PKEY_DeviceInterface_FriendlyName) }.ok()?;
    // SAFETY: the union is read as a wide string only when its tag says it holds one.
    let name = unsafe {
        let inner = &value.Anonymous.Anonymous;
        (inner.vt == VT_LPWSTR)
            .then(|| inner.Anonymous.pwszVal.to_string().ok())
            .flatten()
    };
    let _ = unsafe { PropVariantClear(&mut value) };
    name
}

/// COM for the calling thread, released on drop only if this call initialized it.
struct Com(bool);
impl Com {
    fn init() -> Com {
        // SAFETY: plain per-thread COM initialization.
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_round_trips_and_a_missing_one_restores_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let list = vec![Muted {
            id: "{0.0.0}.{a}".into(),
            was: true,
        }];
        std::fs::write(record(dir.path()), serde_json::to_vec(&list).unwrap()).unwrap();
        let back: Vec<Muted> =
            serde_json::from_slice(&std::fs::read(record(dir.path())).unwrap()).unwrap();
        assert_eq!(back, list);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(restore(empty.path()), Ok(()));
    }
}
