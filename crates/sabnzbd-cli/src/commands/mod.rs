//! Command definitions and the seven-phase [`CommandPlan`] lifecycle.
//!
//! 1. Parse the arguments.
//! 2. Validate and confirm before any configuration is read.
//! 3. Run a standalone local command, which loads no local configuration.
//! 4. Load the local configuration and start logging.
//! 5. Prepare the inputs.
//! 6. Apply overrides, build the client and send the call.
//! 7. Render the reply.

use crate::{
    add::{self, AddArgs, PreparedAdd},
    cli_docs::{self, CompletionShell},
    diagnostic::{self, CliError, Status},
    history::{HistoryCommand, PreparedHistory},
    indexers::{IndexersCommand, PreparedIndexers},
    instance::{DASHBOARD_CAVEAT, InstanceCommand},
    instance_config::{InstanceConfigCommand, PreparedInstanceConfig},
    io::{Io, LocalZone},
    local_config,
    orphaned_jobs::{OrphanedJobsCommand, PreparedOrphanedJobs},
    output::{self, OutputFormat, Reply},
    queue::{PreparedQueue, QueueCommand},
    servers::{PreparedServers, ServersCommand},
};
use clap::{Args, Subcommand};
#[cfg(test)]
use sabnzbd_core::Call;
use sabnzbd_core::{Config, SabnzbdClient, SabnzbdClientBuilder, env::Env};
use std::{
    io::{Read as _, Write as _},
    path::PathBuf,
    time::Duration,
};

#[derive(Subcommand)]
pub(crate) enum Command {
    #[command(about = add::ABOUT, long_about = add::LONG_ABOUT, after_help = add::EXAMPLES)]
    Add(AddArgs),
    #[command(
        about = "Show the instance status (shortcut for 'instance status').",
        long_about = format!("Show the instance status (shortcut for 'instance status'). {DASHBOARD_CAVEAT}"),
        after_help = "Examples:\n  sabnzbd status\n  sabnzbd status --skip-dashboard"
    )]
    Status {
        /// Omit the dashboard and its external address lookup.
        #[arg(long)]
        skip_dashboard: bool,
    },
    #[command(
        about = "Show the instance's SABnzbd version. Use --version for the CLI version.",
        after_help = "Examples:\n  sabnzbd version\n  sabnzbd version --output json"
    )]
    Version,
    #[command(
        about = "Ask the instance whether the configured key is an API key or an NZB key.",
        long_about = "Ask the instance whether the configured key is an API key or an NZB key. A wrong key is an access denial and writes no warning in the instance log.",
        after_help = "Examples:\n  sabnzbd check-credential --output json"
    )]
    CheckCredential,
    /// Inspect or change the download queue.
    #[command(after_help = "Examples:\n  sabnzbd queue list")]
    Queue {
        #[command(subcommand)]
        command: QueueCommand,
    },
    /// Inspect or change job history.
    #[command(after_help = "Examples:\n  sabnzbd history list")]
    History {
        #[command(subcommand)]
        command: HistoryCommand,
    },
    /// Inspect or control the instance.
    #[command(after_help = "Examples:\n  sabnzbd instance status")]
    Instance {
        #[command(subcommand)]
        command: InstanceCommand,
    },
    /// Inspect or control the instance's servers.
    #[command(after_help = "Examples:\n  sabnzbd servers statistics")]
    Servers {
        #[command(subcommand)]
        command: ServersCommand,
    },
    /// Search or test the indexers set up on the instance.
    #[command(after_help = "Examples:\n  sabnzbd indexers search \"big buck bunny\"")]
    Indexers {
        #[command(subcommand)]
        command: IndexersCommand,
    },
    /// Retry or delete orphaned jobs.
    #[command(after_help = "Examples:\n  sabnzbd orphaned-jobs retry My.Job")]
    OrphanedJobs {
        #[command(subcommand)]
        command: OrphanedJobsCommand,
    },
    /// Inspect or change the configuration stored by the instance.
    #[command(after_help = "Examples:\n  sabnzbd instance-config get misc")]
    InstanceConfig {
        #[command(subcommand)]
        command: InstanceConfigCommand,
    },
    /// Inspect local configuration.
    #[command(after_help = "Examples:\n  sabnzbd local-config show")]
    LocalConfig {
        #[command(subcommand)]
        command: LocalConfigCommand,
    },
    /// Generate a shell completion script.
    #[command(after_help = "Examples:\n  sabnzbd completions zsh")]
    Completions {
        /// Shell to generate the script for.
        shell: CompletionShell,
    },
    /// Generate man pages for the CLI and its commands.
    #[command(after_help = "Examples:\n  sabnzbd man ./man")]
    Man {
        /// Directory to write the pages into (created if missing).
        out_dir: PathBuf,
    },
}

