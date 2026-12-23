use super::{
    API, ConfigLayer, ConfigOverrides, FileValues, LocalConfigSetting, NZB, Result,
    resolve_file_path,
};
use crate::{Credential, LocalConfigError, env::Env};
use secrecy::ExposeSecret as _;
use std::path::Path;

pub(super) fn missing() -> LocalConfigError {
    LocalConfigError::NoCredential {
        setting: "api_key or nzb_key".into(),
        layer: "default",
    }
}

fn conflict(layer: ConfigLayer) -> LocalConfigError {
    LocalConfigError::BothKeys {
        setting: "api_key and nzb_key".into(),
        layer: layer.label(),
    }
}

fn read_key(path: &Path, name: &str, layer: ConfigLayer) -> Result<String> {
    std::fs::read_to_string(path)
        .map(|value| value.trim().to_owned())
        .map_err(|_io| {
            LocalConfigError::File {
                setting: name.into(),
                layer: layer.label(),
                detail: "cannot read secret file".into(),
            }
            .into()
        })
}

struct Source {
    setting: LocalConfigSetting,
    name: &'static str,
    indirect: bool,
}

impl Source {
    fn in_env(env: &impl Env, setting: LocalConfigSetting) -> Option<Self> {
        if env.contains(setting.environment) {
            return Some(Self {
                setting,
                name: setting.environment,
                indirect: false,
            });
        }
        let name = setting
            .environment_indirect
            .filter(|key| env.contains(key))?;
        Some(Self {
            setting,
            name,
            indirect: true,
        })
    }

    fn in_file(file: &FileValues<'_>, setting: LocalConfigSetting) -> Result<Option<Self>> {
        let direct = file.contains(setting.file);
        let indirect = setting.file_indirect.filter(|key| file.contains(key));
        match (direct, indirect) {
            (true, Some(name)) => Err(LocalConfigError::InvalidValue {
                setting: format!("{} and {name}", setting.file),
                layer: "file",
            }
            .into()),
            (true, None) => Ok(Some(Self {
                setting,
                name: setting.file,
                indirect: false,
            })),
            (false, name) => Ok(name.map(|name| Self {
                setting,
                name,
                indirect: true,
            })),
        }
    }

    fn credential(
        &self,
        value: String,
        layer: ConfigLayer,
        config_dir: Option<&Path>,
    ) -> Result<(Credential, ConfigLayer)> {
        let key = if self.indirect {
            let path = resolve_file_path(config_dir, Path::new(&value));
            read_key(&path, self.name, layer)?
        } else {
            value
        };
        if key.trim().is_empty() {
            return Err(LocalConfigError::EmptyKey {
                setting: self.name.into(),
                layer: layer.label(),
            }
            .into());
        }
        let credential = if self.setting.file == API.file {
            Credential::api_key(key)
        } else {
            Credential::nzb_key(key)
        };
        Ok((credential, layer))
    }
}

pub(super) fn resolve(
    overrides: &ConfigOverrides,
    env: &impl Env,
    file: &FileValues<'_>,
    config_dir: Option<&Path>,
) -> Result<(Credential, ConfigLayer)> {
    match (&overrides.api_key, &overrides.nzb_key) {
        (Some(_), Some(_)) => return Err(conflict(ConfigLayer::Flag).into()),
        (Some(key), None) => {
            if key.expose_secret().trim().is_empty() {
                return Err(LocalConfigError::EmptyKey {
                    setting: API.file.into(),
                    layer: ConfigLayer::Flag.label(),
                }
                .into());
            }
            return Ok((Credential::api_key(key.clone()), ConfigLayer::Flag));
        }
        (None, Some(key)) => {
            if key.expose_secret().trim().is_empty() {
                return Err(LocalConfigError::EmptyKey {
                    setting: NZB.file.into(),
                    layer: ConfigLayer::Flag.label(),
                }
                .into());
            }
            return Ok((Credential::nzb_key(key.clone()), ConfigLayer::Flag));
        }
        (None, None) => {}
    }
    match (Source::in_env(env, API), Source::in_env(env, NZB)) {
        (Some(_), Some(_)) => return Err(conflict(ConfigLayer::Environment).into()),
        (Some(source), None) | (None, Some(source)) => {
            let layer = if source.indirect {
                ConfigLayer::EnvironmentFile
            } else {
                ConfigLayer::Environment
            };
            let value = env
                .get(source.name)
                .ok_or_else(|| LocalConfigError::InvalidValue {
                    setting: source.name.into(),
                    layer: layer.label(),
                })?;
            return source.credential(value, layer, None);
        }
        (None, None) => {}
    }
    let named = |setting: LocalConfigSetting| {
        file.contains(setting.file)
            || setting
                .file_indirect
                .is_some_and(|name| file.contains(name))
    };
    let setting = match (named(API), named(NZB)) {
        (true, true) => return Err(conflict(ConfigLayer::File).into()),
        (true, false) => API,
        (false, true) => NZB,
        (false, false) => return Err(missing().into()),
    };
    let source = Source::in_file(file, setting)?.ok_or_else(missing)?;
    source.credential(
        file.get(source.name)?.ok_or_else(missing)?,
        ConfigLayer::File,
        config_dir,
    )
}
