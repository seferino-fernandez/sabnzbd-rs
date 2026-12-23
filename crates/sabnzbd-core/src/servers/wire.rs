use super::{ServerStatistic, ServerStatistics};
use crate::{
    decode::{Decoded, WireObject, WireValue},
    transport::DecodeError,
};
use std::collections::BTreeMap;

pub(super) fn decode_statistics(root: &WireObject<'_>) -> Result<ServerStatistics, DecodeError> {
    let servers_object = root.object("servers").map_err(DecodeError::InvalidField)?;
    let (total_bytes, month_bytes, week_bytes, day_bytes) = decode_totals(root)?;
    let mut servers = BTreeMap::new();
    for (name, value) in servers_object.plain_text_entries() {
        let stat = value.object("servers")?;
        if servers.insert(name, decode_statistic(&stat)?).is_some() {
            return Err(DecodeError::InvalidOrMissing("servers"));
        }
    }
    Ok(ServerStatistics {
        total_bytes,
        month_bytes,
        week_bytes,
        day_bytes,
        servers,
    })
}

fn decode_totals(object: &WireObject<'_>) -> Decoded<(u64, u64, u64, u64)> {
    Ok((
        object.unsigned("total")?,
        object.unsigned("month")?,
        object.unsigned("week")?,
        object.unsigned("day")?,
    ))
}

fn decode_statistic(stat: &WireObject<'_>) -> Decoded<ServerStatistic> {
    let (total_bytes, month_bytes, week_bytes, day_bytes) = decode_totals(stat)?;
    let articles_failed = match (stat.get("articles_failed"), stat.get("articles_success")) {
        (Some(value), None) | (None, Some(value)) => value
            .object("articles_failed")?
            .date_map("articles_failed", WireValue::count)?,
        (Some(_), Some(_)) | (None, None) => return Err("articles_failed"),
    };
    Ok(ServerStatistic {
        total_bytes,
        month_bytes,
        week_bytes,
        day_bytes,
        daily_bytes: stat
            .object("daily")?
            .date_map("daily", WireValue::unsigned)?,
        articles_tried: stat
            .object("articles_tried")?
            .date_map("articles_tried", WireValue::count)?,
        articles_failed,
    })
}
