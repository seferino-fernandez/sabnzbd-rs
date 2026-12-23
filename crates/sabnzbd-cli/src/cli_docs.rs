//! Static shell completions and man pages for this binary.

use std::ffi::OsString;
use std::io::{self, Write as _};
use std::path::Path;

use clap::{Command, ValueEnum};
use clap_complete::{Generator, Shell, env::Shells};
use clap_complete_nushell::Nushell;
use sabnzbd_core::env::Env;

use crate::{diagnostic::CliError, io::Io};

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

/// Write registration or candidates through a checked writer. `CompleteEnv`'s
/// convenience API discards the I/O error kind needed for broken pipes.
pub(crate) fn dynamic_completion(
    args: &[OsString],
    env: &impl Env,
    io: &mut Io,
) -> Result<bool, CliError> {
    const VAR: &str = "SABNZBD_COMPLETE";
    let Some(shell) = env.get(VAR).filter(|s| !s.is_empty() && s != "0") else {
        return Ok(false);
    };
    let shell = Path::new(&shell);
    let name = shell
        .file_stem()
        .unwrap_or(shell.as_os_str())
        .to_string_lossy();
    let shells = Shells::builtins();
    let completer = shells
        .completer(&name)
        .ok_or_else(|| anyhow::anyhow!("unknown completion shell {name:?}"))?;
    let mut cmd = crate::command_tree(env);
    cmd.build();
    let mut iter = args.iter();
    let executable = iter
        .next()
        .cloned()
        .unwrap_or_else(|| cmd.get_name().into());
    let current_dir = io.current_dir().map(Path::to_path_buf);
    let complete_args: Vec<_> = iter
        .skip_while(|arg| *arg != "--")
        .skip(1)
        .cloned()
        .collect();
    let mut buf = Vec::new();
    if complete_args.is_empty() {
        let path = Path::new(&executable);
        let registration_path = if path.components().count() > 1 {
            current_dir.as_deref().unwrap_or(Path::new("")).join(path)
        } else {
            path.to_owned()
        };
        completer.write_registration(
            VAR,
            cmd.get_name(),
            cmd.get_name(),
            &registration_path.to_string_lossy(),
            &mut buf,
        )?;
    } else {
        completer.write_complete(&mut cmd, complete_args, current_dir.as_deref(), &mut buf)?;
    }
    let stdout = io.stdout();
    crate::output::stdout_result(stdout.write_all(&buf).and_then(|()| stdout.flush()))?;
    Ok(true)
}

/// Writes a static completion script to stdout.
pub(crate) fn write_completions(
    shell: CompletionShell,
    mut cmd: Command,
    io: &mut Io,
) -> io::Result<()> {
    cmd.set_bin_name(cmd.get_name().to_owned());
    cmd.build();
    let out = io.stdout();
    let result = match shell {
        CompletionShell::Bash => Shell::Bash.try_generate(&cmd, out),
        CompletionShell::Elvish => Shell::Elvish.try_generate(&cmd, out),
        CompletionShell::Fish => Shell::Fish.try_generate(&cmd, out),
        CompletionShell::Nushell => Nushell.try_generate(&cmd, out),
        CompletionShell::PowerShell => Shell::PowerShell.try_generate(&cmd, out),
        CompletionShell::Zsh => Shell::Zsh.try_generate(&cmd, out),
    };
    crate::output::stdout_result(result.and_then(|()| out.flush()))
}

/// Generates man pages for the binary and its subcommands.
pub(crate) fn write_man_pages(cmd: Command, out_dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(out_dir)?;
    clap_mangen::generate_to(cmd, out_dir)
}

pub(crate) const EXAMPLES: &str =
    "Examples:\n  sabnzbd version\n  sabnzbd check-credential --output json";

pub(crate) fn root_help() -> String {
    let variables = sabnzbd_core::local_config_settings()
        .iter()
        .flat_map(|setting| {
            std::iter::once(setting.environment).chain(setting.environment_indirect)
        })
        .chain([
            "SABNZBD_CONFIG",
            "SABNZBD_COMPLETE",
            "RUST_LOG",
            "NO_COLOR",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
        ])
        .collect::<Vec<_>>()
        .join("\n  ");
    let exit_codes = crate::diagnostic::Status::TABLE
        .map(|(status, meaning)| format!("  {}  {meaning}", status.code()))
        .join("\n");
    format!(
        "Environment variables:
  {variables}

Output formats:
  table (default), json, csv (row results only)

Exit codes:
{exit_codes}

JSON, CSV and exit codes are stable contracts. Table output and stderr may change.

{EXAMPLES}"
    )
}
