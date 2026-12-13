//! System prompt and output schema for the LLM (spec §6.2, §6.3).
//!
//! The system prompt must stay byte-identical across requests so the prompt cache can serve
//! it; everything request-specific goes in the user message via `snapshot_message`.

use serde_json::json;

use crate::domain::request::TradePlanRequest;

pub const SYSTEM_PROMPT: &str = "\
You are a technical analyst for Indian index derivatives. You receive a JSON snapshot of one index:
the last 4 daily sessions (OHLC, oldest first), EMA 20/50, RSI 14, trend, classic pivot levels and
session structure. Produce a plan for the NEXT trading session.

Rules:
- Use only numbers present in the snapshot. Every trigger, target and stop-loss must be one of the
  provided levels (pivot, r1, r2, s1, s2, rangeHigh, rangeLow) or a value derived from them that you
  state in the note. Never invent prices.
- Always return exactly three scenarios: BULLISH (SUSTAIN_ABOVE), BEARISH (SUSTAIN_BELOW) and
  NO_TRADE (RANGE_BOUND, triggerPrice = lower bound, upperBound = upper bound, no strategy, null
  targets and stop).
- BULLISH: stopLoss < triggerPrice < target1 <= target2. BEARISH: stopLoss > triggerPrice > target1 >= target2.
- bias must follow the evidence; use NEUTRAL when signals conflict. confidence is 0-100 and should be
  below 60 when signals conflict.
- Directional scenarios carry one defined-risk option strategy (spreads only, no naked selling).
  Express strikes as atmOffsetSteps from the at-the-money strike (0 = ATM, +4 = four strikes above).
  Default to WEEKLY expiry and 1 lot.
- rationale: 3-5 short, factual bullets that cite the snapshot values. No predictions of certainty,
  no advice language (\"you should\"), no emojis.
- note: one sentence per scenario on how to act on it.";

/// The user message: the snapshot only (market data, no user identifiers).
pub fn snapshot_message(req: &TradePlanRequest) -> anyhow::Result<String> {
    Ok(format!("Snapshot:\n{}", serde_json::to_string(req)?))
}

/// JSON schema for `output_config.format`. Range checks (confidence 0–100, lots ≥ 1,
/// |offset| ≤ 10) live in `PlanValidator`: the structured-output grammar does not support
/// numeric constraints. 5 union-typed fields, well under the API's limit of 16.
pub fn plan_schema() -> serde_json::Value {
    let leg = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["side", "optionType", "atmOffsetSteps", "expiryType", "lots"],
        "properties": {
            "side": { "type": "string", "enum": ["BUY", "SELL"] },
            "optionType": { "type": "string", "enum": ["CE", "PE"] },
            "atmOffsetSteps": { "type": "integer" },
            "expiryType": { "type": "string", "enum": ["WEEKLY", "MONTHLY"] },
            "lots": { "type": "integer" }
        }
    });
    let strategy = json!({
        "type": ["object", "null"],
        "additionalProperties": false,
        "required": ["name", "legs"],
        "properties": {
            "name": { "type": "string" },
            "legs": { "type": "array", "items": leg }
        }
    });
    let scenario = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["type", "triggerCondition", "triggerPrice", "upperBound",
                     "target1", "target2", "stopLoss", "note", "strategy"],
        "properties": {
            "type": { "type": "string", "enum": ["BULLISH", "BEARISH", "NO_TRADE"] },
            "triggerCondition": { "type": "string", "enum": ["SUSTAIN_ABOVE", "SUSTAIN_BELOW", "RANGE_BOUND"] },
            "triggerPrice": { "type": "number" },
            "upperBound": { "type": ["number", "null"] },
            "target1": { "type": ["number", "null"] },
            "target2": { "type": ["number", "null"] },
            "stopLoss": { "type": ["number", "null"] },
            "note": { "type": "string" },
            "strategy": strategy
        }
    });
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["bias", "confidence", "scenarios", "rationale"],
        "properties": {
            "bias": { "type": "string", "enum": ["BULLISH", "BEARISH", "NEUTRAL"] },
            "confidence": { "type": "integer" },
            "rationale": { "type": "array", "items": { "type": "string" } },
            "scenarios": { "type": "array", "items": scenario }
        }
    })
}