#[derive(Subcommand)]
pub(crate) enum LocalConfigCommand {
    /// Show resolved settings and where they came from without contacting the instance.
    #[command(
        after_help = "Examples:\n  sabnzbd local-config show\n  sabnzbd local-config show --output json"
    )]
    Show,
}

#[derive(Args)]
pub(crate) struct Confirmation {
    /// Confirm the call.
    #[arg(long, short = 'y')]
    pub(crate) yes: bool,
}

/// Confirmation gate required by a dangerous command.
pub(crate) struct ConfirmationRequirement {
    confirmed: bool,
    action: String,
}

impl ConfirmationRequirement {
    pub(crate) fn new(confirmation: &Confirmation, action: impl Into<String>) -> Self {
        Self {
            confirmed: confirmation.yes,
            action: action.into(),
        }
    }

    pub(crate) fn confirm(&self, io: &mut Io) -> Result<(), CliError> {
        if self.confirmed {
            return Ok(());
        }
        if io.stdin_is_terminal() && io.stderr_is_terminal() {
            {
                let stderr = io.stderr();
                write!(stderr, "Proceed to {}? [y/N] ", self.action)?;
                stderr.flush()?;
            }
            let answer = read_confirmation_line(io)?;
            if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                return Ok(());
            }
            return Err(CliError::Aborted);
        }
        Err(CliError::usage(format!(
            "would {}; confirmation required\nhint: rerun with --yes",
            self.action
        )))
    }
}

