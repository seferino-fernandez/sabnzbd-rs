use super::{Check, Record, Rendered, credential, render, round_trip};
use sabnzbd_core::{
    AddOptions, CategoryChanges, DeleteOptions, Error, FileMove, HistoryBulkFilter, HistoryQuery,
    InstanceConfigQuery, JobFileId, JobId, MiscSettings, NzbUpload, QueueDeleteAll, QueueQuery,
    QueueSortKey, RetryOptions, RssFeedChanges, SabnzbdClient, Secret, Section, ServerChanges,
    ServerTest, SettingChange, SettingValue, SortDirection, SorterChanges, StatusOptions,
    WritableSetting,
    input::{
        CategoryName, ConfigEntryName, NonBlank, NonEmpty, NzbUrl, OnFinishAction, PauseMinutes,
        PostProcessingLevel, Priority, RemovableCategory, ScriptChoice, SpeedLimit,
    },
};
use serde::Serialize;
use std::{fmt::Debug, num::NonZeroU32};

type Reply = Check<Rendered>;

fn model<T: Debug + Serialize>(result: Result<T, Error>) -> Reply {
    render(&result?)
}

#[expect(
    clippy::cognitive_complexity,
    reason = "Each recorded call label names its public decoder in one dispatch table."
)]
pub(super) async fn decode(client: &SabnzbdClient, record: &Record) -> Reply {
    let instance = client.instance();
    match record.label.as_str() {
        "version" => model(client.version().await),
        "auth" => model(client.check_credential().await),
        "status" | "fullstatus" => status(client, record).await,
        "warnings" | "warnings/show" => round_trip(&instance.warnings().await?),
        "warnings/clear" => model(instance.clear_warnings().await),
        "showlog" => model(instance.log().await),
        "get_cats" => model(instance.categories().await),
        "get_scripts" => model(instance.scripts().await),
        "translate" => model(instance.translate(&NonBlank::new("Paused")?).await),
        "pause_pp" => model(instance.pause_post_processing().await),
        "resume_pp" => model(instance.resume_post_processing().await),
        "rss_now" => model(instance.read_rss_feeds().await),
        "watched_now" => model(instance.scan_watched_folder().await),
        "reset_quota" => model(instance.reset_quota().await),
        "shutdown" => model(instance.shut_down().await),
        "restart" => model(instance.restart().await),
        "restart_repair" => model(instance.restart_and_repair_queue().await),
        "server_stats" => model(client.servers().statistics().await),
        "config/test_server" => model(
            client
                .servers()
                .test(&ServerTest::new(NonBlank::new("fakenews")?))
                .await,
        ),
        "disconnect" => model(client.servers().disconnect().await),
        "status/unblock_server" => {
            model(client.servers().unblock(&NonBlank::new("deadnews")?).await)
        }
        "status/delete_orphan" => model(
            client
                .orphaned_jobs()
                .delete(&NonBlank::new("orphan")?)
                .await,
        ),
        "status/delete_all_orphan" => model(client.orphaned_jobs().delete_all().await),
        "status/add_orphan" => model(
            client
                .orphaned_jobs()
                .retry(&NonBlank::new("orphan")?)
                .await,
        ),
        "status/add_all_orphan" => model(client.orphaned_jobs().retry_all().await),
        "get_config"
        | "set_config"
        | "set_config_default"
        | "del_config"
        | "config/set_apikey"
        | "config/set_nzbkey"
        | "config/regenerate_certs"
        | "config/create_backup"
        | "config/purge_log_files" => config(client, record).await,
        "history"
        | "history/bogus"
        | "history/delete"
        | "history/mark_as_completed"
        | "cancel_pp"
        | "retry"
        | "retry_all" => history(client, record).await,
        _ => queue(client, record).await,
    }
}

async fn status(client: &SabnzbdClient, record: &Record) -> Reply {
    let instance = client.instance();
    let skip = record.param("skip_dashboard") == Some("1");
    let status = if record.param("calculate_performance") == Some("1") {
        instance.test_performance().await?
    } else {
        let options = if skip {
            StatusOptions::new().skip_dashboard()
        } else {
            StatusOptions::new()
        };
        instance.status(&options).await?
    };
    let json = serde_json::to_value(&status)?;
    if json.get("dashboard").is_some() == skip {
        return Err("dashboard presence differs from the status selection".into());
    }
    if json.get("apikey").is_some() || json.get("api_key").is_some() {
        return Err("serialized status includes the API key field".into());
    }
    round_trip(&status)
}

