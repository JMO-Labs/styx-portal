//! `enroll` and `deregister`: the install-time commands (error codes mirror `agent/enroll.sh`).
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use styx_core::config::Config;
use styx_core::fsutil::write_atomic_private;
use styx_core::platform::Platform;
use styx_core::portal::PortalClient;
use styx_core::portal::enroll::{check_pin, register};
use styx_core::portal::pin::{der_to_pem, fetch_server_cert};
use styx_core::portal::types::RegisterResponse;

#[derive(Debug, PartialEq)]
pub struct Args {
    pub server: String,
    pub token: String,
    /// `--token-file`: read the token from `<state dir>\enroll.token` (fixed path, deleted after
    /// reading) so it never appears on a command line or in an installer log.
    pub token_file: bool,
    pub ca_pin: String,
    pub port: Option<u16>,
}

/// `--server URL --token T [--ca-pin P] [--port N]`; `Err` is an `E00` message.
pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let get = |n: &str| super::flag(args, n).filter(|v| !v.is_empty());
    let token_file = args.iter().any(|a| a == "--token-file");
    let token = if token_file {
        Some(String::new())
    } else {
        get("--token")
    };
    let (Some(server), Some(token)) = (get("--server"), token) else {
        return Err("E00: --token and --server are required. (--token-file reads the token from the state dir.)".into());
    };
    let port = match get("--port") {
        None => None,
        Some(p) => Some(p.parse().map_err(|_| format!("E00: bad --port {p}"))?),
    };
    Ok(Args {
        server,
        token,
        token_file,
        ca_pin: get("--ca-pin").unwrap_or_default(),
        port,
    })
}

/// Host and port of an `https://host[:port]/…` URL (443 default).
pub fn host_port(server: &str) -> Option<(String, u16)> {
    let rest = server.strip_prefix("https://")?;
    let auth = rest.split('/').next()?;
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => (h, p.parse().ok()?),
        _ => (auth, 443),
    };
    let host = host.trim_matches(['[', ']']);
    (!host.is_empty()).then(|| (host.to_string(), port))
}

pub fn build_config(a: &Args, r: RegisterResponse, state_dir: &Path, server_cert: &Path) -> Config {
    Config {
        server: a.server.trim_end_matches('/').to_string(),
        agent_token: r.agent_token,
        workstation_id: r.workstation_id,
        port: r.port,
        selkies_user: r.selkies_user,
        selkies_password: r.selkies_password,
        mode: "console".into(),
        stream_settings: r.stream_settings,
        install_dir: state_dir.to_path_buf(),
        ca_pin: a.ca_pin.clone(),
        server_cert: if a.ca_pin.is_empty() {
            String::new()
        } else {
            server_cert.to_string_lossy().into_owned()
        },
        extra: Default::default(),
    }
}

/// Where failures are also written (an MSI custom action's stderr is lost). Fixed path under the
/// secured state dir, set once the dir is secured.
static LOG: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Exit code = the E-code's number (E05 -> 5, E00 -> 2 like enroll.sh), so a failed MSI custom
/// action shows the E-code in the installer log ("returned actual error code 5").
fn exit_code_for(code: &str) -> u8 {
    match code[1..].parse::<u8>() {
        Ok(0) => 2,
        Ok(n) => n,
        Err(_) => 1,
    }
}

fn fail(code: &str, msg: &str) -> ExitCode {
    eprintln!("{code}: {msg}");
    if let Some(log) = LOG.get() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
        {
            let _ = writeln!(f, "{code}: {msg}");
        }
    }
    ExitCode::from(exit_code_for(code))
}

pub fn enroll(
    args: &[String],
    config_path: PathBuf,
    platform: Arc<dyn Platform>,
    version: &'static str,
) -> ExitCode {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(m) => {
            eprintln!("{m}");
            return ExitCode::from(2);
        }
    };
    if let Err(e) = super::secure_dirs(&config_path, &*platform) {
        return fail("E01", &e);
    }
    let cfg_dir = config_path.parent().map(PathBuf::from).unwrap_or_default();
    let state_dir = platform.state_dir().unwrap_or_else(|| cfg_dir.clone());
    let cert_path = cfg_dir.join("server-cert.pem");
    let logs = state_dir.join("logs");
    if std::fs::create_dir_all(&logs).is_ok() {
        let _ = LOG.set(logs.join("enroll.log"));
    }
    if !a.ca_pin.is_empty() {
        let Some((host, port)) = host_port(&a.server) else {
            return fail(
                "E06",
                &format!("--ca-pin needs an https:// server URL (got {})", a.server),
            );
        };
        let der = match fetch_server_cert(&host, port) {
            Ok(d) => d,
            Err(e) => {
                return fail(
                    "E06",
                    &format!("Could not read TLS certificate from {host}:{port}: {e}"),
                );
            }
        };
        if !check_pin(&der, &a.ca_pin) {
            return fail(
                "E06",
                "TLS certificate fingerprint mismatch. Wrong server or MITM.",
            );
        }
        if let Err(e) = write_atomic_private(&cert_path, der_to_pem(&der).as_bytes()) {
            return fail("E06", &format!("cannot save the pinned certificate: {e}"));
        }
        println!("certificate pin verified — pinned cert saved for all further requests");
    }
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return fail("E01", &format!("cannot start runtime: {e}")),
    };
    let mut a = a;
    if a.token_file {
        // Fixed name inside the secured state dir. Read once, then deleted whatever happens next.
        let f = state_dir.join("enroll.token");
        let t = std::fs::read_to_string(&f);
        let _ = std::fs::remove_file(&f);
        match t.map(|t| t.trim().to_string()) {
            Ok(t) if !t.is_empty() => a.token = t,
            _ => return fail("E00", &format!("--token-file: no token in {}", f.display())),
        }
    }
    let pinned = (!a.ca_pin.is_empty()).then_some(cert_path.as_path());
    let resp = rt.block_on(register(
        &a.server, pinned, &a.token, a.port, &*platform, version,
    ));
    let resp = match resp {
        Ok(r) => r,
        Err(styx_core::portal::PortalError::Status(c)) => {
            return fail(
                "E05",
                &format!(
                    "Registration rejected (HTTP {c}). If the token expired or was already used, mint a new one in the admin Workstations panel."
                ),
            );
        }
        Err(e) => {
            return fail(
                "E05",
                &format!(
                    "Could not register with {}: {e}. Check LAN routing/firewall.",
                    a.server
                ),
            );
        }
    };
    let subdomain = resp.subdomain.clone();
    let cfg = build_config(&a, resp, &state_dir, &cert_path);
    if let Err(e) = cfg.save(&config_path) {
        return fail(
            "E01",
            &format!("cannot write {}: {e}", config_path.display()),
        );
    }
    println!("registered as: {subdomain}");
    ExitCode::SUCCESS
}

