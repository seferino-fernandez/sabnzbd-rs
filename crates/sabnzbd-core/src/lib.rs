//! An unofficial async client for `SABnzbd` 5.1 and 5.2, independent of the `SABnzbd` project.
//!
//! Use it to add, watch and manage downloads on an instance that you run. Start with
//! [`SabnzbdClient::builder`].
//!
//! The decoder accepts equivalent wire encodings, such as a number sent as text.
//! It ignores unknown fields and preserves unfamiliar enum values. A missing required
//! field or a value of the wrong kind fails the call with [`Error::Deserialization`].
//!
//! # Quick start
//!
//! List the queue, then pause a job selected by its ID.
//!
//! ```no_run
//! use sabnzbd_core::{Credential, Error, JobId, QueueQuery, SabnzbdClient};
//!
//! async fn pause_if_queued(base: &str, key: String, selected: JobId) -> Result<(), Error> {
//!     let client = SabnzbdClient::builder(base, Credential::api_key(key)).build()?;
//!     let queue = client.queue();
//!     let listing = queue.list(&QueueQuery::new()).await?;
//!     if listing.jobs.iter().any(|job| job.id == selected) {
//!         queue.pause_jobs(&sabnzbd_core::input::NonEmpty::one(selected)).await?;
//!     }
//!     Ok(())
//! }
//! ```
//!
//! # Finding a call
//!
//! [`SabnzbdClient::version`] and [`SabnzbdClient::check_credential`] are on the client.
//! Each handle borrows that client.
//!
//! | Handle | Use it for |
//! | --- | --- |
//! | [`SabnzbdClient::queue`] | List, add, reorder or delete jobs and manage downloads. |
//! | [`SabnzbdClient::history`] | Read, retry, archive or delete jobs that have left the queue. |
//! | [`SabnzbdClient::instance`] | Inspect status, manage post-processing and control the running instance. |
//! | [`SabnzbdClient::servers`] | Test Usenet servers, read transfer statistics or unblock a server. |
//! | [`SabnzbdClient::indexers`] | Search the indexers the instance is set up with, or test one. |
//! | [`SabnzbdClient::orphaned_jobs`] | Retry or delete folders in temporary storage that no job owns. |
//! | [`SabnzbdClient::instance_config`] | Read or change the configuration stored by the instance. |
//!
//! [`Call`] identifies each call and tells whether it is a read, is dangerous or accepts an NZB key.
//!
//! # Choosing the right operation
//!
//! A job is one download, identified by [`JobId`] through queue, post-processing and history.
//! The instance runs `SABnzbd`. A [`Server`] supplies articles to the instance over Usenet.
//! Deleting removes a job permanently. Archiving moves a history record out of the normal listing.
//! See [`HistoryHandle::archive`] for the effect of disabling the archive.
//!
//! [`QueueHandle::pause`] pauses downloads except jobs with force priority.
//! [`QueueHandle::pause_for`] sets a timed queue pause. [`QueueHandle::pause_jobs`] pauses only
//! the selected jobs. [`InstanceHandle::pause_post_processing`] lets downloading continue.
//!
//! # What a reply means
//!
//! A call reports what the instance said. A successful `()` acknowledges the request.
//! Core sends one request per call and leaves verification to the caller. For example,
//! [`QueueHandle::files`] can return an empty list for two different reasons. Two kinds of call
//! can send a second request: [`InstanceConfigHandle::get`], for a category name with capitals, and
//! saving a category, sorter or RSS feed whose list has a single entry that contains a space.
//!
//! # Errors
//!
//! Match [`Error`] to distinguish local refusals, transport failures and replies from the
//! instance. [`Error::outcome_unknown`] tells whether the request could have taken effect
//! before an error. A request that times out while the instance is processing it may have acted.
//! The variants that any call can return are listed under
//! [errors common to every call](Error#errors-common-to-every-call).
//! [`Error::public_message`] returns a message without the client's key, and
//! [`Error::is_not_found`] checks for missing targets.
//!
//! # Secrets
//!
//! Replies are returned as `SABnzbd` sent them, including the keys, passwords and indexer URLs
//! they hold. `SABnzbd` itself replaces the passwords and indexer keys it withholds with ten
//! asterisks.
//!
//! Client credentials and the password and key settings are backed by [`secrecy::SecretString`].
//! A [`Secret`] is masked in debug output but serializes as the value itself. Other text can hold
//! a password or key too, such as a job's source URL, the link of an indexer search result or the
//! SOCKS5 proxy address. It is readable in debug output, so do not log whole replies.
//!
//! Core logs no reply data. It masks the client's key in errors and in the debug output of the
//! client and its configuration.
//!
//! ```
//! use sabnzbd_core::{MASKED_VALUE, Secret};
//!
//! let secret = Secret::from("hunter2");
//! assert_eq!(format!("{secret:?}"), MASKED_VALUE);
//! assert_eq!(secret.expose(), Some("hunter2"));
//! assert_eq!(serde_json::to_string(&secret)?, r#""hunter2""#);
//! # Ok::<(), serde_json::Error>(())
//! ```
//!
//! # Connecting
//!
//! Supply one [`Credential`]. An API key can authorize every call. An NZB key permits adds,
//! version and credential checks. The builder accepts HTTP or HTTPS base URLs with an optional
//! path prefix. See [features](#features) for HTTPS support.
//!
//! HTTP and HTTPS use `HTTP_PROXY` and `HTTPS_PROXY` respectively, subject to `NO_PROXY`.
//! Loopback connections bypass proxies. The client follows no redirects and makes no retries.
//! Connection and whole-request timeouts default to 10 and 30 seconds respectively.
//! Change them on [`SabnzbdClientBuilder`].
//!
//! # Runtime
//!
//! Run calls inside Tokio. A synchronous caller can drive the same futures with
//! `tokio::runtime::Runtime::block_on`. See [cancel safety](SabnzbdClient#cancel-safety)
//! before dropping a call's future.
//!
//! # Features
//!
//! - `rustls` (default) enables HTTPS and takes precedence over `native-tls`.
//! - `native-tls` alone uses the system TLS library. With neither TLS feature, the builder
//!   accepts HTTP and refuses HTTPS and certificate settings. Both backends are tested on
//!   Linux only. See [`SabnzbdClientBuilder::trusted_certificate_pem`] for hostname limits.
//! - `config` adds local settings, credential loading, `SabnzbdClient::from_config`, and conversion to a client builder.
//! - `schema` adds JSON Schema for caller inputs and public models such as [`Queue`] and [`Secret`].
//! - `clap` adds command-line value parsing to input enums such as [`input::Priority`].
//!
//! # MSRV and stability
//!
//! The minimum supported Rust version is 1.100. Before 1.0, a breaking change increments the minor version.
//! Compatibility covers four contracts.
//!
//! - Public Rust items, fields, variants, features and handle placement.
//! - Model JSON keys and units.
//! - The read, dangerous and NZB-key flags on [`Call`].
//! - Shared local settings' file names, environment variables, value syntax, default location
//!   and precedence.
//!
//! Adding a model JSON key is compatible. Call labels, error wording, log events and the
//! user-agent string may change in a patch release.

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

