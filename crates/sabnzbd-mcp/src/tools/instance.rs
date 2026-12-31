//! Reads and controls for the `SABnzbd` instance.

use sabnzbd_core::{
    Call, Categories, CredentialResult, InstanceStatus, SabnzbdClient, Scripts, StatusOptions,
    VersionResult, Warnings,
};
use schemars::JsonSchema;
use serde::Deserialize;

use super::error::ToolError;
use super::registry::{EmptyParams, ToolRegistry, ToolSpec};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetInstanceStatus {
    /// Includes the dashboard when true. Omitted or false skips the external address lookup.
    #[serde(default)]
    include_dashboard: bool,
}

pub(super) fn register(registry: &mut ToolRegistry) {
    register_reads(registry);
    register_controls(registry);
}

fn register_reads(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::Version,
            "sabnzbd_get_version",
            "Get version",
            "Gets the SABnzbd instance version and returns its version string.",
        ),
        get_version,
    );
    registry.register(
        ToolSpec::new(
            Call::CheckCredential,
            "sabnzbd_check_credential",
            "Check credential",
            "Checks the configured credential and returns the kind of key the instance reports. An invalid key is refused.",
        ),
        check_credential,
    );
    registry.register(
        ToolSpec::new(
            Call::InstanceStatus,
            "sabnzbd_get_instance_status",
            "Get instance status",
            "Gets the instance status with the folders the instance is using now, its servers, warnings and orphaned jobs. The sabnzbd_get_instance_config tool gives the settings behind those folders. The dashboard is skipped by default. Including it asks an outside service for the instance's public address, which can be rate-limited or take 3 to 8 seconds without working DNS; from SABnzbd 5.2 on, a successful answer is kept for 10 minutes.",
        )
        .open_world(),
        get_instance_status,
    );
    registry.register(
        ToolSpec::new(
            Call::InstanceWarnings,
            "sabnzbd_list_warnings",
            "List warnings",
            "Lists warnings and errors the instance has logged. Each warning records a past event.",
        ),
        list_warnings,
    );
    registry.register(
        ToolSpec::new(
            Call::InstanceCategories,
            "sabnzbd_list_categories",
            "List categories",
            "Lists category names, with \"*\" for the default category. If the default category was removed outside this toolkit, reading the list rebuilds it and resets movies, tv, audio and software to their defaults.",
        ),
        list_categories,
    );
    registry.register(
        ToolSpec::new(
            Call::InstanceScripts,
            "sabnzbd_list_scripts",
            "List scripts",
            "Lists available post-processing script names. The instance's leading None choice is omitted.",
        ),
        list_scripts,
    );
}

fn register_controls(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::InstancePausePostProcessing,
            "sabnzbd_pause_post_processing",
            "Pause post-processing",
            "Pauses post-processing and returns an empty object on acceptance or a tool error if the instance refuses the call. The queue and individual job pauses are controlled separately.",
        ),
        pause_post_processing,
    );
    registry.register(
        ToolSpec::new(
            Call::InstanceResumePostProcessing,
            "sabnzbd_resume_post_processing",
            "Resume post-processing",
            "Resumes post-processing and returns an empty object on acceptance or a tool error if the instance refuses the call. The queue and individual job pauses are controlled separately.",
        ),
        resume_post_processing,
    );
    registry.register(
        ToolSpec::new(
            Call::InstanceReadRssFeeds,
            "sabnzbd_read_rss_feeds",
            "Read RSS feeds",
            "Asks the instance to fetch its configured RSS feeds now and returns an empty object on acceptance or a tool error if the instance refuses the call. Matching feed entries can add jobs. The instance config read shows the feeds and their settings in the rss section.",
        )
        .non_idempotent()
        .open_world(),
        read_rss_feeds,
    );
    registry.register(
        ToolSpec::new(
            Call::InstanceScanWatchedFolder,
            "sabnzbd_scan_watched_folder",
            "Scan watched folder",
            "Asks the instance to scan its watched folder now for NZBs to add and returns an empty object on acceptance or a tool error if the instance refuses the call. The instance config read shows the watched folder in the dirscan_dir setting in section misc.",
        )
        .non_idempotent(),
        scan_watched_folder,
    );
}