async fn history(client: &SabnzbdClient, record: &Record) -> Reply {
    let history = client.history();
    let job = JobId::new("SABnzbd_nzo_doesnotexist")?;
    let jobs = NonEmpty::one(job.clone());
    let query = HistoryQuery::new();
    match record.label.as_str() {
        "history/delete" => {
            let all = matches!(record.param("value"), Some("all" | "failed" | "completed"));
            let permanent = record.param("archive") == Some("0");
            model(match (all, permanent) {
                (true, true) => {
                    history
                        .delete_all(&HistoryBulkFilter::new(), &DeleteOptions::new())
                        .await
                }
                (true, false) => history.archive_all(&HistoryBulkFilter::new()).await,
                (false, true) => history.delete(&jobs, &DeleteOptions::new()).await,
                (false, false) => history.archive(&jobs).await,
            })
        }
        "history" if record.param("last_history_update").is_some() => {
            model(history.list_if_changed(&query, 0).await)
        }
        "history" | "history/bogus" => model(history.list(&query).await),
        "history/mark_as_completed" => model(history.mark_completed(&jobs).await),
        "cancel_pp" => model(history.abort_post_processing(&job).await),
        "retry" => model(history.retry(&job, &RetryOptions::new()).await),
        "retry_all" => model(history.retry_all().await),
        label => Err(format!("unaccounted history call {label}").into()),
    }
}

#[expect(
    clippy::cognitive_complexity,
    reason = "Each queue label and selector names its public queue method in one table."
)]
async fn queue(client: &SabnzbdClient, record: &Record) -> Reply {
    let queue = client.queue();
    let job = JobId::new("SABnzbd_nzo_doesnotexist")?;
    let jobs = NonEmpty::one(job.clone());
    let files = NonEmpty::one(JobFileId::new("SABnzbd_nzf_nope")?);
    match record.label.as_str() {
        "queue" | "queue/bogus" => round_trip(&queue.list(&QueueQuery::new()).await?),
        "pause" => model(queue.pause().await),
        "resume" => model(queue.resume().await),
        "config/set_pause" => model(queue.pause_for(PauseMinutes::try_from(1)?).await),
        "config/speedlimit" if record.param("value") == Some("0") => {
            model(queue.clear_speed_limit().await)
        }
        "config/speedlimit" => model(queue.set_speed_limit(SpeedLimit::try_from(1024)?).await),
        "queue/sort" => model(
            queue
                .sort(QueueSortKey::Name, SortDirection::Ascending)
                .await,
        ),
        "queue/change_complete_action" if record.param("value") == Some("") => {
            model(queue.clear_on_finish_action().await)
        }
        "queue/change_complete_action" => model(
            queue
                .set_on_finish_action(OnFinishAction::HibernateMachine)
                .await,
        ),
        "queue/pause" => model(queue.pause_jobs(&jobs).await),
        "queue/resume" => model(queue.resume_jobs(&jobs).await),
        "queue/priority" if record.param("value2") == Some("-4") => model(queue.stop(&job).await),
        "queue/priority" => model(queue.set_priority(&job, Priority::Normal).await),
        "switch" => model(queue.move_job(&job, 0).await),
        "queue/rename" => model(
            queue
                .rename(&job, &NonBlank::new("Rig.Renamed")?, None)
                .await,
        ),
        "change_cat" => model(queue.set_category(&job, &CategoryName::DEFAULT).await),
        "change_script" => model(queue.set_script(&job, &ScriptChoice::NoScript).await),
        "change_opts" => model(
            queue
                .set_post_processing_level(&job, PostProcessingLevel::DownloadOnly)
                .await,
        ),
        "queue/delete" => model(queue.delete(&jobs, &DeleteOptions::new()).await),
        "queue/purge" => model(queue.delete_all(&QueueDeleteAll::new()).await),
        "get_files" => model(queue.files(&job).await),
        "queue/delete_nzf" => model(queue.delete_files(&job, &files).await),
        "addfile" => model(
            queue
                .add_upload(
                    &NzbUpload::new("tiny.nzb", sabnzbd_test_support::TINY_NZB)?,
                    &AddOptions::new(),
                )
                .await,
        ),
        "addurl" => {
            let url = NzbUrl::new("http://fakenews:8000/nzb/small.nzb")?;
            model(queue.add_url(&url, &AddOptions::new()).await)
        }
        "addlocalfile" => {
            let path = NonBlank::new("small.nzb")?;
            model(queue.add_path(&path, &AddOptions::new()).await)
        }
        label => {
            let direction = match label {
                "move_nzf_bulk/top" | "move_nzf_bulk/sideways" => FileMove::Top,
                "move_nzf_bulk/bottom" => FileMove::Bottom,
                "move_nzf_bulk/up" => FileMove::Up(NonZeroU32::MIN),
                "move_nzf_bulk/down" => FileMove::Down(NonZeroU32::MIN),
                _ => return Err(format!("unaccounted call {label}").into()),
            };
            model(queue.move_files(&job, &files, direction).await)
        }
    }
}

