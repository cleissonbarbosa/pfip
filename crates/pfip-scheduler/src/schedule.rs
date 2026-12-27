//! Routine schedule parsing and evaluation in `America/Sao_Paulo`.
//!
//! Supported formats:
//! - `weekdays HH:MM` (Monday through Friday)
//! - `daily HH:MM` (every calendar day)
//! - `weekly <mon|tue|wed|thu|fri|sat|sun> HH:MM` (once per week)
//! - `monthly D HH:MM` (once per month on day `D`, 1 to 31; in a month without that day, on
//!   its last day)
//! - Standard 5-field cron subset matching the above (`M H * * 1-5`, `M H * * *`, `M H * * <dow>`),
//!   ensuring compatibility with both migration 0002 schedules and `InMemoryStore` defaults.

use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use jiff::tz::{TimeZone, offset};
use thiserror::Error;

/// Canonical timezone for PFIP deterministic routines (`America/Sao_Paulo`, UTC-3).
pub fn sao_paulo_tz() -> TimeZone {
    TimeZone::get("America/Sao_Paulo").unwrap_or_else(|_| TimeZone::fixed(offset(-3)))
}

/// Errors returned when parsing a routine schedule expression.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ScheduleError {
    #[error("Agenda vazia.")]
    Empty,
    #[error("Expressão de agenda inválida: '{0}'.")]
    InvalidSyntax(String),
    #[error("Horário inválido '{0}': use HH:MM entre 00:00 e 23:59.")]
    InvalidTime(String),
    #[error("Dia da semana inválido '{0}': use mon, tue, wed, thu, fri, sat ou sun.")]
    InvalidWeekday(String),
    #[error("Dia do mês inválido '{0}': use um número de 1 a 31.")]
    InvalidDayOfMonth(String),
}

/// Parsed routine schedule evaluated in `America/Sao_Paulo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoutineSchedule {
    /// Monday through Friday at `hour:minute` (`America/Sao_Paulo`).
    Weekdays { hour: i8, minute: i8 },
    /// Every day at `hour:minute` (`America/Sao_Paulo`).
    Daily { hour: i8, minute: i8 },
    /// Once per week on `weekday` at `hour:minute` (`America/Sao_Paulo`).
    Weekly {
        weekday: Weekday,
        hour: i8,
        minute: i8,
    },
    /// Once per month on `day` (1 to 31) at `hour:minute`; a month without that day uses its
    /// last day (`America/Sao_Paulo`).
    Monthly { day: i8, hour: i8, minute: i8 },
}

impl RoutineSchedule {
    /// Parses a human-readable PFIP schedule or its equivalent 5-field cron subset.
    pub fn parse(expr: &str) -> Result<Self, ScheduleError> {
        let trimmed = expr.trim();
        if trimmed.is_empty() {
            return Err(ScheduleError::Empty);
        }

        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        match tokens.as_slice() {
            [kind, time_str] if kind.eq_ignore_ascii_case("weekdays") => {
                let (hour, minute) = parse_hh_mm(time_str)?;
                Ok(Self::Weekdays { hour, minute })
            }
            [kind, time_str] if kind.eq_ignore_ascii_case("daily") => {
                let (hour, minute) = parse_hh_mm(time_str)?;
                Ok(Self::Daily { hour, minute })
            }
            [kind, day_str, time_str] if kind.eq_ignore_ascii_case("monthly") => {
                let day = parse_bounded_i8(day_str, 1, 31)
                    .ok_or_else(|| ScheduleError::InvalidDayOfMonth((*day_str).to_string()))?;
                let (hour, minute) = parse_hh_mm(time_str)?;
                Ok(Self::Monthly { day, hour, minute })
            }
            [kind, day_str, time_str] if kind.eq_ignore_ascii_case("weekly") => {
                let weekday = parse_weekday(day_str)?;
                let (hour, minute) = parse_hh_mm(time_str)?;
                Ok(Self::Weekly {
                    weekday,
                    hour,
                    minute,
                })
            }
            // Compatibility with standard 5-field cron expressions (`min hour * * dow`)
            [min_str, hour_str, "*", "*", dow_str] => {
                let minute = parse_bounded_i8(min_str, 0, 59)
                    .ok_or_else(|| ScheduleError::InvalidTime(format!("{hour_str}:{min_str}")))?;
                let hour = parse_bounded_i8(hour_str, 0, 23)
                    .ok_or_else(|| ScheduleError::InvalidTime(format!("{hour_str}:{min_str}")))?;
                match *dow_str {
                    "*" => Ok(Self::Daily { hour, minute }),
                    "1-5" | "mon-fri" | "MON-FRI" => Ok(Self::Weekdays { hour, minute }),
                    other => {
                        let weekday = parse_weekday(other)?;
                        Ok(Self::Weekly {
                            weekday,
                            hour,
                            minute,
                        })
                    }
                }
            }
            _ => Err(ScheduleError::InvalidSyntax(trimmed.to_string())),
        }
    }

