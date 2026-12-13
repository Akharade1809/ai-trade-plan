//! Server-side mirror of the app's `TradePlanValidator.kt` (spec §7), plus the extra
//! guardrails the server can afford (level band, strategy shape). Bad plans are fixed or
//! dropped here, so nothing invalid is ever cached.

use std::collections::HashSet;

use crate::{
    config::PlanSettings,
    domain::{
        plan::{
            DraftLeg, DraftPlan, DraftScenario, DraftStrategy, MarketBias, OptionType, ScenarioType, Side,
            TriggerCondition,
        },
        request::TradePlanRequest,
    },
    AppError,
};

const MAX_RATIONALE: usize = 5;
const MAX_TEXT_CHARS: usize = 280;

/// Why something was dropped. Becomes the `reason` label on `atp_validation_dropped_total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    BullishInconsistent,
    BearishInconsistent,
    NoTradeInconsistent,
    WrongTriggerCondition,
    LevelOutOfBand,
    DuplicateScenario,
    LegOffsetOutOfRange,
    StrategyEmpty,
    StrategyUnbounded,
    StrategyWrongDirection,
}

impl DropReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BullishInconsistent => "bullish_inconsistent",
            Self::BearishInconsistent => "bearish_inconsistent",
            Self::NoTradeInconsistent => "no_trade_inconsistent",
            Self::WrongTriggerCondition => "wrong_trigger_condition",
            Self::LevelOutOfBand => "level_out_of_band",
            Self::DuplicateScenario => "duplicate_scenario",
            Self::LegOffsetOutOfRange => "leg_offset_out_of_range",
            Self::StrategyEmpty => "strategy_empty",
            Self::StrategyUnbounded => "strategy_unbounded",
            Self::StrategyWrongDirection => "strategy_wrong_direction",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlanValidator {
    level_band_pct: f64,
    max_offset_steps: i64,
    max_lots: i64,
}

impl PlanValidator {
    pub fn new(settings: &PlanSettings) -> Self {
        Self {
            level_band_pct: settings.level_band_pct,
            max_offset_steps: i64::from(settings.max_offset_steps),
            max_lots: i64::from(settings.max_lots.max(1)),
        }
    }

    /// Returns the cleaned plan and what was dropped, or `NoValidPlan` if nothing survives.
    pub fn validate(
        &self,
        mut plan: DraftPlan,
        req: &TradePlanRequest,
    ) -> Result<(DraftPlan, Vec<DropReason>), AppError> {
        let mut dropped = Vec::new();
        let mut seen = HashSet::new();
        let ltp = req.last_traded_price;

        let scenarios = std::mem::take(&mut plan.scenarios);
        for mut s in scenarios {
            if !seen.insert(s.kind) {
                dropped.push(DropReason::DuplicateScenario);
                continue;
            }
            if let Err(reason) = self.check_levels(&mut s, ltp) {
                dropped.push(reason);
                seen.remove(&s.kind);
                continue;
            }
            self.check_strategy(&mut s, &mut dropped);
            s.note = s.note.map(|n| clip(n.trim())).filter(|n| !n.is_empty());
            plan.scenarios.push(s);
        }

        // Rule 5: clamp confidence.
        plan.confidence = plan.confidence.clamp(0, 100);

        // Rule 7: bias must be backed by a surviving scenario.
        if let Some(needed) = plan.bias.backing_scenario() {
            if !plan.scenarios.iter().any(|s| s.kind == needed) {
                plan.bias = MarketBias::Neutral;
            }
        }

        plan.rationale = std::mem::take(&mut plan.rationale)
            .into_iter()
            .map(|r| clip(r.trim()))
            .filter(|r| !r.is_empty())
            .take(MAX_RATIONALE)
            .collect();

        // Rule 8.
        if plan.scenarios.is_empty() {
            return Err(AppError::NoValidPlan);
        }
        Ok((plan, dropped))
    }

