//! Local calendar deadlines and relative session times.
use chrono::{Local, MappedLocalTime, NaiveDateTime, TimeDelta};

/// Return the possible Unix times in milliseconds. A clock change can skip a
/// reminder, midnight or even a whole local date. Stop at the first valid minute.
pub fn local_minute_ms(start: NaiveDateTime) -> MappedLocalTime<u64> {
    let candidates = (0..=24 * 60)
        .map_while(|n| start.checked_add_signed(TimeDelta::minutes(n)))
        .map(|minute| {
            minute
                .and_local_timezone(Local)
                .map(|t| t.timestamp_millis().max(0) as u64)
        });
    first_valid_minute(candidates)
}

fn first_valid_minute(times: impl Iterator<Item = MappedLocalTime<u64>>) -> MappedLocalTime<u64> {
    for time in times {
        match time {
            MappedLocalTime::None => continue,
            // Local can return the later instant first when the clock falls
            // back. A timer armed for the past would wake up continuously.
            MappedLocalTime::Ambiguous(a, b) if a > b => return MappedLocalTime::Ambiguous(b, a),
            valid => return valid,
        }
    }
    MappedLocalTime::None
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// First wall-clock millisecond at which the visible relative label changes.
/// The formatter rounds to seconds, so "1m" starts at 59.5 seconds.
pub fn next_relative_change(value: u64, now: u64) -> Option<u64> {
    const MINUTE: u64 = 60_000;
    const DAY: u64 = 1_440 * MINUTE;
    let age = now.saturating_sub(value).saturating_add(500);
    if value == 0 || age >= 7 * DAY {
        return None;
    }
    let step = if age < DAY { MINUTE } else { DAY };
    value.checked_add((age / step + 1) * step - 500)
}

/// `42s`, `3m 59s` or `1h 4m`.
pub fn short_duration(ms: u64) -> String {
    let seconds = ms / 1000;
    match seconds {
        0..=59 => format!("{seconds}s"),
        60..=3599 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, seconds / 60 % 60),
    }
}

pub fn relative(value: u64, now: u64) -> String {
    if value == 0 {
        return String::new();
    }
    let seconds = now.saturating_sub(value).saturating_add(500) / 1_000;
    if seconds < 60 {
        return "now".into();
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return if minutes.is_multiple_of(60) {
            format!("{hours}h")
        } else {
            format!("{hours}h {}m", minutes % 60)
        };
    }
    let days = hours / 24;
    if days < 7 {
        return format!("{days}d");
    }
    i64::try_from(value)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|date| date.format("%b %-d").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_deadlines_skip_gaps_and_order_repeated_minutes_by_instant() {
        let candidates = [MappedLocalTime::None, MappedLocalTime::Single(300)];
        assert_eq!(
            first_valid_minute(candidates.into_iter()).single(),
            Some(300)
        );
        let repeated = first_valid_minute(std::iter::once(MappedLocalTime::Ambiguous(900, 500)));
        assert_eq!(repeated.earliest(), Some(500));
        assert_eq!(repeated.latest(), Some(900));
    }

    #[test]
    fn session_ages_match_the_sidebar_and_keep_unknown_times_blank() {
        let value = 1_700_000_000_000;
        assert_eq!(relative(0, value), "");
        assert_eq!(next_relative_change(0, value), None);
        for age in [
            0,
            59_499,
            59_500,
            3_599_500,
            86_399_499,
            86_399_500,
            604_799_499,
        ] {
            let now = value + age;
            let at = next_relative_change(value, now).unwrap();
            assert!(at > now);
            assert_eq!(relative(value, now), relative(value, at - 1));
            assert_ne!(relative(value, now), relative(value, at));
        }
        assert_eq!(next_relative_change(value, value + 604_799_500), None);
        assert_eq!(relative(value, value - 1_000), "now");
        assert_eq!(relative(value, value + 59_499), "now");
        assert_eq!(relative(value, value + 59_500), "1m");
        assert_eq!(relative(value, value + 900_000), "15m");
        assert_eq!(relative(value, value + 3_600_000), "1h");
        assert_eq!(relative(value, value + 10_740_000), "2h 59m");
        assert_eq!(relative(value, value + 86_400_000), "1d");
        assert_eq!(relative(value, value + 604_800_000), "Nov 14");
    }
}
