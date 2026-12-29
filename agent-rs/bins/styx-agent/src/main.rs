//! `styx-agent` entry point. Commands are parsed by hand (no clap).
#[cfg(not(windows))]
mod dev_platform;
mod enroll;
#[cfg(windows)]
mod hook_win;
#[cfg(windows)]
mod service_win;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use styx_core::agent::{LoopTiming, RunOptions, exit_code};
use styx_core::config::{Config, ConfigError};
use styx_core::fsutil::now_unix;
use styx_core::health::status_line;
use styx_core::platform::Platform;
use tokio_util::sync::CancellationToken;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const USAGE: &str =
    "usage: styx-agent run|status|doctor|update|enroll|deregister|service|driver [--config <path>]";

/// The platform this binary drives: the real Windows one, or the Linux dev stand-in.
fn platform() -> Option<Arc<dyn Platform>> {
    #[cfg(not(windows))]
    return Some(Arc::new(dev_platform::DevPlatform::default()));
    #[cfg(windows)]
    return Some(Arc::new(styx_win::WinPlatform::default()));
}

/// `--flag value` from the argument list.
pub(crate) fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn config_path(args: &[String], p: &dyn Platform) -> PathBuf {
    flag(args, "--config")
        .map(PathBuf::from)
        .unwrap_or_else(|| p.default_config_path())
}

fn status(path: PathBuf) -> ExitCode {
    match Config::load(&path) {
        Ok(cfg) => {
            let (line, code) = status_line(cfg.state_dir(), now_unix());
            println!("{line}");
            ExitCode::from(code as u8)
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

fn doctor(path: PathBuf, p: &dyn Platform) -> ExitCode {
    println!("styx-agent {VERSION} doctor:");
    match Config::load(&path) {
        Ok(cfg) => {
            let (report, ok) = styx_core::doctor::doctor(&cfg, p, now_unix());
            println!("{report}");
            ExitCode::from(!ok as u8)
        }
        Err(e) => {
            println!("  [FAIL] config: {e}");
            if matches!(&e, ConfigError::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied)
            {
                println!("Run this as administrator: the config holds the agent's token.");
            }
            ExitCode::from(1)
        }
    }
}

async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            },
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

/// Own and lock the config's directory, the platform state dir and the configured state dir
/// before anything is read or written there. Fails closed: a directory we cannot secure is not used.
pub(crate) fn secure_dirs(config: &std::path::Path, p: &dyn Platform) -> Result<(), String> {
    let secure = |d: &std::path::Path| {
        p.secure_state_dir(d)
            .map_err(|e| format!("cannot secure {}: {e} — refusing to start", d.display()))
    };
    let parent = config.parent().filter(|d| !d.as_os_str().is_empty());
    for d in parent.map(PathBuf::from).into_iter().chain(p.state_dir()) {
        secure(&d)?;
    }
    if let Ok(cfg) = Config::load(config)
        && !cfg.install_dir.as_os_str().is_empty()
    {
        p.validate_state_dir(&cfg.install_dir)
            .map_err(|e| format!("{e} — refusing to start"))?;
        secure(&cfg.install_dir)?;
    }
    Ok(())
}

fn run(path: PathBuf, platform: Arc<dyn Platform>) -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    if let Err(e) = secure_dirs(&path, &*platform) {
        eprintln!("{e}");
        return ExitCode::from(1);
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("cannot start runtime: {e}");
            return ExitCode::from(1);
        }
    };
    let result = rt.block_on(async {
        let stop = CancellationToken::new();
        let s = stop.clone();
        tokio::spawn(async move {
            wait_for_signal().await;
            s.cancel();
        });
        let opts = RunOptions {
            config_path: path,
            agent_version: VERSION,
            timing: LoopTiming::default(),
        };
        styx_core::agent_run::run(platform, opts, stop).await
    });
    if let Err(e) = &result {
        eprintln!("{e}");
    }
    ExitCode::from(exit_code(&result) as u8)
}

