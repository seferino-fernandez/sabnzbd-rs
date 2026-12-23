//! The three ways to add one NZB to the queue.

use sabnzbd_core::input::{self, PostProcessingLevel, Priority};
use sabnzbd_core::{AddOptions, Call, JobId, SabnzbdClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::error::ToolError;
use super::registry::{ToolRegistry, ToolSpec};
use super::upload::read_nzb_upload;
use super::{MAX_RESULT_IDS, count_and_cap};

struct AddFields {
    name: Option<String>,
    category: Option<input::CategoryName>,
    priority: Option<Priority>,
    script: Option<input::ScriptName>,
    no_script: bool,
    post_processing_level: Option<PostProcessingLevel>,
    password: Option<String>,
    paused: bool,
}

impl AddFields {
    fn into_options(self) -> Result<AddOptions, ToolError> {
        let mut options = AddOptions::new();
        if let Some(name) = self.name {
            options = options.name(name);
        }
        if let Some(category) = self.category {
            options = options.category(category);
        }
        if let Some(script) = self.script {
            if self.no_script {
                return Err("script and no_script: cannot be given together"
                    .to_owned()
                    .into());
            }
            options = options.script(input::ScriptChoice::Named(script));
        } else if self.no_script {
            options = options.script(input::ScriptChoice::NoScript);
        }
        if let Some(priority) = self.priority {
            if self.paused {
                return Err("priority and paused: cannot be given together"
                    .to_owned()
                    .into());
            }
            options = options.priority(priority);
        } else if self.paused {
            options = options.paused();
        }
        if let Some(level) = self.post_processing_level {
            options = options.post_processing_level(level);
        }
        if let Some(password) = self.password {
            options = options.password(password);
        }
        Ok(options)
    }
}

macro_rules! define_add_params {
    ($name:ident { $(#[$doc:meta])* $field:ident: $ty:ty }) => {
        #[derive(Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        struct $name {
            $(#[$doc])*
            $field: $ty,
            /// The job's name. Omitted, the instance determines the name.
            #[serde(default)]
            name: Option<String>,
            /// A category's name, as the category list gives it. Omitted or "*", the category default applies. The instance config read shows category defaults in section categories.
            #[serde(default)]
            category: Option<input::CategoryName>,
            /// Scheduling priority. Omitted, the category default applies unless paused is true.
            #[serde(default)]
            priority: Option<Priority>,
            /// A script's name, as the script list gives it. Omitted, the category default applies unless `no_script` is true.
            #[serde(default)]
            script: Option<input::ScriptName>,
            /// Runs no script when true and cannot be combined with script. Omitted or false, the script choice is unaffected.
            #[serde(default)]
            no_script: bool,
            /// Post-processing level. Omitted, the category default applies.
            #[serde(default)]
            post_processing_level: Option<PostProcessingLevel>,
            /// Archive password the job's files need.
            #[serde(default)]
            password: Option<String>,
            /// Adds the job paused when true and cannot be combined with priority. Omitted or false, scheduling follows the selected priority or the category default.
            #[serde(default)]
            paused: bool,
        }

        impl $name {
            fn into_parts(self) -> ($ty, AddFields) {
                (
                    self.$field,
                    AddFields {
                        name: self.name,
                        category: self.category,
                        priority: self.priority,
                        script: self.script,
                        no_script: self.no_script,
                        post_processing_level: self.post_processing_level,
                        password: self.password,
                        paused: self.paused,
                    },
                )
            }
        }
    };
}

define_add_params!(AddNzbUrl {
    /// HTTP or HTTPS URL that the `SABnzbd` instance fetches.
    url: input::NzbUrl
});

define_add_params!(AddNzbUpload {
    /// Absolute path on the MCP server's machine, ending in .nzb, .gz, .bz2, .zip, .rar or .7z (case-insensitive). Tilde expansion is disabled. Links to regular files are followed, and the whole file is read.
    local_path: String
});

define_add_params!(AddNzbInstancePath {
    /// Path on the `SABnzbd` instance's machine, read by the instance.
    instance_path: input::NonBlank
});

#[derive(Serialize, JsonSchema)]
struct AddedJobs {
    /// Total number of job IDs reported by the instance.
    job_count: usize,
    /// First 100 job IDs reported by the instance, in order.
    #[schemars(length(max = MAX_RESULT_IDS))]
    job_ids: Vec<JobId>,
}

impl From<sabnzbd_core::AddedJobs> for AddedJobs {
    fn from(added: sabnzbd_core::AddedJobs) -> Self {
        let mut job_ids = added.job_ids;
        Self {
            job_count: count_and_cap(&mut job_ids),
            job_ids,
        }
    }
}

pub(super) fn register(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::QueueAddUrl,
            "sabnzbd_add_nzb_url",
            "Add NZB URL",
            "Adds one job by URL and returns the total job count and the first 100 job IDs reported by the instance. The instance queues a placeholder and fetches the NZB later. An archive of NZBs can yield several IDs, and success can include jobs sent straight to failed history because of duplicate detection or unwanted extensions, whose settings the instance config read shows in section misc. SABnzbd reads an archive password embedded in the job name as name{{password}} or name/password.",
        )
        .non_idempotent()
        .open_world(),
        add_nzb_url,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueAddUpload,
            "sabnzbd_add_nzb_upload",
            "Add NZB upload",
            "Adds one job by uploading a file from the MCP server's machine and returns the total job count and the first 100 job IDs reported by the instance. This tool checks the filename extension locally, since SABnzbd accepts some uploads with other extensions. An archive of NZBs can yield several IDs, and success can include jobs sent straight to failed history because of duplicate detection or unwanted extensions, whose settings the instance config read shows in section misc. SABnzbd reads an archive password embedded in the job name as name{{password}} or name/password.",
        )
        .non_idempotent(),
        add_nzb_upload,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueAddPath,
            "sabnzbd_add_nzb_instance_path",
            "Add NZB from instance path",
            "Adds one job from a path on the SABnzbd instance's machine and returns the total job count and the first 100 job IDs reported by the instance. The instance reads the file directly. An archive of NZBs can yield several IDs, and success can include jobs sent straight to failed history because of duplicate detection or unwanted extensions, whose settings the instance config read shows in section misc. SABnzbd reads an archive password embedded in the job name as name{{password}} or name/password.",
        )
        .non_idempotent(),
        add_nzb_instance_path,
    );
}

async fn add_nzb_url(client: &SabnzbdClient, params: AddNzbUrl) -> Result<AddedJobs, ToolError> {
    let (url, fields) = params.into_parts();
    let added = client
        .queue()
        .add_url(&url, &fields.into_options()?)
        .await?;
    Ok(AddedJobs::from(added))
}

async fn add_nzb_upload(
    client: &SabnzbdClient,
    params: AddNzbUpload,
) -> Result<AddedJobs, ToolError> {
    let (local_path, fields) = params.into_parts();
    let options = fields.into_options()?;
    let upload = read_nzb_upload("local_path", &local_path).await?;
    let added = client.queue().add_upload(&upload, &options).await?;
    Ok(AddedJobs::from(added))
}

async fn add_nzb_instance_path(
    client: &SabnzbdClient,
    params: AddNzbInstancePath,
) -> Result<AddedJobs, ToolError> {
    let (instance_path, fields) = params.into_parts();
    let added = client
        .queue()
        .add_path(&instance_path, &fields.into_options()?)
        .await?;
    Ok(AddedJobs::from(added))
}
