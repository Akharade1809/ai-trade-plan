//! Composition root: the only place that picks concrete types for the traits.

use std::{sync::Arc, time::Duration};

use axum::Router;
use metrics_exporter_prometheus::PrometheusBuilder;

use crate::{
    api::{self, AppState},
    config::{CacheBackend, Secrets, Settings},
    domain::validator::PlanValidator,
    generator::{llm::LlmPlanGenerator, rules::RulePlanGenerator, PlanGenerator},
    infra::{
        cache::{MokaPlanCache, PlanCache, RedisPlanCache},
        calendar::NseCalendar,
        llm_factory::build_client,
    },
    service::{now_ms, TradePlanService},
};

pub async fn build(settings: Settings, secrets: Secrets) -> anyhow::Result<Router> {
    let metrics = PrometheusBuilder::new()
        .install_recorder()
        .inspect_err(|e| tracing::warn!(error = %e, "metrics recorder not installed"))
        .ok();

    let primary: Option<Arc<dyn PlanGenerator>> = build_client(&settings.llm, &secrets)?
        .map(|client| Arc::new(LlmPlanGenerator::new(client)) as Arc<dyn PlanGenerator>);
    let fallback: Option<Arc<dyn PlanGenerator>> =
        settings.plan.rule_fallback.then(|| Arc::new(RulePlanGenerator) as _);
    if primary.is_none() && fallback.is_none() {
        tracing::warn!("no generator configured: every request will return 503");
    }

    let cache: Arc<dyn PlanCache> = match settings.cache.backend {
        CacheBackend::Moka => Arc::new(MokaPlanCache::new(settings.cache.moka_max_entries)),
        CacheBackend::Redis => {
            let url = secrets
                .redis_url
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("cache.backend = redis needs REDIS_URL"))?;
            Arc::new(RedisPlanCache::connect(url, Duration::from_millis(settings.cache.redis_timeout_ms)).await?)
        }
    };

    let service = TradePlanService::new(
        primary,
        fallback,
        cache,
        Arc::new(NseCalendar::new(settings.calendar.holidays.iter().copied())),
        PlanValidator::new(&settings.plan),
        Duration::from_secs(settings.cache.min_ttl_secs),
        now_ms,
    );

    let state = AppState {
        service: Arc::new(service),
        pivot_tolerance: settings.plan.pivot_tolerance,
        handler_timeout: Duration::from_secs(settings.server.handler_timeout_secs),
        metrics,
    };
    Ok(api::router(state, settings.server.body_limit_bytes))
}
