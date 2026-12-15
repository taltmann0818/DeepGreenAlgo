//! Exchange session calendar with America/New_York DST and early-close handling.
use crate::engine::{parse_date, weekday, R};
use chrono::{DateTime, Datelike, Duration, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const EST_OFFSET: i64 = -5 * 3600;
const EDT_OFFSET: i64 = -4 * 3600;
pub const REGULAR_OPEN_SECS: i64 = 9 * 3600 + 30 * 60;
pub const REGULAR_CLOSE_SECS: i64 = 16 * 3600;
pub const EARLY_CLOSE_SECS: i64 = 13 * 3600;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TradingSession {
    pub date: String,
    #[serde(default)]
    pub open_utc: Option<i64>,
    #[serde(default)]
    pub close_utc: Option<i64>,
    #[serde(default)]
    pub early_close: bool,
    #[serde(default)]
    pub closed: bool,
}

#[derive(Clone, Debug)]
pub struct SessionWindow {
    pub date: NaiveDate,
    pub open_utc: i64,
    pub close_utc: i64,
    pub early_close: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SessionCalendar {
    overrides: BTreeMap<NaiveDate, Option<SessionWindow>>,
    explicit_only: bool,
}

fn nth_weekday_of_month(year: i32, month: u32, target: Weekday, nth: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    let offset = (target.num_days_from_monday() + 7 - first.weekday().num_days_from_monday()) % 7;
    first + Duration::days(i64::from(offset) + 7 * i64::from(nth - 1))
}

fn last_weekday_of_month(year: i32, month: u32, target: Weekday) -> NaiveDate {
    let next_month = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1).unwrap()
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1).unwrap()
    };
    let last = next_month - Duration::days(1);
    let back = (last.weekday().num_days_from_monday() + 7 - target.num_days_from_monday()) % 7;
    last - Duration::days(i64::from(back))
}

fn easter_sunday(year: i32) -> NaiveDate {
    let a = year % 19;
    let b = year / 100;
    let c = year % 100;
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
    NaiveDate::from_ymd_opt(year, month as u32, day as u32).unwrap()
}

fn observed(d: NaiveDate) -> NaiveDate {
    match d.weekday() {
        Weekday::Sat => d - Duration::days(1),
        Weekday::Sun => d + Duration::days(1),
        _ => d,
    }
}

/// US Eastern Time (America/New_York) UTC offset in seconds (-18000 EST, -14400 EDT).
pub fn et_offset_secs(utc: i64) -> i64 {
    let Some(dt) = DateTime::from_timestamp(utc, 0) else {
        return EST_OFFSET;
    };
    let year = dt.year();
    if year < 2007 {
        return EST_OFFSET;
    }
    let dst_start_day = nth_weekday_of_month(year, 3, Weekday::Sun, 2);
    let dst_end_day = nth_weekday_of_month(year, 11, Weekday::Sun, 1);
    let dst_start_utc = dst_start_day.and_hms_opt(7, 0, 0).unwrap().and_utc().timestamp();
    let dst_end_utc = dst_end_day.and_hms_opt(6, 0, 0).unwrap().and_utc().timestamp();
    if utc >= dst_start_utc && utc < dst_end_utc {
        EDT_OFFSET
    } else {
        EST_OFFSET
    }
}

pub fn et_date(utc: i64) -> NaiveDate {
    let off = et_offset_secs(utc);
    DateTime::from_timestamp(utc + off, 0).unwrap().date_naive()
}

#[allow(dead_code)]
pub fn et_seconds_since_midnight(utc: i64) -> i64 {
    let off = et_offset_secs(utc);
    (utc + off).rem_euclid(86400)
}

pub fn utc_from_et(date: NaiveDate, secs_since_midnight: i64) -> i64 {
    let midnight_naive = date.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp() + secs_since_midnight;
    // Probe with EST first; if that lands inside EDT, shift using EDT.
    let probe = midnight_naive - EST_OFFSET;
    let off = et_offset_secs(probe);
    midnight_naive - off
}

