//! Thin OS binary entry point for the `sabnzbd` CLI.

use sabnzbd_cli::{Io, run_cli};
use sabnzbd_core::env::SystemEnv;
use std::process::ExitCode;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut io = Io::stdio();
    // Ctrl-C keeps its default action. A handler could not run while a prompt waits for an answer.
    ExitCode::from(run_cli(std::env::args_os(), &SystemEnv, &mut io).await)
}
