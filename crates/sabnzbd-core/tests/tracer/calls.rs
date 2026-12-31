//! Every call once over HTTP: the exact form it sends, and a reply it accepts.
//!
//! A call has a second row only when it turns an option into form fields itself. All other
//! options, replies and errors are tested as plain functions next to the code in `src`.

use crate::support::KEY;
use sabnzbd_core::input::{self, ConfigEntryName, NonBlank, NonEmpty};
use sabnzbd_core::{
    AddOptions, Call, CategoryChanges, Credential, DeleteOptions, Error, FileMove,
    HistoryBulkFilter, HistoryQuery, IndexerChanges, IndexerSearchQuery, IndexerTest,
    InstanceConfigQuery, JobFileId, JobId, MiscSettings, NotFoundKind, NzbUpload, QueueDeleteAll,
    QueueQuery, QueueSortKey, RetryOptions, RssFeedChanges, SabnzbdClient, Section, ServerChanges,
    ServerTest, SortDirection, SorterChanges, StatusOptions, WritableSetting,
};
use std::{future::Future, num::NonZeroU32, pin::Pin, time::Duration};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::method};

type Invoked<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'a>>;

pub(super) struct Row {
    pub(super) call: Call,
    form: &'static str,
    reply: &'static str,
    pub(super) invoke: fn(&SabnzbdClient) -> Invoked<'_>,
}

macro_rules! row {
    ($call:ident, $mode:literal, $fields:literal, $reply:expr, $handle:ident.$method:ident($($arg:expr),*)) => {
        Row {
            call: Call::$call,
            form: concat!(
                "mode=", $mode, "&output=json&apikey=held%2Bkey%26suffix", $fields
            ),
            reply: $reply,
            invoke: |client| {
                Box::pin(async move { client.$handle().$method($($arg),*).await.map(drop) })
            },
        }
    };
}

const ACCEPTED: &str = r#"{"status":true}"#;
const JOB_IDS: &str = r#"{"status":true,"nzo_ids":["a"]}"#;
const FILE_IDS: &str = r#"{"status":true,"nzf_ids":["f"]}"#;
const EMPTY_HISTORY: &str = r#"{"history":{
    "version":"5.1.3","total_size":"0","month_size":"0","week_size":"0","day_size":"0",
    "noofslots":0,"ppslots":0,"last_history_update":1,"slots":[]
}}"#;
const RETRIED: &str = r#"{"status":true,"nzo_id":"b"}"#;
const SAVED_SERVER: &str = r#"{"config":{"servers":[{
    "name":"news","displayname":"news","host":"","port":119,"timeout":60,"username":"",
    "password":"","connections":1,"ssl":0,"ssl_verify":3,"ssl_ciphers":"","enable":1,
    "required":0,"optional":0,"pipelining_requests":2,"retention":0,"expire_date":"",
    "quota":"","usage_at_start":0,"priority":0,"notes":""
}]}}"#;
pub(super) const SAVED_CATEGORY: &str = r#"{"config":{"categories":[{
    "name":"tv","order":0,"pp":"","script":"Default","dir":"","newzbin":"","priority":-100
}]}}"#;
pub(super) const SAVED_FEED: &str = r#"{"config":{"rss":[{
    "name":"feed","uri":[],"cat":"","pp":"","script":"","enable":0,"priority":-100
}]}}"#;
pub(super) const SAVED_SORTER: &str = r#"{"config":{"sorters":[{
    "name":"sort","order":0,"min_size":"50M","multipart_label":"","sort_string":"%sn",
    "sort_cats":["tv"],"sort_type":[1],"is_active":1
}]}}"#;
pub(super) const SAVED_INDEXER: &str = r#"{"config":{"indexers":[{
    "name":"indexer","host":"","api_key":"","api_path":"/api","enable":1,"notes":""
}]}}"#;
const EMPTY_QUEUE: &str = r#"{"queue":{
    "version":"5.1.3","status":"Idle","paused":false,"paused_all":false,"pause_int":"0",
    "kbpersec":"0.00","speedlimit_abs":"0","mb":"0.00","mbleft":"0.00","timeleft":"0:00:00",
    "noofslots":0,"noofslots_total":0,"diskspace1":"1.00","diskspacetotal1":"1.00",
    "diskspace2":"1.00","diskspacetotal2":"1.00","have_quota":false,"quota":"0 B",
    "left_quota":"0 B","cache_art":"0","cache_size":"0 B","have_warnings":"0",
    "finishaction":null,"slots":[]
}}"#;

