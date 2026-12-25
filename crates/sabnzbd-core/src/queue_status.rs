//! Queue and full-status replies carry the same `SABnzbd` fields.
use crate::{
    OnFinishAction,
    decode::{Decoded, WireObject, WireValue},
};
use std::time::Duration;

pub(crate) struct QueueStatusFields {
    pub(crate) version: String,
    pub(crate) paused: bool,
    pub(crate) all_paused: bool,
    pub(crate) pause_time_left: Option<Duration>,
    pub(crate) speed_limit_bytes_per_second: Option<u64>,
    pub(crate) temporary_folder_free_bytes: u64,
    pub(crate) temporary_folder_total_bytes: u64,
    pub(crate) completed_folder_free_bytes: u64,
    pub(crate) completed_folder_total_bytes: u64,
    pub(crate) quota_bytes: Option<u64>,
    pub(crate) quota_left_bytes: Option<i64>,
    pub(crate) cached_articles: u32,
    pub(crate) cache_bytes: u64,
    pub(crate) warning_count: u32,
    pub(crate) on_finish_action: Option<OnFinishAction>,
}

impl QueueStatusFields {
    pub(crate) fn from_wire(object: &WireObject<'_>) -> Decoded<Self> {
        let have_quota = object.boolean("have_quota")?;
        Ok(Self {
            version: object.text("version")?,
            paused: object.boolean("paused")?,
            all_paused: object.boolean("paused_all")?,
            pause_time_left: object.pause("pause_int")?,
            speed_limit_bytes_per_second: object
                .optional("speedlimit_abs", WireValue::unsigned)?
                .filter(|bytes| *bytes != 0),
            temporary_folder_free_bytes: object.scaled_bytes("diskspace1", 1 << 30)?,
            temporary_folder_total_bytes: object.scaled_bytes("diskspacetotal1", 1 << 30)?,
            completed_folder_free_bytes: object.scaled_bytes("diskspace2", 1 << 30)?,
            completed_folder_total_bytes: object.scaled_bytes("diskspacetotal2", 1 << 30)?,
            // With a quota setting of -1, `have_quota` is false and the size is `-1 B`.
            quota_bytes: if have_quota {
                object.optional("quota", WireValue::size_bytes)?
            } else {
                None
            },
            quota_left_bytes: object
                .optional("left_quota", WireValue::signed_size_bytes)?
                .filter(|_| have_quota),
            cached_articles: object.count("cache_art")?,
            cache_bytes: object.size_bytes("cache_size")?,
            warning_count: object.count("have_warnings")?,
            on_finish_action: object.optional_reply_enum("finishaction")?,
        })
    }
}