    /// Rules 1–4: price-level consistency for each scenario type.
    fn check_levels(&self, s: &mut DraftScenario, ltp: f64) -> Result<(), DropReason> {
        let in_band = |v: f64| v.is_finite() && ((v - ltp).abs() / ltp) * 100.0 <= self.level_band_pct;
        let t = s.trigger_price;

        match s.kind {
            ScenarioType::Bullish => {
                if s.trigger_condition != TriggerCondition::SustainAbove {
                    return Err(DropReason::WrongTriggerCondition);
                }
                let (Some(sl), Some(t1)) = (s.stop_loss, s.target1) else {
                    return Err(DropReason::BullishInconsistent);
                };
                if !(sl < t && t < t1) {
                    return Err(DropReason::BullishInconsistent);
                }
                // target2 is optional; an inconsistent one is removed, not fatal.
                if s.target2.is_some_and(|t2| t2 < t1) {
                    s.target2 = None;
                }
                s.upper_bound = None;
            }
            ScenarioType::Bearish => {
                if s.trigger_condition != TriggerCondition::SustainBelow {
                    return Err(DropReason::WrongTriggerCondition);
                }
                let (Some(sl), Some(t1)) = (s.stop_loss, s.target1) else {
                    return Err(DropReason::BearishInconsistent);
                };
                if !(sl > t && t > t1) {
                    return Err(DropReason::BearishInconsistent);
                }
                if s.target2.is_some_and(|t2| t2 > t1) {
                    s.target2 = None;
                }
                s.upper_bound = None;
            }
            ScenarioType::NoTrade => {
                if s.trigger_condition != TriggerCondition::RangeBound {
                    return Err(DropReason::WrongTriggerCondition);
                }
                let Some(upper) = s.upper_bound else {
                    return Err(DropReason::NoTradeInconsistent);
                };
                if upper < t {
                    return Err(DropReason::NoTradeInconsistent);
                }
                // A no-trade zone carries no trade.
                s.target1 = None;
                s.target2 = None;
                s.stop_loss = None;
                s.strategy = None;
            }
        }

        let levels = [Some(t), s.upper_bound, s.target1, s.target2, s.stop_loss];
        if levels.into_iter().flatten().all(in_band) {
            Ok(())
        } else {
            Err(DropReason::LevelOutOfBand)
        }
    }

    /// Rules 5–6 for strategies. A bad strategy is removed; the scenario itself stays.
    fn check_strategy(&self, s: &mut DraftScenario, dropped: &mut Vec<DropReason>) {
        let Some(mut strategy) = s.strategy.take() else { return };

        let before = strategy.legs.len();
        strategy
            .legs
            .retain(|l| l.atm_offset_steps.abs() <= self.max_offset_steps);
        dropped.extend(std::iter::repeat_n(
            DropReason::LegOffsetOutOfRange,
            before - strategy.legs.len(),
        ));
        for leg in &mut strategy.legs {
            leg.lots = leg.lots.clamp(1, self.max_lots);
        }
        strategy.name = clip(strategy.name.trim());

        if strategy.legs.is_empty() {
            dropped.push(DropReason::StrategyEmpty);
            return;
        }
        if !is_defined_risk(&strategy.legs) {
            dropped.push(DropReason::StrategyUnbounded);
            return;
        }
        if !direction_matches(s.kind, &strategy) {
            dropped.push(DropReason::StrategyWrongDirection);
            return;
        }
        s.strategy = Some(strategy);
    }
}

/// Signed lots: +lots for BUY, −lots for SELL.
fn signed(leg: &DraftLeg) -> i64 {
    match leg.side {
        Side::Buy => leg.lots,
        Side::Sell => -leg.lots,
    }
}

/// Expiry payoff (intrinsic only) at price `x`, measured in strike steps from ATM.
fn payoff(legs: &[DraftLeg], x: i64) -> i64 {
    legs.iter()
        .map(|l| {
            let k = l.atm_offset_steps;
            let intrinsic = match l.option_type {
                OptionType::Ce => (x - k).max(0),
                OptionType::Pe => (k - x).max(0),
            };
            signed(l) * intrinsic
        })
        .sum()
}

/// "Spreads only, no naked selling": the loss must stay bounded as price runs either way.
/// Above every strike only calls matter; below every strike only puts do.
fn is_defined_risk(legs: &[DraftLeg]) -> bool {
    let net = |ty: OptionType| legs.iter().filter(|l| l.option_type == ty).map(signed).sum::<i64>();
    net(OptionType::Ce) >= 0 && net(OptionType::Pe) >= 0
}

/// Rule 6, made precise: compare the payoff just above the highest strike with the payoff
/// just below the lowest. A bull call spread (buy 0, sell +4) pays more up than down, so it
/// is bullish even though it is "net zero" calls by count.
fn direction_matches(kind: ScenarioType, strategy: &DraftStrategy) -> bool {
    let strikes = strategy.legs.iter().map(|l| l.atm_offset_steps);
    let (Some(lo), Some(hi)) = (strikes.clone().min(), strikes.max()) else {
        return false;
    };
    let up = payoff(&strategy.legs, hi + 1);
    let down = payoff(&strategy.legs, lo - 1);
    match kind {
        ScenarioType::Bullish => up > down,
        ScenarioType::Bearish => down > up,
        ScenarioType::NoTrade => false,
    }
}

fn clip(s: &str) -> String {
    s.chars().take(MAX_TEXT_CHARS).collect()
}