pub fn is_nyse_holiday(d: NaiveDate) -> bool {
    let y = d.year();
    let jan1 = NaiveDate::from_ymd_opt(y, 1, 1).unwrap();
    // NYSE Rule 7.2 does not observe Saturday New Year's Day on Dec 31.
    let new_years = if jan1.weekday() == Weekday::Sun {
        Some(jan1 + Duration::days(1))
    } else if jan1.weekday() == Weekday::Sat {
        None
    } else {
        Some(jan1)
    };
    let mlk = nth_weekday_of_month(y, 1, Weekday::Mon, 3);
    let presidents = nth_weekday_of_month(y, 2, Weekday::Mon, 3);
    let good_friday = easter_sunday(y) - Duration::days(2);
    let memorial = last_weekday_of_month(y, 5, Weekday::Mon);
    let juneteenth = (y >= 2022).then(|| observed(NaiveDate::from_ymd_opt(y, 6, 19).unwrap()));
    let july4 = observed(NaiveDate::from_ymd_opt(y, 7, 4).unwrap());
    let labor = nth_weekday_of_month(y, 9, Weekday::Mon, 1);
    let thanksgiving = nth_weekday_of_month(y, 11, Weekday::Thu, 4);
    let christmas = observed(NaiveDate::from_ymd_opt(y, 12, 25).unwrap());

    new_years == Some(d)
        || d == mlk
        || d == presidents
        || d == good_friday
        || d == memorial
        || juneteenth == Some(d)
        || d == july4
        || d == labor
        || d == thanksgiving
        || d == christmas
}

pub fn is_standard_early_close(d: NaiveDate) -> bool {
    if !weekday(d) || is_nyse_holiday(d) {
        return false;
    }
    let y = d.year();
    let black_friday = nth_weekday_of_month(y, 11, Weekday::Thu, 4) + Duration::days(1);
    let july3 = NaiveDate::from_ymd_opt(y, 7, 3).unwrap();
    let dec24 = NaiveDate::from_ymd_opt(y, 12, 24).unwrap();
    d == black_friday || d == july3 || d == dec24
}

impl SessionCalendar {
    pub fn from_sessions(sessions: &[TradingSession], explicit_only: bool) -> R<Self> {
        let mut overrides = BTreeMap::new();
        for s in sessions {
            let date = parse_date(&s.date)?;
            if s.closed {
                overrides.insert(date, None);
                continue;
            }
            let open_utc = s
                .open_utc
                .unwrap_or_else(|| utc_from_et(date, REGULAR_OPEN_SECS));
            let close_utc = s.close_utc.unwrap_or_else(|| {
                utc_from_et(
                    date,
                    if s.early_close {
                        EARLY_CLOSE_SECS
                    } else {
                        REGULAR_CLOSE_SECS
                    },
                )
            });
            if close_utc <= open_utc {
                return Err(format!("Invalid session window for {}", s.date));
            }
            let early = s.early_close || (close_utc - open_utc) < (REGULAR_CLOSE_SECS - REGULAR_OPEN_SECS);
            overrides.insert(
                date,
                Some(SessionWindow {
                    date,
                    open_utc,
                    close_utc,
                    early_close: early,
                }),
            );
        }
        Ok(Self {
            overrides,
            explicit_only,
        })
    }

    pub fn session(&self, date: NaiveDate) -> Option<SessionWindow> {
        if let Some(ov) = self.overrides.get(&date) {
            return ov.clone();
        }
        if self.explicit_only || !weekday(date) || is_nyse_holiday(date) {
            return None;
        }
        let early = is_standard_early_close(date);
        Some(SessionWindow {
            date,
            open_utc: utc_from_et(date, REGULAR_OPEN_SECS),
            close_utc: utc_from_et(
                date,
                if early {
                    EARLY_CLOSE_SECS
                } else {
                    REGULAR_CLOSE_SECS
                },
            ),
            early_close: early,
        })
    }

    pub fn is_trading_day(&self, date: NaiveDate) -> bool {
        self.session(date).is_some()
    }

    #[allow(dead_code)]
    pub fn is_open(&self, utc: i64) -> bool {
        let d = et_date(utc);
        self.session(d)
            .is_some_and(|w| utc >= w.open_utc && utc <= w.close_utc)
    }

    pub fn nth_trading_day_after(&self, start_date: NaiveDate, n: usize) -> Option<SessionWindow> {
        if n == 0 {
            return self.session(start_date);
        }
        let mut count = 0usize;
        let mut cursor = start_date;
        for _ in 0..3660 {
            cursor += Duration::days(1);
            if let Some(win) = self.session(cursor) {
                count += 1;
                if count == n {
                    return Some(win);
                }
            }
        }
        None
    }

