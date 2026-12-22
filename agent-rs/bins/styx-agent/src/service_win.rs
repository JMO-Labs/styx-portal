//! `styx-agent service`: the Windows service entry (SCM dispatcher, stop handling, file log).
use crate::{VERSION, secure_dirs};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use styx_core::agent::{LoopTiming, RunExit, RunOptions};
use styx_core::platform::Platform;
use tokio_util::sync::CancellationToken;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{
    self, ServiceControlHandlerResult, ServiceStatusHandle,
};
use windows_service::{define_windows_service, service_dispatcher};

const NAME: &str = "StyxAgent";
/// `agent.log` is truncated at start past this size. ponytail: no rolling.
const LOG_MAX: u64 = 10 * 1024 * 1024;

static CONFIG: OnceLock<(PathBuf, Arc<dyn Platform>)> = OnceLock::new();

define_windows_service!(ffi_service_main, service_main);

pub fn run(config: PathBuf, platform: Arc<dyn Platform>) -> ExitCode {
    let _ = CONFIG.set((config, platform));
    match service_dispatcher::start(NAME, ffi_service_main) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!(
                "cannot start as a service ({e}); run it with `sc start {NAME}`, or use `run` interactively"
            );
            ExitCode::from(1)
        }
    }
}

fn status(
    state: ServiceState,
    accept: ServiceControlAccept,
    code: u32,
    hint: u64,
) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accept,
        exit_code: ServiceExitCode::Win32(code),
        checkpoint: 0,
        wait_hint: Duration::from_secs(hint),
        process_id: None,
    }
}

fn init_log(dir: &std::path::Path) {
    let logs = dir.join("logs");
    let _ = std::fs::create_dir_all(&logs);
    let path = logs.join("agent.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "info".into()),
            )
            .with_ansi(false)
            .with_writer(Mutex::new(f))
            .init();
    }
}

fn service_main(_args: Vec<OsString>) {
    let Some((config, platform)) = CONFIG.get().cloned() else {
        return;
    };
    let stop = CancellationToken::new();
    let s = stop.clone();
    let handler = move |ev| match ev {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            s.cancel();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(handle) = service_control_handler::register(NAME, handler) else {
        return;
    };
    let code = run_agent(&handle, config, platform, stop);
    let _ = handle.set_service_status(status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        code,
        0,
    ));
}

/// Win32 exit code to report: 0 for a clean stop *and* for revocation (no restart wanted).
fn run_agent(
    handle: &ServiceStatusHandle,
    config: PathBuf,
    platform: Arc<dyn Platform>,
    stop: CancellationToken,
) -> u32 {
    let _ = handle.set_service_status(status(
        ServiceState::StartPending,
        ServiceControlAccept::empty(),
        0,
        30,
    ));
    if let Err(e) = secure_dirs(&config, &*platform) {
        eprintln!("{e}");
        return 1;
    }
    if let Some(d) = platform.state_dir() {
        init_log(&d);
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            tracing::error!("cannot start runtime: {e}");
            return 1;
        }
    };
    let _ = handle.set_service_status(status(
        ServiceState::Running,
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        0,
        0,
    ));

    // The Styx display driver, if the MSI carries it: installed off the start path. Until it
    // answers, privacy mode falls back to the other virtual displays.
    let pkg = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("driver")))
        .filter(|d| d.is_dir());
    if let Some(pkg) = pkg {
        std::thread::spawn(move || {
            let t = std::time::Instant::now();
            match styx_win::driver::ensure(&pkg, &styx_win::state_dir()) {
                Ok(true) => tracing::info!(
                    ms = t.elapsed().as_millis() as u64,
                    "display driver installed"
                ),
                Ok(false) => {}
                Err(e) => tracing::warn!("display driver: {e}"),
            }
        });
    }

    let opts = RunOptions {
        config_path: config,
        agent_version: VERSION,
        timing: LoopTiming::default(),
    };
    // Said the moment a stop is asked for: a service still "running" two seconds after its stop
    // is reported as failed, by PowerShell among others, however soon it then ends.
    let (h, asked) = (*handle, stop.clone());
    rt.spawn(async move {
        asked.cancelled().await;
        let _ = h.set_service_status(status(
            ServiceState::StopPending,
            ServiceControlAccept::empty(),
            0,
            15,
        ));
    });
    let result = rt.block_on(styx_core::agent_run::run(platform, opts, stop.clone()));
    let _ = handle.set_service_status(status(
        ServiceState::StopPending,
        ServiceControlAccept::empty(),
        0,
        15,
    ));
    match result {
        Ok(RunExit::Stopped) => 0,
        Ok(RunExit::Revoked) => {
            tracing::warn!("revoked by the portal; service stopping and will not restart");
            0
        }
        Err(e) => {
            tracing::error!("agent failed: {e}");
            1
        }
    }
}
