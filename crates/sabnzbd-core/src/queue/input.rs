use crate::InvalidInput;
use crate::form::FormParams;
use crate::input::{CategoryFilter, NonBlank, NonEmpty, PostProcessingLevel, Priority};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::{num::NonZeroU32, str::FromStr};

/// Opaque identifier for a job in the queue or history.
///
/// ```no_run
/// use sabnzbd_core::{Error, JobId, QueueQuery, SabnzbdClient};
/// # async fn example(client: &SabnzbdClient, text: &str) -> Result<(), Error> {
/// let id = JobId::new(text)?;
/// let queue = client.queue().list(&QueueQuery::new().job_ids([id])).await?;
/// # Ok(())
/// # }
/// ```
#[doc(alias = "nzo_id", alias = "nzo")]
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(try_from = "String")]
pub struct JobId(String);

impl JobId {
    /// Keeps the identifier exactly as supplied.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::JobId;
    ///
    /// # fn main() -> Result<(), sabnzbd_core::Error> {
    /// assert_eq!(JobId::new("SABnzbd_nzo_a")?.as_str(), "SABnzbd_nzo_a");
    /// assert!(JobId::new("all").is_err());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when the identifier is blank or contains a
    /// comma. The words `all`, `failed` and `completed` are refused in any ASCII case because
    /// `SABnzbd` treats them as bulk selectors for queue or history deletion.
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidInput> {
        let value = value.into();
        if value.trim().is_empty()
            || value.contains(',')
            || ["all", "failed", "completed"]
                .iter()
                .any(|selector| value.eq_ignore_ascii_case(selector))
        {
            return Err(InvalidInput::new(
                "expected one nonempty job id, excluding bulk selectors",
            ));
        }
        Ok(Self(value))
    }

