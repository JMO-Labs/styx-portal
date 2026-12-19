#![forbid(unsafe_code)]
//! OS-neutral core of the Styx workstation agent.

pub mod config;
pub mod fsutil;
pub mod platform;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;
