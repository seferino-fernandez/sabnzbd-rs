use jiff::{SignedDuration, civil::Date};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, num::NonZeroU32};

/// Transfer totals for the instance and for each configured server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "server_stats")]
pub struct ServerStatistics {
    /// All-time traffic, exact to the byte.
    pub total_bytes: u64,
    /// Traffic this month, exact to the byte.
    pub month_bytes: u64,
    /// Traffic this week, exact to the byte.
    pub week_bytes: u64,
    /// Traffic today, exact to the byte.
    pub day_bytes: u64,
    /// Statistics keyed by server configuration name, in name order.
    pub servers: BTreeMap<String, ServerStatistic>,
}

impl ServerStatistics {
    /// Keeps only daily entries within the inclusive `days`-day calendar window
    /// ending on the newest date present in any server's daily maps.
    ///
    /// Leaves totals unchanged, and does nothing when every daily map is empty.
    pub fn retain_recent_days(&mut self, days: NonZeroU32) {
        let Some(newest_day) = self.newest_day() else {
            return;
        };
        let preceding_days = i64::from(days.get().saturating_sub(1));
        let first_day = newest_day.saturating_sub(SignedDuration::from_hours(
            preceding_days.saturating_mul(24),
        ));
        for server in self.servers.values_mut() {
            server.daily_bytes.retain(|&date, _| date >= first_day);
            server.articles_tried.retain(|&date, _| date >= first_day);
            server.articles_failed.retain(|&date, _| date >= first_day);
        }
    }

    fn newest_day(&self) -> Option<Date> {
        self.servers
            .values()
            .flat_map(|server| {
                [
                    server.daily_bytes.keys().next_back(),
                    server.articles_tried.keys().next_back(),
                    server.articles_failed.keys().next_back(),
                ]
                .into_iter()
                .flatten()
            })
            .copied()
            .max()
    }
}

/// Traffic and article counts for one configured server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct ServerStatistic {
    /// All-time traffic, exact to the byte.
    pub total_bytes: u64,
    /// Traffic this month, exact to the byte.
    pub month_bytes: u64,
    /// Traffic this week, exact to the byte.
    pub week_bytes: u64,
    /// Traffic today, exact to the byte.
    pub day_bytes: u64,
    /// Traffic by day, exact to the byte.
    #[cfg_attr(
        feature = "schema",
        schemars(with = "BTreeMap<crate::decode::Date, u64>")
    )]
    pub daily_bytes: BTreeMap<Date, u64>,
    /// Article attempts by day.
    #[cfg_attr(
        feature = "schema",
        schemars(with = "BTreeMap<crate::decode::Date, u32>")
    )]
    pub articles_tried: BTreeMap<Date, u32>,
    /// Failed articles by day.
    #[cfg_attr(
        feature = "schema",
        schemars(with = "BTreeMap<crate::decode::Date, u32>")
    )]
    pub articles_failed: BTreeMap<Date, u32>,
}

/// The result of a test or backup the instance performed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct Outcome {
    /// Whether the operation succeeded.
    #[doc(alias = "result")]
    pub passed: bool,
    /// The instance's explanation or backup path.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub message: Option<String>,
}

/// How strictly the instance verifies a Server's TLS certificate.
///
/// A value named in a later release stops decoding to `Unrecognized`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(
        with = "String",
        description = "Known values: disabled, minimal, medium, strict."
    )
)]
#[serde(rename_all = "snake_case", from = "String")]
#[non_exhaustive]
pub enum CertificateVerification {
    /// Disable certificate verification.
    Disabled,
    /// Verify the certificate chain without checking the hostname.
    Minimal,
    /// Verify the chain and hostname with relaxed X.509 checks.
    Medium,
    /// Verify the chain and hostname with strict X.509 checks.
    Strict,
    /// Certificate verification level the toolkit does not recognize.
    #[serde(untagged)]
    Unrecognized(String),
}

