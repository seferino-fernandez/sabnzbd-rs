//! Tools for jobs left in the instance's temporary folder.

use sabnzbd_core::{Call, SabnzbdClient, input};
use schemars::JsonSchema;
use serde::Deserialize;

use super::error::ToolError;
use super::registry::{EmptyParams, ToolRegistry, ToolSpec};

const DELETE_ALL_ORPHANED_JOBS_PROMPT: &str = "Delete every orphaned job: each folder in the temporary folder that no job owns, and every file in it? This cannot be undone.";

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OrphanedJob {
    /// Folder name from `orphaned_jobs` in the result of `sabnzbd_get_instance_status`.
    #[schemars(length(min = 1))]
    folder: input::NonBlank,
}

fn delete_orphaned_job_prompt(params: &OrphanedJob) -> String {
    format!(
        "Delete the orphaned job {:?}: the folder and every file in it? This cannot be undone.",
        params.folder.as_str()
    )
}

pub(super) fn register(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::OrphanedJobsRetry,
            "sabnzbd_retry_orphaned_job",
            "Retry orphaned job",
            "Retries one orphaned job by folder name without reporting its new ID and returns an empty object on acceptance or a tool error if the instance refuses the call. The folder names are in orphaned_jobs from sabnzbd_get_instance_status. The tool sabnzbd_retry_all_orphaned_jobs retries them in bulk. The instance can accept a missing folder and reports a name outside the temporary folder as a missing job.",
        )
        .non_idempotent(),
        retry_orphaned_job,
    );
    registry.register(
        ToolSpec::new(
            Call::OrphanedJobsRetryAll,
            "sabnzbd_retry_all_orphaned_jobs",
            "Retry all orphaned jobs",
            "Retries all orphaned jobs and returns an empty object on acceptance or a tool error if the instance refuses the call. The folder names are in orphaned_jobs from sabnzbd_get_instance_status. The tool sabnzbd_retry_orphaned_job selects one folder. Retried jobs get new IDs, which this call does not return.",
        )
        .non_idempotent(),
        retry_all_orphaned_jobs,
    );
    registry.register_confirming(
        ToolSpec::new(
            Call::OrphanedJobsDelete,
            "sabnzbd_delete_orphaned_job",
            "Delete orphaned job",
            "Permanently deletes one orphaned job's folder and every file in it and returns an empty object on acceptance or a tool error if the instance refuses the call. The folder names are in orphaned_jobs from sabnzbd_get_instance_status. The tool sabnzbd_delete_all_orphaned_jobs deletes them in bulk. The instance can accept a missing folder and reports a name outside the temporary folder as a missing job.",
        ),
        delete_orphaned_job_prompt,
        delete_orphaned_job,
    );
    registry.register_confirming(
        ToolSpec::new(
            Call::OrphanedJobsDeleteAll,
            "sabnzbd_delete_all_orphaned_jobs",
            "Delete all orphaned jobs",
            "Permanently deletes every orphaned job's folder and all files in those folders and returns an empty object on acceptance or a tool error if the instance refuses the call. The folder names are in orphaned_jobs from sabnzbd_get_instance_status. The tool sabnzbd_delete_orphaned_job selects one folder.",
        ),
        |_: &EmptyParams| DELETE_ALL_ORPHANED_JOBS_PROMPT.to_owned(),
        delete_all_orphaned_jobs,
    );
}

async fn retry_orphaned_job(client: &SabnzbdClient, params: OrphanedJob) -> Result<(), ToolError> {
    client.orphaned_jobs().retry(&params.folder).await?;
    Ok(())
}

async fn retry_all_orphaned_jobs(client: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
    client.orphaned_jobs().retry_all().await?;
    Ok(())
}

async fn delete_orphaned_job(client: &SabnzbdClient, params: OrphanedJob) -> Result<(), ToolError> {
    client.orphaned_jobs().delete(&params.folder).await?;
    Ok(())
}

async fn delete_all_orphaned_jobs(client: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
    client.orphaned_jobs().delete_all().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::tools::test_support::{
        assert_no_requests, confirmable_error, confirmation_prompt, tools_for, untouched_upstream,
    };

    #[tokio::test]
    async fn orphaned_job_deletions_describe_what_is_lost_before_sending() {
        let server = untouched_upstream().await;
        let tools = tools_for(&server);
        for (name, arguments, expected) in [
            (
                "sabnzbd_delete_orphaned_job",
                json!({"folder": "Rig \"Orphan\"\nOther"}),
                "Delete the orphaned job \"Rig \\\"Orphan\\\"\\nOther\": the folder and every file in it? This cannot be undone.",
            ),
            (
                "sabnzbd_delete_all_orphaned_jobs",
                json!({}),
                "Delete every orphaned job: each folder in the temporary folder that no job owns, and every file in it? This cannot be undone.",
            ),
        ] {
            assert_eq!(
                confirmation_prompt(&tools, name, arguments).await,
                expected,
                "{name}"
            );
        }
        assert_no_requests(&server).await;
    }

    #[tokio::test]
    async fn blank_orphaned_job_folders_fail_before_confirmation() {
        let server = untouched_upstream().await;
        let tools = tools_for(&server);
        for folder in ["", " \t\n "] {
            let message = confirmable_error(
                &tools,
                "sabnzbd_delete_orphaned_job",
                json!({"folder": folder}),
            )
            .await;
            assert!(message.contains("expected nonblank text"), "{message}");
        }
        assert_no_requests(&server).await;
    }
}
