//! `styx-agent` entry point. Commands are parsed by hand (no clap).
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("styx-agent {VERSION}");
            ExitCode::SUCCESS
        }
        Some(cmd) => {
            eprintln!("Unknown command: {cmd} (expected run|status|update)");
            ExitCode::from(2)
        }
        None => {
            eprintln!("usage: styx-agent run|status|update [--config <path>]");
            ExitCode::from(2)
        }
    }
}
