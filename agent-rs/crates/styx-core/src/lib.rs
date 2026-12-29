#![forbid(unsafe_code)]
//! OS-neutral core of the Styx workstation agent.

pub mod agent;
pub mod agent_run;
pub mod config;
pub mod doctor;
pub mod engine_spec;
pub mod favicon;
pub mod fsutil;
pub mod gateway;
pub mod health;
pub mod platform;
pub mod portal;
pub mod settings;
pub mod supervisor;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;
pub mod thumb;
pub mod update;