/// Tell the portal to forget this workstation, then delete the config. Best effort: always exit 0
/// so an uninstall never fails because the portal is unreachable.
pub fn deregister(config_path: PathBuf, platform: &dyn Platform) -> ExitCode {
    // An untrusted config dir is moved aside here, so a planted config never drives deletes.
    if let Err(e) = crate::secure_dirs(&config_path, platform) {
        eprintln!("{e}");
        return ExitCode::from(1);
    }
    let Ok(cfg) = Config::load(&config_path) else {
        println!(
            "No config at {} — nothing to deregister.",
            config_path.display()
        );
        return ExitCode::SUCCESS;
    };
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
        .and_then(|rt| {
            let c = PortalClient::from_config(&cfg).map_err(|e| e.to_string())?;
            rt.block_on(c.deregister()).map_err(|e| e.to_string())
        });
    match result {
        Ok(()) => println!("Deregistered from server."),
        Err(e) => println!(
            "Could not deregister (server unreachable?): {e} — remove it from the admin Workstations panel."
        ),
    }
    let _ = std::fs::remove_file(&config_path);
    // Only delete the cert when it sits next to the config (never a path the config names elsewhere).
    let cert = PathBuf::from(&cfg.server_cert);
    if !cfg.server_cert.is_empty() && cert.parent() == config_path.parent() {
        let _ = std::fs::remove_file(&cert);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn args_required_and_port() {
        assert_eq!(
            parse_args(&v(&[
                "--server",
                "https://p",
                "--token",
                "t",
                "--port",
                "8443"
            ]))
            .unwrap(),
            Args {
                server: "https://p".into(),
                token: "t".into(),
                token_file: false,
                ca_pin: "".into(),
                port: Some(8443)
            }
        );
        assert!(
            parse_args(&v(&["--server", "https://p"]))
                .unwrap_err()
                .starts_with("E00")
        );
        assert!(parse_args(&v(&["--server", "s", "--token", "t", "--port", "x"])).is_err());
        let f = parse_args(&v(&["--server", "s", "--token-file"])).unwrap();
        assert!(f.token_file && f.token.is_empty());
        // an empty MSI property (STYX_CA_PIN unset) must not count as given
        let a = parse_args(&v(&["--server", "s", "--token", "t", "--ca-pin", ""])).unwrap();
        assert_eq!(a.ca_pin, "");
    }

    #[test]
    fn exit_code_is_the_e_number() {
        assert_eq!(exit_code_for("E05"), 5);
        assert_eq!(exit_code_for("E06"), 6);
        assert_eq!(exit_code_for("E00"), 2);
        assert_eq!(exit_code_for("E01"), 1);
    }

    #[test]
    fn host_port_forms() {
        assert_eq!(
            host_port("https://p.example"),
            Some(("p.example".into(), 443))
        );
        assert_eq!(
            host_port("https://10.0.0.1:8443/x"),
            Some(("10.0.0.1".into(), 8443))
        );
        assert_eq!(host_port("https://[::1]:9/"), Some(("::1".into(), 9)));
        assert_eq!(host_port("http://p"), None);
    }

    #[test]
    fn config_from_register_response() {
        let r: RegisterResponse = serde_json::from_value(json!({
            "workstation_id":"w","agent_token":"tok","subdomain":"s","selkies_user":"u",
            "selkies_password":"pw","port":8443,"stream_settings":{"transport":"webrtc"}}))
        .unwrap();
        let a = Args {
            server: "https://p/".into(),
            token: "t".into(),
            token_file: false,
            ca_pin: "sha256:AA".into(),
            port: None,
        };
        let c = build_config(&a, r, Path::new("S"), Path::new("S/server-cert.pem"));
        assert_eq!(c.server, "https://p");
        assert_eq!(c.install_dir, Path::new("S"));
        assert_eq!(c.server_cert, "S/server-cert.pem");
        assert_eq!(c.mode, "console");
        assert_eq!(c.stream_settings["transport"], "webrtc");
    }
}
