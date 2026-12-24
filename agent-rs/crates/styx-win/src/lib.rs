//! Windows `Platform` for `styx-agent`. The Win32 modules are `cfg(windows)`; `fmt` is plain
//! logic so it is unit-tested on every OS and the crate compiles to (almost) nothing elsewhere.
pub mod cmdline;
pub mod fmt;
pub mod parsec_modes;

#[cfg(windows)]
pub mod acl;
#[cfg(windows)]
pub mod audio;
#[cfg(windows)]
mod devio;
#[cfg(windows)]
pub mod display;
#[cfg(windows)]
pub mod driver;
#[cfg(windows)]
pub mod files;
#[cfg(windows)]
mod gather;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
pub mod hook;
#[cfg(windows)]
pub mod host;
#[cfg(windows)]
pub mod launch;
#[cfg(windows)]
pub mod msi;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod pointer;
#[cfg(windows)]
pub mod privacy;
#[cfg(windows)]
pub mod session;
#[cfg(windows)]
pub mod styxvda;
#[cfg(windows)]
pub mod takeover;
#[cfg(windows)]
pub mod topology;
#[cfg(windows)]
pub mod transfer;
#[cfg(windows)]
pub mod vdd;
#[cfg(windows)]
pub mod vscreen;
#[cfg(windows)]
pub use platform::{WinPlatform, state_dir};
