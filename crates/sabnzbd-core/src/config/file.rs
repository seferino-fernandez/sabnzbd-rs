use super::{ConfigPathSource, Result, diagnostic::parse_error, local_config_settings};
use crate::LocalConfigError;
use serde::de::DeserializeOwned;
use std::{collections::BTreeMap, io::ErrorKind, path::PathBuf};
use toml::de::{DeTable, DeValue, ValueDeserializer};

pub(super) fn read(
    resolved: Option<(PathBuf, ConfigPathSource)>,
) -> Result<Option<(PathBuf, String, ConfigPathSource)>> {
    let Some((path, source)) = resolved else {
        return Ok(None);
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some((path, text, source))),
        Err(err) => {
            let missing = matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory);
            if missing && source == ConfigPathSource::Default {
                return Ok(None);
            }
            let (setting, layer) = match source {
                ConfigPathSource::Explicit => ("--config", "flag"),
                ConfigPathSource::Env => ("SABNZBD_CONFIG", "environment"),
                ConfigPathSource::Default => ("config_file", "default"),
            };
            let detail = if missing {
                let by = if source == ConfigPathSource::Env {
                    " set by SABNZBD_CONFIG"
                } else {
                    ""
                };
                format!("config file {}{by} does not exist", path.display())
            } else {
                format!("cannot read config file {}: {}", path.display(), err.kind())
            };
            Err(LocalConfigError::File {
                setting: setting.into(),
                layer,
                detail,
            }
            .into())
        }
    }
}

pub(super) struct FileValues<'a> {
    path: PathBuf,
    text: &'a str,
    values: BTreeMap<String, toml::Spanned<DeValue<'a>>>,
    extra_tables: BTreeMap<String, toml::Spanned<DeValue<'a>>>,
}

impl<'a> FileValues<'a> {
    pub(super) fn parse(path: PathBuf, text: &'a str, extra_tables: &[&str]) -> Result<Self> {
        let document =
            DeTable::parse(text).map_err(|e| super::diagnostic::syntax_error(&path, text, &e))?;
        let mut file = Self {
            path,
            text,
            values: BTreeMap::new(),
            extra_tables: BTreeMap::new(),
        };
        for (name, value) in document.into_inner() {
            let name = name.into_inner();
            let shared_table = shared_file_names()
                .filter_map(|setting| setting.split_once('.'))
                .any(|(table, _)| table == name);
            let extra_table = !shared_table
                && extra_tables.contains(&name.as_ref())
                && !shared_file_names().any(|setting| setting == name);
            if !shared_table && !extra_table {
                file.insert(None, &name, value)?;
                continue;
            }
            let span = value.span();
            let DeValue::Table(entries) = value.into_inner() else {
                return Err(
                    super::diagnostic::expected_table(&name, &file.path, text, span).into(),
                );
            };
            if extra_table {
                file.extra_tables.insert(
                    name.into_owned(),
                    toml::Spanned::new(span, DeValue::Table(entries)),
                );
            } else {
                for (field, entry) in entries {
                    file.insert(Some(&name), &field.into_inner(), entry)?;
                }
            }
        }
        Ok(file)
    }

    fn insert(
        &mut self,
        table: Option<&str>,
        field: &str,
        value: toml::Spanned<DeValue<'a>>,
    ) -> Result<()> {
        let known = shared_file_names().any(|name| match name.split_once('.') {
            Some((known_table, key)) => table == Some(known_table) && field == key,
            None => table.is_none() && field == name,
        });
        let setting = table.map_or_else(|| field.to_owned(), |table| format!("{table}.{field}"));
        if !known {
            return Err(LocalConfigError::UnknownSetting {
                setting,
                layer: "file",
            }
            .into());
        }
        self.values.insert(setting, value);
        Ok(())
    }

    pub(super) fn contains(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    pub(super) fn get<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        self.decode(name, self.values.get(name))
    }

    pub(super) fn extra_table<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        self.decode(name, self.extra_tables.get(name))
    }

    fn decode<T: DeserializeOwned>(
        &self,
        name: &str,
        value: Option<&toml::Spanned<DeValue<'_>>>,
    ) -> Result<Option<T>> {
        value
            .map(|value| {
                T::deserialize(ValueDeserializer::from(value.clone()))
                    .map_err(|e| parse_error(name, &self.path, self.text, &e).into())
            })
            .transpose()
    }
}

fn shared_file_names() -> impl Iterator<Item = &'static str> {
    local_config_settings()
        .iter()
        .flat_map(|setting| std::iter::once(setting.file).chain(setting.file_indirect))
}