    /// Borrows the opaque text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for JobId {
    type Err = InvalidInput;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<String> for JobId {
    type Error = InvalidInput;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<&str> for JobId {
    type Error = InvalidInput;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// Opaque identifier for a file of a queue job.
#[doc(alias = "nzf_id", alias = "nzf")]
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(try_from = "String")]
pub struct JobFileId(String);

impl JobFileId {
    /// Keeps the identifier exactly as supplied.
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when the identifier is blank or contains a
    /// comma.
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidInput> {
        let value = value.into();
        if value.trim().is_empty() || value.contains(',') {
            return Err(InvalidInput::new("expected one nonempty file id"));
        }
        Ok(Self(value))
    }

    /// Borrows the opaque text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for JobFileId {
    type Err = InvalidInput;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<String> for JobFileId {
    type Error = InvalidInput;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<&str> for JobFileId {
    type Error = InvalidInput;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Scheduling {
    #[default]
    CategoryDefault,
    Priority(Priority),
    Paused,
}

/// Optional overrides for adding a job.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
#[must_use]
pub struct AddOptions {
    name: Option<String>,
    password: Option<String>,
    category: Option<crate::input::CategoryName>,
    script: Option<crate::input::ScriptChoice>,
    scheduling: Scheduling,
    post_processing_level: Option<PostProcessingLevel>,
}

impl AddOptions {
    /// Creates options that keep every default of the instance.
    pub fn new() -> Self {
        Self::default()
    }

    /// Overrides the job name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the job's archive password, as plain text.
    pub fn password(mut self, password: impl Into<String>) -> Self {
        self.password = Some(password.into());
        self
    }

    /// Sets the job's category.
    #[doc(alias = "cat")]
    pub fn category(mut self, category: crate::input::CategoryName) -> Self {
        self.category = Some(category);
        self
    }

    /// Overrides the category's script choice.
    pub fn script(mut self, script: crate::input::ScriptChoice) -> Self {
        self.script = Some(script);
        self
    }

    /// Overrides the category's priority, replacing any earlier [`Self::paused`] selection.
    pub const fn priority(mut self, priority: Priority) -> Self {
        self.scheduling = Scheduling::Priority(priority);
        self
    }

    /// Overrides the category's post-processing level.
    #[doc(alias = "pp")]
    pub const fn post_processing_level(mut self, level: PostProcessingLevel) -> Self {
        self.post_processing_level = Some(level);
        self
    }

    /// Requests that the job start paused, replacing any earlier [`Self::priority`] selection.
    pub const fn paused(mut self) -> Self {
        self.scheduling = Scheduling::Paused;
        self
    }

    pub(super) fn form(&self) -> FormParams {
        let mut form = FormParams::new();
        form.push_opt("nzbname", self.name.as_deref())
            .push_opt("password", self.password.as_deref())
            .push_opt("cat", self.category.as_ref())
            .push_opt("script", self.script.as_ref());
        match self.scheduling {
            Scheduling::CategoryDefault => {}
            Scheduling::Priority(priority) => {
                form.push("priority", priority);
            }
            Scheduling::Paused => {
                form.push("priority", "-2");
            }
        }
        form.push_opt("pp", self.post_processing_level);
        form
    }
}

/// An NZB or archive to upload, with its file name and owned contents.
#[derive(Clone, PartialEq, Eq)]
pub struct NzbUpload {
    file_name: String,
    bytes: Bytes,
}

impl NzbUpload {
    /// Takes the file name and contents for a multipart upload.
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when the file name is blank or the
    /// contents are empty.
    pub fn new(
        file_name: impl Into<String>,
        bytes: impl Into<Vec<u8>>,
    ) -> Result<Self, InvalidInput> {
        let file_name = file_name.into();
        let bytes = bytes.into();
        if file_name.trim().is_empty() {
            return Err(InvalidInput::new("expected a file name"));
        }
        if bytes.is_empty() {
            return Err(InvalidInput::new("expected nonempty file contents"));
        }
        Ok(Self {
            file_name,
            bytes: Bytes::from(bytes),
        })
    }

    pub(crate) fn multipart_part(&self) -> reqwest::multipart::Part {
        reqwest::multipart::Part::stream(self.bytes.clone()).file_name(self.file_name.clone())
    }
}

impl std::fmt::Debug for NzbUpload {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NzbUpload")
            .field("file_name", &self.file_name)
            .field("byte_count", &self.bytes.len())
            .finish()
    }
}

/// Options for deleting selected jobs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
#[must_use]
pub struct DeleteOptions {
    delete_files: bool,
}

impl DeleteOptions {
    /// Creates options that keep the jobs' downloaded files.
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests that the jobs' downloaded files are deleted too.
    ///
    /// For history jobs, this covers only what failed jobs left in the temporary folder.
    pub fn delete_files(mut self) -> Self {
        self.delete_files = true;
        self
    }

    pub(crate) const fn removes_files(&self) -> bool {
        self.delete_files
    }
}

/// Options for purging the queue.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
#[must_use]
pub struct QueueDeleteAll {
    pub(super) search: Option<NonBlank>,
}

impl QueueDeleteAll {
    /// Creates a selection of every queue job.
    pub fn new() -> Self {
        Self::default()
    }

    /// Narrows the selection to jobs matching a plain substring.
    ///
    /// [`NonBlank::new`] refuses an empty or whitespace-only search because an empty filter
    /// would select every job.
    pub fn search(mut self, value: NonBlank) -> Self {
        self.search = Some(value);
        self
    }
}

/// Where selected files move within their job.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum FileMove {
    /// Move to the top.
    Top,
    /// Move to the bottom.
    Bottom,
    /// Move up by this many positions.
    Up(NonZeroU32),
    /// Move down by this many positions.
    Down(NonZeroU32),
}

/// Optional filters and paging for a queue listing.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
#[must_use]
pub struct QueueQuery {
    search: Option<String>,
    categories: Option<NonEmpty<CategoryFilter>>,
    priorities: Option<NonEmpty<Priority>>,
    job_ids: Option<NonEmpty<JobId>>,
    start: Option<u32>,
    limit: Option<NonZeroU32>,
}

impl QueueQuery {
    /// Creates a query for the entire queue.
    pub fn new() -> Self {
        Self::default()
    }
    /// Narrows the listing to jobs whose name contains the text.
    pub fn search(mut self, text: impl Into<String>) -> Self {
        self.search = Some(text.into());
        self
    }
    /// Narrows the listing to jobs in the supplied categories.
    pub fn categories(mut self, values: impl Into<NonEmpty<CategoryFilter>>) -> Self {
        self.categories = Some(values.into());
        self
    }
    /// Narrows the listing to jobs with these priorities.
    pub fn priorities(mut self, values: impl Into<NonEmpty<Priority>>) -> Self {
        self.priorities = Some(values.into());
        self
    }
    /// Narrows the listing to specific jobs.
    #[doc(alias = "nzo_ids")]
    pub fn job_ids(mut self, values: impl Into<NonEmpty<JobId>>) -> Self {
        self.job_ids = Some(values.into());
        self
    }
    /// Sets how many matching jobs to skip.
    pub const fn start(mut self, offset: u32) -> Self {
        self.start = Some(offset);
        self
    }
    /// Sets the maximum number of jobs to return.
    pub const fn limit(mut self, count: NonZeroU32) -> Self {
        self.limit = Some(count);
        self
    }

    pub(super) fn form(&self) -> FormParams {
        let mut form = FormParams::new();
        form.push_search_and_categories(self.search.as_deref(), self.categories.as_ref());
        if let Some(priorities) = &self.priorities {
            form.push_joined("priority", priorities, |priority| priority.wire_value());
        }
        form.push_ids_and_start(self.job_ids.as_ref(), self.start)
            .push_opt("limit", self.limit);
        form
    }
}

/// The queue field to sort on.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
#[non_exhaustive]
pub enum QueueSortKey {
    /// Job name.
    Name,
    /// Total job size.
    Size,
    /// Average article age.
    Age,
    /// Percentage of the job left to download.
    PercentageRemaining,
    /// Bytes left to download.
    RemainingSize,
}

impl QueueSortKey {
    pub(super) const fn wire_value(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Size => "size",
            Self::Age => "avg_age",
            Self::PercentageRemaining => "remaining",
            Self::RemainingSize => "remaining_bytes",
        }
    }
}

/// The order in which to sort queue jobs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
#[non_exhaustive]
pub enum SortDirection {
    /// Sort from lowest to highest.
    Ascending,
    /// Sort from highest to lowest.
    Descending,
}

impl SortDirection {
    pub(super) const fn wire_value(self) -> &'static str {
        match self {
            Self::Ascending => "asc",
            Self::Descending => "desc",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{CategoryName, ScriptChoice};
    use std::sync::Arc;

    fn pairs(form: &FormParams) -> Vec<(&str, &str)> {
        let pairs = form.pairs().iter();
        pairs.map(|(name, value)| (*name, value.as_str())).collect()
    }

    #[test]
    fn a_queue_query_sends_only_the_filters_that_are_set() {
        assert_eq!(pairs(&QueueQuery::new().form()), []);
        let query = QueueQuery::new()
            .search("show")
            .categories([CategoryFilter::new("TV").unwrap()])
            .priorities(NonEmpty::new([Priority::Low, Priority::Force]).unwrap())
            .job_ids(NonEmpty::new([JobId::new("a").unwrap(), JobId::new("b").unwrap()]).unwrap())
            .start(1)
            .limit(NonZeroU32::MIN);
        assert_eq!(
            pairs(&query.form()),
            [
                ("search", "show"),
                ("cat", "TV,tv"),
                ("priority", "-1,2"),
                ("nzo_ids", "a,b"),
                ("start", "1"),
                ("limit", "1"),
            ]
        );
    }

    #[test]
    fn add_options_send_only_the_overrides_that_are_set() {
        assert_eq!(pairs(&AddOptions::new().form()), []);
        let options = AddOptions::new()
            .name("Rig.Show")
            .password("pass+word&")
            .category(CategoryName::DEFAULT)
            .script(ScriptChoice::NoScript)
            .priority(Priority::High)
            .post_processing_level(PostProcessingLevel::Repair);
        assert_eq!(
            pairs(&options.form()),
            [
                ("nzbname", "Rig.Show"),
                ("password", "pass+word&"),
                ("cat", "*"),
                ("script", "None"),
                ("priority", "1"),
                ("pp", "1"),
            ]
        );
    }

    #[test]
    fn the_last_of_priority_and_paused_wins() {
        let paused = AddOptions::new().priority(Priority::High).paused();
        assert_eq!(pairs(&paused.form()), [("priority", "-2")]);
        let high = AddOptions::new().paused().priority(Priority::High);
        assert_eq!(pairs(&high.form()), [("priority", "1")]);
    }

    #[test]
    fn job_and_file_ids_refuse_blanks_lists_and_bulk_selectors() {
        for id in ["", " ", "a,b", "all", "ALL", "Failed", "cOmPlEtEd"] {
            let expected = "expected one nonempty job id, excluding bulk selectors";
            assert_eq!(JobId::new(id).unwrap_err().message(), expected);
            let json = serde_json::from_value::<JobId>(id.into()).unwrap_err();
            assert_eq!(json.to_string(), expected);
        }
        for id in ["", " \t", "a,b"] {
            let expected = "expected one nonempty file id";
            assert_eq!(JobFileId::new(id).unwrap_err().message(), expected);
            let json = serde_json::from_value::<JobFileId>(id.into()).unwrap_err();
            assert_eq!(json.to_string(), expected);
        }
        assert_eq!("opaque:ID".parse::<JobId>().unwrap().as_str(), "opaque:ID");
        assert_eq!(JobId::try_from("opaque:ID").unwrap().as_str(), "opaque:ID");
        assert_eq!(JobFileId::try_from("all").unwrap().as_str(), "all");
    }

    #[test]
    fn an_upload_needs_a_name_and_contents() {
        for name in ["", " \t"] {
            let refusal = NzbUpload::new(name, b"nzb").unwrap_err();
            assert_eq!(refusal.message(), "expected a file name");
        }
        let refusal = NzbUpload::new("job.nzb", b"").unwrap_err();
        assert_eq!(refusal.message(), "expected nonempty file contents");
    }

    #[test]
    fn sort_keys_and_directions_use_sabnzbd_names() {
        let keys = [
            QueueSortKey::Name,
            QueueSortKey::Size,
            QueueSortKey::Age,
            QueueSortKey::PercentageRemaining,
            QueueSortKey::RemainingSize,
        ];
        assert_eq!(
            keys.map(QueueSortKey::wire_value),
            ["name", "size", "avg_age", "remaining", "remaining_bytes"]
        );
        let directions = [SortDirection::Ascending, SortDirection::Descending];
        assert_eq!(directions.map(SortDirection::wire_value), ["asc", "desc"]);
    }

    #[test]
    fn multipart_part_retains_the_upload_buffer() {
        let bytes = Vec::from(b"nzb");
        let address = bytes.as_ptr();
        let from_vec = NzbUpload::new("sample.nzb", bytes).unwrap();
        assert_eq!(from_vec.bytes.as_ptr(), address);

        // The owner stays alive only while a Bytes handle shares this buffer.
        let owner = Arc::<[u8]>::from(b"nzb".as_slice());
        let original = Arc::downgrade(&owner);
        let upload = NzbUpload {
            file_name: "sample.nzb".into(),
            bytes: Bytes::from_owner(owner),
        };
        let part = upload.multipart_part();

        drop(upload);
        assert!(original.upgrade().is_some(), "the part copied the upload");
        drop(part);
        assert!(original.upgrade().is_none());
    }
}