#[expect(
    clippy::cognitive_complexity,
    reason = "Config labels share methods across sections; each label and section pair names its public decoder."
)]
async fn config(client: &SabnzbdClient, record: &Record) -> Reply {
    let config = client.instance_config();
    let section = record.param("section");
    match (record.label.as_str(), section) {
        ("get_config", section) => {
            let mut query = InstanceConfigQuery::new();
            if let Some(name) = section {
                query = query.section(serde_json::from_value(serde_json::json!(name))?);
                if let Some(keyword) = record.param("keyword") {
                    query = query.name(match keyword {
                        // A valid selector reaches the mock even for a missing-setting reply.
                        "bogus" => "history_limit",
                        // Any other letter case sends a second request.
                        "Movies" => "movies",
                        _ => keyword,
                    });
                }
            }
            model(config.get(&query).await)
        }
        ("set_config", Some("misc" | "bogus")) => model(config.set(misc_change(record)?).await),
        ("set_config", Some("servers")) => model(
            config
                .save_server(&ConfigEntryName::new("backup")?, &ServerChanges::new())
                .await,
        ),
        ("set_config", Some("categories")) => model(
            config
                .save_category(&ConfigEntryName::new("anime")?, &CategoryChanges::new())
                .await,
        ),
        ("set_config", Some("rss")) => model(
            config
                .save_rss_feed(&ConfigEntryName::new("rigfeed")?, &RssFeedChanges::new())
                .await,
        ),
        ("set_config", Some("sorters")) => model(
            config
                .save_sorter(&ConfigEntryName::new("rigsort")?, &SorterChanges::new())
                .await,
        ),
        ("set_config", Some("prowl")) => model(
            config
                .set(
                    WritableSetting::new(Section::Prowl, "prowl_apikey")?
                        .change(Secret::from(""))?,
                )
                .await,
        ),
        ("del_config", Some("servers")) => {
            model(config.delete_server(&ConfigEntryName::new("backup")?).await)
        }
        ("del_config", Some("categories")) => {
            let category = RemovableCategory::try_from(ConfigEntryName::new("anime")?)?;
            model(config.delete_category(&category).await)
        }
        ("del_config", Some("rss")) => model(
            config
                .delete_rss_feed(&ConfigEntryName::new("rigfeed")?)
                .await,
        ),
        ("del_config", Some("sorters")) => model(
            config
                .delete_sorter(&ConfigEntryName::new("rigsort")?)
                .await,
        ),
        ("set_config_default", _) => model(
            config
                .reset_to_default(&MiscSettings::new(["history_limit"])?)
                .await,
        ),
        ("config/set_apikey", _) => credential(&config.regenerate_api_key().await?),
        ("config/set_nzbkey", _) => credential(&config.regenerate_nzb_key().await?),
        ("config/regenerate_certs", _) => model(config.regenerate_certificates().await),
        ("config/create_backup", _) => model(config.create_backup().await),
        ("config/purge_log_files", _) => model(config.delete_logs().await),
        (label, _) => Err(format!("unaccounted {label} section {section:?}").into()),
    }
}

fn misc_change(record: &Record) -> Check<SettingChange> {
    let keyword = record.param("keyword").ok_or("missing setting keyword")?;
    let (name, value): (&str, SettingValue) = match keyword {
        "email_pwd" => (keyword, Secret::from("").into()),
        "email_account" | "bandwidth_max" | "unwanted_extensions" => (keyword, "".into()),
        "pre_check" | "config_lock" => (keyword, false.into()),
        "bogus" | "history_limit" => ("history_limit", 0.into()),
        other => return Err(format!("unaccounted setting {other}").into()),
    };
    Ok(WritableSetting::new(Section::Misc, name)?.change(value)?)
}
