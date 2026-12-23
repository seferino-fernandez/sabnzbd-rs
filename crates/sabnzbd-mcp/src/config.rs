//! Shared client configuration and the MCP server's own settings.

use sabnzbd_core::env::{Env, SystemEnv, env_parse, env_parse_bool};
use sabnzbd_core::{Config, ConfigOverrides};
use serde::{Deserialize, Serialize, de::IgnoredAny};
use std::{collections::BTreeMap, fmt, path::Path, str::FromStr};

/// Policy for confirming dangerous MCP tools before execution.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ConfirmDestructive {
    /// Confirm when the client supports form elicitation; run directly otherwise.
    #[default]
    Auto,
    /// Require form elicitation and refuse with `confirmation_required:` if unavailable.
    Require,
    /// Never ask for confirmation.
    Off,
}

impl fmt::Display for ConfirmDestructive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Auto => "auto",
            Self::Require => "require",
            Self::Off => "off",
        })
    }
}

impl FromStr for ConfirmDestructive {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "require" => Ok(Self::Require),
            "off" => Ok(Self::Off),
            _ => Err("expected auto, require, or off"),
        }
    }
}

/// The same rows drive typed TOML decoding, environment overrides, defaults,
/// the help text and the committed settings list.
macro_rules! mcp_settings {
    ($($field:ident: $ty:ty = $default:expr, $env:literal, $parse:ident;)+) => {
        #[derive(Debug, Clone)]
        pub(crate) struct McpConfig {
            $(pub(crate) $field: $ty,)+
        }

        impl Default for McpConfig {
            fn default() -> Self {
                Self { $($field: $default,)+ }
            }
        }

        #[derive(Default, Deserialize)]
        struct FileSettings {
            $($field: Option<$ty>,)+
            // Core masks quoted values in serde errors, including misspelled
            // keys. Keep unknown names so we can diagnose them without values.
            #[serde(flatten)]
            unknown: BTreeMap<String, IgnoredAny>,
        }

        impl FileSettings {
            fn resolve(self, env: &impl Env) -> anyhow::Result<McpConfig> {
                if let Some(name) = self.unknown.keys().next() {
                    anyhow::bail!("file setting mcp.{name}: unknown setting");
                }
                Ok(McpConfig {
                    $($field: $parse(env, $env)?.or(self.$field).unwrap_or($default),)+
                })
            }
        }

        pub(crate) const MCP_ENVIRONMENT: &[&str] = &[$($env,)+];

        #[cfg(test)]
        fn settings_list() -> serde_json::Value {
            serde_json::json!([$( {
                "file": concat!("mcp.", stringify!($field)),
                "environment": $env,
                "default": $default
            } ),+])
        }
    }
}

mcp_settings! {
    read_only: bool = false, "SABNZBD_MCP_READ_ONLY", env_parse_bool;
    confirm_destructive: ConfirmDestructive = ConfirmDestructive::Auto, "SABNZBD_MCP_CONFIRM_DESTRUCTIVE", env_parse;
    max_response_bytes: usize = 65_536, "SABNZBD_MCP_MAX_RESPONSE_BYTES", env_budget;
}

impl McpConfig {
    pub(crate) const fn tool_options(&self) -> crate::tools::ToolOptions {
        crate::tools::ToolOptions {
            read_only: self.read_only,
            confirm_destructive: self.confirm_destructive,
            max_response_bytes: self.max_response_bytes,
        }
    }
}

fn env_budget(env: &impl Env, name: &str) -> Result<Option<usize>, sabnzbd_core::Error> {
    // Preserve an effectively unlimited budget on 32-bit targets.
    Ok(env_parse::<u64>(env, name)?.map(|n| usize::try_from(n).unwrap_or(usize::MAX)))
}

/// Full server configuration.
#[derive(Debug, Clone, Default)]
pub(crate) struct ServerConfig {
    /// Upstream API client config.
    pub core: Config,
    /// MCP server settings.
    pub mcp: McpConfig,
}

/// Explicit values that sit above every other layer: the server's CLI flags.
///
/// Each `Some` beats the matching env var, env `*_FILE` var and TOML setting.
/// A winning secret is used verbatim, even when empty.
#[derive(Debug, Default)]
pub(crate) struct ServerOverrides {
    /// Core client overrides (`--base-url`).
    pub core: ConfigOverrides,
    /// Whether the operator passed `--read-only`.
    pub read_only: bool,
}

