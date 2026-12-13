//! Deterministic fallback generator.
//!
//! TODO(M1): align the scoring and levels with the app's `MockTradePlanGenerator.kt` so the
//! server plan and the app's offline plan agree. This version uses the same inputs: trend,
//! RSI, session structure and LTP against the pivot, with pivots for every level.

use crate::{
    domain::{
        plan::{
            DraftLeg, DraftPlan, DraftScenario, DraftStrategy, ExpiryType, MarketBias, OptionType, ScenarioType, Side,
            TriggerCondition,
        },
        request::{TradePlanRequest, Trend},
    },
    generator::PlanGenerator,
};

/// Spread width in strike steps (NIFTY: 4 × 50 = 200 points, as in the spec example).
const SPREAD_STEPS: i64 = 4;

#[derive(Debug, Default, Clone, Copy)]
pub struct RulePlanGenerator;

#[async_trait::async_trait]
impl PlanGenerator for RulePlanGenerator {
    fn name(&self) -> &'static str {
        "rules"
    }

    async fn generate(&self, req: &TradePlanRequest) -> anyhow::Result<DraftPlan> {
        Ok(build(req))
    }
}

pub fn build(req: &TradePlanRequest) -> DraftPlan {
    let p = req.pivot_levels;
    let ind = req.indicators;
    let st = req.structure;
    let ltp = req.last_traded_price;

    // Each signal votes +1 (bullish), −1 (bearish) or 0.
    let trend = match ind.trend {
        Trend::Uptrend => 1,
        Trend::Downtrend => -1,
        Trend::Sideways => 0,
    };
    let rsi = match ind.rsi14 {
        Some(r) if r >= 55.0 => 1,
        Some(r) if r <= 45.0 => -1,
        _ => 0,
    };
    let up = i32::from(st.higher_highs) + i32::from(st.higher_lows);
    let down = i32::from(st.lower_highs) + i32::from(st.lower_lows);
    let structure = (up - down).signum();
    let vs_pivot = if ltp > p.pivot {
        1
    } else if ltp < p.pivot {
        -1
    } else {
        0
    };
    let score = trend + rsi + structure + vs_pivot;

    let (bias, confidence) = match score {
        s if s >= 2 => (MarketBias::Bullish, 50 + 8 * i64::from(s)),
        s if s <= -2 => (MarketBias::Bearish, 50 + 8 * i64::from(-s)),
        _ => (MarketBias::Neutral, 45),
    };

    let spread = |ty: OptionType, sell_offset: i64| DraftStrategy {
        name: match ty {
            OptionType::Ce => "Bull Call Spread",
            OptionType::Pe => "Bear Put Spread",
        }
        .to_owned(),
        legs: vec![leg(Side::Buy, ty, 0), leg(Side::Sell, ty, sell_offset)],
    };

    let bullish = DraftScenario {
        kind: ScenarioType::Bullish,
        trigger_condition: TriggerCondition::SustainAbove,
        trigger_price: r2dp(p.r1),
        upper_bound: None,
        target1: Some(r2dp(p.r2)),
        target2: Some(r2dp(p.r2 + (p.r2 - p.r1))),
        stop_loss: Some(r2dp(p.pivot)),
        note: Some("Go long only on a sustained move above R1; stop below the pivot.".into()),
        strategy: Some(spread(OptionType::Ce, SPREAD_STEPS)),
    };
    let bearish = DraftScenario {
        kind: ScenarioType::Bearish,
        trigger_condition: TriggerCondition::SustainBelow,
        trigger_price: r2dp(p.s1),
        upper_bound: None,
        target1: Some(r2dp(p.s2)),
        target2: Some(r2dp(p.s2 - (p.s1 - p.s2))),
        stop_loss: Some(r2dp(p.pivot)),
        note: Some("Go short only on a sustained move below S1; stop above the pivot.".into()),
        strategy: Some(spread(OptionType::Pe, -SPREAD_STEPS)),
    };
    let no_trade = DraftScenario {
        kind: ScenarioType::NoTrade,
        trigger_condition: TriggerCondition::RangeBound,
        trigger_price: r2dp(p.s1),
        upper_bound: Some(r2dp(p.r1)),
        target1: None,
        target2: None,
        stop_loss: None,
        note: Some("Stay out while price chops between S1 and R1.".into()),
        strategy: None,
    };

    let mut rationale = Vec::new();
    if let (Some(e20), Some(e50)) = (ind.ema20, ind.ema50) {
        let rel = if e20 > e50 { "above" } else { "below" };
        let trend_word = match ind.trend {
            Trend::Uptrend => "up",
            Trend::Downtrend => "down",
            Trend::Sideways => "sideways",
        };
        rationale.push(format!(
            "EMA 20 ({e20:.0}) is {rel} EMA 50 ({e50:.0}); the daily trend is {trend_word}."
        ));
    }
    if let Some(r) = ind.rsi14 {
        rationale.push(format!("RSI 14 is {r:.0}."));
    }
    rationale.push(format!(
        "Last 4 sessions: {} higher highs, {} higher lows, {} lower highs, {} lower lows.",
        st.higher_highs, st.higher_lows, st.lower_highs, st.lower_lows
    ));
    rationale.push(format!(
        "LTP {ltp:.2} is {} the pivot {:.2}.",
        if ltp >= p.pivot { "above" } else { "below" },
        p.pivot
    ));

    DraftPlan {
        bias,
        confidence,
        scenarios: vec![bullish, bearish, no_trade],
        rationale,
    }
}

fn leg(side: Side, option_type: OptionType, atm_offset_steps: i64) -> DraftLeg {
    DraftLeg {
        side,
        option_type,
        atm_offset_steps,
        expiry_type: ExpiryType::Weekly,
        lots: 1,
    }
}

fn r2dp(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
