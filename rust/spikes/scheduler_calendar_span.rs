//! Find the next known civil mark using externally resolved UTC offset windows.

const SECONDS_PER_MINUTE: i64 = 60;
const MINUTES_PER_HOUR: i64 = 60;
const MINUTES_PER_DAY: i64 = 1_440;
const MILLIS_PER_SECOND: i64 = 1_000;
const MAX_WINDOWS: usize = 8;

/// All sixty minute marks, for a rule with no explicit minute field.
pub const EVERY_MINUTE: u64 = (1 << 60) - 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    Rule,
    MissingWindow,
    NonAdvancingWindow,
    WindowLimit,
    TimestampRange,
}

/// Offset at the requested UTC whole second, valid up to an exclusive transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OffsetWindow {
    pub seconds_east: i32,
    pub until_epoch_second: Option<i64>,
}

/// The finite hour/minute/second grammar used by Ferry's direct schedule rules.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rule {
    hour: Option<u8>,
    minutes: u64,
    second: u8,
}

impl Rule {
    // reject any mark outside the supported calendar fields
    pub fn new(hour: Option<u8>, minutes: u64, second: u8) -> Result<Self, Hold> {
        // an empty minute set cannot produce a future occurrence
        if hour.is_some_and(|hour| hour >= 24)
            || minutes == 0
            || minutes & !EVERY_MINUTE != 0
            || second >= 60
        {
            return Err(Hold::Rule);
        }
        Ok(Self {
            hour,
            minutes,
            second,
        })
    }

    /// Find a strictly later Unix millisecond. The caller owns timezone selection
    /// and must return the actual offset and first following transition.
    pub fn next_after(
        self,
        after_ms: i64,
        mut window_at: impl FnMut(i64) -> Option<OffsetWindow>,
    ) -> Result<i64, Hold> {
        let mut cursor = after_ms.div_euclid(MILLIS_PER_SECOND) + 1;
        // bound transition lookups without inventing an offset when evidence is missing
        for _ in 0..MAX_WINDOWS {
            // a following transition may lie outside the output timestamp range
            if cursor > i64::MAX / MILLIS_PER_SECOND {
                return Err(Hold::TimestampRange);
            }
            let window = window_at(cursor).ok_or(Hold::MissingWindow)?;
            let offset = i64::from(window.seconds_east);
            let candidate = self.next_in_local_seconds(cursor + offset) - offset;
            // a candidate at the transition must be evaluated with the new offset
            match window.until_epoch_second {
                Some(until) if until <= cursor => return Err(Hold::NonAdvancingWindow),
                Some(until) if candidate >= until => cursor = until,
                _ => {
                    return candidate
                        .checked_mul(MILLIS_PER_SECOND)
                        .ok_or(Hold::TimestampRange);
                }
            }
        }
        Err(Hold::WindowLimit)
    }

    // jump directly to an eligible mark at or after the local cursor
    fn next_in_local_seconds(self, cursor: i64) -> i64 {
        let second = i64::from(self.second);
        let mut minute = cursor.div_euclid(SECONDS_PER_MINUTE);
        // after the target second only subsequent minute marks are eligible
        if cursor.rem_euclid(SECONDS_PER_MINUTE) > second {
            minute += 1;
        }
        let minute_in_hour = minute.rem_euclid(MINUTES_PER_HOUR);
        let current_hour = minute - minute_in_hour;
        let eligible = self.minutes & (u64::MAX << minute_in_hour);
        let first = i64::from(self.minutes.trailing_zeros());
        let chosen = match self.hour {
            None if eligible != 0 => current_hour + i64::from(eligible.trailing_zeros()),
            None => current_hour + MINUTES_PER_HOUR + first,
            Some(hour) => {
                let day = minute - minute.rem_euclid(MINUTES_PER_DAY);
                let target_hour = day + i64::from(hour) * MINUTES_PER_HOUR;
                match current_hour.cmp(&target_hour) {
                    std::cmp::Ordering::Less => target_hour + first,
                    std::cmp::Ordering::Equal if eligible != 0 => {
                        target_hour + i64::from(eligible.trailing_zeros())
                    }
                    _ => target_hour + MINUTES_PER_DAY + first,
                }
            }
        };
        chosen * SECONDS_PER_MINUTE + second
    }
}

#[cfg(test)]
#[path = "scheduler_calendar_span_tests.rs"]
pub(crate) mod tests;
