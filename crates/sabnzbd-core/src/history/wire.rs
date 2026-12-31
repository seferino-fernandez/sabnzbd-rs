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
