//! `styx-agent privacy-hook --parent <pid>`: the input-blocking helper privacy mode runs in the
//! console session. All the Win32 work lives in `styx_win::hook`.
use std::process::ExitCode;

pub fn run(args: &[String]) -> ExitCode {
    let Some(parent) = crate::flag(args, "--parent").and_then(|p| p.parse().ok()) else {
        eprintln!("usage: styx-agent privacy-hook --parent <pid>");
        return ExitCode::from(2);
    };
    match styx_win::hook::run(parent) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("privacy-hook: {e}");
            ExitCode::from(1)
        }
    }
}

/// `styx-agent display <snapshot|virtual-only|virtual-existing|restore|dump>`: one display step, run in the console
/// session by the service (see `styx_win::display`).
pub fn display(args: &[String]) -> ExitCode {
    let Some(op) = args
        .get(1)
        .filter(|o| styx_win::display::OPS.contains(&o.as_str()))
    else {
        eprintln!(
            "usage: styx-agent display <snapshot|virtual-only|virtual-existing|restore|dump>"
        );
        return ExitCode::from(2);
    };
    match styx_win::display::helper_main(op) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("ERR: {e}");
            ExitCode::from(1)
        }
    }
}
