//! Terminal exit codes, typed CLI errors, and actionable hints for core diagnostics.

use crate::io::Io;
use sabnzbd_core::{AccessDeniedReason, Call, Error, InvalidInput, LocalConfigError};
use std::{
    fmt::{self, Display},
    io::Write as _,
    process::ExitCode,
};

/// Process exit status returned by the CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Command completed successfully (`0`).
    Success = 0,
    /// Runtime, configuration, or aborted failure (`1`).
    Failure = 1,
    /// Usage, validation, or non-interactive confirmation refusal (`2`).
    Usage = 2,
    /// Check or verification failed (`3`).
    CheckFailed = 3,
    /// Operation queued or still running with unknown final outcome (`4`).
    Queued = 4,
}

impl Status {
    pub(crate) const TABLE: [(Self, &'static str); 5] = [
        (Self::Success, "Success"),
        (Self::Failure, "Runtime, configuration, or aborted error"),
        (Self::Usage, "Usage error or missing confirmation"),
        (Self::CheckFailed, "Check failed"),
        (Self::Queued, "Queued or still running (outcome unknown)"),
    ];

    pub(crate) const fn from_outcome(passed: bool) -> Self {
        if passed {
            Self::Success
        } else {
            Self::CheckFailed
        }
    }

    /// Returns the numeric process exit code for this status.
    pub const fn code(self) -> u8 {
        self as u8
    }
}

impl From<Status> for ExitCode {
    fn from(status: Status) -> Self {
        Self::from(status.code())
    }
}

impl From<Status> for u8 {
    fn from(status: Status) -> Self {
        status.code()
    }
}

/// Typed CLI failure mapped directly to a [`Status`] without downcasting.
#[derive(Debug)]
pub(crate) enum CliError {
    /// Command-line usage, format, non-interactive confirmation, or input validation error (exit `2`).
    Usage(String),
    /// Interactive confirmation was declined (exit `1`).
    Aborted,
    /// Partial or complete missing target error reported by the CLI (exit `1`).
    NotFound(String),
    /// Error returned by `sabnzbd-core`.
    Core(Error),
    /// Other I/O, serialization, or internal failure (exit `1`).
    Other(anyhow::Error),
}

impl CliError {
    pub(crate) fn usage(message: impl Into<String>) -> Self {
        Self::Usage(message.into())
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound(message.into())
    }

    pub(crate) fn status_and_hint(&self) -> (Status, Option<&'static str>) {
        match self {
            Self::Usage(_) => (Status::Usage, None),
            Self::Aborted | Self::NotFound(_) | Self::Other(_) => (Status::Failure, None),
            Self::Core(error) => core_diagnostic(error),
        }
    }
}

impl Display for CliError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) | Self::NotFound(message) => formatter.write_str(message),
            Self::Aborted => formatter.write_str("aborted"),
            Self::Core(error) => format_chain(error, formatter),
            Self::Other(error) => write!(formatter, "{error:#}"),
        }
    }
}

impl From<Error> for CliError {
    fn from(error: Error) -> Self {
        Self::Core(error)
    }
}

impl From<InvalidInput> for CliError {
    fn from(error: InvalidInput) -> Self {
        Self::Core(error.into())
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        Self::Other(error.into())
    }
}

impl From<serde_json::Error> for CliError {
    fn from(error: serde_json::Error) -> Self {
        Self::Other(error.into())
    }
}

impl From<jiff::Error> for CliError {
    fn from(error: jiff::Error) -> Self {
        Self::Other(error.into())
    }
}

impl From<anyhow::Error> for CliError {
    fn from(error: anyhow::Error) -> Self {
        Self::Other(error)
    }
}

pub(crate) fn argument_error(name: &str, error: Error) -> CliError {
    if let Error::InvalidInput(rule) = error {
        CliError::Usage(format!("{name}: {rule}"))
    } else {
        CliError::Core(error)
    }
}

fn format_chain(error: &dyn std::error::Error, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(formatter, "{error}")?;
    let mut source = error.source();
    while let Some(cause) = source {
        write!(formatter, ": {cause}")?;
        source = cause.source();
    }
    Ok(())
}

fn core_diagnostic(error: &Error) -> (Status, Option<&'static str>) {
    match error {
        Error::InvalidInput(_) => (Status::Usage, None),
        Error::LocalConfig(LocalConfigError::NoCredential { .. }) => (
            Status::Failure,
            Some("set SABNZBD_API_KEY or api_key in the local config"),
        ),
        Error::Transport(t) if t.is_connect() => (
            Status::Failure,
            Some("run sabnzbd local-config show to see the base URL in use"),
        ),
        // An unknown path is a 404 on SABnzbd 5.1 and a redirect from 5.2 on.
        Error::Redirected { .. } | Error::UnexpectedHttpStatus { status: 404, .. } => (
            Status::Failure,
            Some("the base URL may be wrong; run sabnzbd local-config show to see it"),
        ),
        Error::NzbKeyNotAllowed { .. } => (
            Status::Failure,
            Some("this command needs the API key; set SABNZBD_API_KEY or api_key"),
        ),
        Error::AccessDenied {
            reason: AccessDeniedReason::KeyIncorrect | AccessDeniedReason::KeyRequired,
            ..
        } => (
            Status::Failure,
            Some("run sabnzbd check-credential and sabnzbd local-config show"),
        ),
        Error::AccessDenied {
            reason: AccessDeniedReason::HostnameVerificationFailed,
            ..
        } => (
            Status::Failure,
            Some(
                "use SABnzbd's IP address in the base URL, or add this host name to host_whitelist in SABnzbd under Config > Special",
            ),
        ),
        Error::AccessDenied {
            reason: AccessDeniedReason::NotStated,
            ..
        } => (
            Status::Failure,
            Some(
                "run sabnzbd version, which needs no key; if that is refused too, SABnzbd is refusing your address or host name",
            ),
        ),
        Error::Unsupported { call, .. } => (Status::Failure, newer_version_hint(*call)),
        Error::InstanceFailure(_)
        | Error::InstanceConfigLocked
        | Error::NotFound { .. }
        | Error::LocalConfig(_)
        | Error::AccessDenied { .. }
        | Error::UnexpectedHttpStatus {
            status: 400..=499, ..
        } => (Status::Failure, None),
        Error::Transport(_)
        | Error::Deserialization { .. }
        | Error::ReplyTooLarge { .. }
        | Error::UnexpectedHttpStatus { .. } => (Status::Queued, None),
        future => (
            if future.outcome_unknown() {
                Status::Queued
            } else {
                Status::Failure
            },
            None,
        ),
    }
}

/// The version a command needs, for the calls that `SABnzbd` 5.1 does not have.
fn newer_version_hint(call: Call) -> Option<&'static str> {
    if call == Call::HistoryScriptLog {
        return Some("script logs need SABnzbd 5.2 or later");
    }
    matches!(
        call,
        Call::InstanceConfigSaveIndexer
            | Call::InstanceConfigDeleteIndexer
            | Call::IndexersSearch
            | Call::IndexersCategories
            | Call::IndexersTest
    )
    .then_some("indexers need SABnzbd 5.2 or later")
}

pub(crate) fn report(error: &CliError, io: &mut Io) -> Status {
    let (status, hint) = error.status_and_hint();
    let stderr = io.stderr();
    if writeln!(stderr, "sabnzbd: {error}").is_ok()
        && let Some(hint) = hint
    {
        // Even if stderr has closed, preserve the exit code for the original failure.
        drop(writeln!(stderr, "hint: {hint}"));
    }
    status
}
