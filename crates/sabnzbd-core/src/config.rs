//! Shared local configuration for programs that use this client.
//!
//! Its file names, environment variables, value syntax, default location and
//! layer order are under core's semver.
//! Flags take precedence over environment variables, then secret-file environment
//! variables, the TOML file and defaults. The highest credential layer chooses
//! either an API key or an NZB key. Each binary supplies its own default log level.
//!
//! ```no_run
//! use sabnzbd_core::{Config, ConfigOverrides, Error, SabnzbdClientBuilder};
//!
//! # fn run() -> Result<(), Error> {
//! let config = Config::load(None, &ConfigOverrides::default())?;
//! let client = SabnzbdClientBuilder::try_from(config)?.build()?;
//! # Ok(())
//! # }
//! ```

use crate::env::{Env, SystemEnv, env_non_empty};
use crate::redact::Redactor;
use crate::sabnzbd_client::Sourced;
use crate::{
    Credential, Error, LocalConfigError, MASKED_VALUE, SabnzbdClientBuilder, SecretString,
};
use serde::de::DeserializeOwned;
use std::{
    collections::BTreeMap,
    fmt::{self, Display},
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};

mod diagnostic;
mod file;
mod settings;
use file::FileValues;
use settings::{
    ACCEPT, API, BASE, CERT, DEFAULT_ACCEPT_INVALID, DEFAULT_BASE_URL, DEFAULT_CONNECT,
    DEFAULT_REQUEST, NZB,
};
pub use settings::{LocalConfigSetting, SettingDefault, local_config_settings};

type Result<T> = std::result::Result<T, Error>;

/// Source of a loaded value.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum ConfigLayer {
    /// A command-line flag.
    Flag,
    /// An environment variable.
    Environment,
    /// An environment variable naming a secret file.
    EnvironmentFile,
    /// The local configuration file, including its secret-file references.
    File,
    /// A built-in or binary-specific default.
    #[default]
    Default,
}

impl ConfigLayer {
    /// Returns display text for the layer that provided a setting.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Environment => "environment",
            Self::EnvironmentFile => "_FILE environment",
            Self::File => "file",
            Self::Default => "default",
        }
    }
}

/// Shared local configuration, with the layer each value came from.
///
/// Use [`Credential::kind`](crate::Credential::kind) to report a loaded credential. Debug
/// output masks its value and sensitive parts of the base URL.
///
/// Relative `api_key_file`, `nzb_key_file` and `[http] ca_cert_file` paths in the config file
/// resolve against its directory. Relative paths from `SABNZBD_API_KEY_FILE`,
/// `SABNZBD_NZB_KEY_FILE` and `SABNZBD_HTTP_CA_CERT_FILE` resolve against the working
/// directory.
#[derive(Clone)]
#[non_exhaustive]
pub struct Config {
    /// Upstream instance.
    pub base_url: String,
    /// Exactly one credential after a successful load.
    pub credential: Option<Credential>,
    /// Logging settings.
    pub log: LogConfig,
    /// HTTP and TLS settings.
    pub http: HttpConfig,
    /// The file actually read, if any.
    pub config_file: Option<PathBuf>,
    /// Winning layers by dotted file name, plus `credential` and `config_file`.
    pub sources: BTreeMap<&'static str, ConfigLayer>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("base_url", &self.base_url_for_log())
            .field("credential", &self.credential)
            .field(
                "log",
                &LogConfig {
                    level: self.masked_log_level(),
                },
            )
            .field("http", &self.http)
            .field("config_file", &self.config_file)
            .field("sources", &self.sources)
            .finish()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.into(),
            credential: None,
            log: LogConfig::default(),
            http: HttpConfig::default(),
            config_file: None,
            sources: local_config_settings()
                .iter()
                .filter(|s| !s.secret)
                .map(|s| s.file)
                .chain(["credential", "config_file"])
                .map(|name| (name, ConfigLayer::Default))
                .collect(),
        }
    }
}

