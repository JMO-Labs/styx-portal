//! In-process HTTP/WebSocket gateway in front of the streaming engine (contract §4-§5).
pub mod activity;
pub mod auth;
pub mod config;
pub mod file_api;
pub mod files;
pub mod gw_state;
pub mod headers;
pub mod index;
pub mod misc;
pub mod proxy;
pub mod server;
pub mod takeover;
pub mod turn;
pub mod viewers;
pub mod webrtc;
pub mod ws;

pub use server::{GatewayHandle, Shared, spawn_gateway};
