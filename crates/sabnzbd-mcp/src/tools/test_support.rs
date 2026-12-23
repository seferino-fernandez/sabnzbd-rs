//! The one test harness for calling MCP tools.
//!
//! Every tool test calls through [`ServerHandler::call_tool`], the path a real
//! request takes, so argument checks, destructive-tool
//! confirmation and the response budget apply exactly as they do in
//! production.

use std::collections::HashMap;
use std::num::NonZeroU32;

use super::AppTools;
use crate::config::McpConfig;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ClientCapabilities, JsonObject,
    NumberOrString, ProtocolVersion, Tool,
};
use rmcp::service::{RequestContext, serve_directly};
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use sabnzbd_core::{
    AddOptions, Call, Config, Credential, DeleteOptions, FileMove, HistoryBulkFilter, HistoryQuery,
    InstanceConfigQuery, JobFileId, JobId, NzbUpload, QueueDeleteAll, QueueQuery, QueueSortKey,
    RetryOptions, SabnzbdClientBuilder, Section, SortDirection, StatusOptions, input,
};
use sabnzbd_test_support::{
    CoreCall, RequestBody, TINY_NZB, core_call, json_reply, mock_for, reference_body,
};
use serde_json::{Value, json};
use tokio::sync::OnceCell;
use wiremock::matchers::{any, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The API key every test client sends in the form.
pub(crate) const TEST_API_KEY: &str = "test-key";

/// Reference arguments, core call and capture reply for one MCP tool.
pub(crate) struct ToolCase {
    pub(crate) call: Call,
    pub(crate) arguments: &'static str,
    pub(crate) invoke: CoreCall,
    pub(crate) reply: &'static str,
}

/// Reference examples covering every registered MCP tool.
pub(crate) const TOOL_CASES: &[ToolCase] = &[
    ToolCase {
        call: Call::QueueFiles,
        arguments: r#"{"job_id":"745397fa-4954-4481-aa0e-970db15ed158","start":1,"limit":2}"#,
        invoke: core_call!(
            c,
            c.queue()
                .files(&JobId::new("745397fa-4954-4481-aa0e-970db15ed158")?)
        ),
        reply: "35-files/01-get-files-partway.json",
    },
    ToolCase {
        call: Call::QueueMoveFiles,
        arguments: r#"{"job_id":"f9838c8a-1f92-4f4f-842e-732ceba7bf34","file_ids":["SABnzbd_nzf_f8v_1528"],"down":1}"#,
        invoke: core_call!(
            c,
            c.queue().move_files(
                &JobId::new("f9838c8a-1f92-4f4f-842e-732ceba7bf34")?,
                &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_f8v_1528")?),
                FileMove::Down(NonZeroU32::MIN)
            )
        ),
        reply: "30-queue/69-move-nzf-bulk-down.json",
    },
    ToolCase {
        call: Call::QueueDeleteFiles,
        arguments: r#"{"job_id":"f9838c8a-1f92-4f4f-842e-732ceba7bf34","file_ids":["SABnzbd_nzf_l0ca5y79","SABnzbd_nzf_nope"]}"#,
        invoke: core_call!(
            c,
            c.queue().delete_files(
                &JobId::new("f9838c8a-1f92-4f4f-842e-732ceba7bf34")?,
                &input::NonEmpty::new([
                    JobFileId::new("SABnzbd_nzf_l0ca5y79")?,
                    JobFileId::new("SABnzbd_nzf_nope")?
                ])?
            )
        ),
        reply: "30-queue/73-delete-nzf-mixed.json",
    },
    ToolCase {
        call: Call::QueueDeleteAll,
        arguments: r#"{"search":"golf"}"#,
        invoke: core_call!(
            c,
            c.queue()
                .delete_all(&QueueDeleteAll::new().search(input::NonBlank::new("golf")?))
        ),
        reply: "30-queue/93-purge-search.json",
    },
    ToolCase {
        call: Call::Version,
        arguments: "{}",
        invoke: core_call!(c, c.version()),
        reply: "00-fresh/01-version.json",
    },
    ToolCase {
        call: Call::CheckCredential,
        arguments: "{}",
        invoke: core_call!(c, c.check_credential()),
        reply: "10-gates/03-auth-key-api.json",
    },
    ToolCase {
        call: Call::QueueList,
        arguments: "{}",
        invoke: core_call!(
            c,
            c.queue()
                .list(&QueueQuery::new().limit(input::list_limit(20)?))
        ),
        reply: "30-queue/19-queue.json",
    },
    ToolCase {
        call: Call::QueueDelete,
        arguments: r#"{"job_ids":["8a2c60ee-c893-4beb-9b6b-551263b03c90","SABnzbd_nzo_doesnotexist"]}"#,
        invoke: core_call!(
            c,
            c.queue().delete(
                &input::NonEmpty::new([
                    JobId::new("8a2c60ee-c893-4beb-9b6b-551263b03c90")?,
                    JobId::new("SABnzbd_nzo_doesnotexist")?
                ])?,
                &DeleteOptions::default()
            )
        ),
        reply: "30-queue/92-delete-mixed.json",
    },
    ToolCase {
        call: Call::QueueAddUrl,
        arguments: r#"{"url":"http://fakenews:8000/nzb/slow-foxtrot.nzb","name":"Rig.From.Url","category":"*","priority":"high","script":"ok.sh","no_script":false,"post_processing_level":"delete","password":"archive-pass","paused":false}"#,
        invoke: core_call!(
            c,
            c.queue().add_url(
                &input::NzbUrl::new("http://fakenews:8000/nzb/slow-foxtrot.nzb")?,
                &AddOptions::new()
                    .name("Rig.From.Url")
                    .password("archive-pass")
                    .category(input::CategoryName::DEFAULT)
                    .script(input::ScriptChoice::Named(input::ScriptName::new("ok.sh")?))
                    .priority(input::Priority::High)
                    .post_processing_level(input::PostProcessingLevel::Delete)
            )
        ),
        reply: "30-queue/10-addurl.json",
    },
    ToolCase {
        call: Call::QueueAddPath,
        arguments: r#"{"instance_path":"/nzb/pack-slow.nzb","name":"Rig.Pack","category":"movies","no_script":true,"paused":true}"#,
        invoke: core_call!(
            c,
            c.queue().add_path(
                &input::NonBlank::new("/nzb/pack-slow.nzb")?,
                &AddOptions::new()
                    .name("Rig.Pack")
                    .category(input::CategoryName::named("movies")?)
                    .script(input::ScriptChoice::NoScript)
                    .paused()
            )
        ),
        reply: "30-queue/09-addlocalfile.json",
    },
    ToolCase {
        call: Call::QueuePause,
        arguments: "{}",
        invoke: core_call!(c, c.queue().pause()),
        reply: "30-queue/01-pause.json",
    },
    ToolCase {
        call: Call::QueueResume,
        arguments: "{}",
        invoke: core_call!(c, c.queue().resume()),
        reply: "30-queue/18-resume.json",
    },
    ToolCase {
        call: Call::QueuePauseFor,
        arguments: r#"{"minutes":10}"#,
        invoke: core_call!(
            c,
            c.queue()
                .pause_for(std::time::Duration::from_secs(600).try_into()?)
        ),
        reply: "60-config/55-set-pause.json",
    },
    ToolCase {
        call: Call::QueueSetSpeedLimit,
        arguments: r#"{"bytes_per_second":204800}"#,
        invoke: core_call!(c, c.queue().set_speed_limit(204_800.try_into()?)),
        reply: "60-config/49-speedlimit-bytes.json",
    },
    ToolCase {
        call: Call::QueueSetSpeedLimitPercent,
        arguments: r#"{"percent":50}"#,
        invoke: core_call!(c, c.queue().set_speed_limit_percent(50.try_into()?)),
        reply: "60-config/45-speedlimit-percent-sign.json",
    },
    ToolCase {
        call: Call::QueueClearSpeedLimit,
        arguments: "{}",
        invoke: core_call!(c, c.queue().clear_speed_limit()),
        reply: "60-config/51-speedlimit-zero.json",
    },
    ToolCase {
        call: Call::QueueSort,
        arguments: r#"{"key":"size"}"#,
        invoke: core_call!(
            c,
            c.queue().sort(QueueSortKey::Size, SortDirection::Ascending)
        ),
        reply: "30-queue/77-sort-size.json",
    },
    ToolCase {
        call: Call::QueuePauseJobs,
        arguments: r#"{"job_ids":["21e8388e-5fe5-4ab2-b4a9-4197ae7724dc","3cea1fcb-146a-46e4-a3db-0a8fa1b03213","SABnzbd_nzo_doesnotexist"]}"#,
        invoke: core_call!(
            c,
            c.queue().pause_jobs(&input::NonEmpty::new([
                JobId::new("21e8388e-5fe5-4ab2-b4a9-4197ae7724dc")?,
                JobId::new("3cea1fcb-146a-46e4-a3db-0a8fa1b03213")?,
                JobId::new("SABnzbd_nzo_doesnotexist")?
            ])?)
        ),
        reply: "30-queue/37-queue-pause-jobs.json",
    },
    ToolCase {
        call: Call::QueueResumeJobs,
        arguments: r#"{"job_ids":["21e8388e-5fe5-4ab2-b4a9-4197ae7724dc","3cea1fcb-146a-46e4-a3db-0a8fa1b03213"]}"#,
        invoke: core_call!(
            c,
            c.queue().resume_jobs(&input::NonEmpty::new([
                JobId::new("21e8388e-5fe5-4ab2-b4a9-4197ae7724dc")?,
                JobId::new("3cea1fcb-146a-46e4-a3db-0a8fa1b03213")?
            ])?)
        ),
        reply: "30-queue/39-queue-resume-jobs.json",
    },
    ToolCase {
        call: Call::QueueSetPriority,
        arguments: r#"{"job_id":"3061944e-0660-481b-8bfe-984569d9b86b","priority":"high"}"#,
        invoke: core_call!(
            c,
            c.queue().set_priority(
                &JobId::new("3061944e-0660-481b-8bfe-984569d9b86b")?,
                input::Priority::High
            )
        ),
        reply: "30-queue/40-priority.json",
    },
    ToolCase {
        call: Call::QueueStop,
        arguments: r#"{"job_id":"d2f0ceca-dfb6-4247-ae12-a837fa6ea7ed"}"#,
        invoke: core_call!(
            c,
            c.queue()
                .stop(&JobId::new("d2f0ceca-dfb6-4247-ae12-a837fa6ea7ed")?)
        ),
        reply: "30-queue/89-priority-stop.json",
    },
    ToolCase {
        call: Call::QueueMoveJob,
        arguments: r#"{"job_id":"3061944e-0660-481b-8bfe-984569d9b86b","position":0}"#,
        invoke: core_call!(
            c,
            c.queue()
                .move_job(&JobId::new("3061944e-0660-481b-8bfe-984569d9b86b")?, 0)
        ),
        reply: "30-queue/57-switch-index.json",
    },
    ToolCase {
        call: Call::QueueRename,
        arguments: r#"{"job_id":"3061944e-0660-481b-8bfe-984569d9b86b","name":"Rig.Renamed.Again","password":"pw-in-value3"}"#,
        invoke: core_call!(
            c,
            c.queue().rename(
                &JobId::new("3061944e-0660-481b-8bfe-984569d9b86b")?,
                &input::NonBlank::new("Rig.Renamed.Again")?,
                Some("pw-in-value3")
            )
        ),
        reply: "30-queue/52-rename-with-password.json",
    },
    ToolCase {
        call: Call::QueueSetCategory,
        arguments: r#"{"job_id":"3061944e-0660-481b-8bfe-984569d9b86b","category":"movies","default_category":false}"#,
        invoke: core_call!(
            c,
            c.queue().set_category(
                &JobId::new("3061944e-0660-481b-8bfe-984569d9b86b")?,
                &input::CategoryName::named("movies")?
            )
        ),
        reply: "30-queue/59-change-cat.json",
    },
    ToolCase {
        call: Call::QueueSetScript,
        arguments: r#"{"job_id":"3061944e-0660-481b-8bfe-984569d9b86b","script":"sleep.sh","no_script":false}"#,
        invoke: core_call!(
            c,
            c.queue().set_script(
                &JobId::new("3061944e-0660-481b-8bfe-984569d9b86b")?,
                &input::ScriptChoice::Named(input::ScriptName::new("sleep.sh")?)
            )
        ),
        reply: "30-queue/62-change-script.json",
    },
    ToolCase {
        call: Call::QueueSetPostProcessingLevel,
        arguments: r#"{"job_id":"3061944e-0660-481b-8bfe-984569d9b86b","post_processing_level":"repair"}"#,
        invoke: core_call!(
            c,
            c.queue().set_post_processing_level(
                &JobId::new("3061944e-0660-481b-8bfe-984569d9b86b")?,
                input::PostProcessingLevel::Repair
            )
        ),
        reply: "30-queue/64-change-opts.json",
    },
    ToolCase {
        call: Call::HistoryList,
        arguments: "{}",
        invoke: core_call!(
            c,
            c.history()
                .list(&HistoryQuery::new().limit(input::list_limit(20)?))
        ),
        reply: "40-history/04-history-page.json",
    },
    ToolCase {
        call: Call::HistoryRetry,
        arguments: r#"{"job_id":"2156828d-f499-479f-8eb7-ec1d0ac7af55"}"#,
        invoke: core_call!(
            c,
            c.history().retry(
                &JobId::new("2156828d-f499-479f-8eb7-ec1d0ac7af55")?,
                &RetryOptions::new()
            )
        ),
        reply: "40-history/29-retry.json",
    },
    ToolCase {
        call: Call::HistoryRetryAll,
        arguments: "{}",
        invoke: core_call!(c, c.history().retry_all()),
        reply: "40-history/36-retry-all.json",
    },
    ToolCase {
        call: Call::HistoryAbortPostProcessing,
        arguments: r#"{"job_id":"abb107bb-e47c-4400-b73c-7abaccad0489"}"#,
        invoke: core_call!(
            c,
            c.history()
                .abort_post_processing(&JobId::new("abb107bb-e47c-4400-b73c-7abaccad0489")?)
        ),
        reply: "40-history/24-cancel-pp-first.json",
    },
    ToolCase {
        call: Call::HistoryDelete,
        arguments: r#"{"job_ids":["224dea1a-f84f-4960-8731-61a836706f36","851f96e0-4fd6-42b1-b228-eb6bf53ef0c4"],"delete_files":true}"#,
        invoke: core_call!(
            c,
            c.history().delete(
                &input::NonEmpty::new([
                    JobId::new("224dea1a-f84f-4960-8731-61a836706f36")?,
                    JobId::new("851f96e0-4fd6-42b1-b228-eb6bf53ef0c4")?
                ])?,
                &DeleteOptions::new().delete_files()
            )
        ),
        reply: "40-history/47-delete-several-with-files.json",
    },
    ToolCase {
        call: Call::HistoryDeleteAll,
        arguments: r#"{"only":"completed","search":"Tiny.1","delete_files":true}"#,
        invoke: core_call!(
            c,
            c.history().delete_all(
                &HistoryBulkFilter::new()
                    .completed_only()
                    .search(input::NonBlank::new("Tiny.1")?),
                &DeleteOptions::new().delete_files()
            )
        ),
        reply: "40-history/49-delete-completed-search.json",
    },
    ToolCase {
        call: Call::HistoryArchive,
        arguments: r#"{"job_ids":["ce9603e3-b881-47d8-89c2-9e068a7ca602"]}"#,
        invoke: core_call!(
            c,
            c.history().archive(&input::NonEmpty::new([JobId::new(
                "ce9603e3-b881-47d8-89c2-9e068a7ca602"
            )?])?)
        ),
        reply: "40-history/41-delete.json",
    },
    ToolCase {
        call: Call::HistoryArchiveAll,
        arguments: r#"{"only":"failed"}"#,
        invoke: core_call!(
            c,
            c.history()
                .archive_all(&HistoryBulkFilter::new().failed_only())
        ),
        reply: "40-history/48-delete-failed.json",
    },
    ToolCase {
        call: Call::HistoryMarkCompleted,
        arguments: r#"{"job_ids":["ff497d1d-73fc-4241-92f0-0953b5fdb061"]}"#,
        invoke: core_call!(
            c,
            c.history()
                .mark_completed(&input::NonEmpty::new([JobId::new(
                    "ff497d1d-73fc-4241-92f0-0953b5fdb061"
                )?])?)
        ),
        reply: "40-history/39-mark-as-completed.json",
    },
    ToolCase {
        call: Call::InstanceStatus,
        arguments: "{}",
        invoke: core_call!(
            c,
            c.instance().status(&StatusOptions::new().skip_dashboard())
        ),
        reply: "50-status/13-status-orphans.json",
    },
    ToolCase {
        call: Call::InstanceWarnings,
        arguments: "{}",
        invoke: core_call!(c, c.instance().warnings()),
        reply: "50-status/09-warnings.json",
    },
    ToolCase {
        call: Call::InstanceCategories,
        arguments: "{}",
        invoke: core_call!(c, c.instance().categories()),
        reply: "70-control/03-get-cats.json",
    },
    ToolCase {
        call: Call::InstanceScripts,
        arguments: "{}",
        invoke: core_call!(c, c.instance().scripts()),
        reply: "70-control/04-get-scripts.json",
    },
    ToolCase {
        call: Call::InstancePausePostProcessing,
        arguments: "{}",
        invoke: core_call!(c, c.instance().pause_post_processing()),
        reply: "70-control/28-pause-pp.json",
    },
    ToolCase {
        call: Call::InstanceResumePostProcessing,
        arguments: "{}",
        invoke: core_call!(c, c.instance().resume_post_processing()),
        reply: "70-control/29-resume-pp.json",
    },
    ToolCase {
        call: Call::InstanceReadRssFeeds,
        arguments: "{}",
        invoke: core_call!(c, c.instance().read_rss_feeds()),
        reply: "70-control/24-rss-now.json",
    },
    ToolCase {
        call: Call::InstanceScanWatchedFolder,
        arguments: "{}",
        invoke: core_call!(c, c.instance().scan_watched_folder()),
        reply: "70-control/25-watched-now.json",
    },
    ToolCase {
        call: Call::ServersStatistics,
        arguments: r#"{"days":7}"#,
        invoke: core_call!(c, c.servers().statistics()),
        reply: "50-status/08-server-stats.json",
    },
    ToolCase {
        call: Call::ServersUnblock,
        arguments: r#"{"server":"deadnews"}"#,
        invoke: core_call!(c, c.servers().unblock(&input::NonBlank::new("deadnews")?)),
        reply: "50-status/05-unblock-server.json",
    },
    ToolCase {
        call: Call::InstanceConfigGet,
        arguments: r#"{"section":"servers","name":"quotanews"}"#,
        invoke: core_call!(
            c,
            c.instance_config().get(
                &InstanceConfigQuery::new()
                    .section(Section::Servers)
                    .name("quotanews")
            )
        ),
        reply: "65-config-resets/05-get-config-server-after-save-without-quota.json",
    },
    ToolCase {
        call: Call::OrphanedJobsRetry,
        arguments: r#"{"folder":"Rig.Status.Job"}"#,
        invoke: core_call!(
            c,
            c.orphaned_jobs()
                .retry(&input::NonBlank::new("Rig.Status.Job")?)
        ),
        reply: "50-status/14-add-orphan.json",
    },
    ToolCase {
        call: Call::OrphanedJobsRetryAll,
        arguments: "{}",
        invoke: core_call!(c, c.orphaned_jobs().retry_all()),
        reply: "50-status/21-add-all-orphan.json",
    },
    ToolCase {
        call: Call::OrphanedJobsDelete,
        arguments: r#"{"folder":"Rig.Orphan.Other"}"#,
        invoke: core_call!(
            c,
            c.orphaned_jobs()
                .delete(&input::NonBlank::new("Rig.Orphan.Other")?)
        ),
        reply: "50-status/19-delete-orphan.json",
    },
    ToolCase {
        call: Call::OrphanedJobsDeleteAll,
        arguments: "{}",
        invoke: core_call!(c, c.orphaned_jobs().delete_all()),
        reply: "50-status/23-delete-all-orphan.json",
    },
    ToolCase {
        call: Call::QueueAddUpload,
        arguments: "{}",
        invoke: core_call!(
            c,
            c.queue()
                .add_upload(&NzbUpload::new("tiny.nzb", TINY_NZB)?, &AddOptions::new())
        ),
        reply: "30-queue/02-addfile.json",
    },
];

/// Looks up the reference [`ToolCase`] for `call`.
pub(crate) fn tool_case(call: Call) -> &'static ToolCase {
    TOOL_CASES
        .iter()
        .find(|case| case.call == call)
        .unwrap_or_else(|| panic!("no tool case for {call:?}"))
}

