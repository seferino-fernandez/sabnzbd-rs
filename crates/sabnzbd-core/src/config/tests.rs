use super::diagnostic::{describe_toml_error, mask_quoted_values};
use super::settings::{CONNECT, LOG, REQUEST};
use super::*;
use crate::env::MapEnv;
use serde::Deserialize;
use tracing::level_filters::LevelFilter;

/// Writes `contents` as `config.toml` in a new temp directory, returning
/// both so the directory outlives the test body.
fn config_file(contents: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    std::fs::write(&path, contents).unwrap();
    (directory, path)
}

fn load(path: &Path, overrides: &ConfigOverrides, env: &MapEnv) -> Result<Config> {
    Config::load_with_env(Some(path), overrides, env)
}

fn missing_secret(directory: &tempfile::TempDir) -> String {
    directory
        .path()
        .join("missing-secret")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn env_api_key_beats_file_value() {
    let (_dir, path) = config_file("api_key='from-toml'");
    let config = load(
        &path,
        &ConfigOverrides::default(),
        &MapEnv::new().with("SABNZBD_API_KEY", "from-env"),
    )
    .unwrap();
    assert_eq!(config.credential.unwrap().expose(), "from-env");
}

#[test]
fn toml_value_and_file_conflict_errors() {
    let (_dir, path) = config_file("api_key='a'\napi_key_file='/tmp/x'");
    let err = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap_err();
    assert!(
        matches!(err, Error::LocalConfig(LocalConfigError::InvalidValue { ref setting, layer: "file" }) if setting.contains("api_key_file"))
    );
}

#[test]
fn base_url_env_overrides_default() {
    let (_directory, path) = config_file("");
    let env = MapEnv::new()
        .with("SABNZBD_API_KEY", "key")
        .with("SABNZBD_BASE_URL", "https://api.example.test");
    let config = load(&path, &ConfigOverrides::default(), &env).unwrap();
    assert_eq!(config.base_url, "https://api.example.test");
}

#[test]
fn api_key_file_is_read_and_trimmed() {
    use std::io::Write;

    let mut file = tempfile::NamedTempFile::new().unwrap();
    write!(file, "  secret-key\n\n").unwrap();
    let path = file.path().to_str().unwrap().to_string();

    let env = MapEnv::new().with("SABNZBD_API_KEY_FILE", path);
    let (_dir, config) = config_file("");
    let loaded = load(&config, &ConfigOverrides::default(), &env).unwrap();
    assert_eq!(loaded.credential.unwrap().expose(), "secret-key");
}

#[test]
fn relative_secret_files_use_the_directory_of_the_winning_layer() {
    let working_dir = tempfile::tempdir_in(".").unwrap();
    let relative_key = Path::new(working_dir.path().file_name().unwrap()).join("key.txt");
    std::fs::write(&relative_key, "working-directory-key").unwrap();

    for (setting, variable, kind) in [
        (
            "api_key_file",
            "SABNZBD_API_KEY_FILE",
            crate::CredentialKind::ApiKey,
        ),
        (
            "nzb_key_file",
            "SABNZBD_NZB_KEY_FILE",
            crate::CredentialKind::NzbKey,
        ),
    ] {
        let (dir, path) = config_file(&format!("{setting}={relative_key:?}"));
        std::fs::create_dir(dir.path().join(relative_key.parent().unwrap())).unwrap();
        std::fs::write(dir.path().join(&relative_key), "config-directory-key").unwrap();

        let overrides = ConfigOverrides::default();
        let config = load(&path, &overrides, &MapEnv::new()).unwrap();
        assert_eq!(config.layer("credential"), ConfigLayer::File);
        let credential = config.credential.unwrap();
        assert_eq!(credential.kind(), kind);
        assert_eq!(credential.expose(), "config-directory-key");

        let env = MapEnv::new().with(variable, relative_key.to_string_lossy());
        let overridden = load(&path, &overrides, &env).unwrap();
        assert_eq!(overridden.layer("credential"), ConfigLayer::EnvironmentFile);
        let env_credential = overridden.credential.unwrap();
        assert_eq!(env_credential.kind(), kind);
        assert_eq!(env_credential.expose(), "working-directory-key");
    }
}

#[test]
fn toml_layer_applies_when_nothing_overrides_it() {
    let (_directory, path) = config_file(
        "base_url = \"https://toml.example.test\"\napi_key = \"toml-key\"\n\
             [log]\nlevel = \"warn\"\n[http]\nrequest_timeout_secs = 45\n",
    );
    let config = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap();
    assert_eq!(config.base_url, "https://toml.example.test");
    assert_eq!(config.credential.unwrap().expose(), "toml-key");
    assert_eq!(config.log.level.as_deref(), Some("warn"));
    assert_eq!(config.http.request_timeout_secs, 45);
}

#[test]
fn env_api_key_file_beats_toml_api_key() {
    let (directory, path) = config_file("api_key = \"toml-key\"\n");
    let secret = directory.path().join("api-key");
    std::fs::write(&secret, "file-key\n").unwrap();
    let env = MapEnv::new().with("SABNZBD_API_KEY_FILE", secret.to_string_lossy());
    let config = load(&path, &ConfigOverrides::default(), &env).unwrap();
    assert_eq!(config.credential.unwrap().expose(), "file-key");
}

#[test]
fn env_api_key_beats_env_api_key_file_without_reading_it() {
    let (directory, path) = config_file("");
    let env = MapEnv::new()
        .with("SABNZBD_API_KEY", "env-key")
        .with("SABNZBD_API_KEY_FILE", missing_secret(&directory));
    let config = load(&path, &ConfigOverrides::default(), &env).unwrap();
    assert_eq!(config.credential.unwrap().expose(), "env-key");
}

#[test]
fn env_api_key_beats_toml_api_key_file_without_reading_it() {
    let directory = tempfile::tempdir().unwrap();
    let toml = format!("api_key_file = {:?}\n", missing_secret(&directory));
    let (_config_directory, path) = config_file(&toml);
    let env = MapEnv::new().with("SABNZBD_API_KEY", "env-key");
    let config = load(&path, &ConfigOverrides::default(), &env).unwrap();
    assert_eq!(config.credential.unwrap().expose(), "env-key");
}

#[test]
fn credential_kinds_share_one_ladder() {
    let (_dir, path) = config_file("api_key='file'\nnzb_key_file='/missing'");
    let overrides = ConfigOverrides::default();
    for (name, kind) in [
        ("SABNZBD_API_KEY", crate::CredentialKind::ApiKey),
        ("SABNZBD_NZB_KEY", crate::CredentialKind::NzbKey),
    ] {
        let env = MapEnv::new().with(name, "selected");
        let loaded = load(&path, &overrides, &env).unwrap();
        assert_eq!(loaded.layer("credential"), ConfigLayer::Environment);
        let credential = loaded.credential.unwrap();
        assert_eq!(credential.kind(), kind);
        assert_eq!(credential.expose(), "selected");
    }
    for api in ["SABNZBD_API_KEY", "SABNZBD_API_KEY_FILE"] {
        for nzb in ["SABNZBD_NZB_KEY", "SABNZBD_NZB_KEY_FILE"] {
            let env = MapEnv::new().with(api, "unused").with(nzb, "unused");
            assert!(matches!(
                load(&path, &overrides, &env),
                Err(Error::LocalConfig(LocalConfigError::BothKeys {
                    layer: "environment",
                    ..
                }))
            ));
        }
    }
    assert!(matches!(
        load(&path, &overrides, &MapEnv::new()),
        Err(Error::LocalConfig(LocalConfigError::BothKeys {
            layer: "file",
            ..
        }))
    ));
}

#[test]
fn empty_winning_key_is_rejected_before_opening_lower_secret_files() {
    let (directory, path) = config_file("nzb_key='from-toml'");
    for blank in ["", " ", "\t\n"] {
        let env = MapEnv::new()
            .with("SABNZBD_API_KEY", blank)
            .with("SABNZBD_API_KEY_FILE", missing_secret(&directory));
        let err = load(&path, &ConfigOverrides::default(), &env).unwrap_err();
        assert!(matches!(
            err,
            Error::LocalConfig(LocalConfigError::EmptyKey {
                layer: "environment",
                ..
            })
        ));
    }
}

#[test]
fn whitespace_api_key_from_env_toml_or_file_is_rejected_naming_the_sources() {
    let (directory, secret_path) = config_file(" \n");
    for (toml, env, source) in [
        (
            String::new(),
            MapEnv::new().with("SABNZBD_API_KEY", "  "),
            "SABNZBD_API_KEY",
        ),
        ("api_key = \" \"\n".to_string(), MapEnv::new(), "api_key"),
        (
            format!("api_key_file = {:?}\n", secret_path.display().to_string()),
            MapEnv::new(),
            "api_key_file",
        ),
    ] {
        let path = directory.path().join("main.toml");
        std::fs::write(&path, &toml).unwrap();
        let err = load(&path, &ConfigOverrides::default(), &env).unwrap_err();
        let message = err.to_string();
        assert!(
            matches!(err, Error::LocalConfig(LocalConfigError::EmptyKey { .. })),
            "{toml}: {err:?}"
        );
        assert!(message.contains(source), "{message}");
    }
}

#[test]
fn base_url_override_beats_env_and_toml() {
    let (_directory, path) = config_file("base_url = \"https://toml.example.test\"\n");
    let env = MapEnv::new()
        .with("SABNZBD_API_KEY", "key")
        .with("SABNZBD_BASE_URL", "https://env.example.test");
    let overrides = ConfigOverrides {
        base_url: Some("https://cli.example.test".into()),
        ..ConfigOverrides::default()
    };
    let config = load(&path, &overrides, &env).unwrap();
    assert_eq!(config.base_url, "https://cli.example.test");
}

#[test]
fn env_beats_toml_for_log_level_and_timeouts() {
    let (_directory, path) = config_file(
        "[log]\nlevel = \"warn\"\n[http]\nrequest_timeout_secs = 45\nconnect_timeout_secs = 5\n",
    );
    let env = MapEnv::new()
        .with("SABNZBD_API_KEY", "key")
        .with("SABNZBD_LOG_LEVEL", "debug")
        .with("SABNZBD_HTTP_REQUEST_TIMEOUT_SECS", "60")
        .with("SABNZBD_HTTP_CONNECT_TIMEOUT_SECS", " 3\n");
    let config = load(&path, &ConfigOverrides::default(), &env).unwrap();
    assert_eq!(config.log.level.as_deref(), Some("debug"));
    assert_eq!(config.http.request_timeout_secs, 60);
    assert_eq!(config.http.connect_timeout_secs, 3);
}

#[test]
fn blank_timeout_env_keeps_toml_value() {
    let (_directory, path) = config_file("[http]\nrequest_timeout_secs = 45\n");
    for blank in ["", " \t "] {
        let env = MapEnv::new()
            .with("SABNZBD_API_KEY", "key")
            .with("SABNZBD_HTTP_REQUEST_TIMEOUT_SECS", blank);
        let config = load(&path, &ConfigOverrides::default(), &env).unwrap();
        assert_eq!(config.http.request_timeout_secs, 45, "{blank:?}");
    }
}

#[test]
fn zero_timeout_file_values_name_the_setting_and_file_layer() {
    for (field, setting) in [
        ("request_timeout_secs", REQUEST),
        ("connect_timeout_secs", CONNECT),
    ] {
        let (_directory, path) = config_file(&format!("api_key='key'\n[http]\n{field} = 0\n"));
        let err = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap_err();
        assert!(
            matches!(&err, Error::LocalConfig(LocalConfigError::Parse { setting: name, layer: "file", .. }) if name == setting.file),
            "{err:?}"
        );
    }
}

#[test]
fn zero_timeout_environment_values_name_the_variable_and_environment_layer() {
    let (_directory, path) = config_file("api_key='key'");
    for var in [REQUEST.environment, CONNECT.environment] {
        let env = MapEnv::new().with(var, "0");
        let err = load(&path, &ConfigOverrides::default(), &env).unwrap_err();
        assert!(
            matches!(&err, Error::LocalConfig(LocalConfigError::InvalidValue { setting, layer: "environment" }) if setting == var),
            "{err:?}"
        );
    }
}

#[test]
fn one_second_timeouts_load_from_file_and_environment() {
    let (_file_directory, file_path) =
        config_file("api_key='key'\n[http]\nrequest_timeout_secs = 1\nconnect_timeout_secs = 1\n");
    let from_file = load(&file_path, &ConfigOverrides::default(), &MapEnv::new()).unwrap();
    assert_eq!(from_file.http.request_timeout_secs, 1);
    assert_eq!(from_file.http.connect_timeout_secs, 1);

    let (_env_directory, env_path) = config_file("api_key='key'");
    let env = MapEnv::new()
        .with(REQUEST.environment, "1")
        .with(CONNECT.environment, "1");
    let from_env = load(&env_path, &ConfigOverrides::default(), &env).unwrap();
    assert_eq!(from_env.http.request_timeout_secs, 1);
    assert_eq!(from_env.http.connect_timeout_secs, 1);
}

#[test]
fn invalid_timeout_env_names_only_the_variable() {
    let (_directory, path) = config_file("");
    for var in [
        "SABNZBD_HTTP_REQUEST_TIMEOUT_SECS",
        "SABNZBD_HTTP_CONNECT_TIMEOUT_SECS",
    ] {
        for raw in ["xyz", "-1", "1.5"] {
            let env = MapEnv::new().with(var, raw);
            let err = load(&path, &ConfigOverrides::default(), &env).unwrap_err();
            assert!(
                matches!(
                    err,
                    Error::LocalConfig(LocalConfigError::InvalidValue { .. })
                ),
                "{var}={raw}: {err:?}"
            );
            let message = err.to_string();
            assert!(
                message.contains(var) && !message.contains(raw),
                "{var}={raw}: {message}"
            );
        }
    }
}

#[test]
fn unset_log_level_is_none() {
    let (_directory, path) = config_file("nzb_key='k'");
    let config = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap();
    assert!(config.log.level.is_none());
    assert!(Config::default().log.level.is_none());
}

#[test]
fn missing_explicit_config_file_errors_with_path() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("typo.toml");
    let err = load(&missing, &ConfigOverrides::default(), &MapEnv::new()).unwrap_err();
    let Error::LocalConfig(config @ LocalConfigError::File { .. }) = err else {
        panic!("expected LocalConfigError::File, got {err:?}");
    };
    let message = config.to_string();
    assert_eq!(
        message,
        format!(
            "flag setting --config: config file {} does not exist",
            missing.display()
        )
    );
}

