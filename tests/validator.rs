//! One test per validator rule (spec §7).

mod common;

use ai_trade_plan::{
    domain::{
        plan::{DraftLeg, DraftScenario, ExpiryType, MarketBias, OptionType, ScenarioType, Side},
        validator::DropReason,
    },
    AppError,
};

fn scenario(plan: &mut ai_trade_plan::domain::plan::DraftPlan, kind: ScenarioType) -> &mut DraftScenario {
    plan.scenarios.iter_mut().find(|s| s.kind == kind).unwrap()
}

fn leg(side: Side, option_type: OptionType, off: i64, lots: i64) -> DraftLeg {
    DraftLeg {
        side,
        option_type,
        atm_offset_steps: off,
        expiry_type: ExpiryType::Weekly,
        lots,
    }
}

#[test]
fn good_plan_passes_untouched() {
    let req = common::nifty_request();
    let (plan, dropped) = common::validator().validate(common::good_draft(), &req).unwrap();
    assert!(dropped.is_empty(), "{dropped:?}");
    assert_eq!(plan.scenarios.len(), 3);
    assert_eq!(plan.bias, MarketBias::Bullish);
}

#[test]
fn rule1_bullish_dropped_when_stop_not_below_trigger_or_target_not_above() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    let s = scenario(&mut d, ScenarioType::Bullish);
    s.stop_loss = Some(s.trigger_price + 1.0);
    let (plan, dropped) = common::validator().validate(d, &req).unwrap();
    assert!(dropped.contains(&DropReason::BullishInconsistent));
    assert!(plan.scenarios.iter().all(|s| s.kind != ScenarioType::Bullish));

    let mut d = common::good_draft();
    let s = scenario(&mut d, ScenarioType::Bullish);
    s.target1 = Some(s.trigger_price);
    let (_, dropped) = common::validator().validate(d, &req).unwrap();
    assert!(dropped.contains(&DropReason::BullishInconsistent));
}

#[test]
fn rule2_bearish_dropped_when_inconsistent() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    let s = scenario(&mut d, ScenarioType::Bearish);
    s.target1 = Some(s.trigger_price + 10.0);
    let (plan, dropped) = common::validator().validate(d, &req).unwrap();
    assert!(dropped.contains(&DropReason::BearishInconsistent));
    assert!(plan.scenarios.iter().all(|s| s.kind != ScenarioType::Bearish));
}

#[test]
fn rule3_no_trade_dropped_when_upper_below_lower() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    let s = scenario(&mut d, ScenarioType::NoTrade);
    s.upper_bound = Some(s.trigger_price - 1.0);
    let (_, dropped) = common::validator().validate(d, &req).unwrap();
    assert!(dropped.contains(&DropReason::NoTradeInconsistent));
}

#[test]
fn rule4_levels_outside_band_are_dropped() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    scenario(&mut d, ScenarioType::Bullish).target2 = Some(req.last_traded_price * 1.05);
    let (_, dropped) = common::validator().validate(d, &req).unwrap();
    assert!(dropped.contains(&DropReason::LevelOutOfBand));
}

#[test]
fn rule5_clamps_confidence_and_lots_and_drops_far_legs() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    d.confidence = 250;
    let st = scenario(&mut d, ScenarioType::Bullish).strategy.as_mut().unwrap();
    st.legs = vec![
        leg(Side::Buy, OptionType::Ce, 0, 50),
        leg(Side::Sell, OptionType::Ce, 4, 50),
        leg(Side::Buy, OptionType::Ce, 11, 1),
    ];
    let (plan, dropped) = common::validator().validate(d, &req).unwrap();
    assert_eq!(plan.confidence, 100);
    assert!(dropped.contains(&DropReason::LegOffsetOutOfRange));
    let legs = &plan
        .scenarios
        .iter()
        .find(|s| s.kind == ScenarioType::Bullish)
        .unwrap()
        .strategy
        .as_ref()
        .unwrap()
        .legs;
    assert_eq!(legs.len(), 2);
    assert!(legs.iter().all(|l| l.lots == 10));

    let mut d = common::good_draft();
    d.confidence = -5;
    scenario(&mut d, ScenarioType::Bullish).strategy.as_mut().unwrap().legs[0].lots = 0;
    let (plan, _) = common::validator().validate(d, &req).unwrap();
    assert_eq!(plan.confidence, 0);
    assert_eq!(plan.scenarios[0].strategy.as_ref().unwrap().legs[0].lots, 1);
}