/// Explicit flag overrides.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ConfigOverrides {
    /// Upstream URL for this invocation.
    pub base_url: Option<String>,
    /// API key supplied on the command line.
    pub api_key: Option<SecretString>,
    /// NZB key supplied on the command line.
    pub nzb_key: Option<SecretString>,
}

impl fmt::Debug for ConfigOverrides {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let base_url = self
            .base_url
            .as_deref()
            .map(|url| Redactor::without_credential().url(url));
        let api_key = self.api_key.as_ref().map(|_| MASKED_VALUE);
        let nzb_key = self.nzb_key.as_ref().map(|_| MASKED_VALUE);
        f.debug_struct("ConfigOverrides")
            .field("base_url", &base_url)
            .field("api_key", &api_key)
            .field("nzb_key", &nzb_key)
            .finish()
    }
}

/// HTTP transport configuration.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct HttpConfig {
    /// Total request timeout in whole seconds, with a minimum of 1.
    pub request_timeout_secs: u64,
    /// Connection timeout in whole seconds, with a minimum of 1.
    pub connect_timeout_secs: u64,
    /// File holding the trusted PEM certificates.
    pub ca_cert_file: Option<PathBuf>,
    /// Whether to accept an invalid peer certificate.
    pub danger_accept_invalid_certs: bool,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            request_timeout_secs: DEFAULT_REQUEST,
            connect_timeout_secs: DEFAULT_CONNECT,
            ca_cert_file: None,
            danger_accept_invalid_certs: DEFAULT_ACCEPT_INVALID,
        }
    }
}

/// Logging configuration.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct LogConfig {
    /// Level text, or the binary's own default when absent.
    pub level: Option<String>,
}

/// Layer that selected the configuration file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConfigPathSource {
    /// The caller named the file.
    Explicit,
    /// `SABNZBD_CONFIG` named the file.
    Env,
    /// Platform-specific default location.
    Default,
}

impl Config {
    /// Returns the upstream URL with credentials and query values masked, for logging.
    pub fn base_url_for_log(&self) -> String {
        Redactor::optional(self.credential.as_ref()).url(&self.base_url)
    }

    /// Returns the selected configuration path with credentials masked, for logging.
    pub fn config_file_for_log(&self) -> Option<String> {
        let redactor = Redactor::optional(self.credential.as_ref());
        self.config_file
            .as_ref()
            .map(|path| redactor.text(&path.to_string_lossy()))
    }

    /// Returns the configured log level with credentials masked, because an address or a key may be
    /// pasted into the wrong setting.
    fn masked_log_level(&self) -> Option<String> {
        let redactor = Redactor::optional(self.credential.as_ref());
        self.log.level.as_deref().map(|level| redactor.url(level))
    }

    /// Resolves the startup log level, with a warning when the configured one is invalid.
    ///
    /// The flag wins over the configured level, and `default` applies when neither is usable.
    /// The warning is safe to display.
    pub fn resolve_log_level<L: FromStr + Display>(
        &self,
        flag: Option<L>,
        default: L,
    ) -> (L, Option<String>) {
        if let Some(level) = flag {
            return (level, None);
        }
        // `tracing` reads blank text as the error level.
        let configured = self.log.level.as_deref().map(str::trim);
        if let Some(level) = configured
            .filter(|text| !text.is_empty())
            .and_then(|text| text.parse().ok())
        {
            return (level, None);
        }
        let Some(value) = self.masked_log_level() else {
            return (default, None);
        };
        let warning = format!(
            "ignoring invalid log level {value:?} (expected trace, debug, info, warn, error or off); using {default}"
        );
        (default, Some(warning))
    }

    /// Loads shared settings from the local file, environment and overrides.
    ///
    /// Adapters with extra tables use [`Config::load_with_tables`].
    ///
    /// # Errors
    /// Returns [`Error::LocalConfig`] when a file cannot be read or parsed, a setting is
    /// unknown or invalid, or a single credential cannot be resolved.
    pub fn load(path: Option<&Path>, overrides: &ConfigOverrides) -> Result<Self> {
        Self::load_with_env(path, overrides, &SystemEnv)
    }