/// Quotes each name for a prompt or a sentence.
pub(crate) fn quoted_list<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names
        .map(|name| format!("{name:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn read_confirmation_line(io: &mut Io) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    let mut buf = [0_u8; 1];
    let stdin = io.stdin();
    loop {
        if stdin.read(&mut buf)? == 0 {
            break;
        }
        let [byte] = buf;
        if byte == b'\n' {
            break;
        }
        bytes.push(byte);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Output formats supported by a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutputSupport {
    /// Only `--output table` is accepted (`completions`, `man`).
    TextOnly,
    /// `--output table` and `--output json` are accepted; `--output csv` is refused.
    Object,
    /// `--output table`, `--output json`, and `--output csv` are all accepted.
    Rows,
}

impl OutputSupport {
    const fn from_rows(returns_rows: bool) -> Self {
        if returns_rows {
            Self::Rows
        } else {
            Self::Object
        }
    }
}

/// Single execution plan covering pre-config validation, confirmation, standalone
/// local commands, input preparation, client overrides, and execution.
pub(crate) struct CommandPlan {
    output_support: OutputSupport,
    confirmation: Option<ConfirmationRequirement>,
    pre_config_error: Option<String>,
    work: PlannedWork,
}

pub(crate) enum PlannedWork {
    Standalone(StandaloneCommand),
    Configured(ConfiguredPlan),
}

pub(crate) struct ConfiguredPlan {
    #[cfg(any(test, debug_assertions))]
    output_support: OutputSupport,
    min_request_timeout: Option<Duration>,
    target: ConfiguredTarget,
}

enum ConfiguredTarget {
    LocalConfigShow,
    Instance(InstancePlan),
}

pub(crate) enum StandaloneCommand {
    Completions(CompletionShell),
    Man(PathBuf),
}

impl StandaloneCommand {
    /// Phase 3: run standalone local commands without loading local config.
    pub(crate) fn run(self, env: &impl Env, io: &mut Io) -> Result<Status, CliError> {
        match self {
            Self::Completions(shell) => {
                cli_docs::write_completions(shell, crate::command_tree(env), io)?;
            }
            Self::Man(out_dir) => {
                let resolved = io.resolve_path(&out_dir);
                cli_docs::write_man_pages(crate::command_tree(env), resolved.as_ref())?;
            }
        }
        Ok(Status::Success)
    }
}

/// Execution result returned from phase 6 to phase 7 of [`CommandPlan`].
pub(crate) struct CommandOutcome {
    pub(crate) reply: Reply,
    pub(crate) status: Status,
    pub(crate) notice: Option<String>,
    pub(crate) error: Option<CliError>,
}

impl CommandOutcome {
    pub(crate) const fn ok(reply: Reply) -> Self {
        Self {
            reply,
            status: Status::Success,
            notice: None,
            error: None,
        }
    }

    pub(crate) const fn with_status(mut self, status: Status) -> Self {
        self.status = status;
        self
    }

    pub(crate) fn with_notice(mut self, notice: Option<String>) -> Self {
        self.notice = notice;
        self
    }

    pub(crate) fn with_trailing_error(mut self, error: Option<CliError>) -> Self {
        if let Some(error) = error {
            self.status = error.status_and_hint().0;
            self.error = Some(error);
        }
        self
    }
    pub(crate) fn from_outcome(outcome: &sabnzbd_core::Outcome) -> Result<Self, CliError> {
        let mut rows = vec![["passed".into(), outcome.passed.to_string()]];
        if let Some(message) = &outcome.message {
            rows.push(["message".into(), message.clone()]);
        }
        Ok(Self::ok(Reply::key_value(outcome, rows)?)
            .with_status(Status::from_outcome(outcome.passed)))
    }
}

#[cfg(any(test, debug_assertions))]
fn assert_reply_matches_support(output_support: OutputSupport, reply: &Reply) {
    debug_assert_eq!(
        reply.supports_csv(),
        output_support == OutputSupport::Rows,
        "CommandPlan OutputSupport must stay in parity with Reply::supports_csv()"
    );
}

impl ConfiguredPlan {
    /// Phases 5, 6, and 7: prepare inputs, build the client (applying per-command
    /// overrides), execute the call, and render output.
    pub(crate) async fn run(
        self,
        mut config: Config,
        format: OutputFormat,
        io: &mut Io,
    ) -> Result<Status, CliError> {
        let outcome = match self.target {
            ConfiguredTarget::LocalConfigShow => {
                local_config::show(&config, io.working_dir_override(), format)?
            }
            ConfiguredTarget::Instance(plan) => {
                // Phase 5: prepare inputs (read files/stdin and construct validated core inputs).
                let prepared = plan.prepare(io)?;
                // Phase 6: apply per-command config overrides, build client, execute call.
                if let Some(floor) = self.min_request_timeout {
                    config.http.request_timeout_secs =
                        config.http.request_timeout_secs.max(floor.as_secs());
                }
                let client = build_client(config)?;
                prepared.run(&client, io.time_zone(), format).await?
            }
        };
        #[cfg(any(test, debug_assertions))]
        assert_reply_matches_support(self.output_support, &outcome.reply);
        // Phase 7: render Reply to stdout, then write any stderr notice and trailing error.
        finish_outcome(outcome, format, io)
    }
}

fn finish_outcome(
    outcome: CommandOutcome,
    format: OutputFormat,
    io: &mut Io,
) -> Result<Status, CliError> {
    output::render(outcome.reply, format, io)?;
    if let Some(notice) = outcome.notice {
        writeln!(io.stderr(), "{notice}")?;
    }
    if let Some(error) = outcome.error {
        return Ok(diagnostic::report(&error, io));
    }
    Ok(outcome.status)
}

pub(crate) enum InstancePlan {
    Add(AddArgs),
    Version,
    CheckCredential,
    Queue(QueueCommand),
    History(HistoryCommand),
    Instance(InstanceCommand),
    Servers(ServersCommand),
    Indexers(IndexersCommand),
    OrphanedJobs(OrphanedJobsCommand),
    InstanceConfig(InstanceConfigCommand),
}

enum PreparedCall {
    Add(PreparedAdd),
    Version,
    CheckCredential,
    Queue(Box<PreparedQueue>),
    History(Box<PreparedHistory>),
    Instance(InstanceCommand),
    Servers(PreparedServers),
    Indexers(PreparedIndexers),
    OrphanedJobs(PreparedOrphanedJobs),
    InstanceConfig(Box<PreparedInstanceConfig>),
}

impl Command {
    #[cfg(test)]
    pub(crate) const fn calls(&self) -> &'static [Call] {
        match self {
            Self::Add(_) => &[Call::QueueAddUrl, Call::QueueAddUpload, Call::QueueAddPath],
            Self::Status { .. } => &[Call::InstanceStatus],
            Self::Queue { command } => command.calls(),
            Self::History { command } => command.calls(),
            Self::Instance { command } => command.calls(),
            Self::Servers { command } => command.calls(),
            Self::Indexers { command } => command.calls(),
            Self::OrphanedJobs { command } => command.calls(),
            Self::InstanceConfig { command } => command.calls(),
            Self::Version => &[Call::Version],
            Self::CheckCredential => &[Call::CheckCredential],
            Self::Completions { .. } | Self::Man { .. } | Self::LocalConfig { .. } => &[],
        }
    }

    pub(crate) fn plan(self, stdin_is_terminal: bool) -> CommandPlan {
        match self {
            Self::Add(args) => CommandPlan::instance(
                OutputSupport::Object,
                None,
                args.pre_config_error(stdin_is_terminal).map(str::to_owned),
                None,
                InstancePlan::Add(args),
            ),
            Self::Status { skip_dashboard } => CommandPlan::instance(
                OutputSupport::Object,
                None,
                None,
                None,
                InstancePlan::Instance(InstanceCommand::Status { skip_dashboard }),
            ),
            Self::Version => CommandPlan::simple_instance(InstancePlan::Version),
            Self::CheckCredential => CommandPlan::simple_instance(InstancePlan::CheckCredential),
            Self::Queue { command } => CommandPlan::instance(
                OutputSupport::from_rows(command.returns_rows()),
                command.confirmation(),
                None,
                None,
                InstancePlan::Queue(command),
            ),
            Self::History { command } => CommandPlan::instance(
                OutputSupport::from_rows(command.returns_rows()),
                command.confirmation(),
                None,
                None,
                InstancePlan::History(command),
            ),
            Self::Instance { command } => CommandPlan::instance(
                OutputSupport::from_rows(command.returns_rows()),
                command.confirmation(),
                None,
                command.min_request_timeout(),
                InstancePlan::Instance(command),
            ),
            Self::Servers { command } => CommandPlan::instance(
                OutputSupport::from_rows(command.returns_rows()),
                None,
                None,
                None,
                InstancePlan::Servers(command),
            ),
            Self::Indexers { command } => CommandPlan::instance(
                OutputSupport::from_rows(command.returns_rows()),
                None,
                None,
                Some(IndexersCommand::min_request_timeout()),
                InstancePlan::Indexers(command),
            ),
            Self::OrphanedJobs { command } => CommandPlan::instance(
                OutputSupport::Object,
                command.confirmation(),
                None,
                None,
                InstancePlan::OrphanedJobs(command),
            ),
            Self::InstanceConfig { command } => CommandPlan::instance(
                OutputSupport::from_rows(command.returns_rows()),
                command.confirmation(),
                command.pre_config_error(),
                None,
                InstancePlan::InstanceConfig(command),
            ),
            Self::LocalConfig {
                command: LocalConfigCommand::Show,
            } => CommandPlan::local_config_show(),
            Self::Completions { shell } => {
                CommandPlan::standalone(StandaloneCommand::Completions(shell))
            }
            Self::Man { out_dir } => CommandPlan::standalone(StandaloneCommand::Man(out_dir)),
        }
    }
}

impl CommandPlan {
    const fn standalone(command: StandaloneCommand) -> Self {
        Self {
            output_support: OutputSupport::TextOnly,
            confirmation: None,
            pre_config_error: None,
            work: PlannedWork::Standalone(command),
        }
    }

    const fn local_config_show() -> Self {
        Self {
            output_support: OutputSupport::Rows,
            confirmation: None,
            pre_config_error: None,
            work: PlannedWork::Configured(ConfiguredPlan {
                #[cfg(any(test, debug_assertions))]
                output_support: OutputSupport::Rows,
                min_request_timeout: None,
                target: ConfiguredTarget::LocalConfigShow,
            }),
        }
    }

    const fn instance(
        output_support: OutputSupport,
        confirmation: Option<ConfirmationRequirement>,
        pre_config_error: Option<String>,
        min_request_timeout: Option<Duration>,
        plan: InstancePlan,
    ) -> Self {
        Self {
            output_support,
            confirmation,
            pre_config_error,
            work: PlannedWork::Configured(ConfiguredPlan {
                #[cfg(any(test, debug_assertions))]
                output_support,
                min_request_timeout,
                target: ConfiguredTarget::Instance(plan),
            }),
        }
    }

    const fn simple_instance(plan: InstancePlan) -> Self {
        Self::instance(OutputSupport::Object, None, None, None, plan)
    }

    #[cfg(test)]
    pub(crate) const fn requires_confirmation(&self) -> bool {
        self.confirmation.is_some()
    }

    #[cfg(test)]
    pub(crate) const fn output_support(&self) -> OutputSupport {
        self.output_support
    }

    /// Phase 2a: pure pre-config validation.
    pub(crate) fn validate(&self, format: OutputFormat) -> Result<(), CliError> {
        match (self.output_support, format) {
            (OutputSupport::TextOnly, OutputFormat::Json | OutputFormat::Csv) => {
                return Err(CliError::usage(
                    "completions and man require --output table",
                ));
            }
            (OutputSupport::Object, OutputFormat::Csv) => {
                return Err(CliError::usage(output::CSV_UNSUPPORTED));
            }
            (OutputSupport::TextOnly | OutputSupport::Object, OutputFormat::Table)
            | (OutputSupport::Object, OutputFormat::Json)
            | (OutputSupport::Rows, OutputFormat::Table | OutputFormat::Json | OutputFormat::Csv) =>
                {}
        }
        if let Some(message) = &self.pre_config_error {
            return Err(CliError::usage(message.clone()));
        }
        Ok(())
    }

    /// Phase 2b: dangerous-call confirmation (interactive TTY prompt or fail-closed refusal).
    pub(crate) fn confirm(&self, io: &mut Io) -> Result<(), CliError> {
        if let Some(requirement) = &self.confirmation {
            requirement.confirm(io)?;
        }
        Ok(())
    }

    /// Consumes the validated plan into standalone or configured work.
    pub(crate) fn into_work(self) -> PlannedWork {
        self.work
    }
}

impl InstancePlan {
    fn prepare(self, io: &mut Io) -> Result<PreparedCall, CliError> {
        match self {
            Self::Add(args) => Ok(PreparedCall::Add(args.prepare(io)?)),
            Self::Version => Ok(PreparedCall::Version),
            Self::CheckCredential => Ok(PreparedCall::CheckCredential),
            Self::Queue(command) => Ok(PreparedCall::Queue(Box::new(command.prepare()?))),
            Self::History(command) => Ok(PreparedCall::History(Box::new(command.prepare(io)?))),
            Self::Instance(command) => Ok(PreparedCall::Instance(command)),
            Self::Servers(command) => Ok(PreparedCall::Servers(command.prepare(io)?)),
            Self::Indexers(command) => Ok(PreparedCall::Indexers(command.prepare(io)?)),
            Self::OrphanedJobs(command) => Ok(PreparedCall::OrphanedJobs(command.prepare()?)),
            Self::InstanceConfig(command) => {
                Ok(PreparedCall::InstanceConfig(Box::new(command.prepare(io)?)))
            }
        }
    }
}

impl PreparedCall {
    async fn run(
        self,
        client: &SabnzbdClient,
        zone: &LocalZone,
        format: OutputFormat,
    ) -> Result<CommandOutcome, CliError> {
        match self {
            Self::Add(add) => add.run(client).await,
            Self::Version => {
                let result = client.version().await?;
                Ok(CommandOutcome::ok(Reply::scalar(
                    "version",
                    &result.version,
                    &result,
                )?))
            }
            Self::CheckCredential => {
                let result = client.check_credential().await?;
                Ok(CommandOutcome::ok(Reply::scalar(
                    "credential",
                    &result.credential,
                    &result,
                )?))
            }
            Self::Queue(queue) => queue.run(client, format).await,
            Self::History(history) => history.run(client, zone, format).await,
            Self::Instance(instance) => instance.run(client, zone, format).await,
            Self::Servers(servers) => servers.run(client, format).await,
            Self::Indexers(indexers) => indexers.run(client, format).await,
            Self::OrphanedJobs(jobs) => jobs.run(client).await,
            Self::InstanceConfig(config) => config.run(client, format).await,
        }
    }
}

fn build_client(config: Config) -> Result<SabnzbdClient, CliError> {
    Ok(SabnzbdClientBuilder::try_from(config)?
        .user_agent_product(concat!("sabnzbd-cli/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

#[cfg(test)]
mod tests;