const VERSION: &str = r#"{"version":"5.1.3"}"#;
const STATUS: &str = r#"{"status":{
    "version":"5.1.3","paused":false,"paused_all":false,"diskspace1":"1.00",
    "diskspacetotal1":"1.00","diskspace2":"1.00","diskspacetotal2":"1.00","have_quota":false,
    "cache_art":"0","cache_size":"0 B","have_warnings":"0","uptime":"6m","pid":153,
    "active_lang":"en","rtl":false,"confighelpuri":"","windows":false,"macos":false,
    "power_options":false,"pp_pause_event":false,"cache_buster":"","my_lcldata":"","my_home":"",
    "webdir":"","downloaddir":"","completedir":"","configfn":"","loglevel":"1",
    "delayed_assembler":0,"folders":[],"warnings":[],"dnslookup":true,"servers":[]
}}"#;

pub(super) const ROWS: &[Row] = &[
    Row {
        call: Call::Version,
        form: "mode=version&output=json",
        reply: VERSION,
        invoke: |client| Box::pin(async move { client.version().await.map(drop) }),
    },
    Row {
        call: Call::CheckCredential,
        form: "mode=auth&output=json&key=held%2Bkey%26suffix",
        reply: r#"{"auth":"apikey"}"#,
        invoke: |client| Box::pin(async move { client.check_credential().await.map(drop) }),
    },
    row!(
        QueueList,
        "queue",
        "&search=x%26mode%3Dauth",
        EMPTY_QUEUE,
        queue.list(&QueueQuery::new().search("x&mode=auth"))
    ),
    row!(
        QueueAddUrl,
        "addurl",
        "&cat=tv&name=HTTPS%3A%2F%2Fhost%2Fa.nzb%3Fkey%3D1",
        JOB_IDS,
        queue.add_url(
            &input::NzbUrl::new("HTTPS://host/a.nzb?key=1")?,
            &AddOptions::new().category(input::CategoryName::named("tv")?)
        )
    ),
    row!(
        QueueAddPath,
        "addlocalfile",
        "&nzbname=Pack&name=%2Fnzb%2Fpack.nzb",
        JOB_IDS,
        queue.add_path(
            &NonBlank::new("/nzb/pack.nzb")?,
            &AddOptions::new().name("Pack")
        )
    ),
    row!(QueuePause, "pause", "", ACCEPTED, queue.pause()),
    row!(QueueResume, "resume", "", ACCEPTED, queue.resume()),
    row!(
        QueuePauseFor,
        "config",
        "&name=set_pause&value=10",
        ACCEPTED,
        queue.pause_for(Duration::from_secs(600).try_into()?)
    ),
    row!(
        QueueSetSpeedLimit,
        "config",
        "&name=speedlimit&value=204800",
        ACCEPTED,
        queue.set_speed_limit(204_800.try_into()?)
    ),
    row!(
        QueueSetSpeedLimitPercent,
        "config",
        "&name=speedlimit&value=50%25",
        ACCEPTED,
        queue.set_speed_limit_percent(50.try_into()?)
    ),
    row!(
        QueueClearSpeedLimit,
        "config",
        "&name=speedlimit&value=0",
        ACCEPTED,
        queue.clear_speed_limit()
    ),
    row!(
        QueueSort,
        "queue",
        "&name=sort&sort=avg_age&dir=desc",
        ACCEPTED,
        queue.sort(QueueSortKey::Age, SortDirection::Descending)
    ),
    row!(
        QueueSetOnFinishAction,
        "queue",
        "&name=change_complete_action&value=standby_pc",
        ACCEPTED,
        queue.set_on_finish_action(input::OnFinishAction::StandbyMachine)
    ),
    row!(
        QueueClearOnFinishAction,
        "queue",
        "&name=change_complete_action&value=",
        ACCEPTED,
        queue.clear_on_finish_action()
    ),
    row!(
        QueuePauseJobs,
        "queue",
        "&name=pause&value=a%2Cb",
        JOB_IDS,
        queue.pause_jobs(&NonEmpty::new([JobId::new("a")?, JobId::new("b")?])?)
    ),
    row!(
        QueueResumeJobs,
        "queue",
        "&name=resume&value=a%2Cb",
        JOB_IDS,
        queue.resume_jobs(&NonEmpty::new([JobId::new("a")?, JobId::new("b")?])?)
    ),
    row!(
        QueueSetPriority,
        "queue",
        "&name=priority&value=a&value2=1",
        r#"{"position":2}"#,
        queue.set_priority(&JobId::new("a")?, input::Priority::High)
    ),
    row!(
        QueueStop,
        "queue",
        "&name=priority&value=a&value2=-4",
        ACCEPTED,
        queue.stop(&JobId::new("a")?)
    ),
    row!(
        QueueMoveJob,
        "switch",
        "&value=a&value2=4",
        r#"{"result":{"position":4,"priority":0}}"#,
        queue.move_job(&JobId::new("a")?, 4)
    ),
    row!(
        QueueRename,
        "queue",
        "&name=rename&value=a&value2=New+Name",
        ACCEPTED,
        queue.rename(&JobId::new("a")?, &NonBlank::new("New Name")?, None)
    ),
    row!(
        QueueRename,
        "queue",
        "&name=rename&value=a&value2=New&value3=pw",
        ACCEPTED,
        queue.rename(&JobId::new("a")?, &NonBlank::new("New")?, Some("pw"))
    ),
    row!(
        QueueSetCategory,
        "change_cat",
        "&value=a&value2=*",
        ACCEPTED,
        queue.set_category(&JobId::new("a")?, &input::CategoryName::DEFAULT)
    ),
    row!(
        QueueSetScript,
        "change_script",
        "&value=a&value2=None",
        ACCEPTED,
        queue.set_script(&JobId::new("a")?, &input::ScriptChoice::NoScript)
    ),
    row!(
        QueueSetPostProcessingLevel,
        "change_opts",
        "&value=a&value2=3",
        ACCEPTED,
        queue.set_post_processing_level(&JobId::new("a")?, input::PostProcessingLevel::Delete)
    ),
    row!(
        QueueDelete,
        "queue",
        "&name=delete&value=a%2Cb",
        JOB_IDS,
        queue.delete(
            &NonEmpty::new([JobId::new("a")?, JobId::new("b")?])?,
            &DeleteOptions::new()
        )
    ),
    row!(
        QueueDelete,
        "queue",
        "&name=delete&value=a&del_files=1",
        JOB_IDS,
        queue.delete(
            &NonEmpty::one(JobId::new("a")?),
            &DeleteOptions::new().delete_files()
        )
    ),
    row!(
        QueueDeleteAll,
        "queue",
        "&name=purge",
        JOB_IDS,
        queue.delete_all(&QueueDeleteAll::new())
    ),
    row!(
        QueueDeleteAll,
        "queue",
        "&name=purge&search=golf",
        JOB_IDS,
        queue.delete_all(&QueueDeleteAll::new().search(NonBlank::new("golf")?))
    ),
    row!(
        QueueFiles,
        "get_files",
        "&value=a",
        r#"{"files":[]}"#,
        queue.files(&JobId::new("a")?)
    ),
    row!(
        QueueDeleteFiles,
        "queue",
        "&name=delete_nzf&value=a&value2=f%2Cg",
        FILE_IDS,
        queue.delete_files(
            &JobId::new("a")?,
            &NonEmpty::new([JobFileId::new("f")?, JobFileId::new("g")?])?
        )
    ),
    row!(
        QueueMoveFiles,
        "move_nzf_bulk",
        "&name=top&value=a&nzf_ids=f",
        FILE_IDS,
        queue.move_files(
            &JobId::new("a")?,
            &NonEmpty::one(JobFileId::new("f")?),
            FileMove::Top
        )
    ),
    row!(
        QueueMoveFiles,
        "move_nzf_bulk",
        "&name=bottom&value=a&nzf_ids=f",
        FILE_IDS,
        queue.move_files(
            &JobId::new("a")?,
            &NonEmpty::one(JobFileId::new("f")?),
            FileMove::Bottom
        )
    ),
    row!(
        QueueMoveFiles,
        "move_nzf_bulk",
        "&name=up&value=a&nzf_ids=f&size=1",
        FILE_IDS,
        queue.move_files(
            &JobId::new("a")?,
            &NonEmpty::one(JobFileId::new("f")?),
            FileMove::Up(NonZeroU32::MIN)
        )
    ),
    row!(
        QueueMoveFiles,
        "move_nzf_bulk",
        "&name=down&value=a&nzf_ids=f&size=1",
        FILE_IDS,
        queue.move_files(
            &JobId::new("a")?,
            &NonEmpty::one(JobFileId::new("f")?),
            FileMove::Down(NonZeroU32::MIN)
        )
    ),
    row!(
        HistoryList,
        "history",
        "&archive=0&limit=4294967295",
        EMPTY_HISTORY,
        history.list(&HistoryQuery::new())
    ),
    row!(
        HistoryListIfChanged,
        "history",
        "&archive=0&limit=4294967295&last_history_update=164",
        r#"{"history":false}"#,
        history.list_if_changed(&HistoryQuery::new(), 164)
    ),
    row!(
        HistoryScriptLog,
        "scriptlog",
        "&value=a",
        "the log",
        history.script_log(&JobId::new("a")?)
    ),
    row!(
        HistoryDelete,
        "history",
        "&name=delete&value=a%2Cb&archive=0",
        ACCEPTED,
        history.delete(
            &NonEmpty::new([JobId::new("a")?, JobId::new("b")?])?,
            &DeleteOptions::new()
        )
    ),
    row!(
        HistoryDelete,
        "history",
        "&name=delete&value=a&archive=0&del_files=1",
        ACCEPTED,
        history.delete(
            &NonEmpty::one(JobId::new("a")?),
            &DeleteOptions::new().delete_files()
        )
    ),
    row!(
        HistoryDeleteAll,
        "history",
        "&name=delete&value=all&archive=0",
        ACCEPTED,
        history.delete_all(&HistoryBulkFilter::new(), &DeleteOptions::new())
    ),
    row!(
        HistoryDeleteAll,
        "history",
        "&name=delete&value=failed&archive=0&del_files=1",
        ACCEPTED,
        history.delete_all(
            &HistoryBulkFilter::new().failed_only(),
            &DeleteOptions::new().delete_files()
        )
    ),
    row!(
        HistoryArchive,
        "history",
        "&name=delete&value=a&archive=1",
        ACCEPTED,
        history.archive(&NonEmpty::one(JobId::new("a")?))
    ),
    row!(
        HistoryArchiveAll,
        "history",
        "&name=delete&value=all&archive=1",
        ACCEPTED,
        history.archive_all(&HistoryBulkFilter::new())
    ),
    row!(
        HistoryMarkCompleted,
        "history",
        "&name=mark_as_completed&value=a%2Cb",
        ACCEPTED,
        history.mark_completed(&NonEmpty::new([JobId::new("a")?, JobId::new("b")?])?)
    ),
    row!(
        HistoryRetry,
        "retry",
        "&value=a",
        RETRIED,
        history.retry(&JobId::new("a")?, &RetryOptions::new())
    ),
    row!(
        HistoryRetry,
        "retry",
        "&value=a&password=pass%2Bword%26",
        RETRIED,
        history.retry(
            &JobId::new("a")?,
            &RetryOptions::new().password("pass+word&")
        )
    ),
    row!(
        HistoryRetryAll,
        "retry_all",
        "",
        r#"{"status":[]}"#,
        history.retry_all()
    ),
    row!(
        HistoryAbortPostProcessing,
        "cancel_pp",
        "&value=a",
        ACCEPTED,
        history.abort_post_processing(&JobId::new("a")?)
    ),
    row!(
        InstanceConfigGet,
        "get_config",
        "&section=misc&keyword=port",
        r#"{"config":{"misc":{"port":8080}}}"#,
        instance_config.get(
            &InstanceConfigQuery::new()
                .section(Section::Misc)
                .name("port")
        )
    ),
    row!(
        InstanceConfigSet,
        "set_config",
        "&section=misc&keyword=history_limit&value=25",
        r#"{"config":{"misc":{"history_limit":25}}}"#,
        instance_config.set(WritableSetting::new(Section::Misc, "history_limit")?.change(25)?)
    ),
    row!(
        InstanceConfigResetToDefault,
        "set_config_default",
        "&keyword=history_limit&keyword=bandwidth_max",
        ACCEPTED,
        instance_config.reset_to_default(&MiscSettings::new(["history_limit", "bandwidth_max"])?)
    ),
    row!(
        InstanceConfigSaveServer,
        "set_config",
        "&section=servers&name=a&connections=1",
        SAVED_SERVER,
        instance_config.save_server(
            &ConfigEntryName::new("a")?,
            &ServerChanges::new().connections(1)
        )
    ),
    row!(
        InstanceConfigSaveCategory,
        "set_config",
        "&section=categories&name=a&order=0",
        SAVED_CATEGORY,
        instance_config.save_category(
            &ConfigEntryName::new("a")?,
            &CategoryChanges::new().order(0)
        )
    ),
    row!(
        InstanceConfigSaveRssFeed,
        "set_config",
        "&section=rss&name=a&enable=0",
        SAVED_FEED,
        instance_config.save_rss_feed(
            &ConfigEntryName::new("a")?,
            &RssFeedChanges::new().enabled(false)
        )
    ),
    row!(
        InstanceConfigSaveSorter,
        "set_config",
        "&section=sorters&name=a&is_active=1",
        SAVED_SORTER,
        instance_config.save_sorter(
            &ConfigEntryName::new("a")?,
            &SorterChanges::new().active(true)
        )
    ),
    row!(
        InstanceConfigSaveIndexer,
        "set_config",
        "&section=indexers&name=a&enable=1",
        SAVED_INDEXER,
        instance_config.save_indexer(
            &ConfigEntryName::new("a")?,
            &IndexerChanges::new().enabled(true)
        )
    ),
    row!(
        InstanceConfigDeleteServer,
        "del_config",
        "&section=servers&keyword=a",
        ACCEPTED,
        instance_config.delete_server(&ConfigEntryName::new("a")?)
    ),
    row!(
        InstanceConfigDeleteCategory,
        "del_config",
        "&section=categories&keyword=a",
        ACCEPTED,
        instance_config.delete_category(&ConfigEntryName::new("a")?.try_into()?)
    ),
    row!(
        InstanceConfigDeleteRssFeed,
        "del_config",
        "&section=rss&keyword=a",
        ACCEPTED,
        instance_config.delete_rss_feed(&ConfigEntryName::new("a")?)
    ),
    row!(
        InstanceConfigDeleteSorter,
        "del_config",
        "&section=sorters&keyword=a",
        ACCEPTED,
        instance_config.delete_sorter(&ConfigEntryName::new("a")?)
    ),
    row!(
        InstanceConfigDeleteIndexer,
        "del_config",
        "&section=indexers&keyword=a",
        ACCEPTED,
        instance_config.delete_indexer(&ConfigEntryName::new("a")?)
    ),
    row!(
        InstanceConfigRegenerateApiKey,
        "config",
        "&name=set_apikey",
        r#"{"apikey":"new"}"#,
        instance_config.regenerate_api_key()
    ),
    row!(
        InstanceConfigRegenerateNzbKey,
        "config",
        "&name=set_nzbkey",
        r#"{"nzbkey":"new"}"#,
        instance_config.regenerate_nzb_key()
    ),
    row!(
        InstanceConfigRegenerateCertificates,
        "config",
        "&name=regenerate_certs",
        r#"{"value":true}"#,
        instance_config.regenerate_certificates()
    ),
    row!(
        InstanceConfigCreateBackup,
        "config",
        "&name=create_backup",
        r#"{"value":{"result":true,"message":"/backup.zip"}}"#,
        instance_config.create_backup()
    ),
    row!(
        InstanceConfigDeleteLogs,
        "config",
        "&name=purge_log_files",
        ACCEPTED,
        instance_config.delete_logs()
    ),
    row!(
        ServersStatistics,
        "server_stats",
        "",
        r#"{"total":0,"month":0,"week":0,"day":0,"servers":{}}"#,
        servers.statistics()
    ),
    row!(
        ServersTest,
        "config",
        "&name=test_server&host=news",
        r#"{"value":{"result":false,"message":"481 authentication failed"}}"#,
        servers.test(&ServerTest::new(NonBlank::new("news")?))
    ),
    row!(
        ServersUnblock,
        "status",
        "&name=unblock_server&value=news",
        ACCEPTED,
        servers.unblock(&NonBlank::new("news")?)
    ),
    row!(
        ServersDisconnect,
        "disconnect",
        "",
        ACCEPTED,
        servers.disconnect()
    ),
    row!(
        IndexersSearch,
        "nzbsearch",
        "&search=my+show&cat=5000%2C5040",
        r#"{"nzbsearch":{"query":"my show","results":[],"total":0,"total_available":0}}"#,
        indexers.search(
            &IndexerSearchQuery::new()
                .text(NonBlank::new("my show")?)
                .categories(NonEmpty::new([5000, 5040])?)
        )
    ),
    row!(
        IndexersCategories,
        "nzbsearch",
        "&name=caps",
        r#"{"nzbsearch":{"categories":[],"indexers":[]}}"#,
        indexers.categories()
    ),
    row!(
        IndexersTest,
        "config",
        "&name=test_indexer&host=indexer",
        r#"{"value":{"result":false,"message":"Request failed (HTTP 401)"}}"#,
        indexers.test(&IndexerTest::new(NonBlank::new("indexer")?))
    ),
    row!(
        OrphanedJobsDelete,
        "status",
        "&name=delete_orphan&value=Old+job",
        ACCEPTED,
        orphaned_jobs.delete(&NonBlank::new("Old job")?)
    ),
    row!(
        OrphanedJobsDeleteAll,
        "status",
        "&name=delete_all_orphan",
        ACCEPTED,
        orphaned_jobs.delete_all()
    ),
    row!(
        OrphanedJobsRetry,
        "status",
        "&name=add_orphan&value=Old+job",
        ACCEPTED,
        orphaned_jobs.retry(&NonBlank::new("Old job")?)
    ),
    row!(
        OrphanedJobsRetryAll,
        "status",
        "&name=add_all_orphan",
        ACCEPTED,
        orphaned_jobs.retry_all()
    ),
    row!(
        InstanceStatus,
        "status",
        "",
        STATUS,
        instance.status(&StatusOptions::new())
    ),
    row!(
        InstanceStatus,
        "status",
        "&skip_dashboard=1",
        STATUS,
        instance.status(&StatusOptions::new().skip_dashboard())
    ),
    row!(
        InstanceTestPerformance,
        "status",
        "&calculate_performance=1",
        STATUS,
        instance.test_performance()
    ),
    row!(
        InstanceWarnings,
        "warnings",
        "",
        r#"{"warnings":[]}"#,
        instance.warnings()
    ),
    row!(
        InstanceClearWarnings,
        "warnings",
        "&name=clear",
        ACCEPTED,
        instance.clear_warnings()
    ),
    row!(InstanceLog, "showlog", "", "the log", instance.log()),
    row!(
        InstanceCategories,
        "get_cats",
        "",
        r#"{"categories":["*"]}"#,
        instance.categories()
    ),
    row!(
        InstanceScripts,
        "get_scripts",
        "",
        r#"{"scripts":["None"]}"#,
        instance.scripts()
    ),
    row!(
        InstanceTranslate,
        "translate",
        "&value=No+such+phrase",
        r#"{"value":"No such phrase"}"#,
        instance.translate(&NonBlank::new("No such phrase")?)
    ),
    row!(
        InstancePausePostProcessing,
        "pause_pp",
        "",
        ACCEPTED,
        instance.pause_post_processing()
    ),
    row!(
        InstanceResumePostProcessing,
        "resume_pp",
        "",
        ACCEPTED,
        instance.resume_post_processing()
    ),
    row!(
        InstanceReadRssFeeds,
        "rss_now",
        "",
        ACCEPTED,
        instance.read_rss_feeds()
    ),
    row!(
        InstanceScanWatchedFolder,
        "watched_now",
        "",
        ACCEPTED,
        instance.scan_watched_folder()
    ),
    row!(
        InstanceResetQuota,
        "reset_quota",
        "",
        ACCEPTED,
        instance.reset_quota()
    ),
    row!(
        InstanceShutDown,
        "shutdown",
        "",
        ACCEPTED,
        instance.shut_down()
    ),
    row!(InstanceRestart, "restart", "", ACCEPTED, instance.restart()),
    row!(
        InstanceRestartAndRepairQueue,
        "restart_repair",
        "",
        ACCEPTED,
        instance.restart_and_repair_queue()
    ),
];