/// Valid JSON arguments for calling the tool bound to `call`.
pub(crate) fn valid_arguments(call: Call) -> Value {
    if call == Call::QueueAddUpload {
        let local_path = sabnzbd_test_support::TINY_NZB_PATH;
        return json!({"local_path": local_path});
    }
    serde_json::from_str(tool_case(call).arguments).unwrap()
}

/// Computes and caches the reference [`RequestBody`] for every tool case once
/// per test process.
async fn reference_bodies() -> &'static HashMap<Call, RequestBody> {
    static BODIES: OnceCell<HashMap<Call, RequestBody>> = OnceCell::const_new();
    BODIES
        .get_or_init(|| async {
            let server = MockServer::start().await;
            let mut bodies = HashMap::with_capacity(TOOL_CASES.len());
            for case in TOOL_CASES {
                let expected = reference_body(
                    &server,
                    Credential::api_key(TEST_API_KEY),
                    json_reply(case.reply).unwrap(),
                    case.invoke,
                )
                .await
                .unwrap();
                assert!(bodies.insert(case.call, expected).is_none());
            }
            bodies
        })
        .await
}

/// Starts a fresh [`MockServer`] pre-mounted with every reference tool mock
/// using the process-cached [`RequestBody`] matchers.
pub(crate) async fn upstream() -> (MockServer, &'static HashMap<Call, RequestBody>) {
    let bodies = reference_bodies().await;
    let server = MockServer::start().await;
    for case in TOOL_CASES {
        Mock::given(method("POST"))
            .and(path("/api"))
            .and(bodies[&case.call].clone())
            .respond_with(json_reply(case.reply).unwrap())
            .mount(&server)
            .await;
    }
    (server, bodies)
}

