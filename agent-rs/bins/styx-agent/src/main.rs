//! `styx-agent` entry point. Commands are parsed by hand (no clap).
#[cfg(not(windows))]
mod dev_platform;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use styx_core::agent::{LoopTiming, RunOptions, exit_code};
use styx_core::config::Config;
use styx_core::fsutil::now_unix;
use styx_core::health::status_line;
use styx_core::platform::Platform;
use tokio_util::sync::CancellationToken;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const USAGE: &str = "usage: styx-agent run|status|update [--config <path>]";

/// The platform this binary drives. Windows gets its own in P1c.
fn platform() -> Option<Arc<dyn Platform>> {
    #[cfg(not(windows))]
    return Some(Arc::new(dev_platform::DevPlatform::default()));
    #[cfg(windows)]
    return None;
}

/// `--flag value` from the argument list.
fn flag(args: &[String], name: &str) -> Option<String> {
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

fn run(path: PathBuf, platform: Arc<dyn Platform>) -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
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
        "run" | "status" => {
            let Some(p) = platform() else {
                eprintln!("no platform implementation for this OS yet");
                return ExitCode::from(1);
            };
            let path = config_path(&args, &*p);
            if cmd == "run" {
                run(path, p)
            } else {
                status(path)
            }
        }
        other => {
            eprintln!("Unknown command: {other} (expected run|status|update)");
            ExitCode::from(2)
        }
    }
}