pub(super) fn row(call: Call) -> Option<&'static Row> {
    ROWS.iter().find(|row| row.call == call)
}

pub(super) async fn serve(reply: &str) -> Result<(MockServer, SabnzbdClient), Error> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(reply))
        .mount(&server)
        .await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY)).build()?;
    Ok((server, client))
}

#[test]
fn every_call_has_a_row() {
    for call in Call::ALL {
        // An upload is not a form. It has its own test below.
        assert!(
            row(*call).is_some() || *call == Call::QueueAddUpload,
            "{call}"
        );
    }
}

#[tokio::test]
async fn each_call_sends_its_form_and_accepts_the_reply() {
    for row in ROWS {
        let (server, client) = serve(row.reply).await.unwrap();
        let result = (row.invoke)(&client).await;
        let requests = server.received_requests().await.unwrap();
        let sent: Vec<_> = requests
            .iter()
            .map(|request| String::from_utf8_lossy(&request.body))
            .collect();
        assert_eq!(sent, [row.form]);
        result.unwrap_or_else(|error| panic!("{}: {error}", row.call));
    }
}

#[tokio::test]
async fn a_request_is_a_form_post_without_the_key_in_its_address() {
    let (server, _) = serve(ACCEPTED).await.unwrap();
    let client = SabnzbdClient::builder(
        format!("{}/prefix/api/", server.uri()),
        Credential::api_key(KEY),
    )
    .user_agent_product("test/1")
    .build()
    .unwrap();
    client.queue().pause().await.unwrap();
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].url.path(), "/prefix/api");
    assert_eq!(requests[0].url.query(), None);
    for (name, value) in [
        ("content-type", "application/x-www-form-urlencoded"),
        ("accept-encoding", "gzip"),
        (
            "user-agent",
            concat!("test/1 sabnzbd-rs/", env!("CARGO_PKG_VERSION")),
        ),
    ] {
        assert_eq!(requests[0].headers[name], value);
    }
}