/// Mounts a capture-backed mock matching `invoke` and expecting `count` calls.
pub(crate) async fn mount_capture(server: &MockServer, invoke: CoreCall, file: &str, count: u64) {
    mock_for(
        server,
        Credential::api_key(TEST_API_KEY),
        json_reply(file).unwrap(),
        invoke,
    )
    .await
    .unwrap()
    .expect(count)
    .mount(server)
    .await;
}

/// An upstream that fails the test if any request reaches it.
pub(crate) async fn untouched_upstream() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    server
}

/// Tools talking to the upstream mocked by `server`, with API key
/// [`TEST_API_KEY`], the default budget and confirmation on: the production
/// defaults.
pub(crate) fn tools_for(server: &MockServer) -> AppTools {
    tools_at(server.uri(), McpConfig::default().max_response_bytes)
}

/// Tools talking to the upstream at `base_url`. Building them performs no
/// I/O, so tests that never call a tool can pass any URL, such as
/// `Config::default().base_url`.
pub(crate) fn tools_at(base_url: String, max_response_bytes: usize) -> AppTools {
    tools_in_mode(
        base_url,
        Credential::api_key(TEST_API_KEY),
        &McpConfig {
            max_response_bytes,
            ..McpConfig::default()
        },
    )
}

pub(crate) fn tools_in_mode(
    base_url: String,
    credential: Credential,
    settings: &McpConfig,
) -> AppTools {
    let mut config = Config::default();
    config.base_url = base_url;
    config.credential = Some(credential);
    let client = SabnzbdClientBuilder::try_from(config)
        .unwrap()
        .build()
        .expect("test client builds");
    AppTools::new(client, settings.tool_options())
}

