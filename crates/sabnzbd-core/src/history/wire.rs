use super::{History, HistoryJob, HistoryQuery, RetryAllOutcome, StageLogEntry};
use crate::{
    JobId, PostProcessingLevel,
    decode::{Decoded, WireObject, WireValue},
    transport::DecodeError,
};
use std::time::Duration;

pub(super) fn decode_history_if_changed(
    root: &WireObject<'_>,
    query: &HistoryQuery,
) -> Decoded<Option<History>> {
    let field = root.field("history")?;
    if field.is_false() {
        return Ok(None);
    }
    let history = field.object("history")?;
    decode_history_object(&history, query).map(Some)
}

fn decode_history_object(history: &WireObject<'_>, query: &HistoryQuery) -> Decoded<History> {
    let jobs = history.rows("slots", |job| decode_job(job, query))?;
    Ok(History {
        version: history.text("version")?,
        total_bytes: history.size_bytes("total_size")?,
        month_bytes: history.size_bytes("month_size")?,
        week_bytes: history.size_bytes("week_size")?,
        day_bytes: history.size_bytes("day_size")?,
        job_count: history.count("noofslots")?,
        post_processing_jobs: history.count("ppslots")?,
        change_counter: history.unsigned("last_history_update")?,
        jobs,
    })
}

fn decode_job(job: &WireObject<'_>, query: &HistoryQuery) -> Decoded<HistoryJob> {
    let id = job.text("nzo_id")?;
    Ok(HistoryJob {
        id: JobId::new(id).map_err(|_invalid| "nzo_id")?,
        name: job.text("name")?,
        nzb_name: job.text("nzb_name")?,
        status: job.reply_enum("status")?,
        category: job.optional_category_name("category")?,
        post_processing_level: post_processing_level(job)?,
        script: job.optional_text("script")?,
        source_url: job.optional_text("url")?,
        details_url: job.optional_text("url_info")?,
        report: job.optional_text("report")?,
        completed_folder: job.optional_text("storage")?,
        temporary_folder: job.optional_text("path")?,
        size_bytes: job.exact_bytes("bytes")?,
        download_time: duration(job, "download_time")?,
        post_processing_time: duration(job, "postproc_time")?,
        completed_at: job.timestamp("completed")?.ok_or("completed")?,
        added_at: job.timestamp("time_added")?,
        failure_message: job.optional_text("fail_message")?,
        script_last_line: job.optional_free_text("script_line")?,
        action_line: job.optional_text("action_line")?,
        stage_log: if query.without_stage_logs {
            Vec::new()
        } else {
            stage_log(job)?
        },
        md5sum: job.optional_text("md5sum")?,
        duplicate_key: job.optional_text("duplicate_key")?,
        series: job.optional_text("series")?,
        password: job.optional_free_text("password")?,
        archived: job.boolean("archive")?,
        post_processing_active: job.boolean("loaded")?,
        retryable: job.boolean("retry")?,
    })
}

// History uses letter aliases and an empty string for DownloadOnly.
fn post_processing_level(job: &WireObject<'_>) -> Decoded<Option<PostProcessingLevel>> {
    let Some(value) = job.get("pp") else {
        return Ok(None);
    };
    if value.is_string("") {
        Ok(Some(PostProcessingLevel::DownloadOnly))
    } else if value.is_string("R") {
        Ok(Some(PostProcessingLevel::Repair))
    } else if value.is_string("U") {
        Ok(Some(PostProcessingLevel::Unpack))
    } else if value.is_string("D") {
        Ok(Some(PostProcessingLevel::Delete))
    } else {
        value.optional_reply_enum_scalar("pp")
    }
}

fn duration(job: &WireObject<'_>, field: &'static str) -> Decoded<Option<Duration>> {
    let Some(value) = job.get(field) else {
        return Ok(None);
    };
    if value.is_zero() {
        return Ok(None);
    }
    value.optional(field, |v| v.unsigned().map(Duration::from_secs))
}