    /// Loads shared settings as [`Self::load`] does, reading variables from `env`.
    ///
    /// # Errors
    /// Returns the same errors as [`Self::load`].
    pub fn load_with_env(
        path: Option<&Path>,
        overrides: &ConfigOverrides,
        env: &impl Env,
    ) -> Result<Self> {
        Ok(Self::load_with_tables(path, overrides, env, &[], |_| Ok(()))?.0)
    }

    /// Loads shared settings, and decodes a consumer's own tables from the same file.
    ///
    /// Reads and parses the selected local config file once, then passes a scoped
    /// [`ExtraTables`] handle to `decode` so the caller can decode declared tables
    /// with [`ExtraTables::decode`]. Names in `extra_tables` must name top-level
    /// tables when present.
    ///
    /// ```no_run
    /// use sabnzbd_core::{Config, ConfigOverrides, Error, env::SystemEnv};
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// struct AdapterConfig {
    ///     enabled: bool,
    /// }
    ///
    /// # fn run() -> Result<(), Error> {
    /// let (config, adapter) = Config::load_with_tables(
    ///     None,
    ///     &ConfigOverrides::default(),
    ///     &SystemEnv,
    ///     &["adapter"],
    ///     |tables| tables.decode::<AdapterConfig>("adapter"),
    /// )?;
    /// # let _ = (config, adapter.map(|a| a.enabled));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// See [`Self::load`]. Also returns any error produced by `decode`.
    pub fn load_with_tables<T>(
        path: Option<&Path>,
        overrides: &ConfigOverrides,
        env: &impl Env,
        extra_tables: &[&str],
        decode: impl FnOnce(&ExtraTables<'_>) -> Result<T>,
    ) -> Result<(Self, T)> {
        Self::load_resolved(
            Self::resolve_config_path(path, env),
            overrides,
            env,
            extra_tables,
            decode,
        )
    }

    fn load_resolved<T>(
        resolved: Option<(PathBuf, ConfigPathSource)>,
        overrides: &ConfigOverrides,
        env: &impl Env,
        extra_tables: &[&str],
        decode: impl FnOnce(&ExtraTables<'_>) -> Result<T>,
    ) -> Result<(Self, T)> {
        let mut core = Self::default();
        let (path, text) = if let Some((path, text, source)) = file::read(resolved)? {
            let layer = match source {
                ConfigPathSource::Explicit => ConfigLayer::Flag,
                ConfigPathSource::Env => ConfigLayer::Environment,
                ConfigPathSource::Default => ConfigLayer::Default,
            };
            core.sources.insert("config_file", layer);
            core.config_file = Some(path.clone());
            (path, text)
        } else {
            (PathBuf::new(), String::new())
        };
        let file = FileValues::parse(path, &text, extra_tables)?;
        core.load_shared_settings(&file, env)?;
        let config_dir = core.config_file.as_deref().and_then(Path::parent);
        if core.layer(CERT.file) == ConfigLayer::File
            && let Some(cert_path) = &core.http.ca_cert_file
        {
            core.http.ca_cert_file = Some(resolve_file_path(config_dir, cert_path));
        }
        if let Some(url) = &overrides.base_url {
            core.base_url.clone_from(url);
            core.sources.insert(BASE.file, ConfigLayer::Flag);
        }
        let (credential, layer) = credential::resolve(overrides, env, &file, config_dir)?;
        core.credential = Some(credential);
        core.sources.insert("credential", layer);
        let extra = decode(&ExtraTables { file: &file })?;
        Ok((core, extra))
    }

    fn setting<T: DeserializeOwned>(
        &mut self,
        file: &FileValues<'_>,
        setting: LocalConfigSetting,
        env: Option<T>,
    ) -> Result<Option<T>> {
        let value = file.get(setting.file)?;
        if env.is_some() {
            self.sources.insert(setting.file, ConfigLayer::Environment);
            return Ok(env);
        }
        if value.is_some() {
            self.sources.insert(setting.file, ConfigLayer::File);
        }
        Ok(value)
    }

    pub(crate) fn layer(&self, name: &str) -> ConfigLayer {
        self.sources.get(name).copied().unwrap_or_default()
    }

    /// Finds the config file path and the layer that named it.
    ///
    /// The first of these wins: the explicit `path`, `SABNZBD_CONFIG`, the platform config
    /// directory when the file exists there, and `~/.config/sabnzbd/config.toml`. The returned
    /// path may not exist.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::{Path, PathBuf};
    /// use sabnzbd_core::env::MapEnv;
    /// use sabnzbd_core::{Config, ConfigPathSource};
    ///
    /// let env = MapEnv::new().with("SABNZBD_CONFIG", "/tmp/sabnzbd.toml");
    /// assert_eq!(
    ///     Config::resolve_config_path(None, &env),
    ///     Some((PathBuf::from("/tmp/sabnzbd.toml"), ConfigPathSource::Env)),
    /// );
    /// assert_eq!(
    ///     Config::resolve_config_path(Some(Path::new("explicit.toml")), &env),
    ///     Some((PathBuf::from("explicit.toml"), ConfigPathSource::Explicit)),
    /// );
    /// ```
    pub fn resolve_config_path(
        path: Option<&Path>,
        env: &impl Env,
    ) -> Option<(PathBuf, ConfigPathSource)> {
        if let Some(p) = path {
            return Some((p.to_path_buf(), ConfigPathSource::Explicit));
        }
        if let Some(p) = env_non_empty(env, "SABNZBD_CONFIG") {
            return Some((PathBuf::from(p), ConfigPathSource::Env));
        }
        let platform_path = dirs::config_dir().map(|dir| dir.join("sabnzbd").join("config.toml"));
        let default_path = match platform_path {
            Some(p) if p.exists() => Some(p),
            _ => {
                dirs::home_dir().map(|dir| dir.join(".config").join("sabnzbd").join("config.toml"))
            }
        };
        default_path.map(|p| (p, ConfigPathSource::Default))
    }
}

/// Scoped reader for consumer-owned top-level tables parsed from the local config file.
pub struct ExtraTables<'a> {
    file: &'a FileValues<'a>,
}

impl ExtraTables<'_> {
    /// Decodes a declared top-level table from the parsed file, if present.
    ///
    /// # Errors
    /// Returns [`Error::LocalConfig`] when the table does not match `T`.
    pub fn decode<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        self.file.extra_table(name)
    }
}

