use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Class {
    Read,
    Write,
    Dangerous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AuthPolicy {
    None,
    Key,
    ApiKey,
    ApiOrNzbKey,
}

impl AuthPolicy {
    pub(crate) const fn field(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Key => Some("key"),
            Self::ApiKey | Self::ApiOrNzbKey => Some("apikey"),
        }
    }

    pub(crate) const fn allows_nzb_key(self) -> bool {
        match self {
            Self::None | Self::Key | Self::ApiOrNzbKey => true,
            Self::ApiKey => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct WireRoute {
    pub(crate) mode: &'static str,
    pub(crate) action: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct CallSpec {
    route: WireRoute,
    label: &'static str,
    class: Class,
    auth: AuthPolicy,
}

macro_rules! wire_route {
    ($mode:literal / $action:literal) => {
        WireRoute {
            mode: $mode,
            action: Some($action),
        }
    };
    ($mode:literal) => {
        WireRoute {
            mode: $mode,
            action: None,
        }
    };
}

macro_rules! wire_label {
    ($mode:literal / $action:literal) => {
        concat!($mode, "/", $action)
    };
    ($mode:literal) => {
        $mode
    };
}

macro_rules! define_calls {
    ($(
        $(#[$attr:meta])*
        $variant:ident => $mode:literal $(/ $action:literal)?, $class:ident, $auth:ident;
    )*) => {
        /// An operation offered by the `SABnzbd` client.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        #[non_exhaustive]
        #[doc(alias = "mode")]
        pub enum Call {
            $($(#[$attr])* $variant,)*
        }

        impl Call {
            /// All operations supported by this build.
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            const fn spec(self) -> CallSpec {
                match self {
                    $(
                        Self::$variant => CallSpec {
                            route: wire_route!($mode $(/ $action)?),
                            label: wire_label!($mode $(/ $action)?),
                            class: Class::$class,
                            auth: AuthPolicy::$auth,
                        },
                    )*
                }
            }
        }
    };
}

define_calls! {
    /// Reads the instance version.
    Version => "version", Read, None;
    /// Asks the instance to classify the held credential.
    CheckCredential => "auth", Read, Key;

    /// Lists the queue.
    QueueList => "queue", Read, ApiKey;
    /// Queues a URL for the instance to fetch.
    QueueAddUrl => "addurl", Write, ApiOrNzbKey;
    /// Uploads an NZB or an archive of NZBs.
    QueueAddUpload => "addfile", Write, ApiOrNzbKey;
    /// Adds an NZB from the instance's filesystem.
    QueueAddPath => "addlocalfile", Write, ApiOrNzbKey;
    /// Pauses the queue.
    QueuePause => "pause", Write, ApiKey;
    /// Resumes the queue.
    QueueResume => "resume", Write, ApiKey;
    /// Pauses the queue for a fixed duration.
    QueuePauseFor => "config" / "set_pause", Write, ApiKey;
    /// Sets the download speed limit.
    QueueSetSpeedLimit => "config" / "speedlimit", Write, ApiKey;
    /// Sets the download speed limit as a percentage.
    QueueSetSpeedLimitPercent => "config" / "speedlimit", Write, ApiKey;
    /// Clears the download speed limit.
    QueueClearSpeedLimit => "config" / "speedlimit", Write, ApiKey;
    /// Sorts the queue.
    QueueSort => "queue" / "sort", Write, ApiKey;
    /// Schedules an action for when the queue empties.
    QueueSetOnFinishAction => "queue" / "change_complete_action", Dangerous, ApiKey;
    /// Clears the scheduled queue finish action.
    QueueClearOnFinishAction => "queue" / "change_complete_action", Write, ApiKey;
    /// Pauses selected queue jobs.
    QueuePauseJobs => "queue" / "pause", Write, ApiKey;
    /// Resumes selected queue jobs.
    QueueResumeJobs => "queue" / "resume", Write, ApiKey;
    /// Changes the priority of one queue job.
    QueueSetPriority => "queue" / "priority", Write, ApiKey;
    /// Stops downloading one queue job.
    QueueStop => "queue" / "priority", Write, ApiKey;
    /// Moves one queue job.
    QueueMoveJob => "switch", Write, ApiKey;
    /// Renames one queue job.
    QueueRename => "queue" / "rename", Write, ApiKey;
    /// Changes the category of one queue job.
    QueueSetCategory => "change_cat", Write, ApiKey;
    /// Changes the script of one queue job.
    QueueSetScript => "change_script", Write, ApiKey;
    /// Changes the post-processing level of one queue job.
    QueueSetPostProcessingLevel => "change_opts", Write, ApiKey;
    /// Deletes selected queue jobs.
    QueueDelete => "queue" / "delete", Dangerous, ApiKey;
    /// Deletes all matching queue jobs and their files.
    QueueDeleteAll => "queue" / "purge", Dangerous, ApiKey;
    /// Lists the files of a queue job.
    QueueFiles => "get_files", Read, ApiKey;
    /// Deletes selected files of a queue job.
    QueueDeleteFiles => "queue" / "delete_nzf", Dangerous, ApiKey;
    /// Reorders selected files of a queue job.
    QueueMoveFiles => "move_nzf_bulk", Write, ApiKey;

    /// Lists history or the archive.
    HistoryList => "history", Read, ApiKey;
    /// Lists history or the archive when the counter has changed.
    HistoryListIfChanged => "history", Read, ApiKey;
    /// Reads what a history job's script printed.
    HistoryScriptLog => "scriptlog", Read, ApiKey;
    /// Deletes selected history jobs.
    HistoryDelete => "history" / "delete", Dangerous, ApiKey;
    /// Deletes matching history jobs.
    HistoryDeleteAll => "history" / "delete", Dangerous, ApiKey;
    /// Archives selected history jobs.
    HistoryArchive => "history" / "delete", Dangerous, ApiKey;
    /// Archives matching history jobs.
    HistoryArchiveAll => "history" / "delete", Dangerous, ApiKey;
    /// Marks selected history jobs as completed.
    HistoryMarkCompleted => "history" / "mark_as_completed", Dangerous, ApiKey;
    /// Retries one history job.
    HistoryRetry => "retry", Write, ApiKey;
    /// Retries all eligible history jobs.
    HistoryRetryAll => "retry_all", Write, ApiKey;
    /// Aborts post-processing for one job.
    HistoryAbortPostProcessing => "cancel_pp", Write, ApiKey;

    /// Reads the instance status.
    InstanceStatus => "status", Read, ApiKey;
    /// Runs the instance's performance test.
    InstanceTestPerformance => "status", Write, ApiKey;
    /// Lists the warnings the instance has logged.
    InstanceWarnings => "warnings", Read, ApiKey;
    /// Clears the instance's warnings.
    InstanceClearWarnings => "warnings" / "clear", Write, ApiKey;
    /// Reads the instance log.
    InstanceLog => "showlog", Read, ApiKey;
    /// Lists the instance's categories.
    InstanceCategories => "get_cats", Read, ApiKey;
    /// Lists the instance's scripts.
    InstanceScripts => "get_scripts", Read, ApiKey;
    /// Translates text into the instance's language.
    InstanceTranslate => "translate", Read, ApiKey;
    /// Pauses post-processing.
    InstancePausePostProcessing => "pause_pp", Write, ApiKey;
    /// Resumes post-processing.
    InstanceResumePostProcessing => "resume_pp", Write, ApiKey;
    /// Reads the configured RSS feeds now.
    InstanceReadRssFeeds => "rss_now", Write, ApiKey;
    /// Scans the watched folder now.
    InstanceScanWatchedFolder => "watched_now", Write, ApiKey;
    /// Resets the download quota.
    InstanceResetQuota => "reset_quota", Write, ApiKey;
    /// Shuts down the instance.
    InstanceShutDown => "shutdown", Dangerous, ApiKey;
    /// Restarts the instance.
    InstanceRestart => "restart", Dangerous, ApiKey;
    /// Restarts the instance and repairs its queue.
    InstanceRestartAndRepairQueue => "restart_repair", Dangerous, ApiKey;

    /// Reads the instance configuration.
    InstanceConfigGet => "get_config", Read, ApiKey;
    /// Changes a flat instance setting.
    InstanceConfigSet => "set_config", Dangerous, ApiKey;
    /// Saves a server.
    InstanceConfigSaveServer => "set_config", Dangerous, ApiKey;
    /// Saves a category.
    InstanceConfigSaveCategory => "set_config", Dangerous, ApiKey;
    /// Saves an RSS feed.
    InstanceConfigSaveRssFeed => "set_config", Dangerous, ApiKey;
    /// Saves a sorter.
    InstanceConfigSaveSorter => "set_config", Dangerous, ApiKey;
    /// Saves an indexer.
    InstanceConfigSaveIndexer => "set_config", Dangerous, ApiKey;
    /// Deletes a server.
    InstanceConfigDeleteServer => "del_config", Dangerous, ApiKey;
    /// Deletes a category.
    InstanceConfigDeleteCategory => "del_config", Dangerous, ApiKey;
    /// Deletes an RSS feed.
    InstanceConfigDeleteRssFeed => "del_config", Dangerous, ApiKey;
    /// Deletes a sorter.
    InstanceConfigDeleteSorter => "del_config", Dangerous, ApiKey;
    /// Deletes an indexer.
    InstanceConfigDeleteIndexer => "del_config", Dangerous, ApiKey;
    /// Restores selected settings to their defaults.
    InstanceConfigResetToDefault => "set_config_default", Dangerous, ApiKey;
    /// Replaces the instance's API key.
    InstanceConfigRegenerateApiKey => "config" / "set_apikey", Dangerous, ApiKey;
    /// Replaces the instance's NZB key.
    InstanceConfigRegenerateNzbKey => "config" / "set_nzbkey", Dangerous, ApiKey;
    /// Regenerates the instance's HTTPS certificates.
    InstanceConfigRegenerateCertificates => "config" / "regenerate_certs", Dangerous, ApiKey;
    /// Backs up the instance configuration.
    InstanceConfigCreateBackup => "config" / "create_backup", Write, ApiKey;
    /// Deletes the instance's log files.
    InstanceConfigDeleteLogs => "config" / "purge_log_files", Write, ApiKey;

    /// Reads transfer statistics by server.
    ServersStatistics => "server_stats", Read, ApiKey;
    /// Tests a server connection.
    ServersTest => "config" / "test_server", Read, ApiKey;
    /// Unblocks a server.
    ServersUnblock => "status" / "unblock_server", Write, ApiKey;
    /// Disconnects the instance from its servers.
    ServersDisconnect => "disconnect", Write, ApiKey;

    /// Searches the enabled indexers.
    IndexersSearch => "nzbsearch", Read, ApiKey;
    /// Lists the categories a search can be limited to.
    IndexersCategories => "nzbsearch" / "caps", Read, ApiKey;
    /// Tests an indexer.
    IndexersTest => "config" / "test_indexer", Read, ApiKey;

    /// Deletes one orphaned job folder.
    OrphanedJobsDelete => "status" / "delete_orphan", Dangerous, ApiKey;
    /// Deletes all orphaned job folders.
    OrphanedJobsDeleteAll => "status" / "delete_all_orphan", Dangerous, ApiKey;
    /// Retries one orphaned job.
    OrphanedJobsRetry => "status" / "add_orphan", Write, ApiKey;
    /// Retries all orphaned jobs.
    OrphanedJobsRetryAll => "status" / "add_all_orphan", Write, ApiKey;
}

impl Call {
    pub(crate) const fn wire_route(self) -> WireRoute {
        self.spec().route
    }

    pub(crate) const fn auth(self) -> AuthPolicy {
        self.spec().auth
    }

    /// Returns whether the call leaves the instance unchanged.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::Call;
    ///
    /// assert!(Call::QueueList.is_read());
    /// assert!(!Call::QueuePause.is_read());
    /// assert!(Call::QueueDelete.is_dangerous());
    /// assert!(Call::QueueAddUrl.allows_nzb_key());
    /// ```
    pub const fn is_read(self) -> bool {
        matches!(self.spec().class, Class::Read)
    }

    /// Returns whether the call can take something away that no other call restores.
    ///
    /// That covers a job, a job's files, a history record, part of the instance config, the
    /// running instance, or a working credential.
    pub const fn is_dangerous(self) -> bool {
        matches!(self.spec().class, Class::Dangerous)
    }

    /// Returns whether a client holding an NZB key may send this call.
    pub const fn allows_nzb_key(self) -> bool {
        self.spec().auth.allows_nzb_key()
    }

    /// Returns the wire mode, qualified by its action when applicable.
    pub const fn label(self) -> &'static str {
        self.spec().label
    }
}

impl fmt::Display for Call {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::{AuthPolicy, Call};

    #[test]
    fn every_call_has_consistent_route_and_label() {
        for &call in Call::ALL {
            let route = call.wire_route();
            assert!(!route.mode.is_empty(), "{call:?} mode must be non-empty");
            assert!(
                !route.mode.contains('/'),
                "{call:?} mode must not contain '/'"
            );
            let expected_label = match route.action {
                Some(action) => {
                    assert!(!action.is_empty(), "{call:?} action must be non-empty");
                    assert!(
                        !action.contains('/'),
                        "{call:?} action must not contain '/'"
                    );
                    format!("{}/{action}", route.mode)
                }
                None => route.mode.to_owned(),
            };
            assert_eq!(call.label(), expected_label, "{call:?}");
            assert_eq!(call.to_string(), expected_label, "{call:?}");
            assert!(
                !(call.is_read() && call.is_dangerous()),
                "{call:?} cannot be both read and dangerous"
            );
        }
    }

    #[test]
    fn auth_policy_matches_nzb_key_and_credential_field() {
        for &call in Call::ALL {
            let expected = if call == Call::Version {
                (AuthPolicy::None, None, true)
            } else if call == Call::CheckCredential {
                (AuthPolicy::Key, Some("key"), true)
            } else if matches!(
                call,
                Call::QueueAddUrl | Call::QueueAddUpload | Call::QueueAddPath
            ) {
                (AuthPolicy::ApiOrNzbKey, Some("apikey"), true)
            } else {
                (AuthPolicy::ApiKey, Some("apikey"), false)
            };
            let auth = call.auth();
            assert_eq!(
                (auth, auth.field(), call.allows_nzb_key()),
                expected,
                "{call:?}"
            );
        }
    }

    #[test]
    fn only_these_calls_leave_the_instance_unchanged() {
        let calls = Call::ALL.iter().copied().filter(|call| call.is_read());
        let expected = [
            Call::Version,
            Call::CheckCredential,
            Call::QueueList,
            Call::QueueFiles,
            Call::HistoryList,
            Call::HistoryListIfChanged,
            Call::HistoryScriptLog,
            Call::InstanceStatus,
            Call::InstanceWarnings,
            Call::InstanceLog,
            Call::InstanceCategories,
            Call::InstanceScripts,
            Call::InstanceTranslate,
            Call::InstanceConfigGet,
            Call::ServersStatistics,
            Call::ServersTest,
            Call::IndexersSearch,
            Call::IndexersCategories,
            Call::IndexersTest,
        ];
        assert_eq!(calls.collect::<Vec<_>>(), expected);
    }

    #[test]
    fn these_calls_can_lose_data_or_access() {
        let calls = Call::ALL.iter().copied().filter(|call| call.is_dangerous());
        let expected = [
            Call::QueueSetOnFinishAction,
            Call::QueueDelete,
            Call::QueueDeleteAll,
            Call::QueueDeleteFiles,
            Call::HistoryDelete,
            Call::HistoryDeleteAll,
            Call::HistoryArchive,
            Call::HistoryArchiveAll,
            Call::HistoryMarkCompleted,
            Call::InstanceShutDown,
            Call::InstanceRestart,
            Call::InstanceRestartAndRepairQueue,
            Call::InstanceConfigSet,
            Call::InstanceConfigSaveServer,
            Call::InstanceConfigSaveCategory,
            Call::InstanceConfigSaveRssFeed,
            Call::InstanceConfigSaveSorter,
            Call::InstanceConfigSaveIndexer,
            Call::InstanceConfigDeleteServer,
            Call::InstanceConfigDeleteCategory,
            Call::InstanceConfigDeleteRssFeed,
            Call::InstanceConfigDeleteSorter,
            Call::InstanceConfigDeleteIndexer,
            Call::InstanceConfigResetToDefault,
            Call::InstanceConfigRegenerateApiKey,
            Call::InstanceConfigRegenerateNzbKey,
            Call::InstanceConfigRegenerateCertificates,
            Call::OrphanedJobsDelete,
            Call::OrphanedJobsDeleteAll,
        ];
        assert_eq!(calls.collect::<Vec<_>>(), expected);
    }
}
