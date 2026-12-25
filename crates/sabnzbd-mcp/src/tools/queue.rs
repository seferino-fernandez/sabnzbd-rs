//! Queue listing, controls, job adjustments and deletion.

use std::num::NonZeroU32;

use sabnzbd_core::input::{self, NonBlank, NonEmpty, PostProcessingLevel, Priority};
use sabnzbd_core::{
    Call, DeleteOptions, JobId, JobPosition, Queue, QueueDeleteAll, QueueQuery, QueueSortKey,
    SabnzbdClient, SortDirection,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::budget::Narrowing;
use super::confirm::format_ids;
use super::error::ToolError;
use super::registry::{EmptyParams, ToolRegistry, ToolSpec};
use super::{MAX_RESULT_IDS, count_and_cap, default_list_limit};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListQueue {
    /// Plain substring of the job name. Omitted, all names match.
    #[serde(default)]
    search: Option<String>,
    /// A category's name, as `sabnzbd_list_categories` gives it. The default category is "*". Omitted, all categories match.
    #[serde(default)]
    categories: Option<NonEmpty<input::CategoryFilter>>,
    /// Scheduling priorities to include. Omitted, all priorities match.
    #[serde(default)]
    priorities: Option<NonEmpty<Priority>>,
    /// Queue job IDs from `sabnzbd_list_queue`. Omitted, all matching jobs are eligible.
    #[serde(default)]
    job_ids: Option<NonEmpty<JobId>>,
    /// Number of matching jobs to skip from the top, zero by default.
    #[serde(default)]
    start: Option<u32>,
    /// Maximum jobs to return. The default of 20 leaves later jobs for another page.
    #[serde(default = "default_list_limit")]
    limit: NonZeroU32,
}

impl ListQueue {
    fn query(self) -> QueueQuery {
        let mut query = QueueQuery::new().limit(self.limit);
        if let Some(search) = self.search {
            query = query.search(search);
        }
        if let Some(categories) = self.categories {
            query = query.categories(categories);
        }
        if let Some(priorities) = self.priorities {
            query = query.priorities(priorities);
        }
        if let Some(ids) = self.job_ids {
            query = query.job_ids(ids);
        }
        if let Some(start) = self.start {
            query = query.start(start);
        }
        query
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteQueueJobs {
    /// IDs of the queue jobs to remove, from `sabnzbd_list_queue`.
    job_ids: NonEmpty<JobId>,
    /// Also deletes what the jobs have downloaded so far. Unset, those files stay in the temporary folder.
    #[serde(default)]
    delete_files: bool,
}

impl DeleteQueueJobs {
    fn into_parts(self) -> (NonEmpty<JobId>, DeleteOptions) {
        let options = DeleteOptions::new();
        (
            self.job_ids,
            if self.delete_files {
                options.delete_files()
            } else {
                options
            },
        )
    }
}

#[derive(Serialize, JsonSchema)]
struct DeletedJobs {
    /// Total number of deleted job IDs.
    deleted_job_count: usize,
    /// First 100 deleted job IDs, in order.
    #[schemars(length(max = MAX_RESULT_IDS))]
    deleted_job_ids: Vec<JobId>,
    /// Total number of requested job IDs not found.
    not_found_job_count: usize,
    /// First 100 requested job IDs not found, in order.
    #[schemars(length(max = MAX_RESULT_IDS))]
    not_found_job_ids: Vec<JobId>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteAllQueueJobs {
    /// Plain substring of the job name. Omitted, every queue job is selected.
    #[serde(default)]
    search: Option<NonBlank>,
}

#[derive(Serialize, JsonSchema)]
struct DeletedAllQueueJobs {
    /// Total number of deleted job IDs.
    deleted_job_count: usize,
    /// First 100 deleted job IDs, in order.
    #[schemars(length(max = MAX_RESULT_IDS))]
    deleted_job_ids: Vec<JobId>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PauseFor {
    /// How long the queue stays paused, in whole minutes.
    minutes: input::PauseMinutes,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SpeedLimit {
    /// The limit in bytes per second. `SABnzbd`'s "M" is 1,048,576 bytes, so a user's "5 MB/s" is 5242880.
    bytes_per_second: input::SpeedLimit,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SpeedLimitPercent {
    /// The whole percentage of the configured bandwidth maximum.
    percent: input::SpeedLimitPercent,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SortQueue {
    /// Orders jobs by name, total size, average article age, percentage left, or bytes left.
    key: QueueSortKey,
    /// True puts the highest values first. Omitted or false puts the lowest values first.
    #[serde(default)]
    descending: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct QueueJobs {
    /// IDs of the selected queue jobs, from `sabnzbd_list_queue`.
    job_ids: NonEmpty<JobId>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct QueueJob {
    /// ID of the queue job, from `sabnzbd_list_queue`.
    job_id: JobId,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetPriority {
    /// ID of the queue job, from `sabnzbd_list_queue`.
    job_id: JobId,
    /// The new scheduling priority. Force lets the job download through a queue pause.
    priority: Priority,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MoveJob {
    /// ID of the queue job, from `sabnzbd_list_queue`.
    job_id: JobId,
    /// The destination position, with 0 at the top.
    position: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RenameJob {
    /// ID of the queue job, from `sabnzbd_list_queue`.
    job_id: JobId,
    /// The job's new name.
    name: NonBlank,
    /// The archive password the job's files need. Omitted, no separate password is sent.
    #[serde(default)]
    password: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetCategory {
    /// ID of the queue job, from `sabnzbd_list_queue`.
    job_id: JobId,
    /// A category's name, as `sabnzbd_list_categories` gives it. The default category is "*".
    #[serde(default)]
    category: Option<input::CategoryName>,
    /// True selects the default category. Omitted or false leaves the choice to category.
    #[serde(default)]
    default_category: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetScript {
    /// ID of the queue job, from `sabnzbd_list_queue`.
    job_id: JobId,
    /// The script's name, as `sabnzbd_list_scripts` gives it.
    #[serde(default)]
    script: Option<input::ScriptName>,
    /// True removes the script. Omitted or false leaves the choice to script.
    #[serde(default)]
    no_script: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetProcessingLevel {
    /// ID of the queue job, from `sabnzbd_list_queue`.
    job_id: JobId,
    /// The new post-processing level, from download only through unpacking and deleting the archive.
    post_processing_level: PostProcessingLevel,
}

fn delete_queue_jobs_prompt(params: &DeleteQueueJobs) -> String {
    let count = params.job_ids.len();
    let noun = if count == 1 { "job" } else { "jobs" };
    let effect = if params.delete_files {
        " and what they have downloaded so far?"
    } else {
        "? What they have downloaded so far stays in the temporary folder."
    };
    let ids = format_ids(params.job_ids.iter().map(JobId::as_str));
    format!("Delete {count} queue {noun}{effect} This cannot be undone.\nJobs: {ids}")
}

fn delete_all_queue_jobs_prompt(params: &DeleteAllQueueJobs) -> String {
    let filter = params.search.as_ref().map_or_else(String::new, |search| {
        format!(" whose name contains {:?}", search.as_str())
    });
    format!(
        "Delete every job in the queue{filter}, and what they have downloaded so far? This cannot be undone."
    )
}

pub(super) fn register(registry: &mut ToolRegistry) {
    register_queue_listing_and_deletions(registry);
    register_queue_controls(registry);
    register_job_scheduling(registry);
    register_job_settings(registry);
}

fn register_queue_listing_and_deletions(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::QueueList,
            "sabnzbd_list_queue",
            "List queue",
            "Lists queue jobs and returns the queue with matching jobs in queue order. Search matches a plain substring of the job name. The default page holds up to 20 jobs. The instance count in jobs_matching_search ignores the category and priority filters, so a filtered page with limit jobs may have more.",
        )
        .narrowing(Narrowing::with_filters(
            &["limit", "start"],
            &["search", "categories", "priorities", "job_ids"],
        )),
        list_queue,
    );
    registry.register_confirming(
        ToolSpec::new(
            Call::QueueDelete,
            "sabnzbd_delete_queue_jobs",
            "Delete queue jobs",
            "Deletes queue jobs selected by ID for good and returns the total count and first 100 IDs for each group of deleted and missing IDs. The tool sabnzbd_delete_all_queue_jobs selects jobs by name or clears the queue. Unless delete_files is set, what each job has downloaded so far stays in the temporary folder.",
        ),
        delete_queue_jobs_prompt,
        delete_queue_jobs,
    );
    registry.register_confirming(
        ToolSpec::new(
            Call::QueueDeleteAll,
            "sabnzbd_delete_all_queue_jobs",
            "Delete all queue jobs",
            "Deletes all queue jobs matching the optional search and returns the total deleted job count and first 100 deleted IDs. Omitting search selects every queue job, and deletion always removes what selected jobs have downloaded so far. The tool sabnzbd_delete_queue_jobs selects jobs by ID. An empty selection returns an empty ID list.",
        ),
        delete_all_queue_jobs_prompt,
        delete_all_queue_jobs,
    );
}

fn register_queue_controls(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::QueuePause,
            "sabnzbd_pause_queue",
            "Pause queue",
            "Pauses the queue until it is resumed and returns an empty object on acceptance or a tool error if the instance refuses the call. Jobs with force priority can still download. A timed pause ends by itself, while a job pause applies only to selected jobs.",
        ),
        pause_queue,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueResume,
            "sabnzbd_resume_queue",
            "Resume queue",
            "Resumes the queue from a queue pause or timed pause and returns an empty object on acceptance or a tool error if the instance refuses the call. Individually paused jobs stay paused.",
        ),
        resume_queue,
    );
    registry.register(
        ToolSpec::new(
            Call::QueuePauseFor,
            "sabnzbd_pause_queue_for",
            "Pause queue for a time",
            "Pauses the queue for a whole number of minutes and returns an empty object on acceptance or a tool error if the instance refuses the call. The queue resumes by itself when the timed pause ends. The instance refuses this call when its config is locked, as shown by config_lock in the misc section of the instance config read.",
        ),
        pause_queue_for,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueSetSpeedLimit,
            "sabnzbd_set_speed_limit",
            "Set speed limit",
            "Sets the instance's absolute download speed limit and returns an empty object on acceptance or a tool error if the instance refuses the call. SABnzbd's \"M\" is 1,048,576 bytes, so a user's \"5 MB/s\" is 5242880. Clearing the speed limit removes the cap. The instance refuses this call when its config is locked, as shown by config_lock in the misc section of the instance config read.",
        ),
        set_speed_limit,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueSetSpeedLimitPercent,
            "sabnzbd_set_speed_limit_percent",
            "Set percentage speed limit",
            "Sets the instance's download speed limit as a percentage of bandwidth_max and returns an empty object on acceptance or a tool error if the instance refuses the call. It limits nothing while bandwidth_max is unset. The instance refuses this call when its config is locked. The misc section of sabnzbd_get_instance_config shows bandwidth_max and config_lock.",
        ),
        set_speed_limit_percent,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueClearSpeedLimit,
            "sabnzbd_clear_speed_limit",
            "Clear speed limit",
            "Clears the instance's download speed limit and returns an empty object on acceptance or a tool error if the instance refuses the call. Downloads can then run as fast as the instance can download. The instance refuses this call when its config is locked, as shown by config_lock in the misc section of the instance config read.",
        ),
        clear_speed_limit,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueSort,
            "sabnzbd_sort_queue",
            "Sort queue",
            "Sorts the whole queue by one key and returns an empty object on acceptance or a tool error if the instance refuses the call. The instance groups the sorted jobs by priority. The default is ascending order, with the smallest values first. Moving a job changes one job's position.",
        ),
        sort_queue,
    );
}

fn register_job_scheduling(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::QueuePauseJobs,
            "sabnzbd_pause_jobs",
            "Pause jobs",
            "Pauses selected queue jobs and returns an empty object on acceptance or a tool error if the instance refuses the call. The rest of the queue can keep downloading. The instance echoes even unknown job IDs, so acceptance does not tell which jobs were paused.",
        ),
        pause_jobs,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueResumeJobs,
            "sabnzbd_resume_jobs",
            "Resume jobs",
            "Resumes selected paused queue jobs and returns an empty object on acceptance or a tool error if the instance refuses the call. A queue pause stays in effect. The instance echoes even unknown job IDs, so acceptance does not tell which jobs were resumed.",
        ),
        resume_jobs,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueSetPriority,
            "sabnzbd_set_job_priority",
            "Set job priority",
            "Sets one queue job's scheduling priority and returns its new zero-based position. Changing a paused job's priority resumes it. Force priority lets a job download through a queue pause.",
        ),
        set_job_priority,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueStop,
            "sabnzbd_stop_job",
            "Stop job",
            "Stops one queue job's download, sends what it has to post-processing and returns an empty object on acceptance or a tool error if the instance refuses the call. A pause keeps the job in the queue for resuming. A stopped job can be retried from history.",
        )
        .non_idempotent(),
        stop_job,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueMoveJob,
            "sabnzbd_move_job",
            "Move job",
            "Moves one queue job and returns its new position, with 0 at the top. Moving a job can also change its priority. Sorting the queue reorders the whole queue.",
        ),
        move_job,
    );
}

fn register_job_settings(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::QueueRename,
            "sabnzbd_rename_job",
            "Rename job",
            "Renames one queue job, optionally sets its archive password and returns an empty object on acceptance or a tool error if the instance refuses the call. SABnzbd can also read a password embedded in the name as name{{password}}.",
        ),
        rename_job,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueSetCategory,
            "sabnzbd_set_job_category",
            "Set job category",
            "Sets one queue job's category and returns an empty object on acceptance or a tool error if the instance refuses the call. It takes exactly one of category and default_category set to true. The category can change where the job's files end up, and resets its post-processing level, script and priority to the defaults shown by sabnzbd_get_instance_config in section categories. The instance can report acceptance even for an unknown category.",
        ),
        set_job_category,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueSetScript,
            "sabnzbd_set_job_script",
            "Set job script",
            "Sets or removes the script run at the end of post-processing for one queue job and returns an empty object on acceptance or a tool error if the instance refuses the call. It takes exactly one of script and no_script set to true. A refusal from the instance can mean the job or the script is missing.",
        ),
        set_job_script,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueSetPostProcessingLevel,
            "sabnzbd_set_job_post_processing_level",
            "Set job post-processing level",
            "Sets how far post-processing goes for one queue job and returns an empty object on acceptance or a tool error if the instance refuses the call. Each level includes the ones before it. The script is set separately. A missing job can produce a generic refusal.",
        ),
        set_job_post_processing_level,
    );
}

