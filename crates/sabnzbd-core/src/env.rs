//! Environment variable source abstraction used by the config loader.
//!
//! Splitting the "where does an env var come from?" question behind a trait
//! lets production code read from the process environment while tests pass
//! an in-memory [`crate::env::MapEnv`]. The config module never calls
//! `std::env::var` directly; every env read goes through an
//! [`&impl Env`](crate::env::Env).
//!
//! [`crate::env::env_non_empty`] treats an empty string as
//! unset. The typed parsers [`crate::env::env_parse`] and
//! [`crate::env::env_parse_bool`] trim the value first, treat
//! an empty or whitespace-only value as unset, and fail with
//! a local config error naming the environment variable.

use crate::{Error, LocalConfigError};
type Result<T> = std::result::Result<T, Error>;
use std::collections::HashMap;
use std::str::FromStr;

/// Source of configuration environment variables.
///
/// [`SystemEnv`] reads from the real process environment. [`MapEnv`] holds an in-memory map for
/// tests.
pub trait Env: sealed::Sealed {
    /// Returns whether the variable is present, including an empty value.
    fn contains(&self, key: &str) -> bool;

    /// Returns the raw value for `key`, or `None` if unset.
    ///
    /// Mirrors `std::env::var(key).ok()`: empty strings round-trip as
    /// `Some("")`. Call sites that want to treat empty as missing should
    /// layer [`env_non_empty`] on top.
    fn get(&self, key: &str) -> Option<String>;
}

/// The process environment, read through `std::env::var`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemEnv;

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::SystemEnv {}
    impl Sealed for super::MapEnv {}
}

impl Env for SystemEnv {
    fn contains(&self, key: &str) -> bool {
        std::env::var_os(key).is_some()
    }

    fn get(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }
}

/// An in-memory [`Env`] for tests.
///
/// Keys absent from the map return `None`. Empty-string values round-trip as `Some("")` to
/// match [`SystemEnv`].
///
/// Create one with [`MapEnv::new`], then chain [`MapEnv::with`] to insert keys.
#[derive(Debug, Default, Clone)]
pub struct MapEnv {
    vars: HashMap<String, String>,
}

impl MapEnv {
    /// Creates an empty `MapEnv`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts `value` under `key`, returning `self` so calls chain.
    #[must_use]
    pub fn with<K, V>(mut self, key: K, value: V) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        self.vars.insert(key.into(), value.into());
        self
    }
}

impl Env for MapEnv {
    fn contains(&self, key: &str) -> bool {
        self.vars.contains_key(key)
    }

    fn get(&self, key: &str) -> Option<String> {
        self.vars.get(key).cloned()
    }
}

/// Returns the value of `key` from `env` if it is set and non-empty.
///
/// Treats empty strings as "unset" so a `FOO=` line in a `.env` file or a
/// cleared-but-not-unset shell variable does not clobber a value coming from
/// TOML or defaults.
pub fn env_non_empty(env: &impl Env, key: &str) -> Option<String> {
    env.get(key).filter(|value| !value.is_empty())
}

/// Parses the value of `key` from `env` as `T`, if set.
///
/// Trims the value first. An unset, empty, or whitespace-only value returns
/// `Ok(None)`, leaving the caller's current value untouched.
///
/// # Examples
///
/// ```
/// use sabnzbd_core::env::{MapEnv, env_parse};
///
/// # fn main() -> Result<(), sabnzbd_core::Error> {
/// let env = MapEnv::new()
///     .with("TIMEOUT", " 30 ")
///     .with("BLANK", "  ")
///     .with("INVALID", "soon");
/// assert_eq!(env_parse::<u64>(&env, "TIMEOUT")?, Some(30));
/// assert_eq!(env_parse::<u64>(&env, "BLANK")?, None);
/// assert_eq!(env_parse::<u64>(&env, "UNSET")?, None);
///
/// let err = env_parse::<u64>(&env, "INVALID").unwrap_err();
/// assert!(err.to_string().contains("environment setting INVALID: invalid value"));
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns [`LocalConfigError::InvalidValue`] naming the environment variable, when its value does not parse.
pub fn env_parse<T>(env: &impl Env, key: &str) -> Result<Option<T>>
where
    T: FromStr,
{
    parse_trimmed(env, key, |value| value.parse::<T>().ok())
}

