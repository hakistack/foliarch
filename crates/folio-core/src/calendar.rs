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

/// Number of days up to the first day of a month.
pub fn first_of_month(year: i64, month: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let in_era = year.rem_euclid(400);
    let shifted = (i64::from(month) + 9) % 12;
    let day = (153 * shifted + 2) / 5;
    era * 146_097 + in_era * 365 + in_era / 4 - in_era / 100 + day - 719_468 + EPOCH
}
