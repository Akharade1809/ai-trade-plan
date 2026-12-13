//! NSE trading calendar in IST (spec §8).

use std::{collections::HashSet, time::Duration};

use chrono::{Datelike, NaiveDate, NaiveTime, TimeZone, Weekday};
use chrono_tz::Asia::Kolkata;

pub trait TradingCalendar: Send + Sync {
    /// IST midnight (epoch ms) of the first trading day after the session at `session_ms`.
    fn next_trading_day(&self, session_ms: i64) -> i64;
    /// Time from `now_ms` until pre-open (09:15 IST) on the day at `plan_for_ms`. Zero if past.
    fn ttl_until_open(&self, plan_for_ms: i64, now_ms: i64) -> Duration;
}

pub struct NseCalendar {
    holidays: HashSet<NaiveDate>,
}

impl NseCalendar {
    pub fn new(holidays: impl IntoIterator<Item = NaiveDate>) -> Self {
        let holidays: HashSet<_> = holidays.into_iter().collect();
        let today = chrono::Utc::now().with_timezone(&Kolkata).date_naive();
        if !holidays.iter().any(|d| d.year() == today.year() + 1) && today.month() == 12 {
            tracing::warn!(
                next_year = today.year() + 1,
                "no NSE holidays configured for next year; planForDate may land on a holiday"
            );
        }
        Self { holidays }
    }

    pub fn is_trading_day(&self, d: NaiveDate) -> bool {
        !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) && !self.holidays.contains(&d)
    }

    fn ist_date(ms: i64) -> NaiveDate {
        Kolkata
            .timestamp_millis_opt(ms)
            .single()
            .map(|dt| dt.date_naive())
            .unwrap_or_default()
    }

    fn ist_ms(d: NaiveDate, t: NaiveTime) -> i64 {
        Kolkata
            .from_local_datetime(&d.and_time(t))
            .single()
            .map(|dt| dt.timestamp_millis())
            .unwrap_or_default()
    }
}

impl TradingCalendar for NseCalendar {
    fn next_trading_day(&self, session_ms: i64) -> i64 {
        let mut d = Self::ist_date(session_ms);
        // Bounded: no exchange closes for 30 days straight.
        for _ in 0..30 {
            d = d.succ_opt().unwrap_or(d);
            if self.is_trading_day(d) {
                break;
            }
        }
        Self::ist_ms(d, NaiveTime::MIN)
    }

    fn ttl_until_open(&self, plan_for_ms: i64, now_ms: i64) -> Duration {
        let open = Self::ist_ms(
            Self::ist_date(plan_for_ms),
            NaiveTime::from_hms_opt(9, 15, 0).unwrap_or(NaiveTime::MIN),
        );
        Duration::from_millis(u64::try_from(open - now_ms).unwrap_or(0))
    }
}
