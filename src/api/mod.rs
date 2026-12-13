pub mod envelope;
pub mod trade_plan;

use std::{sync::Arc, time::Duration};

use axum::{
    extract::State,
    routing::{get, post},
    Router,
};
use metrics_exporter_prometheus::PrometheusHandle;
use tower_http::{limit::RequestBodyLimitLayer, trace::TraceLayer};

use crate::service::TradePlanService;

#[derive(Clone)]
pub struct AppState {
    pub service: Arc<TradePlanService>,
    pub pivot_tolerance: f64,
    pub handler_timeout: Duration,
    pub metrics: Option<PrometheusHandle>,
}

/// Auth is handled by the api-orchestrator gateway in front of this service (spec §9).
pub fn router(state: AppState, body_limit_bytes: usize) -> Router {
    Router::new()
        .route(trade_plan::PATH, post(trade_plan::create_plan))
        .route("/health", get(|| async { "ok" }))
        .route("/metrics", get(render_metrics))
        .layer(RequestBodyLimitLayer::new(body_limit_bytes))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn render_metrics(State(state): State<AppState>) -> String {
    state.metrics.as_ref().map(PrometheusHandle::render).unwrap_or_default()
}
