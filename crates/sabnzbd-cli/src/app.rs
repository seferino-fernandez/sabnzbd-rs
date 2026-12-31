//! In-process CLI application runner and argument parser.

use crate::{
    DEFAULT_LOG_LEVEL, cli_docs,
    commands::{Command, PlannedWork},
    diagnostic::{self, CliError, Status},
    io::Io,
    output::{self, OutputFormat},
};
use clap::{ArgAction, ColorChoice, CommandFactory, FromArgMatches, Parser};
use clap_verbosity_flag::{ErrorLevel, Verbosity};
use sabnzbd_core::{Config, ConfigOverrides, SecretString, env::Env};
use std::{
    ffi::OsString,
    io::{self, Write as _},
    path::PathBuf,
};
use tracing::instrument::WithSubscriber as _;
use tracing_subscriber::{EnvFilter, filter::LevelFilter};

#[derive(Parser)]
#[command(name = "sabnzbd", about = "SABnzbd from the terminal", disable_version_flag = true,
          after_help = cli_docs::EXAMPLES,
          after_long_help = cli_docs::root_help())]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Command,

    /// Output format.
    #[arg(short = 'o', long, global = true, default_value = "table")]
    output: OutputFormat,

    #[arg(
        long,
        global = true,
        help = "Path to the local configuration file (SABNZBD_CONFIG)."
    )]
    config: Option<PathBuf>,

    /// Override the instance base URL.
    #[arg(long, global = true)]
    base_url: Option<String>,

    #[arg(
        long,
        global = true,
        help = "Override the API key (visible in process list; prefer SABNZBD_API_KEY or SABNZBD_API_KEY_FILE).",
        long_help = "Override the API key for this invocation. Warning: values passed via command-line flags may be visible to other local users in the process list and shell history; prefer SABNZBD_API_KEY or SABNZBD_API_KEY_FILE."
    )]
    api_key: Option<String>,

    #[arg(
        long,
        global = true,
        help = "Override the NZB key (visible in process list; prefer SABNZBD_NZB_KEY or SABNZBD_NZB_KEY_FILE).",
        long_help = "Override the NZB key for this invocation. Warning: values passed via command-line flags may be visible to other local users in the process list and shell history; prefer SABNZBD_NZB_KEY or SABNZBD_NZB_KEY_FILE."
    )]
    nzb_key: Option<String>,

    #[command(flatten)]
    pub(crate) verbosity: Verbosity<ErrorLevel>,

    #[arg(long, short = 'V', action = ArgAction::Version,
          help = "Print the CLI version. Use 'sabnzbd version' for the instance version.")]
    version: (),
}

/// In-process CLI application entry point.
#[derive(Clone, Copy, Debug, Default)]
pub struct App;

impl App {
    /// Runs the CLI against the provided arguments, environment, and I/O streams.
    pub async fn run<I, T>(&self, args: I, env: &impl Env, io: &mut Io) -> Status
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString>,
    {
        run_cli(args, env, io).await
    }
}

/// Runs the CLI in-process with injected arguments, environment, and I/O streams.
pub async fn run_cli<I, T>(args: I, env: &impl Env, io: &mut Io) -> Status
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    match execute(&args, env, io).await {
        Ok(status) => status,
        Err(error) => diagnostic::report(&error, io),
    }
}

