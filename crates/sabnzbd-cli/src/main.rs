//! Thin OS binary entry point for the `sabnzbd` CLI.

use sabnzbd_cli::{Io, run_cli};
use sabnzbd_core::env::SystemEnv;
use std::process::ExitCode;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut io = Io::stdio();
    tokio::select! {
        status = run_cli(std::env::args_os(), &SystemEnv, &mut io) => ExitCode::from(status),
        _ = tokio::signal::ctrl_c() => ExitCode::from(130),
    }
}