#[tokio::test]
async fn an_nzb_key_is_refused_before_anything_is_sent() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    for row in ROWS.iter().filter(|row| !row.call.allows_nzb_key()) {
        let error = (row.invoke)(&client).await.unwrap_err();
        assert!(
            matches!(error, Error::NzbKeyNotAllowed { call, .. } if call == row.call),
            "{}: {error}",
            row.call
        );
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
}

/// Some calls report an unknown job without saying so.
#[tokio::test]
async fn a_refusal_without_a_reason_means_an_unknown_job_only_for_some_calls() {
    const REFUSED: &str = r#"{"status":false}"#;
    for (call, reply, unknown_job) in [
        (Call::QueueSetPriority, r#"{"position":-1}"#, true),
        (Call::QueueMoveJob, r#"{"result":{"position":-1}}"#, true),
        (Call::QueueRename, REFUSED, true),
        (Call::QueueSetCategory, REFUSED, true),
        (Call::QueueSetScript, REFUSED, false),
        (Call::QueueSetPostProcessingLevel, REFUSED, false),
        (Call::HistoryRetry, REFUSED, false),
        (Call::HistoryAbortPostProcessing, REFUSED, false),
        (Call::QueueAddUrl, "false", false),
        (
            Call::QueueAddPath,
            r#"{"status":false,"nzo_ids":[]}"#,
            false,
        ),
    ] {
        let (_server, client) = serve(reply).await.unwrap();
        let error = (row(call).unwrap().invoke)(&client).await.unwrap_err();
        if unknown_job {
            assert!(
                matches!(
                    error,
                    Error::NotFound {
                        what: NotFoundKind::Job,
                        ..
                    }
                ),
                "{call}: {error}"
            );
        } else {
            assert!(
                matches!(&error, Error::InstanceFailure(detail) if detail.message().is_none()),
                "{call}: {error}"
            );
        }
    }
}

/// The boundary the client chose for its multipart body.
fn boundary(request: &Request) -> Option<&str> {
    let content_type = request.headers.get("content-type")?.to_str().ok()?;
    content_type.strip_prefix("multipart/form-data; boundary=")
}

// Bytes that a text conversion or a trim would change.
const FILE: &[u8] = b"\x00\xff\r\n";

fn upload_body(boundary: &str, mode: &str, fields: &[(&str, &str)]) -> Vec<u8> {
    let part = format!("--{boundary}\r\nContent-Disposition: form-data; name=");
    let mut body: Vec<u8> = [("mode", mode), ("output", "json"), ("apikey", KEY)]
        .iter()
        .chain(fields)
        .flat_map(|(name, value)| format!("{part}\"{name}\"\r\n\r\n{value}\r\n").into_bytes())
        .collect();
    body.extend(format!("{part}\"nzbfile\"; filename=\"small.txt\"\r\n\r\n").bytes());
    body.extend(FILE);
    body.extend(format!("\r\n--{boundary}--\r\n").bytes());
    body
}

#[tokio::test]
async fn an_upload_sends_the_options_and_the_file_and_can_be_repeated() {
    let (server, client) = serve(JOB_IDS).await.unwrap();
    let upload = NzbUpload::new("small.txt", FILE).unwrap();
    let options = AddOptions::new().name("Rig.Show").paused();
    for _ in 0..2 {
        let added = client.queue().add_upload(&upload, &options).await.unwrap();
        assert_eq!(added.job_ids, [JobId::new("a").unwrap()]);
    }
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    let fields = [("nzbname", "Rig.Show"), ("priority", "-2")];
    for request in &requests {
        assert_eq!(
            request.body,
            upload_body(boundary(request).unwrap(), "addfile", &fields)
        );
    }
}

#[tokio::test]
async fn a_retry_can_send_a_new_file() {
    let (server, client) = serve(RETRIED).await.unwrap();
    let upload = NzbUpload::new("small.txt", FILE).unwrap();
    let options = RetryOptions::new().nzb(upload).password("pw");
    let job = JobId::new("a").unwrap();
    let retried = client.history().retry(&job, &options).await.unwrap();
    assert_eq!(retried.job_id, JobId::new("b").unwrap());
    let requests = server.received_requests().await.unwrap();
    let fields = [("value", "a"), ("password", "pw")];
    assert_eq!(
        requests[0].body,
        upload_body(boundary(&requests[0]).unwrap(), "retry", &fields)
    );
}

#[tokio::test]
async fn a_deletion_lists_the_ids_that_were_not_found() {
    let reply = r#"{"status":true,"nzo_ids":["a"],"nzf_ids":["f"]}"#;
    let (_server, client) = serve(reply).await.unwrap();
    let jobs = NonEmpty::new([JobId::new("a").unwrap(), JobId::new("b").unwrap()]).unwrap();
    let deleted = client
        .queue()
        .delete(&jobs, &DeleteOptions::new())
        .await
        .unwrap();
    assert_eq!(deleted.deleted_job_ids, jobs[..1]);
    assert_eq!(deleted.not_found_job_ids, jobs[1..]);

    let files =
        NonEmpty::new([JobFileId::new("f").unwrap(), JobFileId::new("g").unwrap()]).unwrap();
    let deleted_files = client.queue().delete_files(&jobs[0], &files).await.unwrap();
    assert_eq!(deleted_files.deleted_job_file_ids, files[..1]);
    assert_eq!(deleted_files.not_found_job_file_ids, files[1..]);
}

#[tokio::test]
async fn logs_are_returned_as_sent() {
    let sent = "WARNING::[downloader:579] 没有活动的服务器！\npassword=pw held+key&suffix\n";
    let (_server, client) = serve(sent).await.unwrap();
    assert_eq!(client.instance().log().await.unwrap().log, sent);
    let job = JobId::new("a").unwrap();
    assert_eq!(client.history().script_log(&job).await.unwrap().log, sent);
}

/// `SABnzbd` before 5.2 refuses the call with JSON. A script can print the same text itself.
#[tokio::test]
async fn a_script_log_is_refused_only_by_a_reply_sent_as_json() {
    const REFUSED: &str = r#"{"status":false,"error":"not implemented"}"#;
    let job = JobId::new("a").unwrap();
    for (body, expected) in [
        (REFUSED, "instance does not support scriptlog"),
        (ACCEPTED, "could not decode scriptlog reply"),
    ] {
        let server = MockServer::start().await;
        let json = ResponseTemplate::new(200).set_body_raw(body, "application/json;charset=UTF-8");
        Mock::given(method("POST"))
            .respond_with(json)
            .mount(&server)
            .await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        let error = client.history().script_log(&job).await.unwrap_err();
        assert_eq!(error.to_string(), expected);
    }
    let (_server, client) = serve(REFUSED).await.unwrap();
    let printed = client.history().script_log(&job).await.unwrap();
    assert_eq!(printed.log, REFUSED);
}