fn resolve_file_path(config_dir: Option<&Path>, path: &Path) -> PathBuf {
    match config_dir {
        Some(dir) if path.is_relative() => dir.join(path),
        _ => path.to_path_buf(),
    }
}

impl TryFrom<Config> for SabnzbdClientBuilder {
    type Error = Error;

    fn try_from(config: Config) -> Result<Self> {
        let accept = config.layer(ACCEPT.file);
        let cert = config.layer(CERT.file);
        let base = config.layer(BASE.file);
        let credential = config.credential.ok_or_else(credential::missing)?;
        let trusted_pem = config
            .http
            .ca_cert_file
            .map(|path| {
                let pem = std::fs::read(path).map_err(|err| LocalConfigError::File {
                    setting: CERT.file.into(),
                    layer: cert.label(),
                    detail: format!("cannot read trusted certificate file: {}", err.kind()),
                })?;
                Ok::<_, Error>(Sourced::from_config(CERT.file, cert, pem))
            })
            .transpose()?;
        let accept_invalid = (accept != ConfigLayer::Default
            || config.http.danger_accept_invalid_certs)
            .then(|| {
                Sourced::from_config(ACCEPT.file, accept, config.http.danger_accept_invalid_certs)
            });
        Ok(Self::from_sourced(
            Sourced::from_config(BASE.file, base, config.base_url),
            credential,
        )
        .request_timeout(Duration::from_secs(config.http.request_timeout_secs))
        .connect_timeout(Duration::from_secs(config.http.connect_timeout_secs))
        .with_sourced_tls(trusted_pem, accept_invalid))
    }
}

mod credential;
#[cfg(test)]
mod tests;