#[test]
fn missing_env_config_file_errors_with_path_and_variable() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("typo.toml");
    let env = MapEnv::new().with("SABNZBD_CONFIG", missing.to_string_lossy());
    let err = Config::load_with_env(None, &ConfigOverrides::default(), &env).unwrap_err();
    let Error::LocalConfig(config @ LocalConfigError::File { .. }) = err else {
        panic!("expected LocalConfigError::File, got {err:?}");
    };
    let message = config.to_string();
    assert_eq!(
        message,
        format!(
            "environment setting SABNZBD_CONFIG: config file {} set by SABNZBD_CONFIG does not exist",
            missing.display()
        )
    );
}

#[test]
fn explicit_config_path_under_a_regular_file_errors_with_path() {
    let (_directory, path) = config_file("");
    let missing = path.join("x.toml");
    let err = load(&missing, &ConfigOverrides::default(), &MapEnv::new()).unwrap_err();
    let Error::LocalConfig(config @ LocalConfigError::File { .. }) = err else {
        panic!("expected LocalConfigError::File, got {err:?}");
    };
    let message = config.to_string();
    assert!(
        message.contains(&missing.display().to_string()),
        "{message}"
    );
}

#[test]
fn missing_default_config_file_loads_defaults() {
    // The default location is injected so the test never reads the real home config.
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("config.toml");
    let (config, ()) = Config::load_resolved(
        Some((missing, ConfigPathSource::Default)),
        &ConfigOverrides::default(),
        &MapEnv::new().with("SABNZBD_NZB_KEY", "nzb"),
        &[],
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(config.base_url, DEFAULT_BASE_URL);
    assert!(config.config_file.is_none());
    assert_eq!(config.layer("base_url"), ConfigLayer::Default);
}

#[test]
fn unreadable_explicit_config_file_reports_file_error() {
    let directory = tempfile::tempdir().unwrap();
    let err = load(
        directory.path(),
        &ConfigOverrides::default(),
        &MapEnv::new(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            Error::LocalConfig(LocalConfigError::File { layer: "flag", .. })
        ),
        "got {err:?}"
    );
}

#[test]
fn toml_syntax_error_reports_position_without_the_source_line() {
    let (_directory, path) =
        config_file("base_url = \"https://x.test\"\napi_key = \"SENTINEL-SECRET\" junk\n");
    let err = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap_err();
    let message = err.to_string();
    assert!(!message.contains("SENTINEL"), "{message}");
    assert!(message.contains(&path.display().to_string()), "{message}");
    assert!(message.contains("line 2, column "), "{message}");
}

#[test]
fn toml_type_error_masks_the_offending_value() {
    let (_directory, path) = config_file("api_key = 123456789\n");
    let err = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap_err();
    let message = err.to_string();
    assert!(!message.contains("123456789"), "{message}");
    assert!(message.contains("line 1, column 11"), "{message}");
    assert!(message.contains("`********`"), "{message}");
}

#[test]
fn describe_toml_error_without_a_span_is_the_message_alone() {
    use serde::de::Error as _;

    let err = toml::de::Error::custom("boom");
    assert_eq!(describe_toml_error("api_key = \"k\"", &err), "boom");
}

#[test]
fn mask_quoted_values_masks_both_delimiters_and_an_unterminated_one() {
    assert_eq!(
        mask_quoted_values(r#"invalid type: string "SENTINEL", expected u16"#),
        r#"invalid type: string "********", expected u16"#
    );
    assert_eq!(
        mask_quoted_values("invalid type: integer `123456`, expected a string"),
        "invalid type: integer `********`, expected a string"
    );
    assert_eq!(
        mask_quoted_values(r#"invalid type: string "ab\"cd", expected u16"#),
        r#"invalid type: string "********", expected u16"#
    );
    assert_eq!(
        mask_quoted_values("invalid value: `secret, expected"),
        "invalid value: `********"
    );
}

#[test]
fn mask_quoted_values_keeps_the_expected_tail() {
    assert_eq!(
        mask_quoted_values("unknown variant `SENTINEL`, expected one of `token`, `oauth`, `none`"),
        "unknown variant `********`, expected one of `token`, `oauth`, `none`"
    );
}

#[test]
fn mask_quoted_values_masks_a_marker_inside_a_double_quoted_value() {
    assert_eq!(
        mask_quoted_values(r#"invalid type: string "a, expected SENTINEL", expected u16"#),
        r#"invalid type: string "********", expected u16"#
    );
}

#[test]
fn mask_quoted_values_masks_a_backtick_injected_marker() {
    // Serde does not escape the backtick in the value ``x`, expected SECRET``.
    let masked = mask_quoted_values(
        "unknown variant `x`, expected SECRET`, expected one of `token`, `oauth`, `none`",
    );
    assert_eq!(
        masked,
        "unknown variant `********`, expected one of `token`, `oauth`, `none`"
    );
}

#[test]
fn mask_quoted_values_without_a_marker_masks_from_the_first_delimiter() {
    assert_eq!(
        mask_quoted_values("unknown field `a`b`, there are no fields"),
        "unknown field `********"
    );
    assert_eq!(
        mask_quoted_values("missing field api_key"),
        "missing field api_key"
    );
}

#[test]
fn mask_quoted_values_masks_a_marker_followed_by_a_non_schema_tail() {
    let masked = mask_quoted_values("unknown field `x, expected S`, there are no fields");
    assert_eq!(masked, "unknown field `********");
    assert!(!masked.contains('S'), "{masked}");
}

#[test]
fn mask_quoted_values_masks_a_tail_holding_a_quote_outside_a_list() {
    assert_eq!(
        mask_quoted_values(r#"invalid value: "a, expected u16", SECRET"#),
        r#"invalid value: "********"#
    );
    assert_eq!(
        mask_quoted_values("unknown variant `a, expected `token` SECRET`"),
        "unknown variant `********`"
    );
}

#[test]
fn mask_quoted_values_keeps_each_name_list_form() {
    for tail in [
        "one of `token`, `oauth`, `none`",
        "`token` or `oauth`",
        "`token`",
    ] {
        assert_eq!(
            mask_quoted_values(&format!("unknown variant `SENTINEL`, expected {tail}")),
            format!("unknown variant `********`, expected {tail}")
        );
    }
}

#[test]
fn mask_quoted_values_keeps_a_type_description() {
    for tail in ["u16", "a string"] {
        assert_eq!(
            mask_quoted_values(&format!(
                r#"invalid type: string "SENTINEL", expected {tail}"#
            )),
            format!(r#"invalid type: string "********", expected {tail}"#)
        );
    }
}

#[test]
fn unknown_variant_round_trip_keeps_the_expected_text_but_not_the_value() {
    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Mode {
        Token,
        OAuth,
        None,
    }
    #[derive(Debug, Deserialize)]
    struct File {
        #[expect(dead_code, reason = "only the parse error is under test")]
        mode: Mode,
    }

    let text = "mode = \"SENTINEL\"\n";
    let err = toml::from_str::<File>(text).unwrap_err();
    assert_eq!(
        describe_toml_error(text, &err),
        "line 1, column 8: unknown variant `********`, expected one of `token`, `oauth`, `none`"
    );
}

#[test]
fn wrong_type_round_trip_keeps_the_expected_text_but_not_the_value() {
    #[derive(Debug, Deserialize)]
    struct File {
        #[expect(dead_code, reason = "only the parse error is under test")]
        port: u16,
    }

    let text = "port = \"abc\"\n";
    let err = toml::from_str::<File>(text).unwrap_err();
    let described = describe_toml_error(text, &err);
    assert!(!described.contains("abc"), "{described}");
    assert_eq!(
        described,
        "line 1, column 8: invalid type: string \"********\", expected u16"
    );
}

#[test]
fn backtick_injected_variant_names_the_valid_variants_but_not_the_value() {
    #[derive(Debug, Default, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Mode {
        #[default]
        Token,
        OAuth,
    }
    #[derive(Debug, Default, Deserialize)]
    struct File {
        #[serde(default)]
        #[expect(dead_code, reason = "only the parse error is under test")]
        mode: Mode,
    }

    let text = "mode = \"x`, expected SECRET\"\n";
    let err = toml::from_str::<File>(text).unwrap_err();
    let described = describe_toml_error(text, &err);
    assert!(!described.contains("SECRET"), "{described}");
    assert!(
        described.contains("expected `token` or `oauth`"),
        "{described}"
    );
}

#[test]
fn unknown_variant_error_names_the_valid_variants_but_not_the_value() {
    #[derive(Debug, Default, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Mode {
        #[default]
        Token,
        OAuth,
    }
    #[derive(Debug, Default, Deserialize)]
    struct File {
        #[serde(default)]
        #[expect(dead_code, reason = "only the parse error is under test")]
        mode: Mode,
    }

    let text = "mode = \"SENTINEL-SECRET\"\n";
    let err = toml::from_str::<File>(text).unwrap_err();
    let described = describe_toml_error(text, &err);
    assert!(!described.contains("SENTINEL"), "{described}");
    assert!(
        described.contains("expected `token` or `oauth`"),
        "{described}"
    );
}

#[test]
fn resolve_log_level_flag_beats_config_beats_default() {
    let unset = Config::default();
    let configured = Config {
        log: LogConfig {
            level: Some("debug".into()),
        },
        ..Config::default()
    };
    assert_eq!(
        unset.resolve_log_level(None, LevelFilter::INFO),
        (LevelFilter::INFO, None)
    );
    assert_eq!(
        unset.resolve_log_level(None, LevelFilter::ERROR),
        (LevelFilter::ERROR, None)
    );
    assert_eq!(
        configured.resolve_log_level(None, LevelFilter::INFO),
        (LevelFilter::DEBUG, None)
    );
    assert_eq!(
        configured.resolve_log_level(Some(LevelFilter::WARN), LevelFilter::INFO),
        (LevelFilter::WARN, None)
    );
}

#[test]
fn resolve_log_level_warns_and_falls_back_on_an_invalid_value() {
    let config = Config {
        log: LogConfig {
            level: Some("loud".into()),
        },
        ..Config::default()
    };
    let (level, warning) = config.resolve_log_level(None, LevelFilter::INFO);
    assert_eq!(level, LevelFilter::INFO);
    assert_eq!(
        warning.as_deref(),
        Some(
            "ignoring invalid log level \"loud\" (expected trace, debug, info, \
                 warn, error or off); using info"
        )
    );
}

#[test]
fn a_blank_log_level_warns_and_falls_back() {
    let config = Config {
        log: LogConfig {
            level: Some(" ".into()),
        },
        ..Config::default()
    };
    let (level, warning) = config.resolve_log_level(None, LevelFilter::INFO);
    assert_eq!(level, LevelFilter::INFO);
    assert_eq!(
        warning.as_deref(),
        Some(
            "ignoring invalid log level \" \" (expected trace, debug, info, \
                 warn, error or off); using info"
        )
    );
}

#[test]
fn settings_list_matches_committed_snapshot() {
    insta::assert_snapshot!(serde_json::to_string_pretty(local_config_settings()).unwrap());
}

#[test]
fn shared_and_undeclared_names_are_strict() {
    for (toml, setting) in [
        ("unknown='sensitive'", "unknown"),
        ("[https]\nbogus='sensitive'", "https"),
        ("[http]\nbogus='sensitive'", "http.bogus"),
        ("[log]\nlevels='sensitive'", "log.levels"),
        ("'http.ca_cert_file'='sensitive'", "http.ca_cert_file"),
    ] {
        let (_dir, path) = config_file(toml);
        let err = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap_err();
        assert!(
            matches!(&err, Error::LocalConfig(LocalConfigError::UnknownSetting { setting: name, layer: "file" }) if name == setting)
        );
        assert!(!format!("{err:?}").contains("sensitive"));
    }
}

#[test]
fn caller_declares_and_decodes_its_own_table() {
    #[derive(Deserialize)]
    struct Adapter {
        enabled: bool,
    }

    let (_dir, path) = config_file("[adapter]\nenabled=true");
    let env = MapEnv::new()
        .with("SABNZBD_UNKNOWN", "unknown")
        .with("SABNZBD_NZB_KEY", "chosen");
    let (config, (adapter, absent)) = Config::load_with_tables(
        Some(&path),
        &ConfigOverrides::default(),
        &env,
        &["adapter", "absent"],
        |tables| {
            Ok((
                tables.decode::<Adapter>("adapter")?,
                tables.decode::<Adapter>("absent")?,
            ))
        },
    )
    .unwrap();
    assert!(adapter.unwrap().enabled);
    assert!(absent.is_none());
    assert_eq!(
        config.credential.unwrap().kind(),
        crate::CredentialKind::NzbKey
    );
}

#[test]
fn extra_table_type_error_preserves_line_and_column_and_masks_value() {
    #[derive(Deserialize)]
    struct Adapter {
        enabled: bool,
    }

    let (_dir, path) = config_file("[adapter]\nenabled = 'PRIVATE'\n");
    let env = MapEnv::new().with("SABNZBD_API_KEY", "chosen");
    let err = match Config::load_with_tables(
        Some(&path),
        &ConfigOverrides::default(),
        &env,
        &["adapter"],
        |tables| tables.decode::<Adapter>("adapter"),
    ) {
        Ok((_, adapter)) => panic!(
            "expected parse error, got {:?}",
            adapter.map(|item| item.enabled)
        ),
        Err(err) => err,
    };
    assert!(
        matches!(&err, Error::LocalConfig(LocalConfigError::Parse { setting, layer: "file", .. }) if setting == "adapter"),
        "{err:?}"
    );
    let message = err.to_string();
    assert!(message.contains("line 2, column 11"), "{message}");
    assert!(!message.contains("PRIVATE"), "{message}");
}

#[test]
fn missing_credential_is_local_config_error() {
    let (_dir, path) = config_file("");
    let err = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap_err();
    assert!(matches!(
        err,
        Error::LocalConfig(LocalConfigError::NoCredential {
            layer: "default",
            ..
        })
    ));
}

#[test]
fn syntax_error_preserves_expected_equals() {
    let (_dir, path) = config_file("this is not toml");
    let err = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap_err();
    let message = err.to_string();
    assert!(message.contains("line 1, column 6"), "{message}");
    assert!(message.contains("expected `=`"), "{message}");
    assert!(!message.contains("this is not toml"), "{message}");
}

#[test]
fn nzb_secret_files_and_http_settings_record_winning_sources() {
    let (dir, path) = config_file("");
    let secret = dir.path().join("secret");
    std::fs::write(&secret, " nzb-value\n").unwrap();
    let cert = dir.path().join("ca.pem");
    let document = format!(
        "nzb_key_file={secret:?}\n[http]\nca_cert_file={cert:?}\ndanger_accept_invalid_certs=true\nconnect_timeout_secs=2"
    );
    std::fs::write(&path, document).unwrap();
    let env = MapEnv::new().with("SABNZBD_CONFIG", path.to_string_lossy());
    let config = Config::load_with_env(None, &ConfigOverrides::default(), &env).unwrap();
    assert_eq!(config.config_file.as_deref(), Some(path.as_path()));
    assert_eq!(config.layer("config_file"), ConfigLayer::Environment);
    assert_eq!(config.layer("credential"), ConfigLayer::File);
    assert_eq!(config.credential.as_ref().unwrap().expose(), "nzb-value");
    assert_eq!(config.http.ca_cert_file.as_ref(), Some(&cert));
    assert!(config.http.danger_accept_invalid_certs);
    assert_eq!(config.http.connect_timeout_secs, 2);
    assert_eq!(config.layer(CERT.file), ConfigLayer::File);
    assert_eq!(config.layer(ACCEPT.file), ConfigLayer::File);
    assert_eq!(config.layer(REQUEST.file), ConfigLayer::Default);
    let env = env
        .with("SABNZBD_NZB_KEY_FILE", secret.to_string_lossy())
        .with(CERT.environment, "another.pem")
        .with(ACCEPT.environment, "OFF");
    let overridden = Config::load_with_env(None, &ConfigOverrides::default(), &env).unwrap();
    assert_eq!(overridden.layer("credential"), ConfigLayer::EnvironmentFile);
    assert_eq!(overridden.credential.unwrap().expose(), "nzb-value");
    assert_eq!(
        overridden.http.ca_cert_file.as_deref(),
        Some(Path::new("another.pem"))
    );
    assert!(!overridden.http.danger_accept_invalid_certs);
}

#[test]
fn relative_ca_cert_file_is_loaded_from_the_config_directory() {
    let (dir, path) = config_file("api_key='local'\n[http]\nca_cert_file='ca.pem'");
    let cert_path = dir.path().join("ca.pem");
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()])
        .unwrap()
        .cert
        .pem();
    std::fs::write(&cert_path, cert).unwrap();

    let config = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap();
    assert_eq!(config.http.ca_cert_file.as_ref(), Some(&cert_path));
    assert_eq!(config.layer(CERT.file), ConfigLayer::File);
    let _builder = SabnzbdClientBuilder::try_from(config.clone()).unwrap();

    std::fs::remove_file(cert_path).unwrap();
    assert!(matches!(
        SabnzbdClientBuilder::try_from(config),
        Err(Error::LocalConfig(LocalConfigError::File {
            ref setting,
            layer: "file",
            ..
        })) if setting == CERT.file
    ));
}

#[test]
fn defaults_and_overrides_record_each_layer() {
    let (_dir, path) = config_file("api_key='local'");
    let config = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap();
    assert_eq!(config.base_url, "http://localhost:8080");
    assert_eq!(config.http.request_timeout_secs, 30);
    assert_eq!(config.http.connect_timeout_secs, 10);
    assert_eq!(config.http.ca_cert_file, None);
    assert!(!config.http.danger_accept_invalid_certs);
    assert_eq!(config.resolve_log_level(None, 3_u8), (3, None));
    for setting in local_config_settings().iter().filter(|s| !s.secret) {
        assert_eq!(
            config.sources.get(setting.file),
            Some(&ConfigLayer::Default)
        );
    }
    assert_eq!(config.layer("credential"), ConfigLayer::File);
    assert_eq!(config.layer("config_file"), ConfigLayer::Flag);
    let overrides = ConfigOverrides {
        base_url: Some("http://localhost:8081".into()),
        ..ConfigOverrides::default()
    };
    let env = MapEnv::new()
        .with("SABNZBD_LOG_LEVEL", "4")
        .with("SABNZBD_HTTP_CONNECT_TIMEOUT_SECS", "5");
    let loaded = load(&path, &overrides, &env).unwrap();
    assert_eq!(loaded.layer(BASE.file), ConfigLayer::Flag);
    assert_eq!(loaded.layer(LOG.file), ConfigLayer::Environment);
    assert_eq!(loaded.layer(CONNECT.file), ConfigLayer::Environment);
    assert_eq!(loaded.resolve_log_level(None, 3_u8), (4, None));
}

#[test]
fn typed_file_errors_identify_the_setting_location_and_hide_the_value() {
    let (_dir, path) = config_file("[http]\nconnect_timeout_secs='PRIVATE'");
    let env = MapEnv::new().with("SABNZBD_HTTP_CONNECT_TIMEOUT_SECS", "8");
    let err = load(&path, &ConfigOverrides::default(), &env).unwrap_err();
    assert!(
        matches!(&err, Error::LocalConfig(LocalConfigError::Parse { setting, layer: "file", .. }) if setting == CONNECT.file)
    );
    let text = err.to_string();
    assert!(text.contains("line 2, column"), "{text}");
    assert!(!text.contains("PRIVATE"));
}

#[test]
fn startup_settings_are_safe_before_formatting() {
    let config = Config {
        credential: Some(Credential::api_key(r#"held"key"#)),
        base_url: r#"https://user:pw@host/held"key?item=secret"#.into(),
        config_file: Some(r#"/etc/held"key.toml"#.into()),
        log: LogConfig {
            level: Some(r#"bad-held"key"#.into()),
        },
        ..Config::default()
    };
    assert_eq!(
        config.base_url_for_log(),
        "https://********@host/********?item=********"
    );
    assert_eq!(
        config.config_file_for_log().as_deref(),
        Some("/etc/********.toml")
    );
    let (level, warning) = config.resolve_log_level(None, 3_u8);
    assert_eq!(level, 3);
    assert_eq!(
        warning.as_deref(),
        Some(
            "ignoring invalid log level \"bad-********\" (expected trace, debug, info, warn, error or off); using 3"
        )
    );
}

#[test]
fn an_address_pasted_as_the_log_level_is_masked() {
    let config = Config {
        log: LogConfig {
            level: Some("http://user:sentinel@host".into()),
        },
        ..Config::default()
    };
    let shown = config
        .resolved_settings("info")
        .find(|(setting, _)| setting.file == "log.level")
        .map(|(_, value)| value.unwrap());
    assert_eq!(shown, Some("http://********@host".into()));
    assert!(!format!("{config:?}").contains("sentinel"));
}

#[test]
fn config_debug_masks_base_url_and_keeps_other_fields() {
    let overrides = ConfigOverrides {
        base_url: Some("https://user:sentinel-password@host/path?token=x".into()),
        api_key: Some(SecretString::from("flag-secret-key")),
        nzb_key: None,
    };
    let (_dir, path) = config_file("api_key='local'");
    let config = load(&path, &overrides, &MapEnv::new()).unwrap();

    let debug = format!("{config:?}");
    assert!(debug.contains(r#"base_url: "https://********@host/path?token=********""#));
    assert!(!debug.contains("sentinel-password"));
    assert!(!debug.contains("flag-secret-key"));
    assert!(!debug.contains("token=x"));
    for field in ["credential", "log", "http", "config_file", "sources"] {
        assert!(debug.contains(&format!("{field}: ")), "{field} is missing");
    }
    assert_eq!(
        format!("{overrides:?}"),
        r#"ConfigOverrides { base_url: Some("https://********@host/path?token=********"), api_key: Some("********"), nzb_key: None }"#
    );
    assert_eq!(
        format!("{:?}", ConfigOverrides::default()),
        "ConfigOverrides { base_url: None, api_key: None, nzb_key: None }"
    );
}

#[test]
fn credential_flag_overrides_beat_env_and_toml_and_reject_conflicts() {
    let (_dir, path) = config_file("api_key='file-key'");
    let env = MapEnv::new().with("SABNZBD_API_KEY", "env-key");

    let api_overrides = ConfigOverrides {
        api_key: Some(SecretString::from("flag-api")),
        ..ConfigOverrides::default()
    };
    let loaded = load(&path, &api_overrides, &env).unwrap();
    assert_eq!(loaded.credential.as_ref().unwrap().expose(), "flag-api");
    assert_eq!(loaded.layer("credential"), ConfigLayer::Flag);

    let nzb_overrides = ConfigOverrides {
        nzb_key: Some(SecretString::from("flag-nzb")),
        ..ConfigOverrides::default()
    };
    let loaded_nzb = load(&path, &nzb_overrides, &env).unwrap();
    assert_eq!(
        loaded_nzb.credential.as_ref().unwrap().kind(),
        crate::CredentialKind::NzbKey
    );
    assert_eq!(loaded_nzb.credential.as_ref().unwrap().expose(), "flag-nzb");
    assert_eq!(loaded_nzb.layer("credential"), ConfigLayer::Flag);

    let both = ConfigOverrides {
        api_key: Some(SecretString::from("a")),
        nzb_key: Some(SecretString::from("b")),
        ..ConfigOverrides::default()
    };
    assert!(matches!(
        load(&path, &both, &env).unwrap_err(),
        Error::LocalConfig(LocalConfigError::BothKeys { layer: "flag", .. })
    ));

    let blank = ConfigOverrides {
        api_key: Some(SecretString::from("   ")),
        ..ConfigOverrides::default()
    };
    assert!(matches!(
        load(&path, &blank, &env).unwrap_err(),
        Error::LocalConfig(LocalConfigError::EmptyKey { layer: "flag", .. })
    ));
}

#[test]
fn resolved_settings_mask_base_url_secrets_and_preserve_clean_urls() {
    for (base_url, expected) in [
        (
            "https://user:pw@host/path?token=x",
            "https://********@host/path?token=********",
        ),
        ("https://host/local", "https://host/********"),
        ("https://host:8443/path/", "https://host:8443/path/"),
    ] {
        let (_dir, path) = config_file(&format!("base_url='{base_url}'\napi_key='local'"));
        let config = load(&path, &ConfigOverrides::default(), &MapEnv::new()).unwrap();
        let (_, value) = config
            .resolved_settings("warn")
            .find(|(setting, _)| setting.file == BASE.file)
            .unwrap();
        assert_eq!(value.unwrap(), expected);
    }
}
