use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// The largest offset from UTC a time zone has, in seconds.
const MOST_OFFSET_SECONDS: i64 = 14 * 3600;

/// Seconds since the Unix epoch; 0 on a clock set before it.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Today's date as `YYYY-MM-DD` in UTC.
pub fn today() -> String {
    let (year, month, day) = civil_date(i64::try_from(now() / 86_400).unwrap_or(0));
    format!("{year:04}-{month:02}-{day:02}")
}

/// Session id that sorts by time: UTC timestamp plus process id.
pub fn session_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let (year, month, day) = civil_date(i64::try_from(now.as_secs() / 86_400).unwrap_or(0));
    let seconds_today = now.as_secs() % 86_400;
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}-{:x}",
        seconds_today / 3600,
        seconds_today % 3600 / 60,
        seconds_today % 60,
        std::process::id()
    )
}

/// `34s`, `1m 12s`, `1h 3m`.
pub fn duration(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// How long ago `time` was, in the largest whole unit: `just now`, `5 min ago`, `2 h ago`,
/// `3 days ago`.
pub fn ago(time: SystemTime) -> String {
    let seconds = SystemTime::now()
        .duration_since(time)
        .map_or(0, |since| since.as_secs());
    match seconds {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86_400 => format!("{} h ago", seconds / 3600),
        86_400..172_800 => "yesterday".to_owned(),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

/// Seconds the local time is ahead of UTC, asked of `date +%z` once and kept; UTC where
/// there is no `date`, as on Windows, where asking PowerShell would take too long.
pub fn utc_offset() -> i64 {
    static OFFSET: OnceLock<i64> = OnceLock::new();
    *OFFSET.get_or_init(|| {
        if cfg!(windows) {
            return 0;
        }
        std::process::Command::new("date")
            .arg("+%z")
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .and_then(|output| parse_offset(&String::from_utf8_lossy(&output.stdout)))
            .unwrap_or(0)
    })
}

/// `+0300` or `-0530` in seconds; `None` for anything else.
fn parse_offset(text: &str) -> Option<i64> {
    let text = text.trim();
    let (sign, digits) = match text.split_at_checked(1)? {
        ("+", digits) => (1, digits),
        ("-", digits) => (-1, digits),
        _ => return None,
    };
    if digits.len() != 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let hours: i64 = digits[..2].parse().ok()?;
    let minutes: i64 = digits[2..].parse().ok()?;
    let seconds = sign * (hours * 3600 + minutes * 60);
    (seconds.abs() <= MOST_OFFSET_SECONDS).then_some(seconds)
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
fn civil_date(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = u32::try_from(day_of_year - (153 * month_index + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    })
    .unwrap_or(1);
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::{ago, civil_date, duration, parse_offset};

    #[test]
    fn says_how_long_in_two_units() {
        assert_eq!(duration(33), "33s");
        assert_eq!(duration(72), "1m 12s");
        assert_eq!(duration(3720), "1h 2m");
    }

    #[test]
    fn says_how_long_ago_in_one_unit() {
        let before = |seconds| SystemTime::now() - Duration::from_secs(seconds);
        assert_eq!(ago(before(5)), "just now");
        assert_eq!(ago(before(7_300)), "2 h ago");
        assert_eq!(ago(before(100_000)), "yesterday");
        assert_eq!(ago(before(3 * 86_400 + 5)), "3 days ago");
    }

    #[test]
    fn reads_the_offset_date_prints() {
        assert_eq!(parse_offset("+0300\n"), Some(10_800));
        assert_eq!(parse_offset("-0530"), Some(-19_800));
        assert_eq!(parse_offset("+0000"), Some(0));
        assert_eq!(parse_offset("%z"), None);
        assert_eq!(parse_offset("+9900"), None);
        assert_eq!(parse_offset(""), None);
    }

    #[test]
    fn converts_known_days() {
        assert_eq!(civil_date(0), (1970, 1, 1));
        assert_eq!(civil_date(20_442), (2025, 12, 20));
        assert_eq!(civil_date(11_016), (2000, 2, 29));
    }
}
