//! Every tool once over HTTP: the exact form it sends, and the result it returns.
//!
//! Tests next to each tool cover its other arguments.

use super::test_support::{first_text, run_tool, structured, tool_case, valid_arguments};
use sabnzbd_core::Call;
use serde_json::Value;

/// Arguments a tool accepts, the form they become, a reply and the result.
pub(crate) struct ToolCase {
    pub(crate) call: Call,
    pub(crate) arguments: &'static str,
    /// The form without the key and the reply format, which most requests carry.
    form: &'static str,
    pub(crate) reply: &'static str,
    result: &'static str,
}

const fn case(
    call: Call,
    arguments: &'static str,
    form: &'static str,
    reply: &'static str,
    result: &'static str,
) -> ToolCase {
    ToolCase {
        call,
        arguments,
        form,
        reply,
        result,
    }
}

const ACCEPTED: &str = r#"{"status":true}"#;
const ACCEPTED_JOB: &str = r#"{"status":true,"nzo_ids":["job-1"]}"#;
const ADDED: &str = r#"{"status":true,"nzo_ids":["job-3"]}"#;
const ADDED_JOB: &str = r#"{"job_count":1,"job_ids":["job-3"]}"#;
const EMPTY: &str = "{}";
const QUEUE: &str = r#"{"queue":{
    "slots":[{
        "index":0,"nzo_id":"job-1","unpackopts":"2","priority":"High","script":"None",
        "filename":"Show","labels":["ENCRYPTED"],"password":"","cat":"tv","mbleft":"3.00",
        "mb":"4.00","mbmissing":"0.50","percentage":"25","status":"Paused","timeleft":"0:00:30",
        "avg_age":"3h","time_added":1795384946,"direct_unpack":null
    }],
    "noofslots":1,"noofslots_total":2,"mb":"4.00","mbleft":"3.00","kbpersec":"1.00",
    "speedlimit_abs":"2048","timeleft":"0:00:30","status":"Paused","paused":true,
    "paused_all":false,"pause_int":"0","finishaction":"hibernate_pc","have_warnings":"3",
    "cache_art":"7","cache_size":"1 KB","diskspace1":"3.00","diskspace2":"4.00",
    "diskspacetotal1":"5.00","diskspacetotal2":"6.00","have_quota":true,"quota":"10 KB",
    "left_quota":"4 KB","version":"5.2.1"
}}"#;
const JOB_FILES: &str = r#"{"files":[
    {"nzf_id":"file-1","filename":"a.rar","status":"finished","mb":"1.00","mbleft":"0.00","bytes":"1048576.00","age":"2d"},
    {"nzf_id":"file-2","filename":"b.par2","status":"queued","mb":"1.00","mbleft":"0.50","bytes":"1048576.00","age":"2d","set":"a"},
    {"nzf_id":"file-3","filename":"c.rar","status":"active","mb":"1.00","mbleft":"1.00","bytes":"1048576.00","age":"2d"}
]}"#;
const HISTORY: &str = r#"{"history":{
    "slots":[{
        "archive":true,"action_line":"","bytes":2048,"category":"tv","completed":1795384946,
        "download_time":5,"duplicate_key":"","fail_message":"Unpacking failed","loaded":false,
        "md5sum":"c3bed20f","name":"Show","nzb_name":"show.nzb","nzo_id":"job-1","password":"",
        "path":"/temp/Show","postproc_time":1,"pp":"D","report":"","retry":1,"script":"None",
        "script_line":"","stage_log":[{"name":"Unpack","actions":["No space"]}],
        "status":"Failed","storage":"","time_added":1795384940,"url":"","url_info":""
    }],
    "day_size":"1 KB","week_size":"2 KB","month_size":"3 KB","total_size":"4 KB","noofslots":9,
    "ppslots":2,"last_history_update":164,"version":"5.2.1"
}}"#;
const STATUS: &str = r#"{"status":{
    "version":"5.2.1","uptime":"6m","pid":7,"paused":true,"paused_all":true,"cache_art":"2",
    "cache_size":"1 KB","cache_buster":"5.2.1-a","have_warnings":"1","have_quota":true,
    "quota":"4 KB","left_quota":"3 KB","diskspace1":"1.00","diskspace2":"2.00",
    "diskspacetotal1":"3.00","diskspacetotal2":"4.00","downloaddir":"/temp","completedir":"/done",
    "downloaddirspeed":1.5,"completedirspeed":2.5,"internetbandwidth":8.0,"pystone":9,
    "my_home":"/home","my_lcldata":"/data","configfn":"/data/sabnzbd.ini","webdir":"/web",
    "logfile":"/data/sabnzbd.log","loglevel":"1","loadavg":"0.1","delayed_assembler":5,
    "active_lang":"en","rtl":false,"confighelpuri":"https://help.test/","windows":false,
    "macos":true,"power_options":true,"pp_pause_event":false,"folders":["Old job"],
    "warnings":[{"type":"WARNING","text":"Slow","time":1795384946,"origin":"disk.py1"}],
    "servers":[{
        "servername":"News","serveractive":true,"serveractiveconn":1,"servererror":"",
        "serveroptional":true,"serverpriority":2,"servertotalconn":3,"serverbps":"1.00 K",
        "serverssl":1,"serversslinfo":"TLSv1.3","serverwarning":"","serveripaddress":"192.0.2.1",
        "servercanonname":"news.test","serverconnections":[]
    }]
}}"#;
const SERVER: &str = r#"{"config":{"servers":[{
    "name":"news","displayname":"News","host":"news.test","port":563,"timeout":30,
    "username":"me","password":"**********","connections":8,"ssl":1,"ssl_verify":3,
    "ssl_ciphers":"","enable":1,"required":0,"optional":1,"pipelining_requests":2,
    "retention":1,"expire_date":"2027-01-31","quota":"1 K","usage_at_start":5,"priority":1,
    "notes":""
}]}}"#;
const STATISTICS: &str = r#"{"total":4,"month":3,"week":2,"day":1,"servers":{"News":{
    "total":8,"month":7,"week":6,"day":5,"daily":{"2026-11-21":9,"2026-11-22":10},
    "articles_tried":{"2026-11-22":3},"articles_failed":{"2026-11-22":2}
}}}"#;