/// `update --config <path> --target <v>`: run the update state machine over this platform's
/// installer. Linux dev build: directory swap + a user systemd unit `styx-agent-rs`. Windows: MSI
/// major upgrade with rollback to the previous MSI (the updater is a protected copy of the exe).
fn update(path: PathBuf, target: String) -> ExitCode {
    use styx_core::portal::PortalClient;
    use styx_core::update::runner::{GateTiming, Installer, run_update};
    let go = || -> anyhow::Result<()> {
        let cfg = Config::load(&path)?;
        let client = PortalClient::from_config(&cfg)?;
        let installer: Box<dyn Installer> = installer(&cfg)?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(run_update(
            &client,
            cfg.state_dir(),
            VERSION,
            &target,
            &*installer,
            GateTiming::default(),
        ))
        .map_err(anyhow::Error::msg)
    };
    match go() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("update failed: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(windows)]
fn installer(cfg: &Config) -> anyhow::Result<Box<dyn styx_core::update::runner::Installer>> {
    Ok(Box::new(styx_win::msi::MsiInstaller::new(cfg.state_dir())))
}

#[cfg(not(windows))]
fn installer(_cfg: &Config) -> anyhow::Result<Box<dyn styx_core::update::runner::Installer>> {
    use styx_core::update::dirswap::DirSwapInstaller;
    let exe = std::env::current_exe()?;
    let dir = exe.parent().map(PathBuf::from).unwrap_or_default();
    let restart = Box::new(|| {
        let ok = std::process::Command::new("systemctl")
            .args(["--user", "restart", "styx-agent-rs"])
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            Ok(())
        } else {
            Err("systemctl --user restart styx-agent-rs failed".into())
        }
    });
    Ok(Box::new(DirSwapInstaller::new(dir, VERSION, restart)))
}

#[cfg(windows)]
fn driver_command(args: &[String]) -> ExitCode {
    let subcommand = args.get(1).map(String::as_str);
    let install_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default();
    let state_dir = styx_win::state_dir();

    match subcommand {
        Some("install") => {
            let pkg_dir = install_dir.join("driver");
            match styx_win::driver::ensure(&pkg_dir, &state_dir) {
                Ok(_) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("driver install failed: {e}");
                    ExitCode::from(1)
                }
            }
        }
        Some("remove") => match styx_win::driver::remove(&install_dir.join("driver"), &state_dir) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("driver remove failed: {e}");
                ExitCode::from(1)
            }
        },
        _ => {
            eprintln!("usage: styx-agent driver install|remove");
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match cmd {
        "--version" | "-V" => {
            println!("styx-agent {VERSION}");
            ExitCode::SUCCESS
        }
        #[cfg(windows)]
        "privacy-hook" => hook_win::run(&args),
        #[cfg(windows)]
        "display" => hook_win::display(&args),
        #[cfg(windows)]
        "driver" => driver_command(&args),
        "run" | "status" | "doctor" | "update" | "enroll" | "deregister" | "service" => {
            let Some(p) = platform() else {
                eprintln!("no platform implementation for this OS yet");
                return ExitCode::from(1);
            };
            let path = config_path(&args, &*p);
            match cmd {
                "run" => run(path, p),
                "status" => status(path),
                "doctor" => doctor(path, &*p),
                "enroll" => enroll::enroll(&args, path, p, VERSION),
                "deregister" => enroll::deregister(path, &*p),
                #[cfg(windows)]
                "service" => service_win::run(path, p),
                #[cfg(not(windows))]
                "service" => {
                    eprintln!("`service` is Windows-only; use `run`");
                    ExitCode::from(2)
                }
                _ => match flag(&args, "--target") {
                    Some(t) => update(path, t),
                    None => {
                        eprintln!("{USAGE} (update needs --target <version>)");
                        ExitCode::from(2)
                    }
                },
            }
        }
        other => {
            eprintln!(
                "Unknown command: {other} (expected run|status|doctor|update|enroll|deregister|service)"
            );
            ExitCode::from(2)
        }
    }
}
