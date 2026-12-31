//! Domain values available to command-line callers.
#![cfg(feature = "clap")]

use clap::ValueEnum;
use sabnzbd_core::{
    QueueSortKey, SortDirection,
    input::{
        CertificateVerification, HistoryJobStatus, OnFinishAction, PostProcessingLevel, Priority,
    },
};
use std::fmt::Debug;

fn check_values<T: ValueEnum + Debug + PartialEq>(expected: &[(&str, T)]) {
    let variants = T::value_variants();
    assert_eq!(variants.len(), expected.len());
    for (name, value) in expected {
        assert!(variants.contains(value));
        assert_eq!(
            value
                .to_possible_value()
                .as_ref()
                .map(clap::builder::PossibleValue::get_name),
            Some(*name)
        );
        assert_eq!(T::from_str(name, false).as_ref(), Ok(value));
    }
}

#[test]
fn clap_only_offers_sendable_kebab_case_values() {
    fn check_input_enum<T: ValueEnum + Debug + PartialEq>(expected: &[(&str, T)]) {
        check_values(expected);
        T::from_str("unrecognized", false).unwrap_err();
    }

    check_input_enum(&[
        ("low", Priority::Low),
        ("normal", Priority::Normal),
        ("high", Priority::High),
        ("force", Priority::Force),
    ]);
    check_input_enum(&[
        ("disabled", CertificateVerification::Disabled),
        ("minimal", CertificateVerification::Minimal),
        ("medium", CertificateVerification::Medium),
        ("strict", CertificateVerification::Strict),
    ]);
    Priority::from_str("repair", false).unwrap_err();
    check_input_enum(&[
        ("completed", HistoryJobStatus::Completed),
        ("failed", HistoryJobStatus::Failed),
        ("waiting", HistoryJobStatus::Waiting),
        ("quick-check", HistoryJobStatus::QuickCheck),
        ("verifying", HistoryJobStatus::Verifying),
        ("repairing", HistoryJobStatus::Repairing),
        ("fetching", HistoryJobStatus::Fetching),
        ("extracting", HistoryJobStatus::Extracting),
        ("moving", HistoryJobStatus::Moving),
        ("running", HistoryJobStatus::Running),
    ]);
    check_input_enum(&[
        ("download-only", PostProcessingLevel::DownloadOnly),
        ("repair", PostProcessingLevel::Repair),
        ("unpack", PostProcessingLevel::Unpack),
        ("delete", PostProcessingLevel::Delete),
    ]);
    check_input_enum(&[
        ("shut-down-instance", OnFinishAction::ShutDownInstance),
        ("shut-down-machine", OnFinishAction::ShutDownMachine),
        ("hibernate-machine", OnFinishAction::HibernateMachine),
        ("standby-machine", OnFinishAction::StandbyMachine),
    ]);
}

#[test]
fn clap_offers_config_sections_and_sorter_job_types() {
    use sabnzbd_core::{Section, input::SorterJobType};
    check_values(&[
        ("misc", Section::Misc),
        ("logging", Section::Logging),
        ("ncenter", Section::Ncenter),
        ("acenter", Section::Acenter),
        ("ntfosd", Section::Ntfosd),
        ("prowl", Section::Prowl),
        ("pushover", Section::Pushover),
        ("pushbullet", Section::Pushbullet),
        ("apprise", Section::Apprise),
        ("nscript", Section::Nscript),
        ("servers", Section::Servers),
        ("categories", Section::Categories),
        ("rss", Section::Rss),
        ("sorters", Section::Sorters),
        ("indexers", Section::Indexers),
    ]);
    check_values(&[
        ("all", SorterJobType::All),
        ("tv", SorterJobType::Tv),
        ("date", SorterJobType::Date),
        ("movie", SorterJobType::Movie),
        ("unknown", SorterJobType::Unknown),
    ]);
}

#[test]
fn clap_offers_all_queue_sort_keys_and_directions() {
    check_values(&[
        ("name", QueueSortKey::Name),
        ("size", QueueSortKey::Size),
        ("age", QueueSortKey::Age),
        ("percentage-remaining", QueueSortKey::PercentageRemaining),
        ("remaining-size", QueueSortKey::RemainingSize),
    ]);
    check_values(&[
        ("ascending", SortDirection::Ascending),
        ("descending", SortDirection::Descending),
    ]);
}
