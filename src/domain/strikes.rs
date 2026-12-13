//! Turns ATM offsets into absolute strikes (spec §6.5). The LLM never picks a strike itself,
//! which removes hallucinated or non-existent strikes.
//!
//! Phase 2: replace the hard-coded steps with the instrument master / option chain.

use crate::domain::{
    plan::{DraftPlan, Leg, Scenario, Strategy, TradePlan},
    request::TradePlanRequest,
};

pub fn strike_step(instrument_key: &str) -> f64 {
    let name = instrument_key.split('|').nth(1).unwrap_or_default().to_uppercase();
    if name.contains("BANK") || name.contains("SENSEX") || name.contains("BANKEX") {
        100.0
    } else if name.contains("MIDCAP") || name.contains("MID SELECT") {
        25.0
    } else {
        50.0
    }
}

pub fn atm(ltp: f64, step: f64) -> f64 {
    (ltp / step).round() * step
}

#[derive(Debug, Clone, Copy, Default)]
pub struct StrikeResolver;

impl StrikeResolver {
    /// Converts a validated draft into the app's `TradePlan`. Call after `PlanValidator`,
    /// which has already clamped lots and confidence into range.
    pub fn resolve(&self, draft: DraftPlan, req: &TradePlanRequest, plan_for_date: i64) -> TradePlan {
        let step = strike_step(&req.instrument_key);
        let atm = atm(req.last_traded_price, step);

        let scenarios = draft
            .scenarios
            .into_iter()
            .map(|s| Scenario {
                kind: s.kind,
                trigger_condition: s.trigger_condition,
                trigger_price: s.trigger_price,
                upper_bound: s.upper_bound,
                target1: s.target1,
                target2: s.target2,
                stop_loss: s.stop_loss,
                note: s.note,
                strategy: s.strategy.map(|st| Strategy {
                    name: st.name,
                    legs: st
                        .legs
                        .into_iter()
                        .map(|l| Leg {
                            side: l.side,
                            option_type: l.option_type,
                            strike: atm + l.atm_offset_steps as f64 * step,
                            expiry_type: l.expiry_type,
                            lots: u32::try_from(l.lots).unwrap_or(1),
                        })
                        .collect(),
                    max_profit: None,
                    max_loss: None,
                    margin: None,
                }),
            })
            .collect();

        TradePlan {
            plan_for_date,
            bias: draft.bias,
            confidence: u8::try_from(draft.confidence.clamp(0, 100)).unwrap_or(0),
            scenarios,
            rationale: draft.rationale,
        }
    }
}