pub(crate) fn command_tree(env: &impl Env) -> clap::Command {
    let mut command = Cli::command()
        .version(env!("CARGO_PKG_VERSION"))
        .bin_name("sabnzbd")
        .color(ColorChoice::Auto)
        .mut_arg("verbose", |arg| arg.help("Increase logging from error: -v warn, -vv info, -vvv debug, -vvvv trace. Overrides SABNZBD_LOG_LEVEL and [log] level. RUST_LOG overrides this flag."))
        .mut_arg("quiet", |arg| arg.help("Silence logging from error: -q off. Overrides SABNZBD_LOG_LEVEL and [log] level. RUST_LOG overrides this flag."));
    if colour_disabled(env) {
        command = command.color(ColorChoice::Never);
    }
    command.build();
    command.mut_subcommands(|subcommand| match subcommand.get_name() {
        "help" => subcommand.after_help("Examples:\n  sabnzbd help version"),
        "queue" => subcommand.mut_subcommand("help", |help| {
            help.after_help("Examples:\n  sabnzbd queue help list")
        }),
        "history" => subcommand.mut_subcommand("help", |help| {
            help.after_help("Examples:\n  sabnzbd history help list")
        }),
        "instance" => subcommand.mut_subcommand("help", |help| {
            help.after_help("Examples:\n  sabnzbd instance help status")
        }),
        "servers" => subcommand.mut_subcommand("help", |help| {
            help.after_help("Examples:\n  sabnzbd servers help statistics")
        }),
        "indexers" => subcommand.mut_subcommand("help", |help| {
            help.after_help("Examples:\n  sabnzbd indexers help search")
        }),
        "orphaned-jobs" => subcommand.mut_subcommand("help", |help| {
            help.after_help("Examples:\n  sabnzbd orphaned-jobs help retry")
        }),
        "instance-config" => subcommand.mut_subcommand("help", |help| {
            help.after_help("Examples:\n  sabnzbd instance-config help get")
        }),
        "local-config" => subcommand.mut_subcommand("help", |help| {
            help.after_help("Examples:\n  sabnzbd local-config help show")
        }),
        _ => subcommand,
    })
}

fn colour_disabled(env: &impl Env) -> bool {
    env.contains("NO_COLOR") || env.get("TERM").is_some_and(|v| v == "dumb")
}

async fn execute(args: &[OsString], env: &impl Env, io: &mut Io) -> Result<Status, CliError> {
    io.apply_env_time_zone(env);

    // Phase 1: parse arguments (dynamic completion, --version, --help, LocalFilePath).
    if cli_docs::dynamic_completion(args, env, io)? {
        return Ok(Status::Success);
    }
    let matches = match command_tree(env).try_get_matches_from(args) {
        Ok(matches) => matches,
        Err(error) => return handle_clap_error(&error, env, io),
    };
    let cli = Cli::from_arg_matches(&matches).map_err(anyhow::Error::from)?;

    // Phase 2: pure pre-config validation and dangerous-call confirmation.
    let plan = cli.command.plan(io.stdin_is_terminal());
    plan.validate(cli.output)?;
    plan.confirm(io)?;

    // Phase 3: standalone local commands complete without loading local config.
    let configured = match plan.into_work() {
        PlannedWork::Standalone(standalone) => return standalone.run(env, io),
        PlannedWork::Configured(configured) => configured,
    };

    // Phase 4: load local config and initialize per-run scoped logging.
    let mut overrides = ConfigOverrides::default();
    overrides.base_url = cli.base_url;
    overrides.api_key = cli.api_key.map(SecretString::from);
    overrides.nzb_key = cli.nzb_key.map(SecretString::from);
    let config = load_local_config(cli.config.as_deref(), &overrides, env, io)?;
    let dispatch = build_log_dispatch(&config, cli.verbosity, env, io)?;

    // Phases 5, 6, and 7 execute inside the scoped tracing subscriber.
    async {
        tracing::info!(
            target: "sabnzbd",
            base_url = ?config.base_url_for_log(),
            config_file = ?config.config_file_for_log(),
            "starting command"
        );
        configured.run(config, cli.output, io).await
    }
    .with_subscriber(dispatch)
    .await
}

fn handle_clap_error(error: &clap::Error, env: &impl Env, io: &mut Io) -> Result<Status, CliError> {
    let allow_ansi = !colour_disabled(env);
    if error.use_stderr() {
        let styled = allow_ansi && io.stderr_is_terminal();
        let stderr = io.stderr();
        if styled {
            write!(stderr, "{}", error.render().ansi())?;
        } else {
            write!(stderr, "{}", error.render())?;
        }
        stderr.flush()?;
        return Ok(Status::Usage);
    }
    let styled = allow_ansi && io.stdout_is_terminal();
    let stdout = io.stdout();
    let result = if styled {
        write!(stdout, "{}", error.render().ansi())
    } else {
        write!(stdout, "{}", error.render())
    };
    output::stdout_result(result.and_then(|()| stdout.flush()))?;
    Ok(Status::Success)
}