async fn list_queue(client: &SabnzbdClient, params: ListQueue) -> Result<Queue, ToolError> {
    Ok(client.queue().list(&params.query()).await?)
}

async fn delete_queue_jobs(
    client: &SabnzbdClient,
    params: DeleteQueueJobs,
) -> Result<DeletedJobs, ToolError> {
    let (jobs, options) = params.into_parts();
    let sabnzbd_core::DeletedJobs {
        mut deleted_job_ids,
        mut not_found_job_ids,
        ..
    } = client.queue().delete(&jobs, &options).await?;
    Ok(DeletedJobs {
        deleted_job_count: count_and_cap(&mut deleted_job_ids),
        deleted_job_ids,
        not_found_job_count: count_and_cap(&mut not_found_job_ids),
        not_found_job_ids,
    })
}

async fn delete_all_queue_jobs(
    client: &SabnzbdClient,
    params: DeleteAllQueueJobs,
) -> Result<DeletedAllQueueJobs, ToolError> {
    let mut options = QueueDeleteAll::new();
    if let Some(search) = params.search {
        options = options.search(search);
    }
    let mut deleted_job_ids = client.queue().delete_all(&options).await?.deleted_job_ids;
    Ok(DeletedAllQueueJobs {
        deleted_job_count: count_and_cap(&mut deleted_job_ids),
        deleted_job_ids,
    })
}

