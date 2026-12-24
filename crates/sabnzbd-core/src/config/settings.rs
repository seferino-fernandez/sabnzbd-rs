//! Shared local config settings. Their file names and environment variables are
//! covered by the semantic version of `sabnzbd-core`.

use super::{Config, Result, file::FileValues};
use crate::env::{Env, env_non_empty, env_parse, env_parse_bool};
use serde::Serialize;
use std::{num::NonZeroU64, path::PathBuf};

/// Description of one shared setting.
///
/// Nested file names use dotted notation.
#[derive(Clone, Copy, Debug, Serialize)]
#[non_exhaustive]
pub struct LocalConfigSetting {
    /// Name in the configuration file.
    pub file: &'static str,
    /// Environment variable for the setting.
    pub environment: &'static str,
    /// Alternative file name whose value is a path to a secret.
    pub file_indirect: Option<&'static str>,
    /// Environment variable whose value is a path to a secret.
    pub environment_indirect: Option<&'static str>,
    /// Value used when no layer sets the setting.
    pub default: SettingDefault,
    /// Whether the setting supplies a credential.
    pub secret: bool,
}

/// Default as it appears to a consumer of the settings table.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum SettingDefault {
    /// Text or the label for a binary-specific default.
    Text(&'static str),
    /// A timeout in seconds.
    Seconds(u64),
    /// A switch.
    Bool(bool),
    /// No value by default.
    None,
}

use SettingDefault::{Bool, Seconds, Text};

pub(super) const DEFAULT_BASE_URL: &str = "http://localhost:8080";
pub(super) const DEFAULT_REQUEST: u64 = 30;
pub(super) const DEFAULT_CONNECT: u64 = 10;
pub(super) const DEFAULT_ACCEPT_INVALID: bool = false;

const fn setting(
    file: &'static str,
    environment: &'static str,
    default: SettingDefault,
) -> LocalConfigSetting {
    LocalConfigSetting {
        file,
        environment,
        default,
        file_indirect: None,
        environment_indirect: None,
        secret: false,
    }
}

pub(super) const API: LocalConfigSetting = LocalConfigSetting {
    file_indirect: Some("api_key_file"),
    environment_indirect: Some("SABNZBD_API_KEY_FILE"),
    secret: true,
    ..setting("api_key", "SABNZBD_API_KEY", SettingDefault::None)
};
pub(super) const NZB: LocalConfigSetting = LocalConfigSetting {
    file_indirect: Some("nzb_key_file"),
    environment_indirect: Some("SABNZBD_NZB_KEY_FILE"),
    secret: true,
    ..setting("nzb_key", "SABNZBD_NZB_KEY", SettingDefault::None)
};
// Keep the descriptor, typed loader and resolved display value in the same row.
macro_rules! shared_settings {
    (
        $($name:ident: $file:literal, $env:literal, $default:expr,
            $($field:ident).+, $parse:ident $(as $convert:ident)?, $kind:ident $(+ [$($secret:ident),+])?;)+
    ) => {
        $(pub(super) const $name: LocalConfigSetting = setting($file, $env, $default);)+

        /// Returns all shared settings in display order.
        pub const fn local_config_settings() -> &'static [LocalConfigSetting] {
            &[$($name, $($($secret,)+)?)+]
        }

        impl Config {
            pub(super) fn load_shared_settings(
                &mut self,
                file: &FileValues<'_>,
                env: &impl Env,
            ) -> Result<()> {
                $(
                    if let Some(value) = self.setting(file, $name, shared_settings!(@env env, $env, $parse $(as $convert)?))? {
                        self.$($field).+ = shared_settings!(@assign $kind value);
                    }
                )+
                Ok(())
            }

            /// Returns the resolved non-secret settings in display order.
            ///
            /// The held credential, and any user information and query values, are masked in the base
            /// URL and the log level.
            /// `default_log_level` stands in for an unset log setting.
            pub fn resolved_settings(
                &self,
                default_log_level: &str,
            ) -> impl Iterator<Item = (LocalConfigSetting, serde_json::Result<serde_json::Value>)> {
                [$(
                    ($name, serde_json::to_value(shared_settings!(
                        @view $kind self, $($field).+, default_log_level
                    ))),
                )+].into_iter()
            }
        }
    };

    (@env $env:ident, $name:literal, text) => { env_non_empty($env, $name) };
    (@env $env:ident, $name:literal, text as $convert:ident) => {
        env_non_empty($env, $name).map($convert::from)
    };
    (@env $env:ident, $name:literal, timeout) => { env_parse::<NonZeroU64>($env, $name)? };
    (@env $env:ident, $name:literal, $parse:ident) => { $parse($env, $name)? };

    (@assign plain $value:ident) => { $value };
    (@assign timeout $value:ident) => { $value.get() };
    (@assign url $value:ident) => { $value };
    (@assign optional $value:ident) => { Some($value) };
    (@assign log $value:ident) => { Some($value) };

    (@view plain $config:ident, $($field:ident).+, $default:ident) => { &$config.$($field).+ };
    (@view timeout $config:ident, $($field:ident).+, $default:ident) => { &$config.$($field).+ };
    (@view url $config:ident, base_url, $default:ident) => { $config.base_url_for_log() };
    (@view optional $config:ident, $($field:ident).+, $default:ident) => { &$config.$($field).+ };
    (@view log $config:ident, log.level, $default:ident) => {
        $config.masked_log_level().as_deref().unwrap_or($default)
    };
}

shared_settings! {
    BASE: "base_url", "SABNZBD_BASE_URL", Text(DEFAULT_BASE_URL),
        base_url, text, url + [API, NZB];
    REQUEST: "http.request_timeout_secs", "SABNZBD_HTTP_REQUEST_TIMEOUT_SECS",
        Seconds(DEFAULT_REQUEST), http.request_timeout_secs, timeout, timeout;
    CONNECT: "http.connect_timeout_secs", "SABNZBD_HTTP_CONNECT_TIMEOUT_SECS",
        Seconds(DEFAULT_CONNECT), http.connect_timeout_secs, timeout, timeout;
    CERT: "http.ca_cert_file", "SABNZBD_HTTP_CA_CERT_FILE", SettingDefault::None,
        http.ca_cert_file, text as PathBuf, optional;
    ACCEPT: "http.danger_accept_invalid_certs", "SABNZBD_HTTP_DANGER_ACCEPT_INVALID_CERTS",
        Bool(DEFAULT_ACCEPT_INVALID), http.danger_accept_invalid_certs, env_parse_bool, plain;
    LOG: "log.level", "SABNZBD_LOG_LEVEL", Text("the binary's"),
        log.level, text, log;
}