    /// Returns `(hour, minute)` in `America/Sao_Paulo`.
    pub const fn time(self) -> (i8, i8) {
        match self {
            Self::Weekdays { hour, minute }
            | Self::Daily { hour, minute }
            | Self::Weekly { hour, minute, .. }
            | Self::Monthly { hour, minute, .. } => (hour, minute),
        }
    }

    /// Returns `true` if this schedule fires on the given civil `date`.
    pub fn matches_date(self, date: Date) -> bool {
        match self {
            Self::Weekdays { .. } => matches!(
                date.weekday(),
                Weekday::Monday
                    | Weekday::Tuesday
                    | Weekday::Wednesday
                    | Weekday::Thursday
                    | Weekday::Friday
            ),
            Self::Daily { .. } => true,
            Self::Weekly { weekday, .. } => date.weekday() == weekday,
            Self::Monthly { day, .. } => date.day() == day.min(date.days_in_month()),
        }
    }

    /// Computes the next UTC [`Timestamp`] strictly after `now_utc`.
    pub fn next_run_after(&self, now_utc: Timestamp) -> Timestamp {
        next_run_after(self, now_utc)
    }

    /// Returns `true` if a scheduled run occurred at or before `now_utc` and after `last_run_at`
    /// (or if the routine has never run).
    pub fn is_overdue(&self, last_run_at: Option<Timestamp>, now_utc: Timestamp) -> bool {
        is_overdue(self, last_run_at, now_utc)
    }
}

impl FromStr for RoutineSchedule {
    type Err = ScheduleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for RoutineSchedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Weekdays { hour, minute } => write!(f, "weekdays {hour:02}:{minute:02}"),
            Self::Daily { hour, minute } => write!(f, "daily {hour:02}:{minute:02}"),
            Self::Weekly {
                weekday,
                hour,
                minute,
            } => write!(f, "weekly {} {hour:02}:{minute:02}", weekday_str(weekday)),
            Self::Monthly { day, hour, minute } => {
                write!(f, "monthly {day} {hour:02}:{minute:02}")
            }
        }
    }
}

fn parse_bounded_i8(raw: &str, min: i8, max: i8) -> Option<i8> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val: i8 = raw.parse().ok()?;
    (min..=max).contains(&val).then_some(val)
}

fn parse_hh_mm(raw: &str) -> Result<(i8, i8), ScheduleError> {
    let Some((h_str, m_str)) = raw.split_once(':') else {
        return Err(ScheduleError::InvalidTime(raw.to_string()));
    };
    if h_str.len() != 2 || m_str.len() != 2 {
        return Err(ScheduleError::InvalidTime(raw.to_string()));
    }
    let hour = parse_bounded_i8(h_str, 0, 23)
        .ok_or_else(|| ScheduleError::InvalidTime(raw.to_string()))?;
    let minute = parse_bounded_i8(m_str, 0, 59)
        .ok_or_else(|| ScheduleError::InvalidTime(raw.to_string()))?;
    Ok((hour, minute))
}

