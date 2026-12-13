//! Orchestration only: cache → single-flight → generator (LLM, then rules if allowed)
//! → validator → strike resolver → cache. Every collaborator is a trait object wired in
//! `app.rs`, so tests swap in fakes.

use std::{sync::Arc, time::Duration};

use crate::{
    domain::{
        plan::{DraftPlan, TradePlan},
        request::TradePlanRequest,
        strikes::StrikeResolver,
        validator::PlanValidator,
    },
    generator::PlanGenerator,
    infra::{cache::PlanCache, calendar::TradingCalendar},
    service::{cache_key::cache_key, single_flight::SingleFlight},
    AppError,
};

/// Where a plan came from: "cache", "llm" or "rules". Logged and used as a metric label.
pub type Source = &'static str;

type Outcome = Result<(TradePlan, Source), AppError>;

pub struct TradePlanService {
    pub(crate) primary: Option<Arc<dyn PlanGenerator>>,
    pub(crate) fallback: Option<Arc<dyn PlanGenerator>>,
    pub(crate) cache: Arc<dyn PlanCache>,
    pub(crate) calendar: Arc<dyn TradingCalendar>,
    pub(crate) validator: PlanValidator,
    pub(crate) strikes: StrikeResolver,
    pub(crate) min_ttl: Duration,
    pub(crate) clock: fn() -> i64,
    inflight: SingleFlight<Outcome>,
}

impl TradePlanService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        primary: Option<Arc<dyn PlanGenerator>>,
        fallback: Option<Arc<dyn PlanGenerator>>,
        cache: Arc<dyn PlanCache>,
        calendar: Arc<dyn TradingCalendar>,
        validator: PlanValidator,
        min_ttl: Duration,
        clock: fn() -> i64,
    ) -> Self {
        Self {
            primary,
            fallback,
            cache,
            calendar,
            validator,
            strikes: StrikeResolver,
            min_ttl,
            clock,
            inflight: SingleFlight::default(),
        }
    }

    /// `req` must already be validated and have server-recomputed pivots (see the handler).
    pub async fn plan(&self, req: &TradePlanRequest) -> Outcome {
        let plan_for = self.calendar.next_trading_day(req.last_session().timestamp);
        let key = cache_key(req, plan_for);

        if let Some(hit) = self.cache.get(&key).await {
            return Ok((hit, "cache"));
        }

        self.inflight.run(&key, || self.produce(req, plan_for, &key)).await
    }

    async fn produce(&self, req: &TradePlanRequest, plan_for: i64, key: &str) -> Outcome {
        let (draft, source) = self.generate_valid(req).await?;
        let plan = self.strikes.resolve(draft, req, plan_for);

        let ttl = self.calendar.ttl_until_open(plan_for, (self.clock)()).max(self.min_ttl);
        self.cache.put(key, &plan, ttl).await;
        Ok((plan, source))
    }

    /// Primary first; the rule generator only if it is configured. A primary plan that fails
    /// validation also falls through to rules, since an empty plan helps no one.
    async fn generate_valid(&self, req: &TradePlanRequest) -> Result<(DraftPlan, Source), AppError> {
        let mut primary_error = AppError::LlmUnavailable;

        if let Some(primary) = &self.primary {
            match primary.generate(req).await {
                Ok(draft) => match self.validate(draft, req) {
                    Ok(valid) => return Ok((valid, primary.name())),
                    Err(e) => {
                        tracing::warn!(generator = primary.name(), "generator plan failed validation");
                        primary_error = e;
                    }
                },
                Err(e) => tracing::warn!(generator = primary.name(), error = %e, "generator failed"),
            }
        }

        let Some(fallback) = &self.fallback else {
            return Err(primary_error);
        };
        metrics::counter!("atp_fallback_total").increment(1);
        let draft = fallback.generate(req).await.map_err(AppError::internal)?;
        Ok((self.validate(draft, req)?, fallback.name()))
    }

    fn validate(&self, draft: DraftPlan, req: &TradePlanRequest) -> Result<DraftPlan, AppError> {
        let (plan, dropped) = self.validator.validate(draft, req)?;
        for reason in dropped {
            metrics::counter!("atp_validation_dropped_total", "reason" => reason.as_str()).increment(1);
        }
        Ok(plan)
    }
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
