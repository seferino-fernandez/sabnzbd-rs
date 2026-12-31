use crate::JobId;
use crate::form::FormParams;
use crate::input::HistoryJobStatus;
use crate::input::{CategoryFilter, NonBlank, NonEmpty};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum StatusFilter {
    #[default]
    All,
    Statuses(NonEmpty<HistoryJobStatus>),
    FailedOnly,
}

/// Optional filters and paging for a history listing.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
#[must_use]
pub struct HistoryQuery {
    search: Option<String>,
    categories: Option<NonEmpty<CategoryFilter>>,
    status_filter: StatusFilter,
    job_ids: Option<NonEmpty<JobId>>,
    archive: bool,
    start: Option<u32>,
    limit: Option<std::num::NonZeroU32>,
    pub(super) without_stage_logs: bool,
}

impl HistoryQuery {
    /// Creates a query for the entire history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Narrows the listing to jobs whose name matches.
    ///
    /// The instance treats `*`, `%` and space as any text, and `_` as any one character. A leading
    /// `^` matches the start of the name, and without one a trailing `$` matches its end. `*`, `%`,
    /// `_` and space cannot be searched for literally.
    pub fn search(mut self, text: impl Into<String>) -> Self {
        self.search = Some(text.into());
        self
    }

    /// Narrows the listing to jobs in the supplied categories.
    pub fn categories(mut self, values: impl Into<NonEmpty<CategoryFilter>>) -> Self {
        self.categories = Some(values.into());
        self
    }

    /// Narrows the listing to these statuses, replacing any earlier [`Self::failed_only`].
    pub fn statuses(mut self, values: impl Into<NonEmpty<HistoryJobStatus>>) -> Self {
        self.status_filter = StatusFilter::Statuses(values.into());
        self
    }

    /// Narrows the listing to failed jobs, replacing any earlier [`Self::statuses`].
    pub fn failed_only(mut self) -> Self {
        self.status_filter = StatusFilter::FailedOnly;
        self
    }

    /// Narrows the listing to specific jobs.
    #[doc(alias = "nzo_ids")]
    pub fn job_ids(mut self, values: impl Into<NonEmpty<JobId>>) -> Self {
        self.job_ids = Some(values.into());
        self
    }

    /// Selects the archive in place of the rest of history.
    pub const fn archive(mut self) -> Self {
        self.archive = true;
        self
    }

    /// Sets how many matching jobs to skip.
    pub const fn start(mut self, offset: u32) -> Self {
        self.start = Some(offset);
        self
    }

    /// Sets the maximum number of jobs to return.
    pub const fn limit(mut self, count: std::num::NonZeroU32) -> Self {
        self.limit = Some(count);
        self
    }

    /// Leaves every [`HistoryJob::stage_log`](crate::HistoryJob::stage_log) empty.
    ///
    /// The instance always sends the logs. This skips reading them, which makes a long listing
    /// faster, and a malformed log does not fail the call.
    pub const fn without_stage_logs(mut self) -> Self {
        self.without_stage_logs = true;
        self
    }

    pub(super) fn form(&self) -> FormParams {
        let mut form = FormParams::new();
        form.push_search_and_categories(self.search.as_deref(), self.categories.as_ref());
        match &self.status_filter {
            StatusFilter::All => {}
            StatusFilter::Statuses(statuses) => {
                form.push_joined("status", statuses, |status| status.wire_value());
            }
            StatusFilter::FailedOnly => {
                form.push("failed_only", true);
            }
        }
        form.push_ids_and_start(self.job_ids.as_ref(), self.start)
            .push("archive", self.archive)
            .push("limit", self.limit.unwrap_or(std::num::NonZeroU32::MAX));
        form
    }
}

/// Optional filters for deleting or archiving history jobs in bulk.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
#[must_use]
pub struct HistoryBulkFilter {
    selection: Option<crate::input::HistorySelection>,
    search: Option<NonBlank>,
}

impl HistoryBulkFilter {
    /// Creates a filter that selects every history job.
    pub fn new() -> Self {
        Self::default()
    }

    /// Narrows the selection to jobs whose name matches.
    ///
    /// The search has the syntax of [`HistoryQuery::search`], so `my_show` also selects `my.show`.
    /// List the history and the archive with the same search first to see what it selects.
    /// [`NonBlank::new`] refuses an empty or whitespace-only search because an empty filter would
    /// select every job eligible under the status selector.
    pub fn search(mut self, text: NonBlank) -> Self {
        self.search = Some(text);
        self
    }

