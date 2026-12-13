#![allow(dead_code)]

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use ai_trade_plan::{
    config::PlanSettings,
    domain::{plan::DraftPlan, request::TradePlanRequest, validator::PlanValidator},
    generator::{rules, PlanGenerator},
    infra::{cache::MokaPlanCache, calendar::NseCalendar},
    service::TradePlanService,
};

pub fn plan_settings() -> PlanSettings {
    PlanSettings {
        rule_fallback: true,
        pivot_tolerance: 0.5,
        level_band_pct: 3.0,
        max_offset_steps: 10,
        max_lots: 10,
    }
}

/// The §2.2 request with R2 corrected to the classic-pivot value (25415.57).
pub fn nifty_request() -> TradePlanRequest {
    serde_json::from_str(include_str!("../../fixtures/nifty_request.json")).unwrap()
}

pub fn spec_request() -> TradePlanRequest {
    serde_json::from_str(include_str!("../../fixtures/spec_request.json")).unwrap()
}

/// A known-good draft: the rule plan for the NIFTY fixture.
pub fn good_draft() -> DraftPlan {
    rules::build(&nifty_request())
}

pub fn validator() -> PlanValidator {
    PlanValidator::new(&plan_settings())
}

/// Fake generator: returns a fixed draft (or an error) and counts calls.
pub struct FakeGenerator {
    pub name: &'static str,
    pub result: Result<DraftPlan, String>,
    pub delay: Duration,
    pub calls: AtomicUsize,
}

impl FakeGenerator {
    pub fn ok(name: &'static str, draft: DraftPlan) -> Arc<Self> {
        Arc::new(Self {
            name,
            result: Ok(draft),
            delay: Duration::ZERO,
            calls: AtomicUsize::new(0),
        })
    }

    pub fn failing(name: &'static str) -> Arc<Self> {
        Arc::new(Self {
            name,
            result: Err("boom".into()),
            delay: Duration::ZERO,
            calls: AtomicUsize::new(0),
        })
    }

    pub fn slow(name: &'static str, draft: DraftPlan, delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            name,
            result: Ok(draft),
            delay,
            calls: AtomicUsize::new(0),
        })
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl PlanGenerator for FakeGenerator {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn generate(&self, _req: &TradePlanRequest) -> anyhow::Result<DraftPlan> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        self.result.clone().map_err(|e| anyhow::anyhow!(e))
    }
}

/// Fixed "now": Wed 2 Dec 2026, 18:00 IST, after the last fixture session closed.
pub fn fixed_now() -> i64 {
    1_796_149_800_000 + 18 * 3_600_000
}

pub fn service(primary: Option<Arc<dyn PlanGenerator>>, fallback: Option<Arc<dyn PlanGenerator>>) -> TradePlanService {
    TradePlanService::new(
        primary,
        fallback,
        Arc::new(MokaPlanCache::new(100)),
        Arc::new(NseCalendar::new(["2026-12-25".parse().unwrap()])),
        validator(),
        Duration::from_secs(300),
        fixed_now,
    )
}