#[test]
fn rule5_strategy_with_no_legs_left_is_dropped_but_scenario_stays() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    scenario(&mut d, ScenarioType::Bullish).strategy.as_mut().unwrap().legs =
        vec![leg(Side::Buy, OptionType::Ce, 20, 1)];
    let (plan, dropped) = common::validator().validate(d, &req).unwrap();
    assert!(dropped.contains(&DropReason::StrategyEmpty));
    let bull = plan.scenarios.iter().find(|s| s.kind == ScenarioType::Bullish).unwrap();
    assert!(bull.strategy.is_none());
}

#[test]
fn rule6_wrong_direction_strategy_is_dropped() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    // A bear put spread on the bullish scenario.
    scenario(&mut d, ScenarioType::Bullish).strategy.as_mut().unwrap().legs = vec![
        leg(Side::Buy, OptionType::Pe, 0, 1),
        leg(Side::Sell, OptionType::Pe, -4, 1),
    ];
    let (_, dropped) = common::validator().validate(d, &req).unwrap();
    assert!(dropped.contains(&DropReason::StrategyWrongDirection));
}

#[test]
fn rule6_bull_put_spread_counts_as_bullish() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    // Sell the higher put, buy the lower: net-short puts, a bullish credit spread.
    scenario(&mut d, ScenarioType::Bullish).strategy.as_mut().unwrap().legs = vec![
        leg(Side::Sell, OptionType::Pe, 0, 1),
        leg(Side::Buy, OptionType::Pe, -4, 1),
    ];
    let (_, dropped) = common::validator().validate(d, &req).unwrap();
    assert!(dropped.is_empty(), "{dropped:?}");
}

#[test]
fn naked_short_is_rejected() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    scenario(&mut d, ScenarioType::Bearish).strategy.as_mut().unwrap().legs =
        vec![leg(Side::Sell, OptionType::Ce, 0, 1)];
    let (_, dropped) = common::validator().validate(d, &req).unwrap();
    assert!(dropped.contains(&DropReason::StrategyUnbounded));
}

#[test]
fn rule7_bias_downgraded_when_its_scenario_is_dropped() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    assert_eq!(d.bias, MarketBias::Bullish);
    scenario(&mut d, ScenarioType::Bullish).target1 = None;
    let (plan, _) = common::validator().validate(d, &req).unwrap();
    assert_eq!(plan.bias, MarketBias::Neutral);
}

#[test]
fn rule8_no_scenarios_left_is_no_valid_plan() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    for s in &mut d.scenarios {
        s.trigger_price = 1.0;
    }
    assert!(matches!(
        common::validator().validate(d, &req),
        Err(AppError::NoValidPlan)
    ));
}

#[test]
fn duplicate_scenarios_keep_the_first() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    let dup = d.scenarios[0].clone();
    d.scenarios.push(dup);
    let (plan, dropped) = common::validator().validate(d, &req).unwrap();
    assert_eq!(plan.scenarios.len(), 3);
    assert!(dropped.contains(&DropReason::DuplicateScenario));
}

#[test]
fn no_trade_is_stripped_of_targets_and_strategy() {
    let req = common::nifty_request();
    let mut d = common::good_draft();
    let s = scenario(&mut d, ScenarioType::NoTrade);
    s.target1 = Some(req.last_traded_price);
    s.strategy = common::good_draft().scenarios[0].strategy.clone();
    let (plan, _) = common::validator().validate(d, &req).unwrap();
    let nt = plan.scenarios.iter().find(|s| s.kind == ScenarioType::NoTrade).unwrap();
    assert!(nt.target1.is_none() && nt.strategy.is_none());
}