#[cfg(feature = "config")]
pub mod config;
#[cfg(feature = "config")]
pub mod env;
pub mod error;
pub(crate) mod redact;

mod results;
pub use results::{
    AddedJobs, Categories, CredentialResult, DeletedAllJobs, DeletedJobFiles, DeletedJobs,
    InstanceLog, JobFiles, JobFilesPage, JobPosition, RegeneratedCertificates, RetriedJob, Scripts,
    StoredSetting, VersionResult, Warnings,
};

pub use call::Call;
#[cfg(feature = "config")]
pub use config::{
    Config, ConfigOverrides, ConfigPathSource, ExtraTables, HttpConfig, LogConfig,
    local_config_settings,
};
pub use credential::{Credential, CredentialKind};
pub use error::{
    AccessDeniedReason, DeserializationError, Error, InstanceFailure, InvalidInput,
    LocalConfigError, NotFoundKind, TransportError,
};
pub use sabnzbd_client::{SabnzbdClient, SabnzbdClientBuilder};

mod history;
pub use history::{
    History, HistoryBulkFilter, HistoryHandle, HistoryJob, HistoryJobStatus, HistoryQuery,
    RetryAllOutcome, RetryOptions, ScriptLog, StageLogEntry,
};

mod instance_config;
pub use instance_config::{
    Category, CategoryChanges, Indexer, IndexerChanges, InstanceConfig, InstanceConfigHandle,
    InstanceConfigQuery, MiscSettings, RssFeed, RssFeedChanges, RssFilter, RssFilterKind, Section,
    Server, ServerChanges, ServerQuota, ServerRetention, ServerTimeout, SettingChange,
    SettingValue, Settings, Sorter, SorterChanges, SorterJobType, WritableSetting,
};

mod instance;
pub use instance::{
    Dashboard, InstanceHandle, InstanceStatus, InstanceStatusServer, ServerConnection,
    StatusOptions, Warning, WarningLevel,
};

mod queue;
mod queue_status;
pub use queue::{
    AddOptions, CategoryName, DeleteOptions, DirectUnpack, FileMove, JobFile, JobFileId,
    JobFileStatus, JobId, NzbUpload, OnFinishAction, PostProcessingLevel, QueueDeleteAll,
    QueueHandle, QueueJob, QueueJobStatus, QueueQuery, QueueSortKey, QueueStatus, ScriptChoice,
    SortDirection,
};

#[cfg_attr(
    feature = "clap",
    doc = r"
With `clap`, parse the scheduling priorities a caller can send.

```no_run
use clap::ValueEnum;
use sabnzbd_core::{JobId, input::Priority, SabnzbdClient};
# async fn set(client: &SabnzbdClient, job: &JobId, text: &str) -> Result<(), Box<dyn std::error::Error>> {
let priority = Priority::from_str(text, false)?;
client.queue().set_priority(job, priority).await?;
# Ok(())
# }
```
"
)]
pub use queue::Priority;
#[cfg_attr(
    feature = "schema",
    doc = r"
With `schema`, export the schema of the public queue listing.

```no_run
# fn main() -> Result<(), serde_json::Error> {
let schema = schemars::schema_for!(sabnzbd_core::Queue);
serde_json::to_writer(std::io::stdout(), &schema)?;
# Ok(())
# }
```
"
)]
pub use queue::Queue;

mod orphaned_jobs;
pub use orphaned_jobs::OrphanedJobsHandle;

mod indexers;
pub use indexers::{
    IndexerCategories, IndexerCategory, IndexerSearchQuery, IndexerSearchResult,
    IndexerSearchResults, IndexerSubcategory, IndexerTest, IndexersHandle,
};

mod servers;
pub use servers::{
    CertificateVerification, Outcome, ServerStatistic, ServerStatistics, ServerTest, ServersHandle,
};

mod call;
mod credential;
mod decode;
mod field_values;
mod form;
pub mod input;
mod sabnzbd_client;
mod transport;
pub use field_values::{MASKED_VALUE, Secret};
pub use input::{IndexerApiKey, ServerPassword};
pub use secrecy::{ExposeSecret, SecretString};

/// Result of a `SABnzbd` client operation.
pub type Result<T> = std::result::Result<T, Error>;