fn stage_log(job: &WireObject<'_>) -> Decoded<Vec<StageLogEntry>> {
    job.rows("stage_log", |entry| {
        let stage = entry
            .get("name")
            .ok_or("stage_log.name")?
            .text("stage_log.name")?;
        let lines = entry
            .get("actions")
            .ok_or("stage_log.actions")?
            .text_list("stage_log.actions")?;
        Ok(StageLogEntry { stage, lines })
    })
}

fn decode_retry_id(value: &WireValue<'_>, field: &'static str) -> Decoded<JobId> {
    let id = if let Ok(text) = value.text(field) {
        text
    } else {
        // Before 5.2, SABnzbd nests the new ID of a failed URL fetch: `["OK", ["id"]]`.
        let (status, ids) = value.tuple2(field)?;
        if !status.is_string("OK") {
            return Err(field);
        }
        let items = ids.array(field)?;
        let [only] = items.as_slice() else {
            return Err(field);
        };
        only.text(field)?
    };
    JobId::new(id).map_err(|_invalid| field)
}

pub(super) fn decode_retry(root: &WireObject<'_>) -> Result<JobId, DecodeError> {
    let value = root.field("nzo_id").map_err(DecodeError::InvalidField)?;
    decode_retry_id(&value, "nzo_id").map_err(DecodeError::InvalidField)
}

pub(super) fn decode_retry_all(root: &WireObject<'_>) -> Result<RetryAllOutcome, DecodeError> {
    let entries = root
        .field("status")
        .map_err(DecodeError::InvalidField)?
        .array("status")
        .map_err(DecodeError::InvalidField)?;
    let mut job_ids = Vec::new();
    let mut failed = 0_u32;
    for entry in entries {
        if entry.is_null() {
            failed = failed
                .checked_add(1)
                .ok_or(DecodeError::InvalidField("status"))?;
        } else {
            let job_id = decode_retry_id(&entry, "status").map_err(DecodeError::InvalidField)?;
            job_ids.push(job_id);
        }
    }
    Ok(RetryAllOutcome { job_ids, failed })
}

#[cfg(test)]
mod tests {
    use super::{decode_history_if_changed, decode_retry, decode_retry_all};
    use crate::decode::test_reply;
    use crate::transport::DecodeError;
    use crate::{History, HistoryJobStatus, HistoryQuery, PostProcessingLevel, RetryAllOutcome};
    use serde_json::{Value, json};

