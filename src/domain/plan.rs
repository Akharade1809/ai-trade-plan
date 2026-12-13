//! Response types. serde attributes here ARE the contract with the app (spec §2.4): field
//! names and enum spellings must match `TradePlanResponseEntity.kt` exactly.
//!
//! Two shapes live here:
//! * `TradePlan` and friends: what the app receives (absolute strikes).
//! * `DraftPlan` and friends: what a generator produces (strikes as ATM offsets, raw ints).
//!   `PlanValidator` checks a draft and `StrikeResolver` turns it into a `TradePlan`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MarketBias {
    Bullish,
    Bearish,
    Neutral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScenarioType {
    Bullish,
    Bearish,
    NoTrade,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TriggerCondition {
    SustainAbove,
    SustainBelow,
    RangeBound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum OptionType {
    Ce,
    Pe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ExpiryType {
    #[default]
    Weekly,
    Monthly,
}

impl MarketBias {
    /// The scenario that must survive validation for this bias to stand.
    pub fn backing_scenario(self) -> Option<ScenarioType> {
        match self {
            Self::Bullish => Some(ScenarioType::Bullish),
            Self::Bearish => Some(ScenarioType::Bearish),
            Self::Neutral => None,
        }
    }
}

// ---------------------------------------------------------------- what the app receives

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Leg {
    pub side: Side,
    pub option_type: OptionType,
    pub strike: f64,
    pub expiry_type: ExpiryType,
    pub lots: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Strategy {
    pub name: String,
    pub legs: Vec<Leg>,
    // Phase 2 (option chain + margin API). Sent as null so the UI hides them.
    pub max_profit: Option<f64>,
    pub max_loss: Option<f64>,
    pub margin: Option<f64>,
}

/// Optional fields are omitted rather than sent as null, like the NO_TRADE example in §2.4.
/// `riskReward` is deliberately absent: the app always recomputes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scenario {
    #[serde(rename = "type")]
    pub kind: ScenarioType,
    pub trigger_condition: TriggerCondition,
    pub trigger_price: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_bound: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target1: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<Strategy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradePlan {
    pub plan_for_date: i64,
    pub bias: MarketBias,
    pub confidence: u8,
    pub scenarios: Vec<Scenario>,
    pub rationale: Vec<String>,
}

// ---------------------------------------------------------------- what a generator produces

/// Mirrors the LLM output schema (§6.2). Numbers stay wide (`i64`) so out-of-range
/// values reach the validator, which clamps or drops them, instead of failing to parse.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftLeg {
    pub side: Side,
    pub option_type: OptionType,
    pub atm_offset_steps: i64,
    #[serde(default)]
    pub expiry_type: ExpiryType,
    #[serde(default = "one")]
    pub lots: i64,
}

fn one() -> i64 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftStrategy {
    pub name: String,
    pub legs: Vec<DraftLeg>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftScenario {
    #[serde(rename = "type")]
    pub kind: ScenarioType,
    pub trigger_condition: TriggerCondition,
    pub trigger_price: f64,
    #[serde(default)]
    pub upper_bound: Option<f64>,
    #[serde(default)]
    pub target1: Option<f64>,
    #[serde(default)]
    pub target2: Option<f64>,
    #[serde(default)]
    pub stop_loss: Option<f64>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub strategy: Option<DraftStrategy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftPlan {
    pub bias: MarketBias,
    pub confidence: i64,
    pub scenarios: Vec<DraftScenario>,
    #[serde(default)]
    pub rationale: Vec<String>,
}
