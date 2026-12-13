//! LLM-backed generator. Depends on the small `LlmClient` trait, so tests can fake the model
//! and another provider can be swapped in without touching this file.

use std::sync::Arc;

use anyhow::Context;
use serde_json::Value;

use crate::{
    domain::{plan::DraftPlan, request::TradePlanRequest},
    generator::{prompt, PlanGenerator},
};

#[async_trait::async_trait]
pub trait LlmClient: Send + Sync {
    /// Sends one request and returns the parsed JSON that matches `schema`.
    async fn complete_json(&self, system: &str, user: &str, schema: &Value) -> anyhow::Result<Value>;
}

pub struct LlmPlanGenerator {
    client: Arc<dyn LlmClient>,
    schema: Value,
}

impl LlmPlanGenerator {
    pub fn new(client: Arc<dyn LlmClient>) -> Self {
        Self {
            client,
            schema: prompt::plan_schema(),
        }
    }
}

#[async_trait::async_trait]
impl PlanGenerator for LlmPlanGenerator {
    fn name(&self) -> &'static str {
        "llm"
    }

    async fn generate(&self, req: &TradePlanRequest) -> anyhow::Result<DraftPlan> {
        let user = prompt::snapshot_message(req)?;
        let mut json = self
            .client
            .complete_json(prompt::SYSTEM_PROMPT, &user, &self.schema)
            .await?;
        normalize_enums(&mut json);
        serde_json::from_value(json).context("LLM output does not match DraftPlan")
    }
}

/// Structured outputs don't guarantee the casing of enum values, so compare them
/// case-insensitively by upper-casing every enum field before parsing.
pub fn normalize_enums(v: &mut Value) {
    const ENUM_KEYS: [&str; 6] = ["bias", "type", "triggerCondition", "side", "optionType", "expiryType"];
    match v {
        Value::Object(map) => {
            for (k, child) in map.iter_mut() {
                match child {
                    Value::String(s) if ENUM_KEYS.contains(&k.as_str()) => *s = s.trim().to_uppercase(),
                    _ => normalize_enums(child),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalize_enums),
        _ => {}
    }
}
