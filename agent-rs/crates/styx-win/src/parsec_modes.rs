//! Parsec VDD custom display modes: sizes outside the driver's presets are remembered in its
//! registry slots so the next stream gets them natively. The slot policy is plain logic.

/// The modes the Parsec VDD offers out of the box.
pub const PRESETS: [(u32, u32); 27] = [
    (4096, 2160),
    (3840, 2160),
    (3840, 1600),
    (3840, 1080),
    (3440, 1440),
    (3240, 2160),
    (3200, 1800),
    (3000, 2000),
    (2880, 1800),
    (2880, 1620),
    (2736, 1824),
    (2560, 1600),
    (2560, 1440),
    (2560, 1080),
    (2496, 1664),
    (2256, 1504),
    (2048, 1152),
    (1920, 1200),
    (1920, 1080),
    (1800, 1200),
    (1680, 1050),
    (1600, 1200),
    (1600, 900),
    (1440, 900),
    (1366, 768),
    (1280, 800),
    (1280, 720),
];
/// Custom-mode slots the driver reads (`vdd\0..4`).
pub const SLOTS: usize = 5;

/// The slot list after remembering `want` (most recent first, oldest evicted), or `None` when
/// `want` is a preset, already stored, or outside 640..=8192 on either side.
pub fn next_slots(current: &[(u32, u32)], want: (u32, u32)) -> Option<Vec<(u32, u32)>> {
    let ok = |v: u32| (640..=8192).contains(&v);
    if !ok(want.0) || !ok(want.1) || PRESETS.contains(&want) || current.contains(&want) {
        return None;
    }
    let mut v = vec![want];
    v.extend_from_slice(current);
    v.truncate(SLOTS);
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_is_not_stored() {
        assert_eq!(next_slots(&[], (1920, 1080)), None);
    }

    #[test]
    fn present_is_not_stored_again() {
        assert_eq!(next_slots(&[(2000, 1000)], (2000, 1000)), None);
    }

    #[test]
    fn new_size_goes_first() {
        assert_eq!(
            next_slots(&[(2000, 1000)], (2100, 1100)),
            Some(vec![(2100, 1100), (2000, 1000)])
        );
    }

    #[test]
    fn sixth_evicts_the_oldest() {
        let cur: Vec<_> = (1..=5).map(|i| (2000 + i, 1000)).collect();
        let next = next_slots(&cur, (3000, 1000)).unwrap();
        assert_eq!(next.len(), SLOTS);
        assert_eq!(next[0], (3000, 1000));
        assert!(!next.contains(&(2005, 1000)));
    }

    #[test]
    fn out_of_range_is_not_stored() {
        assert_eq!(next_slots(&[], (100, 100)), None);
        assert_eq!(next_slots(&[], (9000, 1000)), None);
    }

    #[test]
    fn presets_are_the_27_parsec_modes() {
        assert_eq!(PRESETS.len(), 27);
    }
}
