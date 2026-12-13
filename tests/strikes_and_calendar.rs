mod common;

use std::time::Duration;

use ai_trade_plan::{
    domain::{
        plan::ScenarioType,
        strikes::{atm, strike_step, StrikeResolver},
    },
    infra::calendar::{NseCalendar, TradingCalendar},
};

#[test]
fn strike_steps_and_atm() {
    assert_eq!(strike_step("NSE_INDEX|Nifty 50"), 50.0);
    assert_eq!(strike_step("NSE_INDEX|Nifty Bank"), 100.0);
    assert_eq!(strike_step("BSE_INDEX|SENSEX"), 100.0);
    assert_eq!(strike_step("NSE_INDEX|NIFTY MID SELECT"), 25.0);
    assert_eq!(atm(25320.61, 50.0), 25300.0);
}

#[test]
fn resolver_turns_offsets_into_strikes() {
    let req = common::nifty_request();
    let plan = StrikeResolver.resolve(common::good_draft(), &req, 0);
    let bull = plan.scenarios.iter().find(|s| s.kind == ScenarioType::Bullish).unwrap();
    let strikes: Vec<f64> = bull.strategy.as_ref().unwrap().legs.iter().map(|l| l.strike).collect();
    assert_eq!(strikes, vec![25300.0, 25500.0]); // ATM, +4 steps
    let bear = plan.scenarios.iter().find(|s| s.kind == ScenarioType::Bearish).unwrap();
    let strikes: Vec<f64> = bear.strategy.as_ref().unwrap().legs.iter().map(|l| l.strike).collect();
    assert_eq!(strikes, vec![25300.0, 25100.0]);
}

fn cal() -> NseCalendar {
    NseCalendar::new(["2026-12-25".parse().unwrap()])
}

#[test]
fn next_trading_day_matches_spec_example() {
    // Last session Wed 2 Dec 2026 → plan for Thu 3 Dec (the planForDate in §2.4).
    assert_eq!(cal().next_trading_day(1_796_149_800_000), 1_796_236_200_000);
}

#[test]
fn next_trading_day_skips_weekend_and_holidays() {
    let ist_midnight = |d: &str| {
        let date: chrono::NaiveDate = d.parse().unwrap();
        date.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis() - 19_800_000
    };
    // Friday → Monday.
    assert_eq!(
        cal().next_trading_day(ist_midnight("2026-12-04")),
        ist_midnight("2026-12-07")
    );
    // Thu 24 Dec → Mon 28 Dec (25th is a holiday, then the weekend).
    assert_eq!(
        cal().next_trading_day(ist_midnight("2026-12-24")),
        ist_midnight("2026-12-28")
    );
}

#[test]
fn ttl_runs_until_pre_open_on_plan_day() {
    let plan_for = 1_796_236_200_000; // Thu 3 Dec 00:00 IST
    let now = plan_for - 6 * 3_600_000; // Wed 18:00 IST
    assert_eq!(
        cal().ttl_until_open(plan_for, now),
        Duration::from_secs((6 * 60 + 9 * 60 + 15) * 60)
    );
    assert_eq!(
        cal().ttl_until_open(plan_for, plan_for + 10 * 3_600_000),
        Duration::ZERO
    );
}