async fn pause_queue(client: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
    client.queue().pause().await?;
    Ok(())
}

async fn resume_queue(client: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
    client.queue().resume().await?;
    Ok(())
}

async fn pause_queue_for(client: &SabnzbdClient, params: PauseFor) -> Result<(), ToolError> {
    client.queue().pause_for(params.minutes).await?;
    Ok(())
}

async fn set_speed_limit(client: &SabnzbdClient, params: SpeedLimit) -> Result<(), ToolError> {
    client
        .queue()
        .set_speed_limit(params.bytes_per_second)
        .await?;
    Ok(())
}

async fn set_speed_limit_percent(
    client: &SabnzbdClient,
    params: SpeedLimitPercent,
) -> Result<(), ToolError> {
    client
        .queue()
        .set_speed_limit_percent(params.percent)
        .await?;
    Ok(())
}

async fn clear_speed_limit(client: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
    client.queue().clear_speed_limit().await?;
    Ok(())
}

async fn sort_queue(client: &SabnzbdClient, params: SortQueue) -> Result<(), ToolError> {
    let direction = if params.descending {
        SortDirection::Descending
    } else {
        SortDirection::Ascending
    };
    client.queue().sort(params.key, direction).await?;
    Ok(())
}

async fn pause_jobs(client: &SabnzbdClient, params: QueueJobs) -> Result<(), ToolError> {
    client.queue().pause_jobs(&params.job_ids).await?;
    Ok(())
}

