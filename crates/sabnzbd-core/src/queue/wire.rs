use super::{DirectUnpack, JobFile, JobFileId, JobId, Queue, QueueJob};
use crate::{
    JobFilesPage,
    decode::{Decoded, WireObject, WireValue},
    queue_status::QueueStatusFields,
    transport::DecodeError,
};
use std::num::NonZeroUsize;

pub(super) fn decode_queue(root: &WireObject<'_>) -> Result<Queue, DecodeError> {
    let queue = root.object("queue").map_err(DecodeError::InvalidField)?;
    let shared = QueueStatusFields::from_wire(&queue)?;
    let jobs = queue.rows("slots", decode_job)?;
    Ok(Queue {
        version: shared.version,
        status: queue.reply_enum("status")?,
        paused: shared.paused,
        all_paused: shared.all_paused,
        pause_time_left: shared.pause_time_left,
        speed_bytes_per_second: queue.scaled_bytes("kbpersec", 1024)?,
        speed_limit_bytes_per_second: shared.speed_limit_bytes_per_second,
        size_bytes: queue.scaled_bytes("mb", 1 << 20)?,
        size_left_bytes: queue.scaled_bytes("mbleft", 1 << 20)?,
        time_left: queue.time_left("timeleft")?,
        jobs_matching_search: queue.count("noofslots")?,
        active_jobs: queue.count("noofslots_total")?,
        temporary_folder_free_bytes: shared.temporary_folder_free_bytes,
        temporary_folder_total_bytes: shared.temporary_folder_total_bytes,
        completed_folder_free_bytes: shared.completed_folder_free_bytes,
        completed_folder_total_bytes: shared.completed_folder_total_bytes,
        quota_bytes: shared.quota_bytes,
        quota_left_bytes: shared.quota_left_bytes,
        cached_articles: shared.cached_articles,
        cache_bytes: shared.cache_bytes,
        warning_count: shared.warning_count,
        on_finish_action: shared.on_finish_action,
        jobs,
    })
}

pub(super) fn decode_files(root: &WireObject<'_>) -> Result<Vec<JobFile>, DecodeError> {
    let files = file_list(root)?;
    Ok(files.iter().map(decode_job_file).collect::<Decoded<_>>()?)
}

pub(super) fn decode_files_page(
    root: &WireObject<'_>,
    start: usize,
    limit: NonZeroUsize,
) -> Result<JobFilesPage, DecodeError> {
    let files = file_list(root)?;
    let page = files.iter().skip(start).take(limit.get());
    Ok(JobFilesPage {
        job_files: page.map(decode_job_file).collect::<Decoded<_>>()?,
        total: files.len(),
    })
}

fn file_list<'a>(root: &WireObject<'a>) -> Result<Vec<WireValue<'a>>, DecodeError> {
    root.field("files")
        .and_then(|files| files.array("files"))
        .map_err(DecodeError::InvalidField)
}

fn decode_job_file(file: &WireValue<'_>) -> Decoded<JobFile> {
    let file = file.object("files")?;
    let id = file.text("nzf_id")?;
    Ok(JobFile {
        id: JobFileId::new(id).map_err(|_invalid| "nzf_id")?,
        name: file.text("filename")?,
        status: file.reply_enum("status")?,
        size_bytes: file.exact_bytes("bytes")?.ok_or("bytes")?,
        size_left_bytes: file.scaled_bytes("mbleft", 1 << 20)?,
        age: file.age("age")?,
        par2_set: file.optional_text("set")?,
    })
}

fn decode_job(job: &WireObject<'_>) -> Decoded<QueueJob> {
    let id = job.text("nzo_id")?;
    Ok(QueueJob {
        id: JobId::new(id).map_err(|_invalid| "nzo_id")?,
        position: job.count("index")?,
        name: job.text("filename")?,
        status: job.reply_enum("status")?,
        priority: job.reply_enum_scalar("priority")?,
        category: job.optional_category_name("cat")?,
        post_processing_level: job.reply_enum_scalar("unpackopts")?,
        script: job.optional_text("script")?,
        labels: job.text_list("labels")?,
        password: job.optional_free_text("password")?,
        size_bytes: job.scaled_bytes("mb", 1 << 20)?,
        size_left_bytes: job.scaled_bytes("mbleft", 1 << 20)?,
        missing_bytes: job.scaled_bytes("mbmissing", 1 << 20)?,
        percentage: job
            .count("percentage")
            .ok()
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| *n <= 100)
            .ok_or("percentage")?,
        direct_unpack: job.optional("direct_unpack", direct_unpack)?,
        time_left: job.time_left("timeleft")?,
        average_age: job.age("avg_age")?,
        added_at: job.timestamp("time_added")?,
    })
}

fn direct_unpack(value: &WireValue<'_>) -> Option<DirectUnpack> {
    let (current_volume, total_volumes) = value.position()?;
    Some(DirectUnpack {
        current_volume,
        total_volumes,
    })
}
