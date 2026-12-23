//! Job file tools for inspecting, reordering and deleting files within a queue job.

use std::num::NonZeroU32;

use sabnzbd_core::input::{FileEnd, NonEmpty};
use sabnzbd_core::{Call, FileMove, JobFile, JobFileId, JobId, SabnzbdClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::budget::Narrowing;
use super::confirm::format_ids;
use super::error::ToolError;
use super::registry::{ToolRegistry, ToolSpec};
use super::{MAX_RESULT_IDS, count_and_cap};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListJobFiles {
    /// Queue job ID from `sabnzbd_list_queue`.
    job_id: JobId,
    /// Number of job files to skip from the top. The default is zero.
    #[serde(default)]
    start: usize,
    /// Maximum job files to return. The default of 100 leaves later files for another page.
    #[serde(default = "default_file_limit")]
    #[schemars(range(min = 1))]
    limit: usize,
}

const fn default_file_limit() -> usize {
    100
}

#[derive(Serialize, JsonSchema)]
struct ListedJobFiles {
    job_files: Vec<JobFile>,
    total: usize,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MoveJobFiles {
    /// Queue job ID from `sabnzbd_list_queue`.
    job_id: JobId,
    /// IDs of the job files to move, from `sabnzbd_list_job_files`.
    file_ids: NonEmpty<JobFileId>,
    /// Moves the selected job files to the top or bottom of their job.
    #[serde(default)]
    to: Option<FileEnd>,
    /// Moves the selected job files up by this many positions.
    #[serde(default)]
    up: Option<NonZeroU32>,
    /// Moves the selected job files down by this many positions.
    #[serde(default)]
    down: Option<NonZeroU32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteJobFiles {
    /// Queue job ID from `sabnzbd_list_queue`.
    job_id: JobId,
    /// IDs of the job files to delete, from `sabnzbd_list_job_files`.
    file_ids: NonEmpty<JobFileId>,
}

#[derive(Serialize, JsonSchema)]
struct DeletedJobFiles {
    /// Total number of deleted job file IDs.
    deleted_job_file_count: usize,
    /// First 100 deleted job file IDs, in order.
    #[schemars(length(max = MAX_RESULT_IDS))]
    deleted_job_file_ids: Vec<JobFileId>,
    /// Total number of requested job file IDs not found.
    not_found_job_file_count: usize,
    /// First 100 requested job file IDs not found, in order.
    #[schemars(length(max = MAX_RESULT_IDS))]
    not_found_job_file_ids: Vec<JobFileId>,
}

fn delete_job_files_prompt(params: &DeleteJobFiles) -> String {
    let count = params.file_ids.len();
    let noun = if count == 1 { "file" } else { "files" };
    let ids = format_ids(params.file_ids.iter().map(JobFileId::as_str));
    format!(
        "Delete {count} job {noun} from queue job {}? The instance will not download them. This cannot be undone.\nJob files: {ids}",
        params.job_id.as_str()
    )
}

pub(super) fn register(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::QueueFiles,
            "sabnzbd_list_job_files",
            "List job files",
            "Lists job files for one queue job and returns a page of files and the total before paging. The default page holds up to 100 job files and leaves later files for another page. An unknown queue job returns the same empty list as a job with no files.",
        )
        .narrowing(Narrowing::new(&["limit", "start"])),
        list_job_files,
    );
    registry.register(
        ToolSpec::new(
            Call::QueueMoveFiles,
            "sabnzbd_move_job_files",
            "Move job files",
            "Moves job files within one queue job and returns an empty object on acceptance or a tool error if the instance refuses the call. The move takes exactly one of to, up, or down. The instance reports acceptance even for an unknown queue job.",
        )
        .non_idempotent(),
        move_job_files,
    );
    registry.register_confirming(
        ToolSpec::new(
            Call::QueueDeleteFiles,
            "sabnzbd_delete_job_files",
            "Delete job files",
            "Deletes selected job files from one queue job and returns the total count and first 100 IDs for each group of deleted and missing IDs. This skips files in a job by removing them from its download for good. The rest of the queue job stays in place.",
        ),
        delete_job_files_prompt,
        delete_job_files,
    );
}

async fn list_job_files(
    client: &SabnzbdClient,
    params: ListJobFiles,
) -> Result<ListedJobFiles, ToolError> {
    if params.limit == 0 {
        return Err("limit: expected at least one job file per page"
            .to_owned()
            .into());
    }
    let files = client.queue().files(&params.job_id).await?.job_files;
    let total = files.len();
    Ok(ListedJobFiles {
        job_files: files
            .into_iter()
            .skip(params.start)
            .take(params.limit)
            .collect(),
        total,
    })
}

async fn move_job_files(client: &SabnzbdClient, params: MoveJobFiles) -> Result<(), ToolError> {
    let direction = match (params.to, params.up, params.down) {
        (Some(end), None, None) => end.into(),
        (None, Some(up), None) => FileMove::Up(up),
        (None, None, Some(down)) => FileMove::Down(down),
        _ => return Err("expected exactly one of to, up, or down".to_owned().into()),
    };
    client
        .queue()
        .move_files(&params.job_id, &params.file_ids, direction)
        .await?;
    Ok(())
}

async fn delete_job_files(
    client: &SabnzbdClient,
    params: DeleteJobFiles,
) -> Result<DeletedJobFiles, ToolError> {
    let sabnzbd_core::DeletedJobFiles {
        mut deleted_job_file_ids,
        mut not_found_job_file_ids,
        ..
    } = client
        .queue()
        .delete_files(&params.job_id, &params.file_ids)
        .await?;
    Ok(DeletedJobFiles {
        deleted_job_file_count: count_and_cap(&mut deleted_job_file_ids),
        deleted_job_file_ids,
        not_found_job_file_count: count_and_cap(&mut not_found_job_file_ids),
        not_found_job_file_ids,
    })
}

#[cfg(test)]
mod tests {
    use sabnzbd_core::Call;
    use serde_json::json;

    use crate::tools::test_support::{
        assert_no_requests, call_error, call_tool, confirmable_error, confirmation_prompt,
        request_count, tools_for, untouched_upstream, upstream, valid_arguments,
    };

    const FILE_JOB: &str = "f9838c8a-1f92-4f4f-842e-732ceba7bf34";
    const FILE_ID: &str = "SABnzbd_nzf_f8v_1528";

    #[tokio::test]
    async fn job_file_pages_keep_the_total() {
        let (server, _) = upstream().await;
        let name = "sabnzbd_list_job_files";
        let tools = tools_for(&server);
        let job = valid_arguments(Call::QueueFiles)["job_id"].clone();
        let page = crate::tools::test_support::structured(
            call_tool(&tools, name, json!({"job_id": job})).await,
        );
        assert_eq!(page["total"], 4);
        assert_eq!(page["job_files"].as_array().unwrap().len(), 4);
        let past_end = crate::tools::test_support::structured(
            call_tool(&tools, name, json!({"job_id": job, "start": 4})).await,
        );
        assert_eq!(past_end, json!({"job_files": [], "total": 4}));
        assert_eq!(request_count(&server).await, 2);
    }

    #[tokio::test]
    async fn file_moves_reject_missing_conflicting_or_invalid_directions() {
        let server = untouched_upstream().await;
        let tools = tools_for(&server);
        let name = "sabnzbd_move_job_files";
        for (direction, expected) in [
            (json!({}), "exactly one of to, up, or down"),
            (json!({"to":"top","up":1}), "exactly one of to, up, or down"),
            (json!({"up":1,"down":1}), "exactly one of to, up, or down"),
            (json!({"to":"sideways"}), "sideways"),
            (json!({"down":0}), "nonzero"),
        ] {
            let mut args = json!({"job_id": FILE_JOB, "file_ids": [FILE_ID]});
            args.as_object_mut()
                .unwrap()
                .extend(direction.as_object().unwrap().clone());
            let message = call_error(&tools, name, args).await;
            assert!(message.contains(expected), "{message}");
        }
        let invalid_page = call_error(
            &tools,
            "sabnzbd_list_job_files",
            json!({"job_id": FILE_JOB, "limit": 0}),
        )
        .await;
        assert!(invalid_page.starts_with("limit:"), "{invalid_page}");
        assert_no_requests(&server).await;
    }

    #[tokio::test]
    async fn invalid_file_delete_arguments_fail_before_confirmation() {
        let server = untouched_upstream().await;
        let tools = tools_for(&server);
        for (args, field) in [
            (json!({"job_id":"all", "file_ids":[FILE_ID]}), "job_id"),
            (json!({"job_id":FILE_JOB, "file_ids":[]}), "file_ids"),
            (json!({"job_id":FILE_JOB, "file_ids":[" "]}), "file_ids"),
            (json!({"job_id":FILE_JOB, "file_ids":["a,b"]}), "file_ids"),
        ] {
            let message = confirmable_error(&tools, "sabnzbd_delete_job_files", args).await;
            assert!(message.contains(field), "{message}");
        }
        assert_no_requests(&server).await;
    }

    #[tokio::test]
    async fn delete_job_files_prompts_before_sending() {
        let server = untouched_upstream().await;
        let tools = tools_for(&server);
        let expected = format!(
            "Delete 1 job file from queue job {FILE_JOB}? The instance will not download them. This cannot be undone.\nJob files: {FILE_ID}"
        );
        assert_eq!(
            confirmation_prompt(
                &tools,
                "sabnzbd_delete_job_files",
                json!({"job_id":FILE_JOB, "file_ids":[FILE_ID]}),
            )
            .await,
            expected
        );
        assert_no_requests(&server).await;
    }
}
