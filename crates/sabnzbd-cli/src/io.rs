//! Injectable standard streams, terminal flags, working directory, and timezone.

use jiff::tz::TimeZone;
use sabnzbd_core::env::Env;
use std::borrow::Cow;
use std::io::{self, Cursor, IsTerminal as _, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use tracing_subscriber::fmt::MakeWriter;

/// Terminal detection flags for standard streams.
#[derive(Clone, Copy, Debug, Default)]
struct TerminalFlags {
    stdin: bool,
    stdout: bool,
    stderr: bool,
}

enum StdinSink {
    Stdio,
    Memory(Cursor<Vec<u8>>),
}

impl Read for StdinSink {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Stdio => io::stdin().lock().read(buf),
            Self::Memory(cursor) => cursor.read(buf),
        }
    }
}

enum StdoutSink {
    Stdio,
    Memory(Vec<u8>),
    Custom(Box<dyn Write + Send>),
}

impl Write for StdoutSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Stdio => io::stdout().lock().write(buf),
            Self::Memory(bytes) => bytes.write(buf),
            Self::Custom(writer) => writer.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Stdio => io::stdout().lock().flush(),
            Self::Memory(bytes) => bytes.flush(),
            Self::Custom(writer) => writer.flush(),
        }
    }
}

/// Shared stderr sink usable by both direct writes and scoped `tracing` subscribers.
#[derive(Clone)]
pub(crate) enum StderrSink {
    Stdio,
    Memory(Arc<Mutex<Vec<u8>>>),
}

impl Write for StderrSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Stdio => io::stderr().lock().write(buf),
            Self::Memory(bytes) => bytes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Stdio => io::stderr().lock().flush(),
            Self::Memory(bytes) => bytes.lock().unwrap_or_else(PoisonError::into_inner).flush(),
        }
    }
}

impl<'a> MakeWriter<'a> for StderrSink {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        match self {
            Self::Stdio => Self::Stdio,
            Self::Memory(bytes) => Self::Memory(Arc::clone(bytes)),
        }
    }
}

/// The timezone times are shown in, looked up when the first one is.
#[derive(Default)]
pub(crate) struct LocalZone {
    /// The `TZ` variable.
    tz: Option<String>,
    /// The zone to use without a usable `TZ`, or the system's when unset.
    fallback: Option<TimeZone>,
    resolved: OnceLock<TimeZone>,
}

impl LocalZone {
    pub(crate) fn get(&self) -> &TimeZone {
        self.resolved.get_or_init(|| {
            self.tz
                .as_deref()
                .and_then(parse_tz)
                .or_else(|| self.fallback.clone())
                .unwrap_or_else(TimeZone::system)
        })
    }
}

impl From<TimeZone> for LocalZone {
    fn from(zone: TimeZone) -> Self {
        Self {
            fallback: Some(zone),
            ..Self::default()
        }
    }
}

/// Standard streams, terminal state, working directory, and timezone for a CLI run.
pub struct Io {
    stdin: StdinSink,
    stdout: StdoutSink,
    stderr: StderrSink,
    terminals: TerminalFlags,
    stdout_width: Option<u16>,
    os_current_dir: Option<PathBuf>,
    working_dir_override: Option<PathBuf>,
    time_zone: LocalZone,
}

impl Io {
    /// Connects to the process standard streams, terminal state, working directory,
    /// and system timezone.
    pub fn stdio() -> Self {
        Self {
            stdin: StdinSink::Stdio,
            stdout: StdoutSink::Stdio,
            stderr: StderrSink::Stdio,
            terminals: TerminalFlags {
                stdin: io::stdin().is_terminal(),
                stdout: io::stdout().is_terminal(),
                stderr: io::stderr().is_terminal(),
            },
            // Needs comfy-table's default `tty` feature. A terminal that does not know its width
            // reports zero.
            stdout_width: comfy_table::Table::new().width().filter(|width| *width > 0),
            os_current_dir: std::env::current_dir().ok(),
            working_dir_override: None,
            time_zone: LocalZone::default(),
        }
    }

    /// Creates an in-memory harness with non-TTY streams and a UTC default timezone.
    pub fn in_memory() -> Self {
        Self {
            stdin: StdinSink::Memory(Cursor::new(Vec::new())),
            stdout: StdoutSink::Memory(Vec::new()),
            stderr: StderrSink::Memory(Arc::new(Mutex::new(Vec::new()))),
            terminals: TerminalFlags::default(),
            stdout_width: None,
            os_current_dir: None,
            working_dir_override: None,
            time_zone: TimeZone::UTC.into(),
        }
    }

    /// Replaces the in-memory standard input buffer.
    #[must_use]
    pub fn with_stdin(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.stdin = StdinSink::Memory(Cursor::new(bytes.into()));
        self
    }

    /// Replaces the standard output sink with a custom writer.
    #[must_use]
    pub fn with_stdout_writer(mut self, writer: impl Write + Send + 'static) -> Self {
        self.stdout = StdoutSink::Custom(Box::new(writer));
        self
    }

    /// Sets whether standard input reports itself as a terminal.
    #[must_use]
    pub fn with_stdin_tty(mut self, is_tty: bool) -> Self {
        self.terminals.stdin = is_tty;
        self
    }

    /// Sets whether standard output reports itself as a terminal.
    #[must_use]
    pub fn with_stdout_tty(mut self, is_tty: bool) -> Self {
        self.terminals.stdout = is_tty;
        self
    }