/// A request context for a tool call. The caller has no elicitation capability
/// unless [`confirmable`] marks it. The connection serving the peer closes on
/// return.
pub(crate) fn context(tools: &AppTools) -> RequestContext<RoleServer> {
    let (server_transport, _client_transport) = tokio::io::duplex(4096);
    let running = serve_directly::<RoleServer, _, _, _, _>(tools.clone(), server_transport, None);
    RequestContext::new(NumberOrString::Number(1), running.peer().clone())
}

/// Marks `context` as coming from a client that can answer a confirmation:
/// protocol 2026-07-28 with form elicitation.
pub(crate) fn confirmable(mut context: RequestContext<RoleServer>) -> RequestContext<RoleServer> {
    context
        .meta
        .set_protocol_version(ProtocolVersion::V_2026_07_28);
    context
        .meta
        .set_client_capabilities(ClientCapabilities::builder().enable_elicitation().build());
    context
}

/// `arguments` as the object a tool call carries.
pub(crate) fn arguments(arguments: Value) -> JsonObject {
    let Value::Object(object) = arguments else {
        panic!("tool arguments are an object");
    };
    object
}

/// Calls tool `name` with `arguments` through `context`.
pub(crate) async fn call_in(
    tools: &AppTools,
    name: &str,
    arguments: Value,
    context: RequestContext<RoleServer>,
) -> Result<CallToolResponse, McpError> {
    ServerHandler::call_tool(
        tools,
        CallToolRequestParams::new(name.to_string()).with_arguments(self::arguments(arguments)),
        context,
    )
    .await
}

