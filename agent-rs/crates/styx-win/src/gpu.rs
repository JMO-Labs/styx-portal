//! How busy the graphics card is, from the performance counters Task Manager reads: every
//! vendor's driver feeds them, so no vendor library is loaded.
use std::collections::HashMap;

use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::core::{PCWSTR, w};

/// An open query of every engine's use, each reading taken over the time since the last.
pub struct GpuUse {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

// SAFETY: PDH handles belong to the process, not to a thread, and `&mut self` serializes their use.
unsafe impl Send for GpuUse {}

impl GpuUse {
    /// `None` where Windows has no GPU counters, as on a machine without a graphics driver.
    pub fn open() -> Option<GpuUse> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: `query` is writable; a null source reads the live system.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut gpu = GpuUse {
            query,
            counter: PDH_HCOUNTER::default(),
        };
        let path = w!("\\GPU Engine(*)\\Utilization Percentage");
        // SAFETY: the query is open, the path a literal and `counter` writable.
        let added = unsafe { PdhAddEnglishCounterW(query, path, 0, &mut gpu.counter) };
        // SAFETY: the query is open. The first reading is the one the next is taken against.
        (added == 0 && unsafe { PdhCollectQueryData(query) } == 0).then_some(gpu)
    }

    /// Use since the last call in percent, `None` where there was nothing to read.
    pub fn pct(&mut self) -> Option<f64> {
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        let (mut bytes, mut count) = (0u32, 0u32);
        // SAFETY: with no buffer the call only writes the size it needs.
        let sized = unsafe {
            PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None)
        };
        if sized != PDH_MORE_DATA {
            return None;
        }
        // The names stand behind the items in the same buffer, so it is sized in bytes.
        let item = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut buf = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(item)];
        // SAFETY: `buf` holds at least `bytes` bytes, aligned for the items.
        let read = unsafe {
            PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(buf.as_mut_ptr()),
            )
        };
        if read != 0 {
            return None;
        }
        let mut engines: HashMap<String, f64> = HashMap::new();
        for i in buf.iter().take(count as usize) {
            let ok = [PDH_CSTATUS_VALID_DATA, PDH_CSTATUS_NEW_DATA].contains(&i.FmtValue.CStatus);
            // SAFETY: the call set each name to a terminated string inside `buf`.
            if let (true, Ok(name)) = (ok, unsafe { i.szName.to_string() }) {
                // SAFETY: PDH_FMT_DOUBLE fills this member of the union.
                let used = unsafe { i.FmtValue.Anonymous.doubleValue };
                *engines
                    .entry(crate::fmt::gpu_engine(&name).to_owned())
                    .or_default() += used;
            }
        }
        crate::fmt::busiest(engines.into_values())
    }
}

impl Drop for GpuUse {
    fn drop(&mut self) {
        // SAFETY: the query is open and closed only here.
        unsafe { PdhCloseQuery(self.query) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_is_a_percentage_where_there_are_counters() {
        if let Some(mut gpu) = GpuUse::open() {
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert!(gpu.pct().is_none_or(|p| (0.0..=100.0).contains(&p)));
        }
    }
}