impl ServerConfig {
    /// Loads core config + `[mcp]` from `path` (or default), then env, then
    /// `overrides`.
    ///
    /// A file named by `path` or `SABNZBD_CONFIG` must exist, as in
    /// [`Config::load`]; a missing file at a default location means defaults.
    ///
    /// Reads environment variables from the real process environment via
    /// [`SystemEnv`]. For test injection, see [`ServerConfig::load_with_env`].
    pub(crate) fn load(path: Option<&Path>, overrides: &ServerOverrides) -> anyhow::Result<Self> {
        Self::load_with_env(path, overrides, &SystemEnv)
    }

    /// Like [`ServerConfig::load`], but reads env vars from the given [`Env`].
    pub(crate) fn load_with_env(
        path: Option<&Path>,
        overrides: &ServerOverrides,
        env: &impl Env,
    ) -> anyhow::Result<Self> {
        let (core, file_settings) =
            Config::load_with_tables(path, &overrides.core, env, &["mcp"], |tables| {
                tables.decode::<FileSettings>("mcp")
            })?;
        let mut mcp = file_settings.unwrap_or_default().resolve(env)?;
        let min_response_bytes = crate::tools::min_response_bytes();
        anyhow::ensure!(
            mcp.max_response_bytes >= min_response_bytes,
            "mcp.max_response_bytes (SABNZBD_MCP_MAX_RESPONSE_BYTES) must be at least {min_response_bytes} bytes"
        );
        mcp.read_only |= overrides.read_only;
        Ok(Self { core, mcp })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sabnzbd_core::env::MapEnv;
    use sabnzbd_core::{Credential, MASKED_VALUE};
    use serde_json::Value;
    use std::fs;

    const README: &str = include_str!("../README.md");
    const SAMPLE: &str = include_str!("../../../config.toml.example");

    fn committed_settings() -> impl Iterator<Item = Value> {
        let snapshots = [
            include_str!(
                "../../sabnzbd-core/src/config/snapshots/sabnzbd_core__config__tests__settings_list_matches_committed_snapshot.snap"
            ),
            include_str!(
                "snapshots/sabnzbd_mcp__config__tests__settings_list_matches_committed_snapshot.snap"
            ),
        ];
        snapshots.into_iter().flat_map(|snapshot| {
            let (_, json) = snapshot.split_once("\n---\n").unwrap();
            serde_json::from_str::<Vec<Value>>(json).unwrap()
        })
    }

    fn setting_names<'a>(setting: &'a Value, field: &str) -> impl Iterator<Item = &'a str> {
        let indirect = format!("{field}_indirect");
        [setting[field].as_str(), setting[indirect].as_str()]
            .into_iter()
            .flatten()
    }

    fn setting_default(setting: &Value) -> Option<String> {
        match &setting["default"] {
            Value::Null => None,
            // The shared setting inherits whichever binary is running.
            Value::String(value) if value == "the binary's" => {
                Some(crate::DEFAULT_LOG_LEVEL.to_string().to_ascii_lowercase())
            }
            Value::String(value) => Some(value.clone()),
            value @ (Value::Bool(_) | Value::Number(_)) => Some(value.to_string()),
            Value::Array(_) | Value::Object(_) => panic!("expected a scalar setting default"),
        }
    }

    #[test]
    fn readme_settings_match_the_committed_settings() {
        let (_, section) = README.split_once("\n## Local config\n").unwrap();
        let (table, _) = section.split_once("\n## ").unwrap();
        let rows: Vec<_> = table
            .lines()
            .filter(|line| line.starts_with("| "))
            .collect();
        let settings: Vec<_> = committed_settings().collect();
        assert_eq!(rows.len(), settings.len() + 2);
        for (row, setting) in rows.into_iter().skip(2).zip(settings) {
            let cells: Vec<_> = row.trim_matches('|').split('|').map(str::trim).collect();
            let [_, file, environment, flag, default] = cells.as_slice() else {
                panic!("expected five cells in settings row: {row}");
            };
            for (column, field) in [(*file, "file"), (*environment, "environment")] {
                let names = setting_names(&setting, field).collect::<Vec<_>>();
                let documented: Vec<_> = column
                    .split(", ")
                    .map(|name| name.trim_matches('`'))
                    .collect();
                assert_eq!(documented, names, "{row}");
            }
            let flags = match setting["file"].as_str().unwrap() {
                "base_url" => "`--base-url`",
                "api_key" => "`--api-key`",
                "nzb_key" => "`--nzb-key`",
                "log.level" => "`-v`, `-q`",
                "mcp.read_only" => "`--read-only`",
                _ => "none",
            };
            assert_eq!(*flag, flags, "{row}");
            assert_eq!(
                default.trim_matches('`'),
                setting_default(&setting).as_deref().unwrap_or("none"),
                "{row}"
            );
        }
    }

    #[test]
    fn sample_config_matches_the_committed_settings() {
        let mut table = "";
        let mut documented = BTreeMap::new();
        for line in SAMPLE.lines() {
            if let Some(name) = line
                .strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'))
            {
                table = name;
                continue;
            }
            let example = line.strip_prefix("# ");
            let Some((key, value)) = example.unwrap_or(line).split_once(" = ") else {
                continue;
            };
            let name = if table.is_empty() {
                key.to_owned()
            } else {
                format!("{table}.{key}")
            };
            let active_value = example.is_none().then(|| value.trim_matches('"'));
            assert!(documented.insert(name, active_value).is_none(), "{line}");
        }

        let mut expected = BTreeMap::new();
        for setting in committed_settings() {
            let mut names = setting_names(&setting, "file");
            let primary = names.next().unwrap();
            let default = if primary == "log.level" {
                // Shared root config.toml.example leaves [log] level commented out because
                // sabnzbd-cli and sabnzbd-mcp use different built-in defaults.
                None
            } else {
                setting_default(&setting)
            };
            expected.insert(primary.to_owned(), default);
            for name in names {
                expected.insert(name.to_owned(), None);
            }
        }
        let actual = documented
            .into_iter()
            .map(|(name, value)| (name, value.map(str::to_owned)))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(actual, expected);

        let (_directory, env) = env_with_toml(SAMPLE);
        load_config(&env).unwrap();
    }

    #[test]
    fn readme_msrv_matches_rust_version() {
        let expected = format!(
            "Building requires Rust {} or later ",
            env!("CARGO_PKG_RUST_VERSION")
        );
        let (_, rest) = README.split_once("\n## Install\n").unwrap();
        let (install, _) = rest.split_once("\n## ").unwrap();
        assert!(install.lines().any(|line| line.starts_with(&expected)));
    }

    /// Writes `toml` as the config file and returns an env pointing at it,
    /// with the temp directory that also holds any secret files. Keeps every
    /// load away from the real user config.
    fn env_with_toml(toml: &str) -> (tempfile::TempDir, MapEnv) {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("config.toml");
        fs::write(&config, toml).unwrap();
        let env = MapEnv::new()
            .with("SABNZBD_API_KEY", "test-key")
            .with("SABNZBD_CONFIG", config.to_string_lossy().into_owned());
        (directory, env)
    }

    fn isolated_env() -> (tempfile::TempDir, MapEnv) {
        env_with_toml("")
    }

    fn load_config(env: &MapEnv) -> anyhow::Result<ServerConfig> {
        ServerConfig::load_with_env(None, &ServerOverrides::default(), env)
    }

    /// Parses `flags` as the server's command line and returns its overrides.
    fn cli_overrides(flags: &[&str]) -> ServerOverrides {
        use clap::Parser;

        let argv = std::iter::once("sabnzbd-mcp").chain(flags.iter().copied());
        crate::shared::Args::try_parse_from(argv)
            .unwrap()
            .overrides()
    }

    #[test]
    fn settings_list_matches_committed_snapshot() {
        insta::assert_json_snapshot!(settings_list());
    }

    #[test]
    fn read_only_and_budget_follow_their_own_layers() {
        let (_dir, env) = env_with_toml("[mcp]\nread_only = true\nmax_response_bytes = 321");
        let file = load_config(&env).unwrap();
        assert!(file.mcp.read_only);
        assert_eq!(file.mcp.max_response_bytes, 321);

        let env = env.with("SABNZBD_MCP_READ_ONLY", "false");
        let from_env = load_config(&env).unwrap();
        assert!(!from_env.mcp.read_only);
        assert_eq!(from_env.mcp.max_response_bytes, 321);
        let env = env.with("SABNZBD_MCP_MAX_RESPONSE_BYTES", "654");
        let config =
            ServerConfig::load_with_env(None, &cli_overrides(&["--read-only"]), &env).unwrap();
        assert!(config.mcp.read_only);
        assert_eq!(config.mcp.max_response_bytes, 654);
    }

    #[test]
    fn read_only_env_applies_without_a_flag() {
        let (_dir, env) = isolated_env();
        assert!(!load_config(&env).unwrap().mcp.read_only);
        assert!(
            load_config(&env.with("SABNZBD_MCP_READ_ONLY", "true"))
                .unwrap()
                .mcp
                .read_only
        );
    }

    #[test]
    fn invalid_read_only_and_budget_name_the_variable() {
        let (_dir, env) = isolated_env();
        for name in ["SABNZBD_MCP_READ_ONLY", "SABNZBD_MCP_MAX_RESPONSE_BYTES"] {
            let error = load_config(&env.clone().with(name, "invalid")).unwrap_err();
            assert!(error.to_string().contains(name), "{error}");
        }
    }

    #[test]
    fn server_config_debug_masks_the_api_key_too() {
        let mut config = ServerConfig::default();
        config.core.credential = Some(Credential::api_key("upstream-api-key"));
        let debug_output = format!("{config:?}");
        assert!(!debug_output.contains("upstream-api-key"), "{debug_output}");
        assert!(debug_output.contains(MASKED_VALUE), "{debug_output}");
    }

    #[test]
    fn response_budget_accepts_the_exact_floor() {
        let floor = crate::tools::min_response_bytes();
        let (_dir, env) = env_with_toml(&format!("[mcp]\nmax_response_bytes = {floor}"));
        assert_eq!(load_config(&env).unwrap().mcp.max_response_bytes, floor);
    }

    #[test]
    fn max_response_bytes_defaults_to_65536() {
        let config = ServerConfig::default();
        assert_eq!(config.mcp.max_response_bytes, 65_536);
    }

    #[test]
    fn max_response_bytes_env_override_applies() {
        let (_directory, env) = isolated_env();
        let env = env.with("SABNZBD_MCP_MAX_RESPONSE_BYTES", "4096");
        let config = load_config(&env).unwrap();
        assert_eq!(config.mcp.max_response_bytes, 4096);
    }

    #[test]
    fn confirm_destructive_defaults_auto_and_toml_and_env_override() {
        assert_eq!(
            ServerConfig::default().mcp.confirm_destructive,
            ConfirmDestructive::Auto
        );

        let (_toml_directory, toml_env) = env_with_toml("[mcp]\nconfirm_destructive = \"off\"\n");
        assert_eq!(
            load_config(&toml_env).unwrap().mcp.confirm_destructive,
            ConfirmDestructive::Off
        );
        let toml_env = toml_env.with("SABNZBD_MCP_CONFIRM_DESTRUCTIVE", "require");
        assert_eq!(
            load_config(&toml_env).unwrap().mcp.confirm_destructive,
            ConfirmDestructive::Require
        );

        let (_directory, env) = isolated_env();
        let env = env.with("SABNZBD_MCP_CONFIRM_DESTRUCTIVE", "off");
        let config = load_config(&env).unwrap();
        assert_eq!(config.mcp.confirm_destructive, ConfirmDestructive::Off);
    }

    #[test]
    fn invalid_confirm_destructive_env_fails_naming_variable() {
        let (_directory, env) = isolated_env();
        let env = env.with("SABNZBD_MCP_CONFIRM_DESTRUCTIVE", "sometimes");
        let err = load_config(&env).unwrap_err();
        assert!(
            err.to_string()
                .contains("environment setting SABNZBD_MCP_CONFIRM_DESTRUCTIVE: invalid value"),
            "{err}"
        );
    }

    #[test]
    fn missing_explicit_config_file_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("typo.toml");
        let err = ServerConfig::load_with_env(
            Some(&missing),
            &ServerOverrides::default(),
            &MapEnv::new(),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains(&format!("config file {} does not exist", missing.display())),
            "{err}"
        );
    }

    #[test]
    fn cli_api_key_and_nzb_key_beat_env_and_toml() {
        let (_directory, env) = env_with_toml("api_key = \"toml-key\"\n");
        let overrides = cli_overrides(&["--api-key", "cli-api-key"]);
        let config = ServerConfig::load_with_env(None, &overrides, &env).unwrap();
        assert_eq!(config.core.credential.unwrap().expose(), "cli-api-key");

        let nzb_overrides = cli_overrides(&["--nzb-key", "cli-nzb-key"]);
        let nzb_config = ServerConfig::load_with_env(None, &nzb_overrides, &env).unwrap();
        assert_eq!(nzb_config.core.credential.unwrap().expose(), "cli-nzb-key");
    }

    #[test]
    fn cli_base_url_beats_env_and_toml_base_url() {
        let (_directory, env) = env_with_toml("base_url = \"https://toml.example.test\"\n");
        let env = env.with("SABNZBD_BASE_URL", "https://env.example.test");
        let overrides = cli_overrides(&["--base-url", "https://cli.example.test"]);
        let config = ServerConfig::load_with_env(None, &overrides, &env).unwrap();
        assert_eq!(config.core.base_url, "https://cli.example.test");
    }
}