/// Parses the value of `key` from `env` as a boolean, if set.
///
/// Trims the value first, then accepts `1`/`true`/`yes`/`on` as `true` and
/// `0`/`false`/`no`/`off` as `false`, case-insensitively. An unset, empty, or
/// whitespace-only value returns `Ok(None)`, leaving the caller's current value
/// untouched.
///
/// # Examples
///
/// ```
/// use sabnzbd_core::env::{MapEnv, env_parse_bool};
///
/// # fn main() -> Result<(), sabnzbd_core::Error> {
/// let env = MapEnv::new()
///     .with("ENABLED", "yes")
///     .with("DISABLED", " OFF ")
///     .with("TYPO", "flase");
/// assert_eq!(env_parse_bool(&env, "ENABLED")?, Some(true));
/// assert_eq!(env_parse_bool(&env, "DISABLED")?, Some(false));
/// assert_eq!(env_parse_bool(&env, "UNSET")?, None);
///
/// let err = env_parse_bool(&env, "TYPO").unwrap_err();
/// assert!(err.to_string().contains("environment setting TYPO: invalid value"));
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns [`LocalConfigError::InvalidValue`] naming the environment variable, when its value does not parse.
pub fn env_parse_bool(env: &impl Env, key: &str) -> Result<Option<bool>> {
    parse_trimmed(env, key, |value| {
        match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        }
    })
}

/// Applies `parse` to the trimmed value of `key`, treating blank as unset.
fn parse_trimmed<T>(
    env: &impl Env,
    key: &str,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Result<Option<T>> {
    let Some(raw) = env.get(key) else {
        return Ok(None);
    };
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    parse(value).map(Some).ok_or_else(|| {
        LocalConfigError::InvalidValue {
            setting: key.into(),
            layer: "environment",
        }
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bool_accepts_every_spelling_trimmed_and_in_any_case() {
        for (raw, expected) in [
            (" 1 ", true),
            ("TRUE", true),
            ("\tYes", true),
            ("oN\n", true),
            (" 0\t", false),
            ("False ", false),
            (" nO", false),
            ("OFF", false),
        ] {
            let env = MapEnv::new().with("FLAG", raw);
            assert_eq!(
                env_parse_bool(&env, "FLAG").unwrap(),
                Some(expected),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn bool_rejects_unrecognized_value_naming_variable() {
        let env = MapEnv::new().with("FLAG", "maybe");
        let err = env_parse_bool(&env, "FLAG").unwrap_err();
        assert!(
            matches!(
                err,
                Error::LocalConfig(LocalConfigError::InvalidValue { .. })
            ),
            "{err:?}"
        );
        assert!(
            err.to_string()
                .contains("environment setting FLAG: invalid value"),
            "{err}"
        );
    }

    #[test]
    fn unset_and_blank_values_are_none() {
        let env = MapEnv::new().with("EMPTY", "").with("BLANK", " \t ");
        for key in ["UNSET", "EMPTY", "BLANK"] {
            assert_eq!(env_parse_bool(&env, key).unwrap(), None, "{key}");
            assert_eq!(env_parse::<u64>(&env, key).unwrap(), None, "{key}");
        }
    }

    #[test]
    fn parse_trims_and_reports_only_the_variable() {
        let env = MapEnv::new().with("PORT", " 8080\n").with("BAD", " 1.5 ");
        assert_eq!(env_parse::<u16>(&env, "PORT").unwrap(), Some(8080));
        let err = env_parse::<u64>(&env, "BAD").unwrap_err();
        assert!(
            err.to_string()
                .contains("environment setting BAD: invalid value"),
            "{err}"
        );
    }

    #[test]
    fn parse_u64_preserves_zero() {
        let env = MapEnv::new().with("COUNT", "0");
        assert_eq!(env_parse::<u64>(&env, "COUNT").unwrap(), Some(0));
    }

    #[test]
    fn parse_rejects_out_of_range_values() {
        let env = MapEnv::new().with("PORT", "70000");
        let err = env_parse::<u16>(&env, "PORT").unwrap_err();
        assert!(
            err.to_string()
                .contains("environment setting PORT: invalid value"),
            "{err}"
        );
    }
}