async fn get_version(client: &SabnzbdClient, _: EmptyParams) -> Result<VersionResult, ToolError> {
    Ok(client.version().await?)
}

async fn check_credential(
    client: &SabnzbdClient,
    _: EmptyParams,
) -> Result<CredentialResult, ToolError> {
    Ok(client.check_credential().await?)
}

async fn get_instance_status(
    client: &SabnzbdClient,
    params: GetInstanceStatus,
) -> Result<InstanceStatus, ToolError> {
    let options = StatusOptions::new();
    let options = if params.include_dashboard {
        options
    } else {
        options.skip_dashboard()
    };
    Ok(client.instance().status(&options).await?)
}

async fn list_warnings(client: &SabnzbdClient, _: EmptyParams) -> Result<Warnings, ToolError> {
    Ok(client.instance().warnings().await?)
}

async fn list_categories(client: &SabnzbdClient, _: EmptyParams) -> Result<Categories, ToolError> {
    Ok(client.instance().categories().await?)
}

async fn list_scripts(client: &SabnzbdClient, _: EmptyParams) -> Result<Scripts, ToolError> {
    Ok(client.instance().scripts().await?)
}

async fn pause_post_processing(client: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
    client.instance().pause_post_processing().await?;
    Ok(())
}

async fn resume_post_processing(client: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
    client.instance().resume_post_processing().await?;
    Ok(())
}

async fn read_rss_feeds(client: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
    client.instance().read_rss_feeds().await?;
    Ok(())
}

async fn scan_watched_folder(client: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
    client.instance().scan_watched_folder().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use sabnzbd_core::{Credential, StatusOptions};
    use sabnzbd_test_support::{capture_instance, core_call};
    use serde_json::{Value, json};
    use wiremock::MockServer;

    use crate::tools::test_support::{
        TEST_API_KEY, assert_succeeded, call_tool, mount_capture, request_count, structured,
        tools_for,
    };

    #[tokio::test]
    async fn check_credential_returns_the_instances_classification() {
        let server = capture_instance(
            Credential::api_key(TEST_API_KEY),
            "10-gates/04-auth-key-nzb.json",
            1,
            core_call!(c, c.check_credential()),
        )
        .await
        .unwrap();
        let result = call_tool(&tools_for(&server), "sabnzbd_check_credential", json!({})).await;
        assert_eq!(structured(result), json!({"credential":"nzb_key"}));
    }

    #[tokio::test]
    async fn instance_status_only_requests_the_dashboard_when_enabled() {
        let server = MockServer::start().await;
        let tools = tools_for(&server);
        for (invoke, file, count) in [
            (
                core_call!(
                    c,
                    c.instance().status(&StatusOptions::new().skip_dashboard())
                ),
                "50-status/02-status-skip-dashboard.json",
                2,
            ),
            (
                core_call!(c, c.instance().status(&StatusOptions::default())),
                "50-status/01-status.json",
                1,
            ),
        ] {
            mount_capture(&server, invoke, file, count).await;
        }
        for (arguments, include_dashboard) in [
            (json!({}), false),
            (json!({"include_dashboard": false}), false),
            (json!({"include_dashboard": true}), true),
        ] {
            let name = "sabnzbd_get_instance_status";
            let result = call_tool(&tools, name, arguments).await;
            assert_succeeded(&result, name);
            let body = structured(result);
            if include_dashboard {
                assert!(body.get("dashboard").is_some_and(Value::is_object));
            } else {
                assert!(body.get("dashboard").is_none());
            }
        }
        // Two reference requests and three tool calls.
        assert_eq!(request_count(&server).await, 2 + 3);
    }
}
