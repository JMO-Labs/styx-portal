//! Portal API client, TLS pinning and enrollment helpers (contract §2).
pub mod client;
pub mod enroll;
pub mod pin;
pub mod types;

pub use client::PortalClient;

#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    #[error("{0}")]
    Http(#[from] reqwest::Error),
    #[error("HTTP {0}")]
    Status(u16),
    #[error("bad response: {0}")]
    Decode(String),
    #[error("download larger than expected")]
    TooLarge,
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("tls: {0}")]
    Tls(String),
}
