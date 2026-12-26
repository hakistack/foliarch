//! Dates as spreadsheets count them, in days since 1899-12-30.

/// Day 0 counted from 1970-01-01.
const EPOCH: i64 = 25_569;

/// Days between the usual day 0 and that of workbooks which count from
/// 1904-01-01.
pub const EPOCH_1904: i64 = 1462;

/// Year, month and day of a number of days, in the Gregorian calendar.
pub fn date(days: i64) -> (i64, u32, u32) {
    // Howard Hinnant's algorithm.
    let z = days.saturating_sub(EPOCH).saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let day = z.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let shifted = (5 * day + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year + era * 400 + i64::from(month <= 2);
    let day = day - (153 * shifted + 2) / 5 + 1;
    (year, month as u32, day as u32)
}

/// The same as Excel has it, which knows a 29th of February 1900 and calls day
/// 0 the 0th of January.
pub fn excel_date(days: i64) -> (i64, u32, u32) {
    match days {
        0 => (1900, 1, 0),
        1..60 => date(days + 1),
        60 => (1900, 2, 29),
        _ => date(days),
    }
}

/// Number of days up to the first day of a month.
pub fn first_of_month(year: i64, month: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let in_era = year.rem_euclid(400);
    let shifted = (i64::from(month) + 9) % 12;
    let day = (153 * shifted + 2) / 5;
    era * 146_097 + in_era * 365 + in_era / 4 - in_era / 100 + day - 719_468 + EPOCH
}

/// A date and a time of day on the clock of the reader, whatever its time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    days: i64,
    seconds: u32,
}

impl Moment {
    /// Year, month and day with hour, minute and second. `None` if the
    /// calendar or the clock has no such moment, or if it is not in the years
    /// 1900 to 9999 that workbooks know.
    pub fn new(date: (i64, u32, u32), time: (u32, u32, u32)) -> Option<Self> {
        let ((year, month, day), (hour, minute, second)) = (date, time);
        if !(1900..=9999).contains(&year) || !(1..=12).contains(&month) || day == 0 {
            return None;
        }
        let days = first_of_month(year, month) + i64::from(day) - 1;
        let is_real =
            self::date(days) == (year, month, day) && hour < 24 && minute < 60 && second < 60;
        is_real.then(|| Self {
            days,
            seconds: (hour * 60 + minute) * 60 + second,
        })
    }

    /// Reads a moment such as `2026-12-23T11:04` or `2026-12-23T11:04:59`.
    pub fn parse(text: &str) -> Option<Self> {
        let (date, time) = text.split_once('T')?;
        let numbers = |text: &str, sign| -> Option<Vec<u32>> {
            text.split(sign)
                .map(|part| {
                    let is_plain = part.bytes().all(|c| c.is_ascii_digit());
                    part.parse().ok().filter(|_| is_plain)
                })
                .collect()
        };
        let [year, month, day] = numbers(date, '-')?[..] else {
            return None;
        };
        let time = match numbers(time, ':')?[..] {
            [hour, minute] => (hour, minute, 0),
            [hour, minute, second] => (hour, minute, second),
            _ => return None,
        };
        Self::new((year.into(), month, day), time)
    }

    /// Days since 1899-12-30.
    pub fn days(self) -> i64 {
        self.days
    }

    /// Seconds since midnight.
    pub fn seconds(self) -> u32 {
        self.seconds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_on_the_calendar() {
        let read = |text| Moment::parse(text).map(|own| (own.days(), own.seconds()));
        assert_eq!(read("2024-02-29T00:00"), Some((45_351, 0)));
        assert_eq!(read("2024-02-29T23:59:58"), Some((45_351, 86_398)));
        for text in [
            "2023-02-29T10:00",
            "2024-00-10T10:00",
            "2024-04-31T10:00",
            "2024-04-30T24:00",
            "2024-04-30T10:60",
            "2024-04-30",
            "2024-04-30T10",
            "2024-04-30T10:00Z",
            "2024-04-+3T10:00",
            "",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }
}
