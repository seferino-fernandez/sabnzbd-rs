//! Paging and human-readable values shared by listing commands.

use crate::io::LocalZone;
use clap::Args;
use jiff::{SignedDuration, Timestamp};
use sabnzbd_core::input;
use std::{num::NonZeroU32, time::Duration};

const DEFAULT_LIMIT: NonZeroU32 = NonZeroU32::new(50).unwrap();

fn positive_limit(text: &str) -> Result<NonZeroU32, String> {
    let limit = text.parse::<u32>().map_err(|error| error.to_string())?;
    input::list_limit(limit).map_err(|error| error.to_string())
}

#[derive(Args)]
pub(crate) struct Paging {
    /// Return at most N jobs (default 50).
    #[arg(long, value_name = "N", conflicts_with = "all", value_parser = positive_limit)]
    limit: Option<NonZeroU32>,
    /// Skip the first N matching jobs.
    #[arg(long, value_name = "N")]
    pub(crate) start: Option<u32>,
    /// Return all matches from the starting position.
    #[arg(long)]
    all: bool,
}

impl Paging {
    pub(crate) fn limit(&self) -> Option<NonZeroU32> {
        (!self.all).then_some(self.limit.unwrap_or(DEFAULT_LIMIT))
    }

    pub(crate) fn notice(&self, shown: usize, total: Option<u32>) -> Option<String> {
        if self.all || self.limit.is_some() || shown != DEFAULT_LIMIT.get() as usize {
            return None;
        }
        match total {
            Some(total)
                if shown < total.saturating_sub(self.start.unwrap_or_default()) as usize =>
            {
                Some(format!(
                    "sabnzbd: showed {shown} of {total} jobs; use --all for the rest"
                ))
            }
            None => Some(format!(
                "sabnzbd: showed {shown} jobs; there may be more; use --all for the rest"
            )),
            Some(_) => None,
        }
    }
}

pub(crate) fn binary_size(text: &str, overflow: &'static str) -> Result<u64, &'static str> {
    let (digits, factor) = if let Some(digits) = text.strip_suffix(['K', 'k']) {
        (digits, 1024)
    } else if let Some(digits) = text.strip_suffix(['M', 'm']) {
        (digits, 1024_u64.pow(2))
    } else if let Some(digits) = text.strip_suffix(['G', 'g']) {
        (digits, 1024_u64.pow(3))
    } else {
        (text, 1)
    };
    let invalid = "expected a whole number of bytes with an optional K, M or G suffix";
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid);
    }
    digits
        .parse::<u64>()
        .map_err(|_parse_error| invalid)?
        .checked_mul(factor)
        .ok_or(overflow)
}

#[expect(
    clippy::arithmetic_side_effects,
    reason = "the binary scales are nonzero and ten times any u64 plus half a scale fits in u128"
)]
pub(crate) fn size(bytes: u64) -> String {
    for (unit, scale) in [
        ("EiB", 1_u64 << 60),
        ("PiB", 1 << 50),
        ("TiB", 1 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ] {
        if bytes >= scale {
            let tenths = (u128::from(bytes) * 10 + u128::from(scale / 2)) / u128::from(scale);
            return format!("{}.{} {unit}", tenths / 10, tenths % 10);
        }
    }
    format!("{bytes} B")
}

pub(crate) fn duration(value: Duration) -> String {
    let seconds = value.as_secs();
    let minutes = seconds / 60;
    if minutes >= 60 {
        format!("{}h {}m", minutes / 60, minutes % 60)
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        format!("{seconds}s")
    }
}

/// Formats an age, which is negative for a date in the future. An age of a day or more is whole
/// days, because `SABnzbd` rounds it.
pub(crate) fn age(value: SignedDuration) -> String {
    let sign = if value.is_negative() { "-" } else { "" };
    let days = value.unsigned_abs().as_secs() / 86_400;
    if days > 0 {
        return format!("{sign}{days}d");
    }
    format!("{sign}{}", duration(value.unsigned_abs()))
}

/// Formats a time to the minute, without its offset, for a narrow column.
pub(crate) fn local_minute(value: Timestamp, zone: &LocalZone) -> String {
    format_local(value, zone, "%F %H:%M")
}

pub(crate) fn local_time(value: Timestamp, zone: &LocalZone) -> String {
    format_local(value, zone, "%F %T %:z")
}

fn format_local(value: Timestamp, zone: &LocalZone, format: &str) -> String {
    jiff::ZonedDateTime::new(value, zone.get().clone())
        .strftime(format)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;

    #[test]
    fn listing_notice_respects_the_page_boundary_and_offset() {
        let page = Paging {
            limit: None,
            start: Some(1),
            all: false,
        };
        assert!(page.notice(49, None).is_none());
        assert_eq!(
            page.notice(50, None).as_deref(),
            Some("sabnzbd: showed 50 jobs; there may be more; use --all for the rest")
        );
        assert!(page.notice(50, Some(51)).is_none());
        assert_eq!(
            page.notice(50, Some(52)).as_deref(),
            Some("sabnzbd: showed 50 of 52 jobs; use --all for the rest")
        );
        assert!(page.notice(0, Some(0)).is_none());
    }

    #[test]
    fn table_units_handle_hour_and_binary_size_boundaries() {
        assert_eq!(duration(Duration::from_secs(59)), "59s");
        assert_eq!(duration(Duration::from_mins(83)), "1h 23m");
        assert_eq!(age(SignedDuration::from_mins(83)), "1h 23m");
        assert_eq!(age(SignedDuration::from_mins(-83)), "-1h 23m");
        assert_eq!(age(SignedDuration::from_hours(-24)), "-1d");
        assert_eq!(age(SignedDuration::from_hours(24 * 400)), "400d");
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1536), "1.5 KiB");
        assert_eq!(size(u64::MAX), "16.0 EiB");
    }

    #[test]
    fn table_time_uses_the_zone_offset_or_utc_when_unknown() {
        let instant = Timestamp::UNIX_EPOCH;
        let local_zone = TimeZone::fixed(jiff::tz::offset(-7));
        assert_eq!(
            local_time(instant, &local_zone.into()),
            "1969-12-31 17:00:00 -07:00"
        );
        assert_eq!(
            local_minute(instant, &TimeZone::fixed(jiff::tz::offset(-7)).into()),
            "1969-12-31 17:00"
        );
        assert_eq!(
            local_time(instant, &TimeZone::unknown().into()),
            "1970-01-01 00:00:00 +00:00"
        );
    }
}