fn parse_weekday(raw: &str) -> Result<Weekday, ScheduleError> {
    match raw.to_ascii_lowercase().as_str() {
        "mon" | "monday" | "1" => Ok(Weekday::Monday),
        "tue" | "tuesday" | "2" => Ok(Weekday::Tuesday),
        "wed" | "wednesday" | "3" => Ok(Weekday::Wednesday),
        "thu" | "thursday" | "4" => Ok(Weekday::Thursday),
        "fri" | "friday" | "5" => Ok(Weekday::Friday),
        "sat" | "saturday" | "6" => Ok(Weekday::Saturday),
        "sun" | "sunday" | "0" | "7" => Ok(Weekday::Sunday),
        _ => Err(ScheduleError::InvalidWeekday(raw.to_string())),
    }
}

const fn weekday_str(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Monday => "mon",
        Weekday::Tuesday => "tue",
        Weekday::Wednesday => "wed",
        Weekday::Thursday => "thu",
        Weekday::Friday => "fri",
        Weekday::Saturday => "sat",
        Weekday::Sunday => "sun",
    }
}

/// Days searched forward or backward for the next or last run.
const SEARCH_WINDOW_DAYS: usize = 62;

fn local_date_time_to_utc(date: Date, hour: i8, minute: i8, tz: &TimeZone) -> Timestamp {
    let dt = date.at(hour, minute, 0, 0);
    tz.to_ambiguous_timestamp(dt)
        .compatible()
        .expect("valid America/Sao_Paulo civil datetime")
}

/// Computes the next UTC [`Timestamp`] strictly after `now_utc` for `schedule` in `America/Sao_Paulo`.
pub fn next_run_after(schedule: &RoutineSchedule, now_utc: Timestamp) -> Timestamp {
    let tz = sao_paulo_tz();
    let local_now = tz.to_datetime(now_utc);
    let (hour, minute) = schedule.time();

    let mut date = local_now.date();
    // Every schedule matches at least once every 31 days (monthly); 62 days always suffice.
    for _ in 0..=SEARCH_WINDOW_DAYS {
        if schedule.matches_date(date) {
            let candidate = local_date_time_to_utc(date, hour, minute, &tz);
            if candidate > now_utc {
                return candidate;
            }
        }
        date = date.tomorrow().expect("next civil date within jiff range");
    }

    unreachable!("RoutineSchedule always matches within 31 calendar days")
}

/// Computes the most recent UTC [`Timestamp`] at or before `now_utc` for `schedule` in `America/Sao_Paulo`.
pub fn last_scheduled_at_or_before(schedule: &RoutineSchedule, now_utc: Timestamp) -> Timestamp {
    let tz = sao_paulo_tz();
    let local_now = tz.to_datetime(now_utc);
    let (hour, minute) = schedule.time();

    let mut date = local_now.date();
    for _ in 0..=SEARCH_WINDOW_DAYS {
        if schedule.matches_date(date) {
            let candidate = local_date_time_to_utc(date, hour, minute, &tz);
            if candidate <= now_utc {
                return candidate;
            }
        }
        date = date
            .yesterday()
            .expect("previous civil date within jiff range");
    }

    unreachable!("RoutineSchedule always matches within 31 calendar days")
}

/// Detects whether a routine has missed at least one scheduled execution up to `now_utc`.
///
/// - If `last_run_at` is `None`, the routine has never succeeded and is considered overdue.
/// - Otherwise, it is overdue iff `last_run_at < last_scheduled_at_or_before(schedule, now_utc)`.
pub fn is_overdue(
    schedule: &RoutineSchedule,
    last_run_at: Option<Timestamp>,
    now_utc: Timestamp,
) -> bool {
    let Some(last_run) = last_run_at else {
        return true;
    };
    let last_due = last_scheduled_at_or_before(schedule, now_utc);
    last_run < last_due
}