fn build_log_dispatch(
    config: &Config,
    verbosity: Verbosity<ErrorLevel>,
    env: &impl Env,
    io: &mut Io,
) -> io::Result<tracing::Dispatch> {
    let default = DEFAULT_LOG_LEVEL;
    let rust_log = env.get("RUST_LOG").filter(|value| !value.trim().is_empty());
    let filter = if let Some(value) = rust_log {
        if let Ok(filter) = EnvFilter::try_new(&value) {
            filter
        } else {
            writeln!(
                io.stderr(),
                "sabnzbd: warning: invalid RUST_LOG filter; using error"
            )?;
            targets(default)
        }
    } else {
        let flag = verbosity
            .is_present()
            .then(|| verbosity.tracing_level_filter());
        let (level, warning) = config.resolve_log_level(flag, default);
        if let Some(warning) = warning {
            writeln!(io.stderr(), "sabnzbd: warning: {warning}")?;
        }
        targets(level)
    };
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io.stderr_make_writer())
        .with_ansi(!colour_disabled(env) && io.stderr_is_terminal())
        .finish();
    Ok(tracing::Dispatch::new(subscriber))
}

fn load_local_config(
    explicit_path: Option<&std::path::Path>,
    overrides: &ConfigOverrides,
    env: &impl Env,
    io: &Io,
) -> Result<Config, CliError> {
    let resolved_explicit = explicit_path.map(|path| io.resolve_path(path));
    if explicit_path.is_none()
        && let Some(env_path) = sabnzbd_core::env::env_non_empty(env, "SABNZBD_CONFIG")
        && std::path::Path::new(&env_path).is_relative()
        && io.working_dir_override().is_some()
    {
        let resolved_env = io.resolve_path(std::path::Path::new(&env_path));
        let (config, ()) = Config::load_with_tables(
            Some(resolved_env.as_ref()),
            overrides,
            env,
            &["mcp"],
            |_| Ok(()),
        )?;
        return Ok(config);
    }
    let (config, ()) = Config::load_with_tables(
        resolved_explicit.as_deref(),
        overrides,
        env,
        &["mcp"],
        |_| Ok(()),
    )?;
    Ok(config)
}

fn targets(level: LevelFilter) -> EnvFilter {
    EnvFilter::new(format!("sabnzbd_core={level},sabnzbd={level}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sabnzbd_core::env::MapEnv;

    #[tokio::test]
    async fn tty_and_no_color_control_ansi_styling_on_stdout_and_stderr() {
        let mut styled_help = Io::in_memory().with_stdout_tty(true);
        assert_eq!(
            run_cli(["sabnzbd", "--help"], &MapEnv::new(), &mut styled_help).await,
            Status::Success
        );
        assert!(styled_help.stdout_text().contains('\x1b'));

        let mut no_color_help = Io::in_memory().with_stdout_tty(true);
        assert_eq!(
            run_cli(
                ["sabnzbd", "--help"],
                &MapEnv::new().with("NO_COLOR", ""),
                &mut no_color_help,
            )
            .await,
            Status::Success
        );
        assert!(!no_color_help.stdout_text().contains('\x1b'));

        let mut styled_err = Io::in_memory().with_stderr_tty(true);
        assert_eq!(
            run_cli(["sabnzbd", "unknown-cmd"], &MapEnv::new(), &mut styled_err).await,
            Status::Usage
        );
        assert!(styled_err.stderr_text().contains('\x1b'));

        let mut dumb_err = Io::in_memory().with_stderr_tty(true);
        assert_eq!(
            run_cli(
                ["sabnzbd", "unknown-cmd"],
                &MapEnv::new().with("TERM", "dumb"),
                &mut dumb_err,
            )
            .await,
            Status::Usage
        );
        assert!(!dumb_err.stderr_text().contains('\x1b'));
    }

    #[tokio::test]
    async fn no_args_prints_short_help_to_stderr_and_exits_usage() {
        let mut io = Io::in_memory();
        let status = run_cli(["sabnzbd"], &MapEnv::new(), &mut io).await;
        assert_eq!(status, Status::Usage);
        assert_eq!(io.stdout_text(), "");
        let stderr = io.stderr_text();
        assert!(stderr.contains("SABnzbd from the terminal"), "{stderr}");
        assert!(stderr.contains("Usage: sabnzbd"), "{stderr}");
    }
}
