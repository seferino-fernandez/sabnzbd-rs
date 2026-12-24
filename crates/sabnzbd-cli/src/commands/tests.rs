mod readme;

use super::{CommandOutcome, ConfiguredTarget, OutputSupport, PlannedWork, finish_outcome};
use crate::{
    app::Cli,
    command_tree,
    diagnostic::{CliError, Status},
    io::Io,
    local_config,
    output::{OutputFormat, Reply},
};
use clap::FromArgMatches;
use jiff::tz::TimeZone;
use sabnzbd_core::{Call, Config, Credential, env::MapEnv};
use std::fmt::Write as _;

const NOT_OFFERED: &[(Call, &str)] = &[
    (Call::InstanceTranslate, "translates UI text for a program"),
    (
        Call::HistoryListIfChanged,
        "requires a change counter carried between calls",
    ),
];

fn commands() -> Vec<(String, clap::Command, super::Command)> {
    let tree = command_tree(&MapEnv::new());
    let mut commands = Vec::new();
    for group in tree
        .get_subcommands()
        .filter(|cmd| cmd.get_name() != "help")
    {
        let leaves = group
            .get_subcommands()
            .filter(|cmd| cmd.get_name() != "help");
        for leaf in leaves.chain((!group.has_subcommands()).then_some(group)) {
            let mut args = vec!["sabnzbd", group.get_name()];
            if group.get_name() != leaf.get_name() {
                args.push(leaf.get_name());
            }
            let method = args[1..].join("-");
            let example: &[&str] = match leaf.get_name() {
                "test" => &["--host", "news.example.com"],
                "unblock" => &["server"],
                "set" => &["misc", "history_limit", "25"],
                "reset-to-default" => &["history_limit"],
                "regenerate" => &["api-key"],
                "save-server" | "save-category" | "save-rss-feed" | "save-sorter"
                | "delete-server" | "delete-category" | "delete-rss-feed" | "delete-sorter" => {
                    &["entry"]
                }
                "completions" => &["zsh"],
                "man" => &["."],
                "files"
                | "pause-jobs"
                | "resume-jobs"
                | "stop"
                | "abort-post-processing"
                | "mark-completed" => &["job"],
                "add" => &["job.nzb"],
                "set-priority" => &["job", "high"],
                "set-category" => &["job", "--default"],
                "set-script" => &["job", "--no-script"],
                "set-post-processing-level" => &["job", "download-only"],
                "move-job" => &["job", "0"],
                "rename" => &["job", "Episode"],
                "sort" => &["name"],
                "set-speed-limit" => &["2M"],
                "set-speed-limit-percent" => &["50"],
                "move-files" => &["job", "file", "--to", "top"],
                "delete" | "retry" | "archive" => &["--all"],
                "delete-files" => &["job", "file"],
                "set-on-finish-action" => &["hibernate-machine"],
                _ => &[],
            };
            args.extend_from_slice(example);
            let matches = tree
                .clone()
                .try_get_matches_from(args)
                .expect("valid command example");
            let cli = Cli::from_arg_matches(&matches).unwrap();
            commands.push((method, leaf.clone(), cli.command));
        }
    }
    commands
}

#[test]
fn every_core_call_has_one_placement() {
    let declared: Vec<Call> = commands()
        .into_iter()
        // `status` is a top-level shortcut for `instance status`.
        .filter(|(method, _, _)| method != "status")
        .flat_map(|(_, _, command)| command.calls().iter().copied())
        .collect();
    for call in Call::ALL {
        let count = declared.iter().filter(|c| *c == call).count()
            + NOT_OFFERED
                .iter()
                .filter(|(excluded, reason)| excluded == call && !reason.is_empty())
                .count();
        assert_eq!(count, 1, "{call:?}");
    }
}

