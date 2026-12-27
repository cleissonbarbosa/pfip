use std::collections::BTreeSet;

use jiff::Span;
use jiff::civil::{Date, Weekday};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Canonical calendar identifier for Brazilian national/financial holidays (ANBIMA/B3).
pub const BR_CALENDAR: &str = "BR";

/// Single holiday entry stored in the `holiday` table.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct Holiday {
    pub calendar: String,
    #[schemars(with = "String")]
    pub date: Date,
    pub name: String,
}

/// Computes Gregorian Easter Sunday for `year` using the Meeus/Jones/Butcher algorithm
/// (pure integer arithmetic).
pub fn easter_sunday(year: i16) -> Date {
    let y = i32::from(year);
    let a = y % 19;
    let b = y / 100;
    let c = y % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = ((h + l - 7 * m + 114) % 31) + 1;

    Date::new(year, month as i8, day as i8).expect("valid Gregorian Easter date")
}

fn shift_days(date: Date, days: i32) -> Date {
    date.checked_add(Span::new().days(days))
        .expect("date within supported civil range")
}

/// Generates all Brazilian national/financial market holidays (ANBIMA) for `year`:
/// fixed national holidays, movable Easter-based holidays (Carnaval Monday/Tuesday,
/// Good Friday, Corpus Christi), and Dia da Consciência Negra (Nov 20) from 2024 onward.
pub fn br_national_holidays(year: i16) -> Vec<Holiday> {
    let easter = easter_sunday(year);
    let mk = |date: Date, name: &str| Holiday {
        calendar: BR_CALENDAR.to_string(),
        date,
        name: name.to_string(),
    };

    let mut holidays = vec![
        mk(
            Date::new(year, 1, 1).expect("Jan 1"),
            "Confraternização Universal",
        ),
        mk(shift_days(easter, -48), "Carnaval (segunda-feira)"),
        mk(shift_days(easter, -47), "Carnaval (terça-feira)"),
        mk(shift_days(easter, -2), "Sexta-feira Santa"),
        mk(Date::new(year, 4, 21).expect("Apr 21"), "Tiradentes"),
        mk(Date::new(year, 5, 1).expect("May 1"), "Dia do Trabalho"),
        mk(shift_days(easter, 60), "Corpus Christi"),
        mk(
            Date::new(year, 9, 7).expect("Sep 7"),
            "Independência do Brasil",
        ),
        mk(
            Date::new(year, 10, 12).expect("Oct 12"),
            "Nossa Senhora Aparecida",
        ),
        mk(Date::new(year, 11, 2).expect("Nov 2"), "Finados"),
        mk(
            Date::new(year, 11, 15).expect("Nov 15"),
            "Proclamação da República",
        ),
        mk(Date::new(year, 12, 25).expect("Dec 25"), "Natal"),
    ];

    if year >= 2024 {
        holidays.push(mk(
            Date::new(year, 11, 20).expect("Nov 20"),
            "Dia Nacional de Zumbi e da Consciência Negra",
        ));
    }

    holidays.sort_by_key(|h| h.date);
    holidays
}

/// Business-day calendar backed by a sorted set of holiday dates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BusinessCalendar {
    holidays: BTreeSet<Date>,
}

impl BusinessCalendar {
    /// Builds a calendar from an iterator of [`Holiday`] entries.
    pub fn new(holidays: impl IntoIterator<Item = Holiday>) -> Self {
        Self {
            holidays: holidays.into_iter().map(|h| h.date).collect(),
        }
    }

    /// Builds a calendar directly from holiday [`Date`] values.
    pub fn from_dates(dates: impl IntoIterator<Item = Date>) -> Self {
        Self {
            holidays: dates.into_iter().collect(),
        }
    }

    /// Builds a Brazilian national calendar covering `[start_year..=end_year]` deterministically.
    pub fn br_national(start_year: i16, end_year: i16) -> Self {
        let mut holidays = BTreeSet::new();
        for year in start_year..=end_year {
            for h in br_national_holidays(year) {
                holidays.insert(h.date);
            }
        }
        Self { holidays }
    }

    /// Adds a single holiday date to this calendar.
    pub fn add_holiday(&mut self, date: Date) {
        self.holidays.insert(date);
    }

    /// Returns all registered holiday dates.
    pub fn holidays(&self) -> &BTreeSet<Date> {
        &self.holidays
    }

    /// Returns `true` if `date` falls on Saturday or Sunday.
    pub fn is_weekend(date: Date) -> bool {
        matches!(date.weekday(), Weekday::Saturday | Weekday::Sunday)
    }

    /// Returns `true` if `date` is a registered holiday.
    pub fn is_holiday(&self, date: Date) -> bool {
        self.holidays.contains(&date)
    }

    /// Returns `true` if `date` is neither a weekend nor a holiday.
    pub fn is_business_day(&self, date: Date) -> bool {
        !Self::is_weekend(date) && !self.is_holiday(date)
    }

    /// Returns the most recent business day strictly before `date`.
    pub fn previous_business_day(&self, date: Date) -> Date {
        let mut current = date.yesterday().expect("date within civil range");
        while !self.is_business_day(current) {
            current = current.yesterday().expect("date within civil range");
        }
        current
    }

    /// Returns `date` itself if it is a business day, otherwise the previous business day.
    pub fn business_day_on_or_before(&self, date: Date) -> Date {
        if self.is_business_day(date) {
            date
        } else {
            self.previous_business_day(date)
        }
    }

    /// Returns the earliest business day strictly after `date`.
    pub fn next_business_day(&self, date: Date) -> Date {
        let mut current = date.tomorrow().expect("date within civil range");
        while !self.is_business_day(current) {
            current = current.tomorrow().expect("date within civil range");
        }
        current
    }

    /// Counts business days in the half-open interval `(start, end]` (exclusive of `start`,
    /// inclusive of `end`, following the Brazilian ANBIMA DU convention).
    /// Returns `0` when `end <= start`.
    pub fn business_days_between(&self, start: Date, end: Date) -> i64 {
        if end <= start {
            return 0;
        }
        let mut count = 0_i64;
        let mut current = start.tomorrow().expect("date within civil range");
        while current <= end {
            if self.is_business_day(current) {
                count += 1;
            }
            if current == end {
                break;
            }
            current = current.tomorrow().expect("date within civil range");
        }
        count
    }

    /// Returns the ordered list of business days in `(start, end]` (exclusive of `start`,
    /// inclusive of `end`). Returns an empty vector when `end <= start`.
    pub fn business_days_in_range(&self, start: Date, end: Date) -> Vec<Date> {
        if end <= start {
            return Vec::new();
        }
        let mut days = Vec::new();
        let mut current = start.tomorrow().expect("date within civil range");
        while current <= end {
            if self.is_business_day(current) {
                days.push(current);
            }
            if current == end {
                break;
            }
            current = current.tomorrow().expect("date within civil range");
        }
        days
    }
}
