//! Signs and names of languages for numbers and dates.

use std::collections::HashMap;
use std::sync::LazyLock;

/// Dates and times for which languages have a code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateKind {
    /// The usual short date.
    Short,
    /// With two digits of the year.
    ShortYear,
    /// With four digits of the year.
    LongYear,
    /// The usual long date.
    Long,
    /// With the short name of the month.
    ShortMonth,
    /// With the name of the month.
    Month,
    /// With the names of the month and, short, of the day.
    ShortDay,
    /// With the names of the month and the day.
    Day,
    /// The time to the second.
    Time,
}

/// Signs and names that a language uses in numbers and dates.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Locale {
    /// Sign before the decimals.
    pub decimal: &'static str,
    /// Sign between groups of three digits.
    pub group: &'static str,
    /// Words for the time before and after noon.
    pub noon: [&'static str; 2],
    /// Words for true and false.
    pub truth: [&'static str; 2],
    /// Names of the days from Sunday on, separated by bars.
    days: [&'static str; 2],
    /// Names of the months in the same way.
    months: [&'static str; 2],
    /// Names of the months next to the number of a day, if they differ.
    months_of_day: &'static str,
    /// Codes for each [`DateKind`], separated by bars.
    dates: &'static str,
}

/// Made by `tools/locales.py` from LibreOffice's locale data (MPL-2.0).
const TABLE: &str = include_str!("locales.txt");

pub(crate) const ENGLISH: &Locale = &Locale {
    decimal: ".",
    group: ",",
    noon: ["AM", "PM"],
    truth: ["TRUE", "FALSE"],
    days: [
        "Sunday|Monday|Tuesday|Wednesday|Thursday|Friday|Saturday",
        "Sun|Mon|Tue|Wed|Thu|Fri|Sat",
    ],
    months: [
        "January|February|March|April|May|June|July|August|September|October|November|December",
        "Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec",
    ],
    months_of_day: "",
    dates: "m/d/yy|mm/dd/yy|mm/dd/yyyy|dddd\", \"mmmm d, yyyy|mmm d, yyyy|mmmm d, yyyy|\
            ddd, mmmm d, yyyy|dddd\", \"mmmm d, yyyy|hh:mm:ss AM/PM",
};

static LOCALES: LazyLock<HashMap<&str, Locale>> = LazyLock::new(|| {
    let mut out = HashMap::new();
    for line in TABLE.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let get = |i: usize| fields.get(i).copied().unwrap_or_default();
        let locale = Locale {
            decimal: get(1),
            group: get(2),
            noon: [get(3), get(4)],
            truth: [get(5), get(6)],
            days: [get(7), get(8)],
            months: [get(9), get(10)],
            months_of_day: get(11),
            dates: get(12),
        };
        for tag in get(0).split(' ') {
            out.insert(tag, locale);
            // The first country stands for the language alone.
            let language = tag.split('-').next().unwrap_or(tag);
            out.entry(language).or_insert(locale);
        }
    }
    out
});

impl Locale {
    /// The entry of a language such as `de-AT`, or that of the language in
    /// another country.
    pub fn find(tag: &str) -> Option<&'static Self> {
        let language = tag.split('-').next()?;
        LOCALES.get(tag).or_else(|| LOCALES.get(language))
    }

    /// The code that the language has for a kind of date.
    pub fn date(&self, kind: DateKind) -> Option<&'static str> {
        self.dates
            .split('|')
            .nth(kind as usize)
            .filter(|code| !code.is_empty())
    }

    /// Name of a day of the week, counted from Sunday.
    pub fn day(&self, index: usize, is_short: bool) -> &'static str {
        let names = self.days[usize::from(is_short)];
        names.split('|').nth(index).unwrap_or_default()
    }

    /// Name of a month, counted from 0.
    pub fn month(&self, index: usize, is_short: bool, has_day: bool) -> &'static str {
        let names = match self.months_of_day {
            own if !own.is_empty() && has_day && !is_short => own,
            _ => self.months[usize::from(is_short)],
        };
        names.split('|').nth(index).unwrap_or_default()
    }
}