#[test]
fn single_call_commands_use_the_method_name() {
    for (method, _, command) in commands() {
        if method == "status" {
            assert_eq!(command.calls(), &[Call::InstanceStatus]);
            continue;
        }
        if let [call] = command.calls() {
            let name = format!("{call:?}");
            let mut kebab = String::new();
            for c in name.chars() {
                if c.is_uppercase() && !kebab.is_empty() {
                    kebab.push('-');
                }
                kebab.push(c.to_ascii_lowercase());
            }
            assert_eq!(method, kebab);
        }
    }
}

#[test]
fn commands_declare_equally_dangerous_calls() {
    for (method, _, command) in commands() {
        if let Some((first, rest)) = command.calls().split_first() {
            assert!(
                rest.iter()
                    .all(|call| call.is_dangerous() == first.is_dangerous()),
                "{method} mixes dangerous and non-dangerous calls"
            );
        }
    }
}

#[test]
fn yes_is_required_exactly_for_dangerous_calls() {
    for (method, clap, command) in commands() {
        let dangerous = command.calls().iter().any(|call| call.is_dangerous());
        let plan = command.plan(false);
        assert_eq!(
            plan.requires_confirmation(),
            dangerous,
            "{method}: CommandPlan confirmation mismatch"
        );
        // The examples parsed above omit --yes. A dangerous one must refuse non-interactively.
        let mut non_tty = Io::in_memory();
        let confirm_result = plan.confirm(&mut non_tty);
        assert_eq!(
            confirm_result.is_err(),
            dangerous,
            "{method}: Phase 2 confirmation mismatch"
        );
        if let Err(err) = confirm_result {
            assert_eq!(err.status_and_hint().0, Status::Usage, "{method}");
        }
        assert_eq!(
            clap.get_arguments()
                .any(|arg| arg.get_long() == Some("yes")),
            dangerous,
            "{method}: clap --yes flag mismatch"
        );
    }
}

#[test]
fn interactive_confirmation_prompts_on_tty_and_aborts_on_decline() {
    let tree = command_tree(&MapEnv::new());
    let matches = tree
        .try_get_matches_from(["sabnzbd", "instance", "shut-down"])
        .unwrap();
    let cli = Cli::from_arg_matches(&matches).unwrap();
    let plan = cli.command.plan(true);

    let mut accept_io = Io::in_memory()
        .with_stdin_tty(true)
        .with_stderr_tty(true)
        .with_stdin(b"y\n".to_vec());
    plan.confirm(&mut accept_io).unwrap();
    assert!(
        accept_io
            .stderr_text()
            .contains("Proceed to shut down the instance? [y/N] "),
        "{}",
        accept_io.stderr_text()
    );

    let mut decline_io = Io::in_memory()
        .with_stdin_tty(true)
        .with_stderr_tty(true)
        .with_stdin(b"n\n".to_vec());
    let declined = plan.confirm(&mut decline_io).unwrap_err();
    assert_eq!(declined.status_and_hint().0, Status::Failure);
    assert_eq!(declined.to_string(), "aborted");

    let mut eof_io = Io::in_memory().with_stdin_tty(true).with_stderr_tty(true);
    let eof = plan.confirm(&mut eof_io).unwrap_err();
    assert_eq!(eof.status_and_hint().0, Status::Failure);
}

#[test]
fn clap_tree_contract() {
    fn describe(command: &clap::Command, path: &str, out: &mut String) {
        writeln!(out, "{path}").unwrap();
        for arg in command.get_arguments() {
            let choices: Vec<_> = arg
                .get_possible_values()
                .into_iter()
                .map(|v| v.get_name().to_owned())
                .collect();
            writeln!(out, "  {} long={:?} short={:?} position={:?} required={} choices={choices:?} default={:?}",
                arg.get_id(), arg.get_long(), arg.get_short(), arg.get_index(), arg.is_required_set(), arg.get_default_values()).unwrap();
        }
        for sub in command.get_subcommands() {
            describe(sub, &format!("{path} {}", sub.get_name()), out);
        }
    }
    let mut tree = command_tree(&MapEnv::new());
    tree.build();
    let mut description = String::new();
    describe(&tree, tree.get_name(), &mut description);
    insta::assert_snapshot!(description);
}

