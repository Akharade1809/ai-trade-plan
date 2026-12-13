//! Plan generators. Each produces a `DraftPlan` (strikes as ATM offsets); the service
//! validates and resolves it. New generators (another model, a quant model) plug in here.

pub mod llm;
pub mod prompt;
pub mod rules;

use crate::domain::{plan::DraftPlan, request::TradePlanRequest};

#[async_trait::async_trait]
pub trait PlanGenerator: Send + Sync {
    /// Short name for logs and metrics, e.g. "llm" or "rules".
    fn name(&self) -> &'static str;

    async fn generate(&self, req: &TradePlanRequest) -> anyhow::Result<DraftPlan>;
}