impl From<String> for CertificateVerification {
    fn from(value: String) -> Self {
        if value.eq_ignore_ascii_case("disabled") {
            Self::Disabled
        } else if value.eq_ignore_ascii_case("minimal") {
            Self::Minimal
        } else if value.eq_ignore_ascii_case("medium") {
            Self::Medium
        } else if value.eq_ignore_ascii_case("strict") {
            Self::Strict
        } else {
            Self::Unrecognized(value)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_verification_is_read_in_any_case_and_a_new_one_is_kept() {
        use CertificateVerification::{Disabled, Medium, Minimal, Strict, Unrecognized};
        for (sent, expected, json) in [
            ("DISABLED", Disabled, "disabled"),
            ("Minimal", Minimal, "minimal"),
            ("medium", Medium, "medium"),
            ("sTrIcT", Strict, "strict"),
            ("Future", Unrecognized("Future".into()), "Future"),
        ] {
            let read: CertificateVerification = serde_json::from_value(sent.into()).unwrap();
            assert_eq!(read, expected);
            assert_eq!(serde_json::to_value(read).unwrap(), json);
        }
    }

    fn day(year: i16, month: i8, day: i8) -> Date {
        Date::new(year, month, day).expect("valid test date")
    }

    fn empty_server(total_bytes: u64) -> ServerStatistic {
        ServerStatistic {
            total_bytes,
            month_bytes: 20,
            week_bytes: 10,
            day_bytes: 5,
            daily_bytes: BTreeMap::new(),
            articles_tried: BTreeMap::new(),
            articles_failed: BTreeMap::new(),
        }
    }

    #[test]
    fn retain_recent_days_anchors_to_the_newest_day_across_all_servers_and_maps() {
        let mut primary = empty_server(1000);
        primary.daily_bytes = BTreeMap::from([
            (day(2026, 3, 30), 10),
            (day(2026, 3, 31), 20),
            (day(2026, 4, 1), 30),
        ]);
        primary.articles_tried = BTreeMap::from([(day(2026, 3, 30), 1), (day(2026, 4, 1), 2)]);
        primary.articles_failed = BTreeMap::from([(day(2026, 3, 30), 1)]);

        let mut backup = empty_server(500);
        backup.daily_bytes = BTreeMap::from([(day(2026, 3, 25), 99)]);
        backup.articles_failed = BTreeMap::from([(day(2026, 4, 2), 4)]);

        let mut stats = ServerStatistics {
            total_bytes: 1500,
            month_bytes: 40,
            week_bytes: 20,
            day_bytes: 10,
            servers: BTreeMap::from([
                ("primary".to_owned(), primary),
                ("backup".to_owned(), backup),
            ]),
        };

        stats.retain_recent_days(NonZeroU32::new(3).expect("non-zero"));

        assert_eq!(stats.total_bytes, 1500);
        let retained_primary = &stats.servers["primary"];
        assert_eq!(
            retained_primary.daily_bytes,
            BTreeMap::from([(day(2026, 3, 31), 20), (day(2026, 4, 1), 30)])
        );
        assert_eq!(
            retained_primary.articles_tried,
            BTreeMap::from([(day(2026, 4, 1), 2)])
        );
        assert!(retained_primary.articles_failed.is_empty());

        let retained_backup = &stats.servers["backup"];
        assert!(retained_backup.daily_bytes.is_empty());
        assert_eq!(
            retained_backup.articles_failed,
            BTreeMap::from([(day(2026, 4, 2), 4)])
        );
    }

    #[test]
    fn retain_recent_days_one_keeps_only_the_newest_day() {
        let mut server = empty_server(100);
        server.daily_bytes = BTreeMap::from([(day(2026, 4, 1), 10), (day(2026, 4, 2), 20)]);
        server.articles_tried = BTreeMap::from([(day(2026, 4, 1), 1), (day(2026, 4, 2), 2)]);

        let mut stats = ServerStatistics {
            total_bytes: 100,
            month_bytes: 20,
            week_bytes: 10,
            day_bytes: 5,
            servers: BTreeMap::from([("primary".to_owned(), server)]),
        };

        stats.retain_recent_days(NonZeroU32::MIN);

        let retained = &stats.servers["primary"];
        assert_eq!(
            retained.daily_bytes,
            BTreeMap::from([(day(2026, 4, 2), 20)])
        );
        assert_eq!(
            retained.articles_tried,
            BTreeMap::from([(day(2026, 4, 2), 2)])
        );
    }

    #[test]
    fn retain_recent_days_with_max_window_saturates_and_keeps_all_entries() {
        let mut server = empty_server(100);
        server.daily_bytes = BTreeMap::from([(day(1970, 1, 1), 1), (day(2026, 4, 2), 2)]);

        let mut stats = ServerStatistics {
            total_bytes: 100,
            month_bytes: 20,
            week_bytes: 10,
            day_bytes: 5,
            servers: BTreeMap::from([("primary".to_owned(), server)]),
        };

        stats.retain_recent_days(NonZeroU32::MAX);

        assert_eq!(stats.servers["primary"].daily_bytes.len(), 2);
    }

    #[test]
    fn retain_recent_days_is_a_noop_when_all_daily_maps_are_empty() {
        let mut stats = ServerStatistics {
            total_bytes: 100,
            month_bytes: 20,
            week_bytes: 10,
            day_bytes: 5,
            servers: BTreeMap::from([("idle".to_owned(), empty_server(100))]),
        };
        let before = stats.clone();

        stats.retain_recent_days(NonZeroU32::new(7).expect("non-zero"));

        assert_eq!(stats, before);
    }
}
