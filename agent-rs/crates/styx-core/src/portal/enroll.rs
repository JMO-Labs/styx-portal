//! Enrollment helpers: certificate pin check and `register`.
use super::PortalError;
use super::client::PortalClient;
use super::types::{RegisterRequest, RegisterResponse};
use crate::platform::Platform;
use sha2::{Digest, Sha256};
use std::net::UdpSocket;
use std::path::Path;

/// Whether `sha256(cert_der)` matches `pin` (`sha256:AA:BB…`, prefix and colons
/// optional, case-insensitive). An empty pin accepts anything.
pub fn check_pin(cert_der: &[u8], pin: &str) -> bool {
    if pin.is_empty() {
        return true;
    }
    let lower = pin.to_lowercase();
    let hex = lower
        .strip_prefix("sha256:")
        .unwrap_or(&lower)
        .replace(':', "");
    let got: String = Sha256::digest(cert_der)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    got == hex
}

/// Local address the OS would use to reach `server`'s host on 443; `""` on any error.
pub fn lan_ip_toward(server: &str) -> String {
    let host = server
        .split("://")
        .last()
        .unwrap_or("")
        .split(['/', ':'])
        .next()
        .unwrap_or("");
    if host.is_empty() {
        return String::new();
    }
    let probe = || -> std::io::Result<String> {
        let sock = UdpSocket::bind("0.0.0.0:0")?;
        sock.connect((host, 443))?;
        Ok(sock.local_addr()?.ip().to_string())
    };
    probe().unwrap_or_default()
}

/// `POST /api/enroll/register` with the one-time enrollment token.
pub async fn register(
    server: &str,
    server_cert: Option<&Path>,
    token: &str,
    port: Option<u16>,
    platform: &dyn Platform,
    agent_version: &str,
) -> Result<RegisterResponse, PortalError> {
    let client = PortalClient::new(server, "", server_cert)?;
    let host = platform.host_info();
    let req = RegisterRequest {
        token: token.into(),
        hostname: host.hostname,
        lan_ip: lan_ip_toward(server),
        platform: platform.platform().into(),
        display_server: platform.display_server().into(),
        gpu_info: host.gpu_info,
        os_info: host.os_info,
        agent_version: agent_version.into(),
        port,
    };
    client.post_json("/api/enroll/register", &req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn pin_with_prefix_and_bare_hex() {
        let der = b"some-der-bytes";
        let hex: String = Sha256::digest(der)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let colon_upper = hex
            .to_uppercase()
            .as_bytes()
            .chunks(2)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join(":");
        assert!(check_pin(der, &format!("sha256:{colon_upper}")));
        assert!(check_pin(der, &hex));
        assert!(check_pin(der, &format!("SHA256:{hex}")));
        assert!(!check_pin(der, "sha256:00"));
        assert!(check_pin(der, ""));
    }

    #[test]
    fn lan_ip_for_unresolvable_is_empty() {
        assert_eq!(lan_ip_toward(""), "");
    }
}
