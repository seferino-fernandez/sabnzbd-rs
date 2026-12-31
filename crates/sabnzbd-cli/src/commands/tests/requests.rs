//! Every command once over HTTP: the exact form it sends, and what it prints.
//!
//! A call has a second row when other options change what is sent.

use super::NOT_OFFERED;
use crate::{
    Status,
    test_run::{STATUS, run},
};
use Output::{Accepted, Sentence, Table};
use sabnzbd_core::Call;
use serde_json::Value;

struct Row {
    call: Call,
    args: &'static str,
    /// The form without the key and the reply format, which most requests carry.
    form: &'static str,
    reply: &'static str,
    output: Output,
}

enum Output {
    /// This line, and `{}` as JSON.
    Accepted(&'static str),
    /// This line, and this JSON.
    Sentence(&'static str, &'static str),
    /// A table, whose text has its own test next to the command.
    Table,
}

const fn row(
    call: Call,
    args: &'static str,
    form: &'static str,
    reply: &'static str,
    output: Output,
) -> Row {
    Row {
        call,
        args,
        form,
        reply,
        output,
    }
}

const ACCEPTED: &str = r#"{"status":true}"#;
const JOB_IDS: &str = r#"{"status":true,"nzo_ids":["a"]}"#;
const ADDED: Output = Sentence("SABnzbd reported job ID a.", r#"{"job_ids":["a"]}"#);
const FILE_IDS: &str = r#"{"status":true,"nzf_ids":["f"]}"#;
const QUEUE: &str = r#"{"queue":{
    "version":"5.2.1","status":"Paused","paused":true,"paused_all":true,"pause_int":"4:30",
    "kbpersec":"12.50","speedlimit_abs":"1048576","mb":"700.00","mbleft":"350.00",
    "timeleft":"1:02:03","noofslots":3,"noofslots_total":4,"diskspace1":"10.50",
    "diskspacetotal1":"20.50","diskspace2":"30.50","diskspacetotal2":"40.50","have_quota":true,
    "quota":"100 GB","left_quota":"40 GB","cache_art":"5","cache_size":"3 MB",
    "have_warnings":"2","finishaction":"standby_pc","slots":[]
}}"#;
const HISTORY: &str = r#"{"history":{
    "version":"5.1.3","total_size":"0","month_size":"0","week_size":"0","day_size":"0",
    "noofslots":0,"ppslots":0,"last_history_update":1,"slots":[]
}}"#;
const CONFIG: &str = r#"{"config":{
    "misc":{},"logging":{},"ncenter":{},"acenter":{},"ntfosd":{},"prowl":{},"pushover":{},
    "pushbullet":{},"apprise":{},"nscript":{},"servers":[],"categories":[],"sorters":[],"rss":[],
    "indexers":[]
}}"#;
const SAVED_SERVER: &str = r#"{"config":{"servers":[{
    "name":"news","displayname":"News","host":"news.test","port":563,"timeout":60,
    "username":"me","password":"********","connections":4,"ssl":1,"ssl_verify":2,
    "ssl_ciphers":"HIGH","enable":1,"required":1,"optional":1,"pipelining_requests":3,
    "retention":3000,"expire_date":"2027-01-31","quota":"100G","usage_at_start":9,
    "priority":2,"notes":"paid"
}]}}"#;
const SAVED_CATEGORY: &str = r#"{"config":{"categories":[{
    "name":"anime","order":0,"pp":"","script":"Default","dir":"","newzbin":"","priority":-100
}]}}"#;
const SAVED_FEED: &str = r#"{"config":{"rss":[{
    "name":"feed","uri":[],"cat":"","pp":"","script":"","enable":0,"priority":-100,
    "fetch_duplicates":0
}]}}"#;
const SAVED_INDEXER: &str = r#"{"config":{"indexers":[{
    "name":"mine","host":"https://api.indexer.test","api_key":"","api_path":"/api","enable":1,
    "notes":""
}]}}"#;
const SAVED_SORTER: &str = r#"{"config":{"sorters":[{
    "name":"shows","order":0,"min_size":"50M","multipart_label":"","sort_string":"%sn",
    "sort_cats":["tv"],"sort_type":[1],"is_active":1
}]}}"#;
const ROWS: &[Row] = &[
    row(
        Call::Version,
        "version",
        "mode=version&output=json",
        r#"{"version":"5.1.3"}"#,
        Table,
    ),
    row(
        Call::CheckCredential,
        "check-credential",
        "mode=auth&output=json&key=key",
        r#"{"auth":"apikey"}"#,
        Table,
    ),
    row(
        Call::QueueList,
        "queue list --search Show --category * --category tv --priority low --priority force --job a --job b --start 1 --limit 2",
        "mode=queue&search=Show&cat=*%2Ctv&priority=-1%2C2&nzo_ids=a%2Cb&start=1&limit=2",
        QUEUE,
        Table,
    ),
    row(
        Call::QueueList,
        "queue list --all",
        "mode=queue",
        QUEUE,
        Table,
    ),
    row(
        Call::QueueFiles,
        "queue files a",
        "mode=get_files&value=a",
        r#"{"files":[]}"#,
        Table,
    ),
    row(
        Call::QueueAddUrl,
        "add https://host/a.nzb?key=1 --name Show --password pw --category tv --script ok.sh --priority high --post-processing delete",
        "mode=addurl&nzbname=Show&password=pw&cat=tv&script=ok.sh&priority=1&pp=3&name=https%3A%2F%2Fhost%2Fa.nzb%3Fkey%3D1",
        JOB_IDS,
        ADDED,
    ),
    row(
        Call::QueueAddUrl,
        "add HTTPS://host/a.nzb --paused --no-script",
        "mode=addurl&script=None&priority=-2&name=HTTPS%3A%2F%2Fhost%2Fa.nzb",
        JOB_IDS,
        ADDED,
    ),
    row(
        Call::QueueAddPath,
        "add /nzb/a.nzb --on-instance",
        "mode=addlocalfile&name=%2Fnzb%2Fa.nzb",
        JOB_IDS,
        ADDED,
    ),
    row(
        Call::QueuePause,
        "queue pause",
        "mode=pause",
        ACCEPTED,
        Accepted("Paused the queue."),
    ),
    row(
        Call::QueuePauseFor,
        "queue pause --for 1h30m",
        "mode=config&name=set_pause&value=90",
        ACCEPTED,
        Accepted("Paused the queue for the requested duration."),
    ),
    row(
        Call::QueueResume,
        "queue resume",
        "mode=resume",
        ACCEPTED,
        Accepted("Resumed the queue."),
    ),
    row(
        Call::QueuePauseJobs,
        "queue pause-jobs a b",
        "mode=queue&name=pause&value=a%2Cb",
        JOB_IDS,
        Accepted("Sent the job pause request."),
    ),
    row(
        Call::QueueResumeJobs,
        "queue resume-jobs a b",
        "mode=queue&name=resume&value=a%2Cb",
        JOB_IDS,
        Accepted("Sent the job resume request."),
    ),
    row(
        Call::QueueStop,
        "queue stop a",
        "mode=queue&name=priority&value=a&value2=-4",
        ACCEPTED,
        Accepted("Sent the job stop request."),
    ),
    row(
        Call::QueueSetPriority,
        "queue set-priority a high",
        "mode=queue&name=priority&value=a&value2=1",
        r#"{"position":2}"#,
        Sentence(
            "Changed the job's priority (position 2).",
            r#"{"position":2}"#,
        ),
    ),
    row(
        Call::QueueSetCategory,
        "queue set-category a tv",
        "mode=change_cat&value=a&value2=tv",
        ACCEPTED,
        Accepted("Sent the category change request."),
    ),
    row(
        Call::QueueSetCategory,
        "queue set-category a --default",
        "mode=change_cat&value=a&value2=*",
        ACCEPTED,
        Accepted("Sent the category change request."),
    ),
    row(
        Call::QueueSetScript,
        "queue set-script a ok.sh",
        "mode=change_script&value=a&value2=ok.sh",
        ACCEPTED,
        Accepted("Sent the script change request."),
    ),
    row(
        Call::QueueSetScript,
        "queue set-script a --no-script",
        "mode=change_script&value=a&value2=None",
        ACCEPTED,
        Accepted("Sent the script change request."),
    ),
    row(
        Call::QueueSetPostProcessingLevel,
        "queue set-post-processing-level a unpack",
        "mode=change_opts&value=a&value2=2",
        ACCEPTED,
        Accepted("Set the job's post-processing level."),
    ),
    row(
        Call::QueueMoveJob,
        "queue move-job a 4",
        "mode=switch&value=a&value2=4",
        r#"{"result":{"position":4,"priority":0}}"#,
        Sentence("Moved the job (position 4).", r#"{"position":4}"#),
    ),
    row(
        Call::QueueRename,
        "queue rename a Show",
        "mode=queue&name=rename&value=a&value2=Show",
        ACCEPTED,
        Accepted("Renamed the job."),
    ),
    row(
        Call::QueueRename,
        "queue rename a Show --password pw",
        "mode=queue&name=rename&value=a&value2=Show&value3=pw",
        ACCEPTED,
        Accepted("Renamed the job."),
    ),
    row(
        Call::QueueSort,
        "queue sort name",
        "mode=queue&name=sort&sort=name&dir=asc",
        ACCEPTED,
        Accepted("Sorted the queue."),
    ),
    row(
        Call::QueueSort,
        "queue sort remaining-size --descending",
        "mode=queue&name=sort&sort=remaining_bytes&dir=desc",
        ACCEPTED,
        Accepted("Sorted the queue."),
    ),
    row(
        Call::QueueSetSpeedLimit,
        "queue set-speed-limit 2M",
        "mode=config&name=speedlimit&value=2097152",
        ACCEPTED,
        Accepted("Set the download speed limit."),
    ),
    row(
        Call::QueueSetSpeedLimitPercent,
        "queue set-speed-limit-percent 50",
        "mode=config&name=speedlimit&value=50%25",
        ACCEPTED,
        Accepted("Set the download speed limit."),
    ),
    row(
        Call::QueueClearSpeedLimit,
        "queue clear-speed-limit",
        "mode=config&name=speedlimit&value=0",
        ACCEPTED,
        Accepted("Cleared the download speed limit."),
    ),
    row(
        Call::QueueSetOnFinishAction,
        "queue set-on-finish-action standby-machine --yes",
        "mode=queue&name=change_complete_action&value=standby_pc",
        ACCEPTED,
        Accepted("Scheduled the on-finish action."),
    ),
    row(
        Call::QueueClearOnFinishAction,
        "queue clear-on-finish-action",
        "mode=queue&name=change_complete_action&value=",
        ACCEPTED,
        Accepted("Cleared the on-finish action."),
    ),
    row(
        Call::QueueMoveFiles,
        "queue move-files a f --to top",
        "mode=move_nzf_bulk&name=top&value=a&nzf_ids=f",
        FILE_IDS,
        Accepted("Sent the file move request."),
    ),
    row(
        Call::QueueMoveFiles,
        "queue move-files a f --to bottom",
        "mode=move_nzf_bulk&name=bottom&value=a&nzf_ids=f",
        FILE_IDS,
        Accepted("Sent the file move request."),
    ),
    row(
        Call::QueueMoveFiles,
        "queue move-files a f g --up 2",
        "mode=move_nzf_bulk&name=up&value=a&nzf_ids=f%2Cg&size=2",
        FILE_IDS,
        Accepted("Sent the file move request."),
    ),
    row(
        Call::QueueMoveFiles,
        "queue move-files a f --down 3",
        "mode=move_nzf_bulk&name=down&value=a&nzf_ids=f&size=3",
        FILE_IDS,
        Accepted("Sent the file move request."),
    ),
    row(
        Call::QueueDelete,
        "queue delete a --yes",
        "mode=queue&name=delete&value=a",
        JOB_IDS,
        Sentence(
            "Deleted queue jobs \"a\".",
            r#"{"deleted_job_ids":["a"],"not_found_job_ids":[]}"#,
        ),
    ),
    row(
        Call::QueueDelete,
        "queue delete a --delete-files --yes",
        "mode=queue&name=delete&value=a&del_files=1",
        JOB_IDS,
        Sentence(
            "Deleted queue jobs \"a\".",
            r#"{"deleted_job_ids":["a"],"not_found_job_ids":[]}"#,
        ),
    ),
    row(
        Call::QueueDeleteAll,
        "queue delete --all --yes",
        "mode=queue&name=purge",
        r#"{"status":true,"nzo_ids":["a","b"]}"#,
        Sentence(
            "Deleted queue jobs \"a\", \"b\".",
            r#"{"deleted_job_ids":["a","b"]}"#,
        ),
    ),
    row(
        Call::QueueDeleteAll,
        "queue delete --all --search golf --yes",
        "mode=queue&name=purge&search=golf",
        r#"{"status":true,"nzo_ids":[]}"#,
        Sentence("Deleted no queue jobs.", r#"{"deleted_job_ids":[]}"#),
    ),
    row(
        Call::QueueDeleteFiles,
        "queue delete-files a f --yes",
        "mode=queue&name=delete_nzf&value=a&value2=f",
        FILE_IDS,
        Sentence(
            "Deleted job files \"f\".",
            r#"{"deleted_job_file_ids":["f"],"not_found_job_file_ids":[]}"#,
        ),
    ),
    row(
        Call::HistoryList,
        "history list --search Show --category * --category tv --job a --job b --status quick-check --start 2 --limit 3",
        "mode=history&search=Show&cat=*%2Ctv&status=QuickCheck&nzo_ids=a%2Cb&start=2&archive=0&limit=3",
        HISTORY,
        Table,
    ),
    row(
        Call::HistoryList,
        "history list --failed --archive --all",
        "mode=history&failed_only=1&archive=1&limit=4294967295",
        HISTORY,
        Table,
    ),
    row(
        Call::HistoryRetry,
        "history retry a --password pw",
        "mode=retry&value=a&password=pw",
        r#"{"status":true,"nzo_id":"b"}"#,
        Sentence("Retried as job b.", r#"{"job_id":"b"}"#),
    ),
    row(
        Call::HistoryRetry,
        "history retry a",
        "mode=retry&value=a",
        r#"{"status":true,"nzo_id":"b"}"#,
        Sentence("Retried as job b.", r#"{"job_id":"b"}"#),
    ),
    row(
        Call::HistoryRetryAll,
        "history retry --all",
        "mode=retry_all",
        r#"{"status":["a",null]}"#,
        Table,
    ),
    row(
        Call::HistoryScriptLog,
        "history script-log a",
        "mode=scriptlog&value=a",
        "one\r\ntwo\r\n",
        Sentence("one\ntwo", r#"{"log":"one\r\ntwo\r\n"}"#),
    ),
    row(
        Call::HistoryAbortPostProcessing,
        "history abort-post-processing a",
        "mode=cancel_pp&value=a",
        ACCEPTED,
        Accepted("SABnzbd accepted the request to abort post-processing."),
    ),
    row(
        Call::HistoryDelete,
        "history delete a b --yes",
        "mode=history&name=delete&value=a%2Cb&archive=0",
        ACCEPTED,
        Accepted("SABnzbd accepted the history deletion request."),
    ),
    row(
        Call::HistoryDelete,
        "history delete a --delete-files --yes",
        "mode=history&name=delete&value=a&archive=0&del_files=1",
        ACCEPTED,
        Accepted("SABnzbd accepted the history deletion request."),
    ),
    row(
        Call::HistoryDeleteAll,
        "history delete --all --completed --yes",
        "mode=history&name=delete&value=completed&archive=0",
        ACCEPTED,
        Accepted("SABnzbd accepted the history deletion request."),
    ),
    row(
        Call::HistoryDeleteAll,
        "history delete --all --failed --search Show --delete-files --yes",
        "mode=history&name=delete&value=failed&archive=0&search=Show&del_files=1",
        ACCEPTED,
        Accepted("SABnzbd accepted the history deletion request."),
    ),
    row(
        Call::HistoryArchive,
        "history archive a --yes",
        "mode=history&name=delete&value=a&archive=1",
        ACCEPTED,
        Accepted("SABnzbd accepted the history archive request."),
    ),
    row(
        Call::HistoryArchiveAll,
        "history archive --all --yes",
        "mode=history&name=delete&value=all&archive=1",
        ACCEPTED,
        Accepted("SABnzbd accepted the history archive request."),
    ),
    row(
        Call::HistoryMarkCompleted,
        "history mark-completed a b --yes",
        "mode=history&name=mark_as_completed&value=a%2Cb",
        ACCEPTED,
        Accepted("SABnzbd accepted the request to mark history jobs as completed."),
    ),
    row(
        Call::InstanceConfigGet,
        "instance-config get",
        "mode=get_config",
        CONFIG,
        Table,
    ),
    row(
        Call::InstanceConfigGet,
        "instance-config get misc port",
        "mode=get_config&section=misc&keyword=port",
        r#"{"config":{"misc":{"port":8080}}}"#,
        Table,
    ),
    row(
        Call::InstanceConfigSet,
        "instance-config set misc history_limit 25 --yes",
        "mode=set_config&section=misc&keyword=history_limit&value=25",
        r#"{"config":{"misc":{"history_limit":25}}}"#,
        Sentence("Stored value: 25", r#"{"value":25}"#),
    ),
    row(
        Call::InstanceConfigSet,
        "instance-config set misc unwanted_extensions exe,com --yes",
        "mode=set_config&section=misc&keyword=unwanted_extensions&value=exe%2C+com",
        r#"{"config":{"misc":{"unwanted_extensions":["exe","com"]}}}"#,
        Sentence("Stored value: exe,com", r#"{"value":["exe","com"]}"#),
    ),
    row(
        Call::InstanceConfigResetToDefault,
        "instance-config reset-to-default history_limit bandwidth_max --yes",
        "mode=set_config_default&keyword=history_limit&keyword=bandwidth_max",
        ACCEPTED,
        Accepted("Requested restoring misc settings to their defaults."),
    ),
    row(
        Call::InstanceConfigSaveServer,
        "instance-config save-server news --display-name News --host news.test --port 563 --timeout 60 --username me --connections 4 --tls --certificate-verification strict --tls-ciphers HIGH --enabled --required --optional --articles-per-request 2 --retention 3000 --account-expiration-date 2027-01-31 --quota 100G --priority 2 --notes paid --yes",
        "mode=set_config&section=servers&name=news&displayname=News&host=news.test&port=563&timeout=60&username=me&connections=4&ssl=1&ssl_verify=3&ssl_ciphers=HIGH&enable=1&required=1&optional=1&pipelining_requests=2&retention=3000&expire_date=2027-01-31&quota=100G&priority=2&notes=paid",
        SAVED_SERVER,
        Table,
    ),
    row(
        Call::InstanceConfigSaveServer,
        "instance-config save-server news --no-tls --no-enabled --no-required --no-optional --no-quota --yes",
        "mode=set_config&section=servers&name=news&ssl=0&enable=0&required=0&optional=0&quota=",
        SAVED_SERVER,
        Table,
    ),
    row(
        Call::InstanceConfigSaveCategory,
        "instance-config save-category anime --order 1 --post-processing unpack --script ok.sh --priority high --folder Anime --indexer-category Anime* --indexer-category TV --yes",
        "mode=set_config&section=categories&name=anime&order=1&pp=2&script=ok.sh&priority=1&dir=Anime&newzbin=Anime*&newzbin=TV",
        SAVED_CATEGORY,
        Table,
    ),
    row(
        Call::InstanceConfigSaveCategory,
        "instance-config save-category anime --no-script --yes",
        "mode=set_config&section=categories&name=anime&script=None",
        SAVED_CATEGORY,
        Table,
    ),
    row(
        Call::InstanceConfigSaveRssFeed,
        "instance-config save-rss-feed feed --url https://host/a --url https://host/b --category tv --post-processing delete --script ok.sh --priority low --enabled --fetch-duplicates --yes",
        "mode=set_config&section=rss&name=feed&uri=https%3A%2F%2Fhost%2Fa&uri=https%3A%2F%2Fhost%2Fb&cat=tv&pp=3&script=ok.sh&priority=-1&enable=1&fetch_duplicates=1",
        SAVED_FEED,
        Table,
    ),
    row(
        Call::InstanceConfigSaveRssFeed,
        "instance-config save-rss-feed feed --no-script --no-enabled --no-fetch-duplicates --yes",
        "mode=set_config&section=rss&name=feed&script=None&enable=0&fetch_duplicates=0",
        SAVED_FEED,
        Table,
    ),
    row(
        Call::InstanceConfigSaveRssFeed,
        "instance-config save-rss-feed feed --yes",
        "mode=set_config&section=rss&name=feed",
        SAVED_FEED,
        Table,
    ),
    row(
        Call::InstanceConfigSaveSorter,
        "instance-config save-sorter shows --yes",
        "mode=set_config&section=sorters&name=shows",
        SAVED_SORTER,
        Table,
    ),
    row(
        Call::InstanceConfigSaveSorter,
        "instance-config save-sorter shows --order 1 --min-size 50M --multipart-label cd%1 --sort-string %sn --category tv --category anime --job-type tv --job-type date --active --yes",
        "mode=set_config&section=sorters&name=shows&order=1&min_size=52428800&multipart_label=cd%251&sort_string=%25sn&sort_cats=tv&sort_cats=anime&sort_type=1&sort_type=2&is_active=1",
        SAVED_SORTER,
        Table,
    ),
    row(
        Call::InstanceConfigSaveSorter,
        "instance-config save-sorter shows --no-active --yes",
        "mode=set_config&section=sorters&name=shows&is_active=0",
        SAVED_SORTER,
        Table,
    ),
    row(
        Call::InstanceConfigSaveIndexer,
        "instance-config save-indexer mine --url https://api.indexer.test --api-path /newznab --enabled --notes paid --yes",
        "mode=set_config&section=indexers&name=mine&host=https%3A%2F%2Fapi.indexer.test&api_path=%2Fnewznab&enable=1&notes=paid",
        SAVED_INDEXER,
        Table,
    ),
    row(
        Call::InstanceConfigSaveIndexer,
        "instance-config save-indexer mine --no-enabled --yes",
        "mode=set_config&section=indexers&name=mine&enable=0",
        SAVED_INDEXER,
        Table,
    ),
    row(
        Call::InstanceConfigDeleteServer,
        "instance-config delete-server news --yes",
        "mode=del_config&section=servers&keyword=news",
        ACCEPTED,
        Accepted("Requested deletion of the server."),
    ),
    row(
        Call::InstanceConfigDeleteCategory,
        "instance-config delete-category Anime --yes",
        "mode=del_config&section=categories&keyword=anime",
        ACCEPTED,
        Accepted("Requested deletion of the category."),
    ),
    row(
        Call::InstanceConfigDeleteRssFeed,
        "instance-config delete-rss-feed feed --yes",
        "mode=del_config&section=rss&keyword=feed",
        ACCEPTED,
        Accepted("Requested deletion of the RSS feed."),
    ),
    row(
        Call::InstanceConfigDeleteSorter,
        "instance-config delete-sorter shows --yes",
        "mode=del_config&section=sorters&keyword=shows",
        ACCEPTED,
        Accepted("Requested deletion of the sorter."),
    ),
    row(
        Call::InstanceConfigDeleteIndexer,
        "instance-config delete-indexer mine --yes",
        "mode=del_config&section=indexers&keyword=mine",
        ACCEPTED,
        Accepted("Requested deletion of the indexer."),
    ),
    row(
        Call::InstanceConfigRegenerateApiKey,
        "instance-config regenerate api-key --yes",
        "mode=config&name=set_apikey",
        r#"{"apikey":"new"}"#,
        Sentence("new", r#"{"api_key":"new"}"#),
    ),
    row(
        Call::InstanceConfigRegenerateNzbKey,
        "instance-config regenerate nzb-key --yes",
        "mode=config&name=set_nzbkey",
        r#"{"nzbkey":"new"}"#,
        Sentence("new", r#"{"nzb_key":"new"}"#),
    ),
    row(
        Call::InstanceConfigRegenerateCertificates,
        "instance-config regenerate certificates --yes",
        "mode=config&name=regenerate_certs",
        r#"{"value":true}"#,
        Sentence(
            "Regenerated the HTTPS certificates.",
            r#"{"regenerated":true}"#,
        ),
    ),
    row(
        Call::InstanceConfigCreateBackup,
        "instance-config create-backup",
        "mode=config&name=create_backup",
        r#"{"value":{"result":true,"message":"/backup.zip"}}"#,
        Table,
    ),
    row(
        Call::InstanceConfigDeleteLogs,
        "instance-config delete-logs",
        "mode=config&name=purge_log_files",
        ACCEPTED,
        Accepted("Requested deletion of the instance's log files."),
    ),
    row(
        Call::ServersStatistics,
        "servers statistics",
        "mode=server_stats",
        r#"{"total":0,"month":0,"week":0,"day":0,"servers":{}}"#,
        Table,
    ),
    row(
        Call::ServersTest,
        "servers test --host news.test --port 563 --username me --server saved --tls --connections 4 --certificate-verification strict --tls-ciphers HIGH --articles-per-request 2",
        "mode=config&name=test_server&host=news.test&port=563&username=me&server=saved&password=********&connections=4&ssl=1&ssl_verify=3&ssl_ciphers=HIGH&pipelining_requests=2",
        r#"{"value":{"result":true,"message":"Connected"}}"#,
        Table,
    ),
    row(
        Call::ServersUnblock,
        "servers unblock news",
        "mode=status&name=unblock_server&value=news",
        ACCEPTED,
        Accepted("Requested a server unblock."),
    ),
    row(
        Call::ServersDisconnect,
        "servers disconnect",
        "mode=disconnect",
        ACCEPTED,
        Accepted("Requested server disconnection."),
    ),
    row(
        Call::IndexersSearch,
        "indexers search show --category 5000 --category 2040",
        "mode=nzbsearch&search=show&cat=5000%2C2040",
        r#"{"nzbsearch":{"query":"show","total":1,"total_available":1,"results":[{
            "title":"Show","url":"https://indexer.test/1","baselink":"indexer.test",
            "size_str":"1.5 GB","age":"5d","category":"","details_url":"","password":false
        }]}}"#,
        Table,
    ),
    row(
        Call::IndexersCategories,
        "indexers categories",
        "mode=nzbsearch&name=caps",
        r#"{"nzbsearch":{"categories":[],"indexers":[]}}"#,
        Table,
    ),
    row(
        Call::IndexersTest,
        "indexers test --url https://api.indexer.test --indexer mine",
        "mode=config&name=test_indexer&host=https%3A%2F%2Fapi.indexer.test&indexer=mine&api_key=********",
        r#"{"value":{"result":true,"message":"Connected"}}"#,
        Table,
    ),
    row(
        Call::OrphanedJobsRetry,
        "orphaned-jobs retry Show",
        "mode=status&name=add_orphan&value=Show",
        ACCEPTED,
        Accepted("Requested an orphaned job retry."),
    ),
    row(
        Call::OrphanedJobsRetryAll,
        "orphaned-jobs retry --all",
        "mode=status&name=add_all_orphan",
        ACCEPTED,
        Accepted("Requested a retry of all orphaned jobs."),
    ),
    row(
        Call::OrphanedJobsDelete,
        "orphaned-jobs delete Show --yes",
        "mode=status&name=delete_orphan&value=Show",
        ACCEPTED,
        Accepted("Requested deletion of an orphaned job and its files."),
    ),
    row(
        Call::OrphanedJobsDeleteAll,
        "orphaned-jobs delete --all --yes",
        "mode=status&name=delete_all_orphan",
        ACCEPTED,
        Accepted("Requested deletion of all orphaned jobs and their files."),
    ),
    row(
        Call::InstanceStatus,
        "instance status",
        "mode=status",
        STATUS,
        Table,
    ),
    row(
        Call::InstanceStatus,
        "status --skip-dashboard",
        "mode=status&skip_dashboard=1",
        STATUS,
        Table,
    ),
    row(
        Call::InstanceTestPerformance,
        "instance test-performance",
        "mode=status&calculate_performance=1",
        STATUS,
        Table,
    ),
    row(
        Call::InstanceWarnings,
        "instance warnings",
        "mode=warnings",
        r#"{"warnings":[]}"#,
        Table,
    ),
    row(
        Call::InstanceClearWarnings,
        "instance clear-warnings",
        "mode=warnings&name=clear",
        ACCEPTED,
        Accepted("Cleared the instance's warnings."),
    ),
    row(
        Call::InstanceLog,
        "instance log",
        "mode=showlog",
        "the log",
        Sentence("the log", r#"{"log":"the log"}"#),
    ),
    row(
        Call::InstanceCategories,
        "instance categories",
        "mode=get_cats",
        r#"{"categories":["*"]}"#,
        Table,
    ),
    row(
        Call::InstanceScripts,
        "instance scripts",
        "mode=get_scripts",
        r#"{"scripts":["None"]}"#,
        Table,
    ),
    row(
        Call::InstancePausePostProcessing,
        "instance pause-post-processing",
        "mode=pause_pp",
        ACCEPTED,
        Accepted("Paused post-processing."),
    ),
    row(
        Call::InstanceResumePostProcessing,
        "instance resume-post-processing",
        "mode=resume_pp",
        ACCEPTED,
        Accepted("Resumed post-processing."),
    ),
    row(
        Call::InstanceReadRssFeeds,
        "instance read-rss-feeds",
        "mode=rss_now",
        ACCEPTED,
        Accepted("Requested an RSS feed check."),
    ),
    row(
        Call::InstanceScanWatchedFolder,
        "instance scan-watched-folder",
        "mode=watched_now",
        ACCEPTED,
        Accepted("Requested a watched folder scan."),
    ),
    row(
        Call::InstanceResetQuota,
        "instance reset-quota",
        "mode=reset_quota",
        ACCEPTED,
        Accepted("Reset the instance's download quota."),
    ),
    row(
        Call::InstanceShutDown,
        "instance shut-down --yes",
        "mode=shutdown",
        ACCEPTED,
        Accepted("Requested instance shutdown."),
    ),
    row(
        Call::InstanceRestart,
        "instance restart --yes",
        "mode=restart",
        ACCEPTED,
        Accepted("Requested an instance restart."),
    ),
    row(
        Call::InstanceRestartAndRepairQueue,
        "instance restart --repair-queue --yes",
        "mode=restart_repair",
        ACCEPTED,
        Accepted("Requested an instance restart with queue repair."),
    ),
];

#[test]
fn every_offered_call_has_a_row() {
    let not_offered = NOT_OFFERED.iter().map(|(call, _reason)| call);
    // An upload is not a form. It is tested in `tests/cli.rs`.
    let without_row: Vec<&Call> = not_offered.chain([&Call::QueueAddUpload]).collect();
    for call in Call::ALL {
        let has_row = ROWS.iter().any(|row| row.call == *call);
        assert_ne!(has_row, without_row.contains(&call), "{call}");
    }
}

#[tokio::test]
async fn each_command_sends_its_form_and_prints_the_result() {
    for row in ROWS {
        let (text, json) = match row.output {
            Accepted(line) => (Some(line), Some("{}")),
            Sentence(line, json) => (Some(line), Some(json)),
            Table => (None, None),
        };
        let mut args: Vec<&str> = row.args.split(' ').collect();
        let table = run(&args, row.reply).await;
        assert_eq!(table.stderr, "", "{}", row.args);
        assert_eq!(table.status, Status::Success, "{}", row.args);
        let form = |sent: &str| sent.replacen("&output=json&apikey=key", "", 1);
        assert_eq!(table.forms.len(), 1, "{}", row.args);
        assert_eq!(form(&table.forms[0]), row.form, "{}", row.args);
        if let Some(text) = text {
            assert_eq!(table.stdout, format!("{text}\n"), "{}", row.args);
        }
        if let Some(json) = json {
            args.extend(["--output", "json"]);
            let structured = run(&args, row.reply).await;
            assert_eq!(structured.forms, table.forms, "{}", row.args);
            let result: Value = serde_json::from_str(&structured.stdout).unwrap();
            assert_eq!(
                result,
                serde_json::from_str::<Value>(json).unwrap(),
                "{}",
                row.args
            );
        }
    }
}