#[test]
fn parsed_verbosity_selects_each_level() {
    use tracing_subscriber::filter::LevelFilter;
    for (flags, expected) in [
        ("", LevelFilter::ERROR),
        ("-v", LevelFilter::WARN),
        ("-vv", LevelFilter::INFO),
        ("-vvv", LevelFilter::DEBUG),
        ("-vvvv", LevelFilter::TRACE),
        ("-q", LevelFilter::OFF),
    ] {
        let mut args = vec!["sabnzbd", "version"];
        if !flags.is_empty() {
            args.push(flags);
        }
        let matches = command_tree(&MapEnv::new())
            .try_get_matches_from(args)
            .unwrap();
        assert_eq!(
            Cli::from_arg_matches(&matches)
                .unwrap()
                .verbosity
                .tracing_level_filter(),
            expected
        );
    }
}

#[test]
fn output_support_phase_2_validation_matches_declared_capability() {
    let mut rows_methods = Vec::new();
    for (method, _, command) in commands() {
        let plan = command.plan(false);
        match plan.output_support() {
            OutputSupport::TextOnly => {
                assert!(plan.validate(OutputFormat::Table).is_ok(), "{method}");
                assert_eq!(
                    plan.validate(OutputFormat::Json)
                        .unwrap_err()
                        .status_and_hint()
                        .0,
                    Status::Usage,
                    "{method}"
                );
                assert_eq!(
                    plan.validate(OutputFormat::Csv)
                        .unwrap_err()
                        .status_and_hint()
                        .0,
                    Status::Usage,
                    "{method}"
                );
            }
            OutputSupport::Object => {
                let csv_err = plan.validate(OutputFormat::Csv).unwrap_err();
                assert_eq!(csv_err.status_and_hint().0, Status::Usage, "{method}");
                assert!(
                    csv_err.to_string().contains("--output csv"),
                    "{method}: expected CSV rejection, got {csv_err}"
                );
            }
            OutputSupport::Rows => {
                rows_methods.push(method.clone());
                assert!(plan.validate(OutputFormat::Table).is_ok(), "{method}");
                assert!(plan.validate(OutputFormat::Json).is_ok(), "{method}");
                assert!(plan.validate(OutputFormat::Csv).is_ok(), "{method}");
            }
        }
    }
    rows_methods.sort();
    assert_eq!(
        rows_methods,
        vec![
            "history-list",
            "instance-categories",
            "instance-config-get",
            "instance-scripts",
            "instance-warnings",
            "local-config-show",
            "queue-files",
            "queue-list",
            "servers-statistics",
        ]
    );
}

const PARITY_CASES: &[(&[&str], Option<&str>, bool)] = &[
    // All 9 OutputSupport::Rows commands -> Reply::Listing (supports CSV).
    (&["sabnzbd", "local-config", "show"], None, true),
    (
        &["sabnzbd", "queue", "list"],
        Some("00-fresh/03-queue-empty.json"),
        true,
    ),
    (
        &[
            "sabnzbd",
            "queue",
            "files",
            "745397fa-4954-4481-aa0e-970db15ed158",
        ],
        Some("35-files/01-get-files-partway.json"),
        true,
    ),
    (
        &["sabnzbd", "history", "list"],
        Some("00-fresh/04-history-empty.json"),
        true,
    ),
    (
        &["sabnzbd", "instance", "warnings"],
        Some("00-fresh/09-warnings.json"),
        true,
    ),
    (
        &["sabnzbd", "instance", "categories"],
        Some("00-fresh/10-get-cats.json"),
        true,
    ),
    (
        &["sabnzbd", "instance", "scripts"],
        Some("00-fresh/11-get-scripts.json"),
        true,
    ),
    (
        &["sabnzbd", "servers", "statistics"],
        Some("00-fresh/08-server-stats.json"),
        true,
    ),
    (
        &["sabnzbd", "instance-config", "get"],
        Some("00-fresh/12-get-config.json"),
        true,
    ),
    // Representative OutputSupport::Object commands covering all 5 non-Listing Reply variants.
    (
        &["sabnzbd", "version"],
        Some("00-fresh/01-version.json"),
        false,
    ),
    (
        &["sabnzbd", "queue", "pause"],
        Some("90-config-locked/13-pause.json"),
        false,
    ),
    (
        &["sabnzbd", "instance", "status", "--skip-dashboard"],
        Some("00-fresh/06-status-skip-dashboard.json"),
        false,
    ),
    (
        &["sabnzbd", "servers", "test", "--host", "news.example.com"],
        Some("60-config/60-test-server.json"),
        false,
    ),
    (
        &[
            "sabnzbd",
            "instance-config",
            "regenerate",
            "api-key",
            "--yes",
        ],
        Some("60-config/70-set-apikey.json"),
        false,
    ),
    (
        &[
            "sabnzbd",
            "instance-config",
            "regenerate",
            "certificates",
            "--yes",
        ],
        Some("60-config/67-regenerate-certs.json"),
        false,
    ),
];