/// Calls tool `name` through [`ServerHandler::call_tool`].
pub(crate) async fn call(
    tools: &AppTools,
    name: &str,
    arguments: Value,
) -> Result<CallToolResponse, McpError> {
    call_in(tools, name, arguments, context(tools)).await
}

/// Calls tool `name` and returns its result, panicking on a protocol error or a
/// response that is not complete.
pub(crate) async fn call_tool(tools: &AppTools, name: &str, arguments: Value) -> CallToolResult {
    complete(call(tools, name, arguments).await)
}

/// Calls dangerous tool `name` with a confirmable context and returns the
/// confirmation prompt message.
pub(crate) async fn confirmation_prompt(tools: &AppTools, name: &str, arguments: Value) -> String {
    let response = call_in(tools, name, arguments, confirmable(context(tools)))
        .await
        .unwrap();
    let CallToolResponse::InputRequired(result) = response else {
        panic!("expected confirmation for {name}, got {response:?}");
    };
    serde_json::to_value(result)
        .unwrap()
        .pointer("/inputRequests/confirm/params/message")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("missing confirmation message for {name}"))
        .to_owned()
}

/// Lists every advertised tool via [`ServerHandler::list_tools`].
pub(crate) async fn listed_tools(tools: &AppTools) -> Vec<Tool> {
    ServerHandler::list_tools(tools, None, context(tools))
        .await
        .expect("tools/list succeeds")
        .tools
}

