//! Stress the Styx virtual display driver: random adds, re-modes, removes and lists from two
//! threads on one handle and a second handle, with abrupt handle closes while displays exist.
//! A test-machine tool: `cargo run --example vda_stress -- <seconds>`; it ends by reporting
//! counts. A driver crash shows as errors on every call until Windows restarts the device.
#[cfg(windows)]
fn main() {
    use std::time::{Duration, Instant};
    use styx_win::styxvda::StyxVda;

    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let end = Instant::now() + Duration::from_secs(secs);
    const SIZES: [(u32, u32); 8] = [
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
        (1280, 800),
        (2560, 1288),
        (2560, 1410),
        (900, 600),
        (5120, 1440),
    ];
    const HZ: [u32; 4] = [60, 120, 144, 240];
    let worker = move |seed: u64| {
        let mut x = seed;
        let mut next = move |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as usize
        };
        let (mut ok, mut err) = (0u32, 0u32);
        let mut vda = StyxVda::open().expect("open");
        let mut mine = Vec::new();
        while Instant::now() < end {
            let r = match next(10) {
                0..=2 if mine.len() < 3 => {
                    let (w, h) = SIZES[next(SIZES.len())];
                    vda.add(w, h, HZ[next(HZ.len())] * 1000, "Stress")
                        .map(|d| mine.push(d))
                }
                3..=4 if !mine.is_empty() => {
                    let (w, h) = SIZES[next(SIZES.len())];
                    vda.set_mode(&mine[next(mine.len())], w, h)
                }
                5..=6 if !mine.is_empty() => {
                    let d = mine.remove(next(mine.len()));
                    vda.remove(&d.guid)
                }
                7 => {
                    // Close with displays still up: the driver removes them on cleanup.
                    mine.clear();
                    drop(vda);
                    vda = StyxVda::open().expect("reopen");
                    Ok(())
                }
                _ => vda.list().map(|_| ()),
            };
            match r {
                Ok(()) => ok += 1,
                Err(e) => {
                    err += 1;
                    if err <= 5 {
                        eprintln!("seed {seed}: {e}");
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(next(150) as u64));
        }
        (ok, err)
    };
    let threads: Vec<_> = [1u64, 7, 99]
        .into_iter()
        .map(|s| std::thread::spawn(move || worker(s)))
        .collect();
    for (i, t) in threads.into_iter().enumerate() {
        let (ok, err) = t.join().unwrap_or((0, u32::MAX));
        println!("worker {i}: {ok} ok, {err} errors");
    }
}

#[cfg(not(windows))]
fn main() {}