    /// Sets the width in columns of the terminal that standard output writes to.
    #[must_use]
    pub const fn with_stdout_width(mut self, columns: u16) -> Self {
        self.stdout_width = Some(columns);
        self
    }

    /// Sets whether standard error reports itself as a terminal.
    #[must_use]
    pub fn with_stderr_tty(mut self, is_tty: bool) -> Self {
        self.terminals.stderr = is_tty;
        self
    }

    /// Sets the working directory for relative config paths and dynamic completion.
    #[must_use]
    pub fn with_current_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.working_dir_override = Some(path.into());
        self
    }

    /// Sets the fallback timezone used when `TZ` is unset in the injected `Env`.
    #[must_use]
    pub fn with_time_zone(mut self, zone: TimeZone) -> Self {
        self.time_zone = zone.into();
        self
    }

    /// Returns captured standard output bytes when constructed with [`Io::in_memory`].
    pub fn stdout_bytes(&self) -> &[u8] {
        match &self.stdout {
            StdoutSink::Memory(bytes) => bytes,
            StdoutSink::Stdio | StdoutSink::Custom(_) => &[],
        }
    }

    /// Returns captured standard error bytes when constructed with [`Io::in_memory`].
    pub fn stderr_bytes(&self) -> Vec<u8> {
        match &self.stderr {
            StderrSink::Memory(bytes) => {
                bytes.lock().unwrap_or_else(PoisonError::into_inner).clone()
            }
            StderrSink::Stdio => Vec::new(),
        }
    }

    /// Returns captured standard output as lossy UTF-8 text.
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(self.stdout_bytes()).into_owned()
    }

    /// Returns captured standard error as lossy UTF-8 text.
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr_bytes()).into_owned()
    }

    pub(crate) fn stdin(&mut self) -> &mut impl Read {
        &mut self.stdin
    }

    pub(crate) fn stdout(&mut self) -> &mut impl Write {
        &mut self.stdout
    }

    pub(crate) fn stderr(&mut self) -> &mut impl Write {
        &mut self.stderr
    }

    pub(crate) fn stderr_make_writer(&self) -> StderrSink {
        self.stderr.make_writer()
    }

    pub(crate) const fn stdin_is_terminal(&self) -> bool {
        self.terminals.stdin
    }

    pub(crate) const fn stdout_is_terminal(&self) -> bool {
        self.terminals.stdout
    }

    /// Returns the terminal's width in columns, or nothing when stdout is not a terminal.
    pub(crate) const fn stdout_width(&self) -> Option<u16> {
        self.stdout_width
    }

    pub(crate) const fn stderr_is_terminal(&self) -> bool {
        self.terminals.stderr
    }

    pub(crate) fn current_dir(&self) -> Option<&Path> {
        self.working_dir_override
            .as_deref()
            .or(self.os_current_dir.as_deref())
    }

    pub(crate) fn working_dir_override(&self) -> Option<&Path> {
        self.working_dir_override.as_deref()
    }

    /// Resolves a relative path against [`Io::with_current_dir`] when set,
    /// leaving absolute paths and production stdio paths untouched.
    pub(crate) fn resolve_path<'a>(&self, path: &'a Path) -> Cow<'a, Path> {
        match self.working_dir_override.as_deref() {
            Some(base) if path.is_relative() => Cow::Owned(base.join(path)),
            _ => Cow::Borrowed(path),
        }
    }

    pub(crate) fn apply_env_time_zone(&mut self, env: &impl Env) {
        self.time_zone.tz = env.get("TZ");
        self.time_zone.resolved = OnceLock::new();
    }

    pub(crate) const fn time_zone(&self) -> &LocalZone {
        &self.time_zone
    }
}

fn parse_tz(raw: &str) -> Option<TimeZone> {
    if raw.is_empty() {
        return Some(TimeZone::UTC);
    }
    let name = raw.strip_prefix(':').unwrap_or(raw);
    // The fallback handles the rest: the system zone also reads tzfile paths
    // such as `:/etc/localtime`.
    TimeZone::get(name)
        .or_else(|_unknown| TimeZone::posix(raw))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;
    use sabnzbd_core::env::MapEnv;

    #[test]
    fn env_tz_overrides_default_and_falls_back_when_unset_or_unrecognized() {
        let mut io = Io::in_memory().with_time_zone(TimeZone::fixed(jiff::tz::offset(2)));
        for (tz, hours) in [
            (None, 2),
            (Some("America/Phoenix"), -7),
            (Some(":America/Phoenix"), -7),
            (Some(""), 0),
            (Some("MST7"), -7),
            // Unrecognized / tzfile-path TZ values defer to Io's default timezone.
            (Some(":/etc/localtime"), 2),
        ] {
            io.apply_env_time_zone(&tz.map_or_default(|tz| MapEnv::new().with("TZ", tz)));
            assert_eq!(
                io.time_zone().get().to_offset(Timestamp::UNIX_EPOCH),
                jiff::tz::offset(hours),
                "{tz:?}"
            );
        }
    }

    #[test]
    fn resolve_path_applies_working_dir_override_only_to_relative_paths() {
        let io = Io::in_memory().with_current_dir("/virtual/work");
        assert_eq!(
            io.resolve_path(Path::new("sub/file.nzb")).as_ref(),
            Path::new("/virtual/work/sub/file.nzb")
        );
        assert_eq!(
            io.resolve_path(Path::new("/abs/file.nzb")).as_ref(),
            Path::new("/abs/file.nzb")
        );
    }
}