/// The result a [`call`] completed with, panicking on a protocol error or a
/// response that is not complete.
pub(crate) fn complete(response: Result<CallToolResponse, McpError>) -> CallToolResult {
    let response = response.unwrap_or_else(|error| panic!("tools/call is answered: {error:?}"));
    if let CallToolResponse::Complete(result) = response {
        result
    } else {
        panic!("expected a complete response, got {response:?}")
    }
}

/// Asserts that `result` did not fail as a tool error.
pub(crate) fn assert_succeeded(result: &CallToolResult, label: &str) {
    assert_ne!(result.is_error, Some(true), "{label}: {result:?}");
}

/// Parses the JSON object returned in a successful plain-text tool result and
/// asserts that `structured_content` is absent.
pub(crate) fn structured(result: CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "tool call failed: {result:?}");
    assert!(
        result.structured_content.is_none(),
        "tool result must not carry structured_content: {result:?}"
    );
    let mut blocks = result.content.into_iter();
    let block = blocks.next().expect("expected one text block");
    assert!(blocks.next().is_none(), "expected exactly one text block");
    let text = block.as_text().expect("expected text content block");
    serde_json::from_str(&text.text).expect("tool text content must be valid JSON")
}

/// Asserts that `result` is a single-block tool error with no structured
/// content and returns its text.
pub(crate) fn error_text(result: &CallToolResult) -> &str {
    assert_eq!(
        result.is_error,
        Some(true),
        "expected tool error: {result:?}"
    );
    assert!(
        result.structured_content.is_none(),
        "tool error must omit structured content: {result:?}"
    );
    assert_eq!(
        result.content.len(),
        1,
        "expected one error block: {result:?}"
    );
    first_text(result)
}