    /// Sets the status to select, or `None` for every status.
    pub const fn only(mut self, status: Option<crate::input::HistorySelection>) -> Self {
        self.selection = status;
        self
    }

    /// Selects failed jobs only, replacing any previous status selection.
    pub const fn failed_only(mut self) -> Self {
        self.selection = Some(crate::input::HistorySelection::Failed);
        self
    }

    /// Selects completed jobs only, replacing any previous status selection.
    pub const fn completed_only(mut self) -> Self {
        self.selection = Some(crate::input::HistorySelection::Completed);
        self
    }

    pub(super) fn form(&self, archive: bool, delete_files: bool) -> FormParams {
        let selector = self
            .selection
            .map_or("all", crate::input::HistorySelection::as_str);
        let mut form = FormParams::single("value", selector);
        form.push("archive", archive)
            .push_opt("search", self.search.as_ref())
            .push_flag("del_files", delete_files);
        form
    }
}

/// Optional replacement NZB and archive password for retrying a history job.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
#[must_use]
pub struct RetryOptions {
    pub(super) password: Option<String>,
    pub(super) nzb: Option<crate::NzbUpload>,
}

impl RetryOptions {
    /// Creates options that reuse the instance's existing job data.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the password for unpacking the job.
    pub fn password(mut self, password: impl Into<String>) -> Self {
        self.password = Some(password.into());
        self
    }

    /// Sets a replacement NZB to upload with the retry.
    pub fn nzb(mut self, upload: crate::NzbUpload) -> Self {
        self.nzb = Some(upload);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;

    #[test]
    fn a_history_query_always_sends_archive_and_limit() {
        // Without a limit SABnzbd returns only the first few jobs.
        assert_eq!(
            HistoryQuery::new().form().text_pairs(),
            [("archive", "0"), ("limit", "4294967295")]
        );
    }

    #[test]
    fn a_history_query_sends_every_filter_that_is_set() {
        let query = HistoryQuery::new()
            .search("Rig*Pack")
            .categories([CategoryFilter::new("*").unwrap()])
            .statuses(NonEmpty::new([HistoryJobStatus::Waiting, HistoryJobStatus::Failed]).unwrap())
            .job_ids(NonEmpty::new([JobId::new("a").unwrap(), JobId::new("b").unwrap()]).unwrap())
            .archive()
            .start(2)
            .limit(NonZeroU32::MIN);
        assert_eq!(
            query.form().text_pairs(),
            [
                ("search", "Rig*Pack"),
                ("cat", "*"),
                ("status", "Queued,Failed"),
                ("nzo_ids", "a,b"),
                ("start", "2"),
                ("archive", "1"),
                ("limit", "1"),
            ]
        );
    }

    #[test]
    fn the_last_of_statuses_and_failed_only_wins() {
        let failed_only = HistoryQuery::new()
            .statuses([HistoryJobStatus::Completed])
            .failed_only();
        assert_eq!(failed_only.form().text_pairs()[0], ("failed_only", "1"));
        let completed = HistoryQuery::new()
            .failed_only()
            .statuses([HistoryJobStatus::Completed]);
        let form = completed.form();
        assert_eq!(form.text_pairs()[0], ("status", "Completed"));
        assert!(!form.text_pairs().contains(&("failed_only", "1")));
    }

    #[test]
    fn leaving_out_stage_logs_does_not_change_the_request() {
        let query = HistoryQuery::new();
        assert_eq!(query.clone().without_stage_logs().form(), query.form());
    }

    #[test]
    fn a_bulk_filter_selects_all_jobs_unless_narrowed() {
        assert_eq!(
            HistoryBulkFilter::new().form(false, false).text_pairs(),
            [("value", "all"), ("archive", "0")]
        );
        let failed = HistoryBulkFilter::new().completed_only().failed_only();
        assert_eq!(
            failed.form(true, false).text_pairs(),
            [("value", "failed"), ("archive", "1")]
        );
        let completed = HistoryBulkFilter::new()
            .failed_only()
            .completed_only()
            .search(NonBlank::new("Tiny *&").unwrap());
        assert_eq!(
            completed.form(false, true).text_pairs(),
            [
                ("value", "completed"),
                ("archive", "0"),
                ("search", "Tiny *&"),
                ("del_files", "1"),
            ]
        );
        assert_eq!(
            completed.only(None).form(false, false).text_pairs()[0],
            ("value", "all")
        );
    }
}