    const HISTORY: &str = r#"{"history": {
        "version": "5.1.3", "total_size": "2.8 M", "month_size": 1024, "week_size": "1.5 K",
        "day_size": "0", "noofslots": "25", "ppslots": 1,
        "last_history_update": "18446744073709551615",
        "slots": [{
            "nzo_id": "job-1", "name": "Show", "nzb_name": "show.nzb", "status": "Running",
            "category": "tv", "pp": "D", "script": "sleep.sh",
            "url": "https://user:pw@host/nzb?key=1", "url_info": "/details?key=2",
            "report": "future", "storage": "/done/Show", "path": "/part/Show",
            "bytes": 20480, "download_time": "10", "postproc_time": 37,
            "completed": "1795385010", "time_added": 1795384971,
            "fail_message": "重复的 NZB 文件", "script_line": "脚本退出代码为 1",
            "action_line": "正在执行脚本",
            "stage_log": [{"name": "Script", "actions": ["password=x", ""]}],
            "md5sum": "abc", "duplicate_key": "show/1/2", "series": "show",
            "password": "pw", "archive": "1", "loaded": true, "retry": 0
        }]
    }}"#;

    fn history_reply() -> Value {
        serde_json::from_str(HISTORY).unwrap()
    }

    fn decode_if_changed(
        reply: &Value,
        query: &HistoryQuery,
    ) -> Result<Option<History>, DecodeError> {
        decode_history_if_changed(&test_reply(&reply.to_string()), query).map_err(Into::into)
    }

    fn decode(reply: &Value) -> Result<History, DecodeError> {
        decode_if_changed(reply, &HistoryQuery::new()).map(Option::unwrap)
    }

    #[test]
    fn a_history_reply_fills_every_field() {
        let history = decode(&history_reply()).unwrap();
        let expected: Value = serde_json::from_str(
            r#"{
                "version": "5.1.3", "total_bytes": 2936013, "month_bytes": 1024,
                "week_bytes": 1536, "day_bytes": 0, "job_count": 25,
                "post_processing_jobs": 1, "change_counter": 18446744073709551615,
                "jobs": [{
                    "id": "job-1", "name": "Show", "nzb_name": "show.nzb", "status": "running",
                    "category": "tv", "post_processing_level": "delete", "script": "sleep.sh",
                    "source_url": "https://user:pw@host/nzb?key=1",
                    "details_url": "/details?key=2", "report": "future",
                    "completed_folder": "/done/Show", "temporary_folder": "/part/Show",
                    "size_bytes": 20480, "download_time_seconds": 10,
                    "post_processing_time_seconds": 37, "completed_at": "2026-11-22T22:03:30Z",
                    "added_at": "2026-11-22T22:02:51Z", "failure_message": "重复的 NZB 文件",
                    "script_last_line": "脚本退出代码为 1", "action_line": "正在执行脚本",
                    "stage_log": [{"stage": "Script", "lines": ["password=x", ""]}],
                    "md5sum": "abc", "duplicate_key": "show/1/2", "series": "show",
                    "password": "pw", "archived": true, "post_processing_active": true,
                    "retryable": false
                }]
            }"#,
        )
        .unwrap();
        assert_eq!(serde_json::to_value(&history).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<History>(expected).unwrap(),
            history
        );
    }

    #[test]
    fn only_the_required_job_fields_must_be_there() {
        let mut reply = history_reply();
        reply["history"]["slots"][0] = json!({
            "nzo_id": "job-1", "name": "Show", "nzb_name": "show.nzb", "status": "Completed",
            "completed": 1_795_385_010, "stage_log": [],
            "archive": false, "loaded": false, "retry": false
        });
        let job = decode(&reply).unwrap().jobs.remove(0);
        assert_eq!(job.status, HistoryJobStatus::Completed);
        assert_eq!(
            (job.size_bytes, job.download_time, job.added_at),
            (None, None, None)
        );
        assert_eq!((job.category, job.post_processing_level), (None, None));
    }

    #[test]
    fn placeholders_are_absent_except_in_free_text() {
        let mut reply = history_reply();
        let fields = &mut reply["history"]["slots"][0];
        for (name, value) in [
            ("script", json!("None")),
            ("report", json!("-")),
            ("storage", json!("")),
            ("path", json!(false)),
            ("md5sum", json!(null)),
            ("download_time", json!("0")),
            ("time_added", json!(0)),
            ("password", json!("None")),
            ("script_line", json!("-")),
        ] {
            fields[name] = value;
        }
        let job = decode(&reply).unwrap().jobs.remove(0);
        assert_eq!((job.script, job.report, job.md5sum), (None, None, None));
        assert_eq!((job.completed_folder, job.temporary_folder), (None, None));
        assert_eq!((job.download_time, job.added_at), (None, None));
        assert_eq!(job.password.as_deref(), Some("None"));
        assert_eq!(job.script_last_line.as_deref(), Some("-"));
    }

    #[test]
    fn a_status_is_read_in_any_case_and_a_new_one_is_kept() {
        for (sent, status) in [
            ("qUiCk_ChEcK", HistoryJobStatus::QuickCheck),
            ("Queued", HistoryJobStatus::Waiting),
            (
                "New state",
                HistoryJobStatus::Unrecognized("New state".into()),
            ),
        ] {
            let mut reply = history_reply();
            reply["history"]["slots"][0]["status"] = json!(sent);
            assert_eq!(decode(&reply).unwrap().jobs[0].status, status);
        }
    }

    #[test]
    fn a_post_processing_level_is_read_from_its_letter_or_name() {
        for (sent, level) in [
            ("", PostProcessingLevel::DownloadOnly),
            ("R", PostProcessingLevel::Repair),
            ("U", PostProcessingLevel::Unpack),
            ("D", PostProcessingLevel::Delete),
            ("dOwNlOaD_oNlY", PostProcessingLevel::DownloadOnly),
        ] {
            let mut reply = history_reply();
            reply["history"]["slots"][0]["pp"] = json!(sent);
            let job = decode(&reply).unwrap().jobs.remove(0);
            assert_eq!(job.post_processing_level, Some(level), "{sent}");
        }
    }

    #[test]
    fn a_large_size_keeps_every_digit() {
        for (sent, size) in [
            ("9007199254740993.0", 9_007_199_254_740_993),
            ("1.8446744073709551615e19", u64::MAX),
        ] {
            let reply = HISTORY.replace("20480", sent);
            let history = decode_history_if_changed(&test_reply(&reply), &HistoryQuery::new());
            assert_eq!(history.unwrap().unwrap().jobs[0].size_bytes, Some(size));
        }
    }

    #[test]
    fn leaving_out_stage_logs_changes_nothing_else() {
        let mut reply = history_reply();
        let mut expected = decode(&reply).unwrap();
        expected.jobs[0].stage_log.clear();
        // Unreadable, so this also shows that the log is not looked at.
        reply["history"]["slots"][0]["stage_log"][0]["actions"] = json!([42]);
        let query = HistoryQuery::new().without_stage_logs();
        assert_eq!(decode_if_changed(&reply, &query).unwrap(), Some(expected));
    }

    #[test]
    fn an_unchanged_history_is_none() {
        let reply = json!({"history": false});
        assert_eq!(
            decode_if_changed(&reply, &HistoryQuery::new()).unwrap(),
            None
        );
    }

    #[test]
    fn an_unreadable_history_field_is_named() {
        for (path, value, field) in [
            ("/history", json!(null), "history"),
            ("/history/total_size", json!("many"), "total_size"),
            ("/history/slots/0/nzo_id", json!("all"), "nzo_id"),
            ("/history/slots/0/completed", json!(0), "completed"),
            (
                "/history/slots/0/download_time",
                json!("slow"),
                "download_time",
            ),
            (
                "/history/slots/0/stage_log/0/name",
                json!(1),
                "stage_log.name",
            ),
            (
                "/history/slots/0/stage_log/0/actions",
                json!([42]),
                "stage_log.actions",
            ),
        ] {
            let mut reply = history_reply();
            *reply.pointer_mut(path).unwrap() = value;
            assert_eq!(
                decode(&reply).unwrap_err(),
                DecodeError::InvalidOrMissing(field)
            );
        }
    }

    #[test]
    fn a_retried_job_id_may_be_nested() {
        for reply in [r#"{"nzo_id": "a"}"#, r#"{"nzo_id": ["OK", ["a"]]}"#] {
            assert_eq!(decode_retry(&test_reply(reply)).unwrap().as_str(), "a");
        }
        for reply in [
            r#"{"nzo_id": ["OK", []]}"#,
            r#"{"nzo_id": ["OK", ["a", "b"]]}"#,
            r#"{"nzo_id": ["Failed", ["a"]]}"#,
            r#"{"nzo_id": ""}"#,
        ] {
            assert_eq!(
                decode_retry(&test_reply(reply)).unwrap_err(),
                DecodeError::InvalidField("nzo_id")
            );
        }
    }

    #[test]
    fn retrying_all_counts_the_jobs_that_failed() {
        let reply = r#"{"status": [null, ["OK", ["a"]], "b", null]}"#;
        let outcome = decode_retry_all(&test_reply(reply)).unwrap();
        let expected = json!({"job_ids": ["a", "b"], "failed": 2});
        assert_eq!(serde_json::to_value(&outcome).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<RetryAllOutcome>(expected).unwrap(),
            outcome
        );
        assert_eq!(
            decode_retry_all(&test_reply(r#"{"status": true}"#)).unwrap_err(),
            DecodeError::InvalidField("status")
        );
    }
}