/// Calls `name` and asserts that it returns a single-block tool error,
/// returning its text.
pub(crate) async fn call_error(tools: &AppTools, name: &str, arguments: Value) -> String {
    let result = call_tool(tools, name, arguments).await;
    error_text(&result).to_owned()
}

/// Calls `name` with a confirmable context and asserts that it returns a
/// single-block tool error (before prompting), returning its text.
pub(crate) async fn confirmable_error(tools: &AppTools, name: &str, arguments: Value) -> String {
    let result = complete(call_in(tools, name, arguments, confirmable(context(tools))).await);
    error_text(&result).to_owned()
}

/// The text of a result's first content block.
pub(crate) fn first_text(result: &CallToolResult) -> &str {
    result
        .content
        .first()
        .and_then(|content| content.as_text())
        .map_or("", |text| text.text.as_str())
}

/// Number of HTTP requests `server` has received so far.
pub(crate) async fn request_count(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .expect("request recording is on")
        .len()
}

/// Asserts that `server` received no request at all.
pub(crate) async fn assert_no_requests(server: &MockServer) {
    let requests = server
        .received_requests()
        .await
        .expect("request recording is on");
    assert!(
        requests.is_empty(),
        "expected no upstream request, got {requests:?}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn upstream_reuses_cached_reference_bodies_without_setup_requests() {
        let first = reference_bodies().await;
        let second = reference_bodies().await;
        assert!(std::ptr::eq(first, second));
        assert_eq!(first.len(), TOOL_CASES.len());

        let (server, bodies) = upstream().await;
        assert!(std::ptr::eq(first, bodies));
        assert_no_requests(&server).await;
    }
}
