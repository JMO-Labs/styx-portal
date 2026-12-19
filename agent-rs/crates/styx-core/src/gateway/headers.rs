//! Proxy header rules and redirect rewriting (contract §4.4).

/// Never forwarded to or from the engine.
pub const HOP: [&str; 9] = [
    "host",
    "connection",
    "keep-alive",
    "transfer-encoding",
    "upgrade",
    "authorization",
    "origin",
    "content-length",
    "accept-encoding",
];

pub fn is_hop(name: &str) -> bool {
    HOP.iter().any(|h| h.eq_ignore_ascii_case(name))
}

fn components(p: &str) -> Vec<&str> {
    let mut out: Vec<&str> = vec![];
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// posixpath.dirname
fn dirname(p: &str) -> &str {
    let Some(i) = p.rfind('/') else { return "" };
    let head = &p[..=i];
    if head.bytes().all(|b| b == b'/') {
        head
    } else {
        head.trim_end_matches('/')
    }
}

/// An absolute-path `Location` made relative to the request path, so a portal prefix
/// (`/w/<slug>`) survives. Other values pass through unchanged.
pub fn relative_location(loc: &str, req_path: &str) -> String {
    if !loc.starts_with('/') || loc.starts_with("//") {
        return loc.to_string();
    }
    let (path, query) = match loc.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (loc, None),
    };
    let start = dirname(req_path);
    let start = if start.is_empty() { "/" } else { start };
    let (to, from) = (components(path), components(start));
    let common = to.iter().zip(&from).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; from.len() - common];
    parts.extend(&to[common..]);
    let mut rel = if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    };
    if path.ends_with('/') && !rel.ends_with('/') {
        rel.push('/');
    }
    match query {
        Some(q) => format!("{rel}?{q}"),
        None => rel,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hop_set() {
        for h in [
            "Host",
            "connection",
            "Keep-Alive",
            "Transfer-Encoding",
            "upgrade",
            "Authorization",
            "origin",
            "Content-Length",
            "ACCEPT-ENCODING",
        ] {
            assert!(is_hop(h), "{h}");
        }
        assert!(!is_hop("cookie"));
        assert_eq!(HOP.len(), 9);
    }
    #[test]
    fn relative_location_rows() {
        assert_eq!(
            relative_location("/api/files/dir/", "/api/files/dir"),
            "dir/"
        );
        assert_eq!(relative_location("//x/y", "/a"), "//x/y");
        assert_eq!(relative_location("https://x/", "/a"), "https://x/");
        assert_eq!(relative_location("/a/x?q=1", "/a/b/c"), "../x?q=1");
        assert_eq!(relative_location("rel/path", "/a/b"), "rel/path");
        assert_eq!(relative_location("/x", "/a"), "x");
        assert_eq!(relative_location("/a/b", "/a/b"), "b");
    }
}