    /// Compute the target exit UTC timestamp `hold_sessions` trading days after entry fill.
    /// Matches Section 7: targets original UTC time-of-day on the N-th trading session,
    /// capped by early session close (never after `close_utc`), and reports any DST shift
    /// or early-close adjustment.
    pub fn target_exit(&self, entry_fill_utc: i64, hold_sessions: usize) -> Option<TargetExit> {
        let entry_date = et_date(entry_fill_utc);
        let win = self.nth_trading_day_after(entry_date, hold_sessions)?;
        let entry_utc_tod = entry_fill_utc.rem_euclid(86400);
        let day_midnight_utc = win.date.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp();
        let raw_target_utc = day_midnight_utc + entry_utc_tod;
        let dst_shift_secs = et_offset_secs(raw_target_utc) - et_offset_secs(entry_fill_utc);
        let mut target_utc = raw_target_utc.max(win.open_utc);
        let mut early_close_adjusted = false;
        if target_utc > win.close_utc {
            target_utc = win.close_utc;
            early_close_adjusted = win.early_close;
        }
        Some(TargetExit {
            target_utc,
            exit_date: win.date,
            early_close_adjusted,
            dst_shift_secs,
        })
    }
}

#[derive(Clone, Debug)]
pub struct TargetExit {
    pub target_utc: i64,
    pub exit_date: NaiveDate,
    pub early_close_adjusted: bool,
    pub dst_shift_secs: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_ny_dst_transitions_and_holidays() {
        // 2026 DST starts March 8, 2026 at 07:00 UTC (02:00 EST -> 03:00 EDT)
        let before = NaiveDate::from_ymd_opt(2026, 3, 6).unwrap();
        let after = NaiveDate::from_ymd_opt(2026, 3, 9).unwrap();
        assert_eq!(et_offset_secs(utc_from_et(before, REGULAR_OPEN_SECS)), EST_OFFSET);
        assert_eq!(et_offset_secs(utc_from_et(after, REGULAR_OPEN_SECS)), EDT_OFFSET);
        assert_eq!(utc_from_et(before, REGULAR_OPEN_SECS) - before.and_hms_opt(14, 30, 0).unwrap().and_utc().timestamp(), 0);
        assert_eq!(utc_from_et(after, REGULAR_OPEN_SECS) - after.and_hms_opt(13, 30, 0).unwrap().and_utc().timestamp(), 0);

        // 2026 Good Friday is April 3, Thanksgiving is Nov 26, Black Friday is Nov 27 (early close)
        let cal = SessionCalendar::default();
        assert!(!cal.is_trading_day(NaiveDate::from_ymd_opt(2026, 4, 3).unwrap()));
        assert!(!cal.is_trading_day(NaiveDate::from_ymd_opt(2026, 11, 26).unwrap()));
        let bf = cal.session(NaiveDate::from_ymd_opt(2026, 11, 27).unwrap()).unwrap();
        assert!(bf.early_close);
        assert_eq!(bf.close_utc, utc_from_et(bf.date, EARLY_CLOSE_SECS));
    }

    #[test]
    fn target_exit_handles_early_close_and_dst_shift() {
        let cal = SessionCalendar::default();
        // Enter Tuesday 2026-11-24 at 15:30 ET (20:30 UTC).
        // +1: Wed 11-25, Thu 11-26 is Thanksgiving (closed), +2: Fri 11-27 (early close 13:00 ET = 18:00 UTC), +3: Mon 11-30
        let entry = utc_from_et(NaiveDate::from_ymd_opt(2026, 11, 24).unwrap(), 15 * 3600 + 30 * 60);
        let t2 = cal.target_exit(entry, 2).unwrap();
        assert_eq!(t2.exit_date, NaiveDate::from_ymd_opt(2026, 11, 27).unwrap());
        assert!(t2.early_close_adjusted);
        assert_eq!(t2.target_utc, utc_from_et(t2.exit_date, EARLY_CLOSE_SECS));

        // Across March 2026 DST spring-forward: Wed Mar 4 10:15 EST -> +3 is Mon Mar 9 EDT
        let mar_entry = utc_from_et(NaiveDate::from_ymd_opt(2026, 3, 4).unwrap(), 10 * 3600 + 15 * 60);
        let t3 = cal.target_exit(mar_entry, 3).unwrap();
        assert_eq!(t3.exit_date, NaiveDate::from_ymd_opt(2026, 3, 9).unwrap());
        assert_eq!(t3.dst_shift_secs, 3600);
    }
}