#[tokio::test]
async fn command_plan_output_support_matches_reply_csv_capability() {
    let tree = command_tree(&MapEnv::new());
    for &(argv, capture, expected_rows) in PARITY_CASES {
        let matches = tree.clone().try_get_matches_from(argv).unwrap();
        let cli = Cli::from_arg_matches(&matches).unwrap();
        let plan = cli.command.plan(false);
        let declared_rows = plan.output_support() == OutputSupport::Rows;
        assert_eq!(declared_rows, expected_rows, "{argv:?}");

        let PlannedWork::Configured(configured) = plan.into_work() else {
            panic!("{argv:?} should be a configured plan");
        };
        let mut io = Io::in_memory();
        let outcome = match configured.target {
            ConfiguredTarget::LocalConfigShow => {
                let mut config = Config::default();
                config.credential = Some(Credential::api_key("test"));
                local_config::show(&config, None, OutputFormat::Table).unwrap()
            }
            ConfiguredTarget::Instance(instance_plan) => {
                let (_server, client) = crate::capture_client(capture.unwrap()).await.unwrap();
                let prepared = instance_plan.prepare(&mut io).unwrap();
                prepared
                    .run(&client, &TimeZone::UTC, OutputFormat::Table)
                    .await
                    .unwrap()
            }
        };
        assert_eq!(
            outcome.reply.supports_csv(),
            declared_rows,
            "{argv:?}: CommandPlan OutputSupport and Reply::supports_csv() diverged"
        );
    }
}

#[test]
fn finish_outcome_preserves_stdout_stderr_and_exit_codes() {
    let mut notice_io = Io::in_memory();
    let notice_status = finish_outcome(
        CommandOutcome::ok(Reply::accepted("done.")).with_notice(Some("paging notice".into())),
        OutputFormat::Table,
        &mut notice_io,
    )
    .unwrap();
    assert_eq!(notice_status, Status::Success);
    assert_eq!(notice_io.stdout_text(), "done.\n");
    assert_eq!(notice_io.stderr_text(), "paging notice\n");

    let mut failed_io = Io::in_memory();
    let failed_status = finish_outcome(
        CommandOutcome::ok(Reply::accepted("failed.")).with_status(Status::CheckFailed),
        OutputFormat::Table,
        &mut failed_io,
    )
    .unwrap();
    assert_eq!(failed_status, Status::CheckFailed);
    assert_eq!(failed_io.stdout_text(), "failed.\n");
    assert_eq!(failed_io.stderr_text(), "");

    let mut partial_io = Io::in_memory();
    let partial_status = finish_outcome(
        CommandOutcome::ok(Reply::accepted("partial."))
            .with_trailing_error(Some(CliError::not_found("missing id"))),
        OutputFormat::Table,
        &mut partial_io,
    )
    .unwrap();
    assert_eq!(partial_status, Status::Failure);
    assert_eq!(partial_io.stdout_text(), "partial.\n");
    assert_eq!(partial_io.stderr_text(), "sabnzbd: missing id\n");
}