pub(crate) const TOOL_CASES: &[ToolCase] = &[
    case(
        Call::QueueList,
        "{}",
        "mode=queue&limit=20",
        QUEUE,
        r#"{"version":"5.2.1","status":"paused","paused":true,"all_paused":false,
            "pause_time_left_seconds":null,"speed_bytes_per_second":1024,
            "speed_limit_bytes_per_second":2048,"size_bytes":4194304,"size_left_bytes":3145728,
            "time_left_seconds":30,"jobs_matching_search":1,"active_jobs":2,
            "temporary_folder_free_bytes":3221225472,"temporary_folder_total_bytes":5368709120,
            "completed_folder_free_bytes":4294967296,"completed_folder_total_bytes":6442450944,
            "quota_bytes":10240,"quota_left_bytes":4096,"cached_articles":7,"cache_bytes":1024,
            "warning_count":3,"on_finish_action":"hibernate_machine","jobs":[{"id":"job-1",
            "position":0,"name":"Show","status":"paused","priority":"high","category":"tv",
            "post_processing_level":"unpack","script":null,"labels":["ENCRYPTED"],
            "password":null,"size_bytes":4194304,"size_left_bytes":3145728,
            "missing_bytes":524288,"percentage":25,"direct_unpack":null,"time_left_seconds":30,
            "average_age_seconds":10800,"added_at":"2026-11-22T22:02:26Z"}]}"#,
    ),
    case(
        Call::QueueFiles,
        r#"{"job_id":"job-1","start":1,"limit":1}"#,
        "mode=get_files&value=job-1",
        JOB_FILES,
        r#"{"job_files":[{"id":"file-2","name":"b.par2","status":"queued","size_bytes":1048576,
            "size_left_bytes":524288,"age_seconds":172800,"par2_set":"a"}],"total":3}"#,
    ),
    case(
        Call::QueueAddUrl,
        r#"{"url":"https://host/a.nzb","name":"Show","category":"*","priority":"high","script":"ok.sh","no_script":false,"post_processing_level":"delete","password":"pw","paused":false}"#,
        "mode=addurl&nzbname=Show&password=pw&cat=*&script=ok.sh&priority=1&pp=3&name=https%3A%2F%2Fhost%2Fa.nzb",
        ADDED,
        ADDED_JOB,
    ),
    case(Call::QueueAddUpload, "", "", ADDED, ADDED_JOB),
    case(
        Call::QueueAddPath,
        r#"{"instance_path":"/nzb/pack.nzb","category":"tv","no_script":true,"paused":true}"#,
        "mode=addlocalfile&cat=tv&script=None&priority=-2&name=%2Fnzb%2Fpack.nzb",
        ADDED,
        ADDED_JOB,
    ),
    case(Call::QueuePause, "{}", "mode=pause", ACCEPTED, EMPTY),
    case(
        Call::QueuePauseFor,
        r#"{"minutes":10}"#,
        "mode=config&name=set_pause&value=10",
        ACCEPTED,
        EMPTY,
    ),
    case(Call::QueueResume, "{}", "mode=resume", ACCEPTED, EMPTY),
    case(
        Call::QueueSetSpeedLimit,
        r#"{"bytes_per_second":204800}"#,
        "mode=config&name=speedlimit&value=204800",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::QueueSetSpeedLimitPercent,
        r#"{"percent":50}"#,
        "mode=config&name=speedlimit&value=50%25",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::QueueClearSpeedLimit,
        "{}",
        "mode=config&name=speedlimit&value=0",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::QueueSort,
        r#"{"key":"size"}"#,
        "mode=queue&name=sort&sort=size&dir=asc",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::QueuePauseJobs,
        r#"{"job_ids":["job-1","job-2"]}"#,
        "mode=queue&name=pause&value=job-1%2Cjob-2",
        ACCEPTED_JOB,
        EMPTY,
    ),
    case(
        Call::QueueResumeJobs,
        r#"{"job_ids":["job-1","job-2"]}"#,
        "mode=queue&name=resume&value=job-1%2Cjob-2",
        ACCEPTED_JOB,
        EMPTY,
    ),
    case(
        Call::QueueSetPriority,
        r#"{"job_id":"job-1","priority":"high"}"#,
        "mode=queue&name=priority&value=job-1&value2=1",
        r#"{"position":2}"#,
        r#"{"position":2}"#,
    ),
    case(
        Call::QueueStop,
        r#"{"job_id":"job-1"}"#,
        "mode=queue&name=priority&value=job-1&value2=-4",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::QueueMoveJob,
        r#"{"job_id":"job-1","position":4}"#,
        "mode=switch&value=job-1&value2=4",
        r#"{"result":{"position":3,"priority":0}}"#,
        r#"{"position":3}"#,
    ),
    case(
        Call::QueueRename,
        r#"{"job_id":"job-1","name":"Show","password":"pw"}"#,
        "mode=queue&name=rename&value=job-1&value2=Show&value3=pw",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::QueueSetCategory,
        r#"{"job_id":"job-1","category":"tv","default_category":false}"#,
        "mode=change_cat&value=job-1&value2=tv",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::QueueSetScript,
        r#"{"job_id":"job-1","script":"ok.sh","no_script":false}"#,
        "mode=change_script&value=job-1&value2=ok.sh",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::QueueSetPostProcessingLevel,
        r#"{"job_id":"job-1","post_processing_level":"repair"}"#,
        "mode=change_opts&value=job-1&value2=1",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::QueueMoveFiles,
        r#"{"job_id":"job-1","file_ids":["file-1"],"down":3}"#,
        "mode=move_nzf_bulk&name=down&value=job-1&nzf_ids=file-1&size=3",
        r#"{"status":true,"nzf_ids":["file-1"]}"#,
        EMPTY,
    ),
    case(
        Call::QueueDelete,
        r#"{"job_ids":["job-1","job-2"]}"#,
        "mode=queue&name=delete&value=job-1%2Cjob-2",
        ACCEPTED_JOB,
        r#"{"deleted_job_count":1,"deleted_job_ids":["job-1"],"not_found_job_count":1,"not_found_job_ids":["job-2"]}"#,
    ),
    case(
        Call::QueueDeleteAll,
        r#"{"search":"golf"}"#,
        "mode=queue&name=purge&search=golf",
        ACCEPTED_JOB,
        r#"{"deleted_job_count":1,"deleted_job_ids":["job-1"]}"#,
    ),
    case(
        Call::QueueDeleteFiles,
        r#"{"job_id":"job-1","file_ids":["file-1","file-2"]}"#,
        "mode=queue&name=delete_nzf&value=job-1&value2=file-1%2Cfile-2",
        r#"{"status":true,"nzf_ids":["file-1"]}"#,
        r#"{"deleted_job_file_count":1,"deleted_job_file_ids":["file-1"],"not_found_job_file_count":1,"not_found_job_file_ids":["file-2"]}"#,
    ),
    case(
        Call::HistoryList,
        "{}",
        "mode=history&archive=0&limit=20",
        HISTORY,
        r#"{"version":"5.2.1","total_bytes":4096,"month_bytes":3072,"week_bytes":2048,
            "day_bytes":1024,"job_count":9,"post_processing_jobs":2,"change_counter":164,
            "jobs":[{"id":"job-1","name":"Show","nzb_name":"show.nzb","status":"failed",
            "category":"tv","post_processing_level":"delete","script":null,"source_url":null,
            "details_url":null,"report":null,"completed_folder":null,
            "temporary_folder":"/temp/Show","size_bytes":2048,"download_time_seconds":5,
            "post_processing_time_seconds":1,"completed_at":"2026-11-22T22:02:26Z",
            "added_at":"2026-11-22T22:02:20Z","failure_message":"Unpacking failed",
            "script_last_line":null,"action_line":null,"md5sum":"c3bed20f","duplicate_key":null,
            "password":null,"archived":true,"post_processing_active":false,
            "retryable":true}]}"#,
    ),
    case(
        Call::HistoryRetry,
        r#"{"job_id":"job-1"}"#,
        "mode=retry&value=job-1",
        r#"{"status":true,"nzo_id":"job-2"}"#,
        r#"{"job_id":"job-2"}"#,
    ),
    case(
        Call::HistoryRetryAll,
        "{}",
        "mode=retry_all",
        r#"{"status":["job-1",null,"job-2"]}"#,
        r#"{"job_count":2,"job_ids":["job-1","job-2"],"failed":1}"#,
    ),
    case(
        Call::HistoryScriptLog,
        r#"{"job_id":"job-1","start":1,"limit":1}"#,
        "mode=scriptlog&value=job-1",
        "one\r\ntwo\r\nthree\r\n",
        r#"{"line_count":3,"start":1,"lines":["two"]}"#,
    ),
    case(
        Call::HistoryAbortPostProcessing,
        r#"{"job_id":"job-1"}"#,
        "mode=cancel_pp&value=job-1",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::HistoryDelete,
        r#"{"job_ids":["job-1","job-2"],"delete_files":true}"#,
        "mode=history&name=delete&value=job-1%2Cjob-2&archive=0&del_files=1",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::HistoryDeleteAll,
        r#"{"only":"completed","search":"Show","delete_files":true}"#,
        "mode=history&name=delete&value=completed&archive=0&search=Show&del_files=1",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::HistoryArchive,
        r#"{"job_ids":["job-1"]}"#,
        "mode=history&name=delete&value=job-1&archive=1",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::HistoryArchiveAll,
        r#"{"only":"failed"}"#,
        "mode=history&name=delete&value=failed&archive=1",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::HistoryMarkCompleted,
        r#"{"job_ids":["job-1"]}"#,
        "mode=history&name=mark_as_completed&value=job-1",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::Version,
        "{}",
        "mode=version&output=json",
        r#"{"version":"5.2.1"}"#,
        r#"{"version":"5.2.1"}"#,
    ),
    case(
        Call::CheckCredential,
        "{}",
        "mode=auth&output=json&key=test-key",
        r#"{"auth":"apikey"}"#,
        r#"{"credential":"api_key"}"#,
    ),
    case(
        Call::InstanceStatus,
        "{}",
        "mode=status&skip_dashboard=1",
        STATUS,
        r#"{"version":"5.2.1","paused":true,"all_paused":true,"pause_time_left_seconds":null,
            "speed_limit_bytes_per_second":null,"temporary_folder_free_bytes":1073741824,
            "temporary_folder_total_bytes":3221225472,"completed_folder_free_bytes":2147483648,
            "completed_folder_total_bytes":4294967296,"quota_bytes":4096,
            "quota_left_bytes":3072,"cached_articles":2,"cache_bytes":1024,"warning_count":1,
            "on_finish_action":null,"uptime_seconds":360,"process_id":7,"language":"en",
            "right_to_left":false,"color_scheme":null,"help_url":"https://help.test/",
            "url_base":null,"windows":false,"macos":true,"power_options":true,
            "post_processing_pause_scheduled":false,"new_release":null,"new_release_url":null,
            "cache_buster":"5.2.1-a","data_folder":"/data","home_folder":"/home",
            "web_folder":"/web","temporary_folder":"/temp","completed_folder":"/done",
            "config_file":"/data/sabnzbd.ini","log_file":"/data/sabnzbd.log",
            "web_log_file":null,"log_level":1,"load_average":"0.1","assembler_delays_today":5,
            "orphaned_jobs":["Old job"],"warnings":[{"level":"warning","text":"Slow",
            "logged_at":"2026-11-22T22:02:26Z","origin":"disk.py1"}],"processor_score":9,
            "temporary_folder_speed_bytes_per_second":1572864,
            "completed_folder_speed_bytes_per_second":2621440,
            "internet_speed_bytes_per_second":8388608,"servers":[{"display_name":"News",
            "active":true,"active_connections":1,"total_connections":3,"busy_connections":[],
            "tls":true,"tls_info":"TLSv1.3","address":"192.0.2.1","canonical_name":"news.test",
            "warning":null,"error":null,"priority":2,"optional":true,
            "speed_bytes_per_second":1024}]}"#,
    ),
    case(
        Call::InstanceWarnings,
        "{}",
        "mode=warnings",
        r#"{"warnings":[{"type":"ERROR","text":"Disk full","time":1795384946,"origin":"disk.py1"}]}"#,
        r#"{"warnings":[{"level":"error","text":"Disk full","logged_at":"2026-11-22T22:02:26Z","origin":"disk.py1"}]}"#,
    ),
    case(
        Call::InstanceCategories,
        "{}",
        "mode=get_cats",
        r#"{"categories":["*","tv"]}"#,
        r#"{"categories":["*","tv"]}"#,
    ),
    case(
        Call::InstanceScripts,
        "{}",
        "mode=get_scripts",
        r#"{"scripts":["None","ok.sh"]}"#,
        r#"{"scripts":["ok.sh"]}"#,
    ),
    case(
        Call::InstancePausePostProcessing,
        "{}",
        "mode=pause_pp",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::InstanceResumePostProcessing,
        "{}",
        "mode=resume_pp",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::InstanceReadRssFeeds,
        "{}",
        "mode=rss_now",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::InstanceScanWatchedFolder,
        "{}",
        "mode=watched_now",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::InstanceConfigGet,
        r#"{"section":"servers","name":"news"}"#,
        "mode=get_config&section=servers&keyword=news",
        SERVER,
        r#"{"servers":[{"name":"news","display_name":"News","host":"news.test","port":563,
            "timeout_seconds":30,"username":"me","password":"**********","connections":8,
            "tls":true,"certificate_verification":"strict","tls_ciphers":null,"enabled":true,
            "required":false,"optional":true,"articles_per_request":2,"retention_seconds":86400,
            "account_expiration_date":"2027-01-31","quota":"1 K","quota_bytes":1024,
            "quota_counted_from_bytes":5,"priority":1,"notes":null}]}"#,
    ),
    case(
        Call::ServersStatistics,
        r#"{"days":7}"#,
        "mode=server_stats",
        STATISTICS,
        r#"{"total_bytes":4,"month_bytes":3,"week_bytes":2,"day_bytes":1,"servers":{"News":{
            "total_bytes":8,"month_bytes":7,"week_bytes":6,"day_bytes":5,"daily_bytes":{
            "2026-11-21":9,"2026-11-22":10},"articles_tried":{"2026-11-22":3},
            "articles_failed":{"2026-11-22":2}}}}"#,
    ),
    case(
        Call::ServersUnblock,
        r#"{"server":"news"}"#,
        "mode=status&name=unblock_server&value=news",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::IndexersSearch,
        r#"{"text":"show","category_ids":[5000,2040]}"#,
        "mode=nzbsearch&search=show&cat=5000%2C2040",
        r#"{"nzbsearch":{"query":"show","total":1,"total_available":7,"results":[{
            "title":"Show","url":"https://indexer.test/get?apikey=k","baselink":"indexer.test",
            "size_str":"1 KB","age":"5d","category":"TV > HD","details_url":"","password":true
        }]}}"#,
        r#"{"result_count":1,"total_available":7,"results":[{"title":"Show",
            "nzb_url":"https://indexer.test/get?apikey=k","details_url":null,
            "indexer_domain":"indexer.test","category":"TV > HD","size_bytes":1024,
            "age_seconds":432000,"password_protected":true}]}"#,
    ),
    case(
        Call::IndexersCategories,
        "{}",
        "mode=nzbsearch&name=caps",
        r#"{"nzbsearch":{"indexers":[],"categories":[
            {"id":5000,"name":"TV","subcats":[{"id":5040,"name":"HD"}]}
        ]}}"#,
        r#"{"categories":[{"id":5000,"name":"TV","subcategories":[{"id":5040,"name":"HD"}]}]}"#,
    ),
    case(
        Call::OrphanedJobsRetry,
        r#"{"folder":"Old job"}"#,
        "mode=status&name=add_orphan&value=Old+job",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::OrphanedJobsRetryAll,
        "{}",
        "mode=status&name=add_all_orphan",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::OrphanedJobsDelete,
        r#"{"folder":"Old job"}"#,
        "mode=status&name=delete_orphan&value=Old+job",
        ACCEPTED,
        EMPTY,
    ),
    case(
        Call::OrphanedJobsDeleteAll,
        "{}",
        "mode=status&name=delete_all_orphan",
        ACCEPTED,
        EMPTY,
    ),
];

#[tokio::test]
async fn each_tool_sends_its_form_and_returns_its_result() {
    for entry in super::all_tools().entries() {
        let name = entry.attr.name.as_ref();
        let expected = tool_case(entry.call);
        let (form, result) = run_tool(name, valid_arguments(entry.call), expected.reply).await;
        // An upload is not a form. Its fields are tested in `add_tests.rs`.
        if entry.call != Call::QueueAddUpload {
            let form = form.replacen("&output=json&apikey=test-key", "", 1);
            assert_eq!(form, expected.form, "{name}");
        }
        let text = first_text(&result).to_owned();
        let body = structured(result);
        assert_eq!(text.len(), body.to_string().len(), "{name}: not compact");
        let expected: Value = serde_json::from_str(expected.result).unwrap();
        assert_eq!(body, expected, "{name}");
    }
}
