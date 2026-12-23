//! Shell completions and man pages for this binary.

use std::{
    env,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use clap::{Command, CommandFactory as _, ValueEnum};
use clap_complete::{Generator, Shell, env::Shells};
use clap_complete_nushell::Nushell;

use crate::shared::Args;

/// Shells supported by static completion generation.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum CompletionShell {
    Bash,
    Elvish,
    Fish,
    Nushell,
    #[value(name = "powershell")]
    PowerShell,
    Zsh,
}

/// Handles dynamic registration and candidate requests before server startup.
pub(crate) fn dynamic_completion() -> clap::error::Result<bool> {
    const VAR: &str = "SABNZBD_MCP_COMPLETE";
    let Some(shell) = env::var_os(VAR).filter(|shell| !shell.is_empty() && shell != "0") else {
        return Ok(false);
    };
    let shell = Path::new(&shell);
    let name = shell
        .file_stem()
        .unwrap_or(shell.as_os_str())
        .to_string_lossy();
    let shells = Shells::builtins();
    let completer = shells.completer(&name).ok_or_else(|| {
        let supported = shells
            .names()
            .map(|shell_name| format!("`{shell_name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        io::Error::other(format!(
            "unknown shell `{name}`, expected one of {supported}"
        ))
    })?;

    let mut cmd = Args::command();
    cmd.build();
    let mut args = env::args_os();
    let executable = PathBuf::from(args.next().unwrap_or_else(|| cmd.get_name().into()));
    let args: Vec<_> = args.skip_while(|arg| arg != "--").skip(1).collect();
    let current_dir = env::current_dir().ok();
    let mut buf = Vec::new();
    if args.is_empty() {
        let executable = match current_dir.as_deref() {
            Some(dir) if executable.components().count() > 1 => dir.join(executable),
            _ => executable,
        };
        completer.write_registration(
            VAR,
            cmd.get_name(),
            cmd.get_bin_name().unwrap_or_else(|| cmd.get_name()),
            &executable.to_string_lossy(),
            &mut buf,
        )?;
    } else {
        completer.write_complete(&mut cmd, args, current_dir.as_deref(), &mut buf)?;
    }

    // Keep the I/O error kind until stdout has been flushed. Clap formats I/O errors as text.
    let mut out = io::stdout().lock();
    let result = out.write_all(&buf).and_then(|()| out.flush());
    match result {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
        result => result?,
    }
    Ok(true)
}

/// Writes a static completion script to stdout.
pub(crate) fn write_completions(shell: CompletionShell, mut cmd: Command) -> io::Result<()> {
    cmd.set_bin_name(cmd.get_name().to_owned());
    cmd.build();
    let mut out = io::stdout().lock();
    let result = match shell {
        CompletionShell::Bash => Shell::Bash.try_generate(&cmd, &mut out),
        CompletionShell::Elvish => Shell::Elvish.try_generate(&cmd, &mut out),
        CompletionShell::Fish => Shell::Fish.try_generate(&cmd, &mut out),
        CompletionShell::Nushell => Nushell.try_generate(&cmd, &mut out),
        CompletionShell::PowerShell => Shell::PowerShell.try_generate(&cmd, &mut out),
        CompletionShell::Zsh => Shell::Zsh.try_generate(&cmd, &mut out),
    };
    match result.and_then(|()| out.flush()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

/// Generates man pages for the binary and its subcommands.
pub(crate) fn write_man_pages(cmd: Command, out_dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(out_dir)?;
    clap_mangen::generate_to(cmd, out_dir)
}

/// Environment section of the server's long help, in configuration table order.
pub(crate) fn environment_help() -> String {
    let variables = sabnzbd_core::local_config_settings()
        .iter()
        .flat_map(|s| std::iter::once(s.environment).chain(s.environment_indirect))
        .chain(crate::config::MCP_ENVIRONMENT.iter().copied())
        .chain([
            "SABNZBD_MCP_COMPLETE",
            "SABNZBD_CONFIG",
            "RUST_LOG",
            "NO_COLOR",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
        ])
        .collect::<Vec<_>>()
        .join("\n  ");
    format!("Environment variables:\n  {variables}")
}