async fn resume_jobs(client: &SabnzbdClient, params: QueueJobs) -> Result<(), ToolError> {
    client.queue().resume_jobs(&params.job_ids).await?;
    Ok(())
}

async fn set_job_priority(
    client: &SabnzbdClient,
    params: SetPriority,
) -> Result<JobPosition, ToolError> {
    Ok(client
        .queue()
        .set_priority(&params.job_id, params.priority)
        .await?)
}

async fn stop_job(client: &SabnzbdClient, params: QueueJob) -> Result<(), ToolError> {
    client.queue().stop(&params.job_id).await?;
    Ok(())
}

async fn move_job(client: &SabnzbdClient, params: MoveJob) -> Result<JobPosition, ToolError> {
    Ok(client
        .queue()
        .move_job(&params.job_id, params.position)
        .await?)
}

async fn rename_job(client: &SabnzbdClient, params: RenameJob) -> Result<(), ToolError> {
    client
        .queue()
        .rename(&params.job_id, &params.name, params.password.as_deref())
        .await?;
    Ok(())
}

async fn set_job_category(client: &SabnzbdClient, params: SetCategory) -> Result<(), ToolError> {
    let category = match (params.category, params.default_category) {
        (Some(category), false) => category,
        (None, true) => input::CategoryName::DEFAULT,
        _ => {
            return Err(String::from(
                "expected exactly one of category and default_category set to true",
            )
            .into());
        }
    };
    client
        .queue()
        .set_category(&params.job_id, &category)
        .await?;
    Ok(())
}

