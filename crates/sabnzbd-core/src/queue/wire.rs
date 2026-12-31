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

#[cfg(test)]
mod tests {
    use super::{decode_files, decode_files_page, decode_queue};
    use crate::decode::test_reply;
    use crate::transport::DecodeError;
    use crate::{JobFile, OnFinishAction, Priority, Queue, QueueJobStatus};
    use jiff::SignedDuration;
    use serde_json::{Value, json};
    use std::num::NonZeroUsize;
    use std::time::Duration;

    const QUEUE: &str = r#"{"queue": {
        "version": "5.1.3", "status": "Downloading", "paused": true, "paused_all": false,
        "pause_int": "0", "kbpersec": "8.58", "speedlimit_abs": "0",
        "mb": "0.94", "mbleft": "0.65", "timeleft": "0:01:17",
        "noofslots": 14, "noofslots_total": 12,
        "diskspace1": "1200.02", "diskspacetotal1": "1861.00",
        "diskspace2": "2.50", "diskspacetotal2": "3.00",
        "have_quota": false, "quota": "-1 B", "left_quota": "-3.0 MB",
        "cache_art": "4", "cache_size": "32 KB", "have_warnings": "20", "finishaction": null,
        "slots": [{
            "nzo_id": "job-1", "index": 3, "filename": "正在装取 NZB", "status": "Downloading",
            "priority": "Force", "unpackopts": "3", "cat": "*", "script": "None",
            "password": "", "labels": ["*重复*"], "mb": "0.94", "mbleft": "0.65",
            "mbmissing": "0.50", "percentage": "30", "direct_unpack": "02/11",
            "timeleft": "0:01:18", "avg_age": "1103d", "time_added": 1795384961
        }]
    }}"#;

    fn queue_reply() -> Value {
        serde_json::from_str(QUEUE).unwrap()
    }

    fn decode(reply: &Value) -> Result<Queue, DecodeError> {
        decode_queue(&test_reply(&reply.to_string()))
    }

    #[test]
    fn a_queue_reply_fills_every_field() {
        let queue = decode(&queue_reply()).unwrap();
        let expected: Value = serde_json::from_str(
            r#"{
                "version": "5.1.3", "status": "downloading", "paused": true, "all_paused": false,
                "pause_time_left_seconds": null, "speed_bytes_per_second": 8786,
                "speed_limit_bytes_per_second": null, "size_bytes": 985661,
                "size_left_bytes": 681574, "time_left_seconds": 77,
                "jobs_matching_search": 14, "active_jobs": 12,
                "temporary_folder_free_bytes": 1288511663636,
                "temporary_folder_total_bytes": 1998233534464,
                "completed_folder_free_bytes": 2684354560,
                "completed_folder_total_bytes": 3221225472,
                "quota_bytes": null, "quota_left_bytes": null, "cached_articles": 4,
                "cache_bytes": 32768, "warning_count": 20, "on_finish_action": null,
                "jobs": [{
                    "id": "job-1", "position": 3, "name": "正在装取 NZB",
                    "status": "downloading", "priority": "force", "category": "*",
                    "post_processing_level": "delete", "script": null, "labels": ["*重复*"],
                    "password": null, "size_bytes": 985661, "size_left_bytes": 681574,
                    "missing_bytes": 524288, "percentage": 30,
                    "direct_unpack": {"current_volume": 2, "total_volumes": 11},
                    "time_left_seconds": 78, "average_age_seconds": 95299200,
                    "added_at": "2026-11-22T22:02:41Z"
                }]
            }"#,
        )
        .unwrap();
        assert_eq!(serde_json::to_value(&queue).unwrap(), expected);
        assert_eq!(serde_json::from_value::<Queue>(expected).unwrap(), queue);
    }

    #[test]
    fn limits_a_timed_pause_and_a_finish_action_are_read_when_set() {
        let mut reply = queue_reply();
        let fields = &mut reply["queue"];
        fields["pause_int"] = json!("-1:59");
        fields["speedlimit_abs"] = json!("204800");
        fields["have_quota"] = json!(true);
        fields["quota"] = json!("100 KB");
        fields["left_quota"] = json!("-110 KB");
        fields["finishaction"] = json!("shutdown_program");
        let queue = decode(&reply).unwrap();
        assert_eq!(queue.pause_time_left, Some(Duration::ZERO));
        assert_eq!(queue.speed_limit_bytes_per_second, Some(204_800));
        assert_eq!(queue.quota_bytes, Some(102_400));
        assert_eq!(queue.quota_left_bytes, Some(-112_640));
        assert_eq!(
            queue.on_finish_action,
            Some(OnFinishAction::ShutDownInstance)
        );
    }

    #[test]
    fn a_job_keeps_what_sabnzbd_sends_and_reads_placeholders_as_absent() {
        let mut reply = queue_reply();
        let fields = &mut reply["queue"]["slots"][0];
        fields["status"] = json!("Queued");
        fields["priority"] = json!(0);
        fields["cat"] = json!("None");
        fields["script"] = json!("-");
        fields["password"] = json!("None");
        fields["avg_age"] = json!("-2d");
        fields["time_added"] = json!(0);
        fields.as_object_mut().unwrap().remove("direct_unpack");
        let job = decode(&reply).unwrap().jobs.remove(0);
        assert_eq!(job.status, QueueJobStatus::Waiting);
        assert_eq!(job.priority, Priority::Unrecognized("0".into()));
        assert_eq!(job.category, None);
        assert_eq!(job.script, None);
        assert_eq!(job.password.as_deref(), Some("None"));
        assert_eq!(job.average_age, Some(SignedDuration::from_hours(-48)));
        assert_eq!(job.added_at, None);
        assert_eq!(job.direct_unpack, None);
    }

    #[test]
    fn an_unreadable_queue_field_is_named() {
        for (path, value, field) in [
            ("/queue/paused", json!("maybe"), "paused"),
            ("/queue/kbpersec", json!("fast"), "kbpersec"),
            ("/queue/noofslots", json!(null), "noofslots"),
            ("/queue/slots/0/nzo_id", json!("all"), "nzo_id"),
            ("/queue/slots/0/percentage", json!("101"), "percentage"),
            ("/queue/slots/0/direct_unpack", json!("x"), "direct_unpack"),
            ("/queue/slots/0/avg_age", json!("old"), "avg_age"),
        ] {
            let mut reply = queue_reply();
            *reply.pointer_mut(path).unwrap() = value;
            assert_eq!(
                decode(&reply).unwrap_err(),
                DecodeError::InvalidOrMissing(field)
            );
        }
    }

    const FILES: &str = r#"{"files": [
        {"nzf_id": "file-1", "filename": "pack.7z.par2", "status": "finished",
         "bytes": "628.00", "mbleft": "0.00", "age": "1103d"},
        {"nzf_id": "file-2", "filename": "pack.7z", "status": "aCtIvE",
         "bytes": 1.8446744073709551615e19, "mbleft": "0.65", "age": "0"},
        {"nzf_id": "file-3", "filename": "pack.7z.vol0+2.par2", "status": "new status",
         "bytes": "132356.00", "mbleft": "0.13", "age": false, "set": "pack.7z"}
    ]}"#;

    #[test]
    fn a_file_list_fills_every_field() {
        let files = decode_files(&test_reply(FILES)).unwrap();
        let expected = json!([
            {"id": "file-1", "name": "pack.7z.par2", "status": "finished", "size_bytes": 628,
             "size_left_bytes": 0, "age_seconds": 95_299_200, "par2_set": null},
            {"id": "file-2", "name": "pack.7z", "status": "active", "size_bytes": u64::MAX,
             "size_left_bytes": 681_574, "age_seconds": null, "par2_set": null},
            {"id": "file-3", "name": "pack.7z.vol0+2.par2", "status": "new status",
             "size_bytes": 132_356, "size_left_bytes": 136_315, "age_seconds": null,
             "par2_set": "pack.7z"}
        ]);
        assert_eq!(serde_json::to_value(&files).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<Vec<JobFile>>(expected).unwrap(),
            files
        );
    }

    #[test]
    fn a_page_of_files_has_the_total_and_reads_only_its_own_files() {
        let page = |reply: &str, start, limit| {
            decode_files_page(&test_reply(reply), start, NonZeroUsize::new(limit).unwrap())
        };
        for (start, limit, ids) in [
            (0, 100, &["file-1", "file-2", "file-3"][..]),
            (1, 1, &["file-2"]),
            (2, 2, &["file-3"]),
            (3, 1, &[]),
            (usize::MAX, usize::MAX, &[]),
        ] {
            let page = page(FILES, start, limit).unwrap();
            let found: Vec<_> = page.job_files.iter().map(|file| file.id.as_str()).collect();
            assert_eq!((found.as_slice(), page.total), (ids, 3));
        }

        let last_is_broken = FILES.replace("132356.00", "132356.50");
        assert_eq!(page(&last_is_broken, 0, 2).unwrap().total, 3);
        assert_eq!(
            page(&last_is_broken, 1, 2).unwrap_err(),
            DecodeError::InvalidOrMissing("bytes")
        );
    }

    #[test]
    fn a_file_list_that_is_not_a_list_is_refused() {
        let reply = test_reply(r#"{"files": null}"#);
        assert_eq!(
            decode_files(&reply).unwrap_err(),
            DecodeError::InvalidField("files")
        );
    }
}
