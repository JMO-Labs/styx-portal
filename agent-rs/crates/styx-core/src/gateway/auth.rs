//! Basic auth and same-origin checks (contract §4.2, §4.5).
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use subtle::ConstantTimeEq;

/// Exact, case-sensitive `Basic ` prefix; strict base64; constant-time compare.
pub fn check_auth(header: Option<&str>, user: &str, password: &str) -> bool {
    let Some(rest) = header.and_then(|h| h.strip_prefix("Basic ")) else {
        return false;
    };
    let Ok(got) = STANDARD.decode(rest) else {
        return false;
    };
    got.ct_eq(format!("{user}:{password}").as_bytes()).into()
}

/// `(lowercase host, explicit port)` of an authority such as `host`, `host:80`, `[::1]:80`.
fn host_port(authority: &str) -> Option<(String, Option<u16>)> {
    let authority = authority.rsplit('@').next()?;
    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']')?;
        (&authority[..=end], authority[end + 1..].strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    if host.is_empty() {
        return None;
    }
    let port = match port {
        None | Some("") => None,
        Some(p) => Some(p.parse().ok()?),
    };
    Some((host.to_lowercase(), port))
}

fn authority_of(s: &str) -> &str {
    s.split(['/', '?', '#']).next().unwrap_or("")
}

/// Cross-site WebSocket guard. No `Origin` (not a browser) passes; otherwise the Origin
/// host and explicit port must equal the `Host` header's.
pub fn same_origin(origin: Option<&str>, host: Option<&str>) -> bool {
    let Some(origin) = origin else { return true };
    let Some((_, rest)) = origin.split_once("://") else {
        return false;
    };
    match (
        host_port(authority_of(rest)),
        host.and_then(|h| host_port(authority_of(h))),
    ) {
        (Some(o), Some(h)) => o == h,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    fn basic(s: &str) -> String {
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(s)
        )
    }

    #[test]
    fn v11_7_auth_rows() {
        assert!(check_auth(Some(&basic("styx:pw")), "styx", "pw"));
        for h in [
            basic("styx:wrong"),
            "".into(),
            "Bearer abc".into(),
            "Basic !!notb64!!".into(),
            "basic c3R5eDpwdw==".into(),
        ] {
            assert!(!check_auth(Some(&h), "styx", "pw"), "{h}");
        }
        assert!(!check_auth(None, "styx", "pw"));
    }
    #[test]
    fn v11_7_origin_rows() {
        assert!(same_origin(None, Some("g.example:443")));
        assert!(same_origin(
            Some("https://g.example:443"),
            Some("g.example:443")
        ));
        assert!(same_origin(Some("https://g.example"), Some("g.example")));
        assert!(!same_origin(
            Some("https://g.example:8080"),
            Some("g.example")
        ));
        assert!(same_origin(
            Some("http://127.0.0.1:18444"),
            Some("127.0.0.1:18444")
        ));
        assert!(!same_origin(
            Some("https://evil.example"),
            Some("g.example")
        ));
        assert!(!same_origin(
            Some("http://127.0.0.1:9999"),
            Some("127.0.0.1:18444")
        ));
    }
    #[test]
    fn origin_edge_cases() {
        assert!(!same_origin(Some("null"), Some("g.example")));
        assert!(!same_origin(Some("https://g.example"), None));
        assert!(same_origin(Some("https://G.Example"), Some("g.example")));
        assert!(same_origin(Some("http://[::1]:80"), Some("[::1]:80")));
    }
}
