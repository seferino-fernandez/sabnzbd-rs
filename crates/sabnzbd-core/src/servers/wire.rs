use super::{ServerStatistic, ServerStatistics};
use crate::{
    decode::{Decoded, WireObject, WireValue},
    transport::DecodeError,
};

pub(super) fn decode_statistics(root: &WireObject<'_>) -> Result<ServerStatistics, DecodeError> {
    let servers_object = root.object("servers").map_err(DecodeError::InvalidField)?;
    let (total_bytes, month_bytes, week_bytes, day_bytes) = decode_totals(root)?;
    let servers = servers_object
        .entries()
        .map(|(name, value)| {
            let stat = value.object("servers")?;
            Ok((name.to_owned(), decode_statistic(&stat)?))
        })
        .collect::<Decoded<_>>()?;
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
    // Before 5.2, SABnzbd reports the failed articles as `articles_success`.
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

#[cfg(test)]
mod tests {
    use super::decode_statistics;
    use crate::{ServerStatistics, decode::test_reply, transport::DecodeError};
    use serde_json::{Value, json};

    const STATISTICS: &str = r#"{
        "total": 101, "month": "404", "week": 303, "day": 202,
        "servers": {
            "news": {
                "total": 1001, "month": 4004, "week": 3003, "day": 2002,
                "daily": {"2026-11-21": "7", "2026-11-22": 3725147},
                "articles_tried": {"2026-11-22": 106},
                "articles_failed": {"2026-11-22": 22}
            },
            "idle": {
                "total": 0, "month": 0, "week": 0, "day": 0,
                "daily": {}, "articles_tried": {}, "articles_failed": {}
            }
        }
    }"#;

    #[test]
    fn statistics_fill_every_field_under_both_names_for_failed_articles() {
        let expected = json!({
            "total_bytes": 101, "month_bytes": 404, "week_bytes": 303, "day_bytes": 202,
            "servers": {
                "news": {
                    "total_bytes": 1001, "month_bytes": 4004, "week_bytes": 3003,
                    "day_bytes": 2002,
                    "daily_bytes": {"2026-11-21": 7, "2026-11-22": 3_725_147},
                    "articles_tried": {"2026-11-22": 106},
                    "articles_failed": {"2026-11-22": 22}
                },
                "idle": {
                    "total_bytes": 0, "month_bytes": 0, "week_bytes": 0, "day_bytes": 0,
                    "daily_bytes": {}, "articles_tried": {}, "articles_failed": {}
                }
            }
        });
        let before_5_2 = STATISTICS.replace("articles_failed", "articles_success");
        for reply in [STATISTICS, &before_5_2] {
            let statistics = decode_statistics(&test_reply(reply)).unwrap();
            assert_eq!(serde_json::to_value(&statistics).unwrap(), expected);
            let restored: ServerStatistics = serde_json::from_value(expected.clone()).unwrap();
            assert_eq!(restored, statistics);
        }
    }

    #[test]
    fn an_unreadable_statistic_is_named() {
        let news = "/servers/news";
        for (path, value, field) in [
            ("/total".to_owned(), json!(null), "total"),
            (news.to_owned(), json!([]), "servers"),
            (format!("{news}/day"), json!("some"), "day"),
            (format!("{news}/daily"), json!({"yesterday": 1}), "daily"),
            (
                format!("{news}/articles_failed"),
                json!({"2026-11-22": -1}),
                "articles_failed",
            ),
        ] {
            let mut reply: Value = serde_json::from_str(STATISTICS).unwrap();
            *reply.pointer_mut(&path).unwrap() = value;
            let error = decode_statistics(&test_reply(&reply.to_string())).unwrap_err();
            assert_eq!(error, DecodeError::InvalidOrMissing(field), "{path}");
        }
    }

    #[test]
    fn failed_articles_have_exactly_one_of_their_names() {
        let mut reply: Value = serde_json::from_str(STATISTICS).unwrap();
        let news = &mut reply["servers"]["news"];
        news["articles_success"] = json!({});
        let both = reply.to_string();
        let neither = STATISTICS.replace("articles_failed", "articles_unknown");
        for invalid in [both, neither] {
            assert_eq!(
                decode_statistics(&test_reply(&invalid)).unwrap_err(),
                DecodeError::InvalidOrMissing("articles_failed")
            );
        }
    }
}