async fn set_job_script(client: &SabnzbdClient, params: SetScript) -> Result<(), ToolError> {
    let script = match (params.script, params.no_script) {
        (Some(script), false) => input::ScriptChoice::Named(script),
        (None, true) => input::ScriptChoice::NoScript,
        _ => {
            return Err(
                String::from("expected exactly one of script and no_script set to true").into(),
            );
        }
    };
    client.queue().set_script(&params.job_id, &script).await?;
    Ok(())
}

async fn set_job_post_processing_level(
    client: &SabnzbdClient,
    params: SetProcessingLevel,
) -> Result<(), ToolError> {
    client
        .queue()
        .set_post_processing_level(&params.job_id, params.post_processing_level)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{DeleteQueueJobs, ListQueue, delete_queue_jobs_prompt};
    use serde_json::json;

    #[test]
    fn delete_prompt_lists_the_first_ten_ids_and_counts_the_rest() {
        let params: DeleteQueueJobs = serde_json::from_value(json!({
            "job_ids": (1..=12).map(|id| id.to_string()).collect::<Vec<_>>()
        }))
        .unwrap();
        let message = delete_queue_jobs_prompt(&params);
        assert_eq!(
            message,
            "Delete 12 queue jobs? What they have downloaded so far stays in the temporary folder. This cannot be undone.\nJobs: \"1\", \"2\", \"3\", \"4\", \"5\", \"6\", \"7\", \"8\", \"9\", \"10\" and 2 more"
        );
    }

    #[test]
    fn queue_params_structs_deny_unknown_fields() {
        let unexpected = json!({"job_ids":["seven"], "extra":true});
        for error in [
            serde_json::from_value::<ListQueue>(unexpected.clone()).err(),
            serde_json::from_value::<DeleteQueueJobs>(unexpected).err(),
        ] {
            assert!(error.unwrap().to_string().contains("unknown field `extra`"));
        }
    }
}
