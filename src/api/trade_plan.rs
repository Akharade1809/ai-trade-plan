//! POST /api-orchestrator/genai/trade-plan/v1

use std::time::Instant;

use axum::{body::Bytes, extract::State, Json};

use crate::{
    api::{envelope::ApiResponse, AppState},
    domain::{plan::TradePlan, request::TradePlanRequest},
    AppError,
};

pub const PATH: &str = "/api-orchestrator/genai/trade-plan/v1";

/// Takes the raw body rather than `Json<T>` so a malformed body still gets the app's
/// error envelope instead of axum's plain-text rejection.
pub async fn create_plan(State(state): State<AppState>, body: Bytes) -> Result<Json<ApiResponse<TradePlan>>, AppError> {
    let started = Instant::now();
    // Raw body at debug (RUST_LOG=ai_trade_plan=debug); truncated so a huge payload can't flood logs.
    tracing::info!(body_bytes = body.len(), "trade plan request received");
    tracing::debug!(body = %String::from_utf8_lossy(&body[..body.len().min(4096)]), "trade plan request body");
    let result = handle(&state, &body).await;

    let latency_ms = started.elapsed().as_millis() as u64;
    match &result {
        Ok((plan, req, source)) => {
            tracing::info!(
                instrument = %req.instrument_key,
                source,
                cache_hit = *source == "cache",
                bias = ?plan.bias,
                scenarios = plan.scenarios.len(),
                latency_ms,
                "trade plan served"
            );
            metrics::counter!("atp_requests_total", "outcome" => "ok", "source" => *source).increment(1);
        }
        Err(e) => {
            tracing::warn!(outcome = e.outcome(), error = %e, latency_ms, body = %String::from_utf8_lossy(&body[..body.len().min(4096)]), "trade plan failed");
            metrics::counter!("atp_requests_total", "outcome" => e.outcome(), "source" => "none").increment(1);
        }
    }
    result.map(|(plan, _, _)| Json(ApiResponse::ok(plan)))
}

async fn handle(state: &AppState, body: &[u8]) -> Result<(TradePlan, TradePlanRequest, &'static str), AppError> {
    let mut req: TradePlanRequest =
        serde_json::from_slice(body).map_err(|e| AppError::BadRequest(format!("unparsable body: {e}")))?;
    req.validate()?;
    req.verify_and_replace_pivots(state.pivot_tolerance)?;

    let (plan, source) = tokio::time::timeout(state.handler_timeout, state.service.plan(&req))
        .await
        .map_err(|_| AppError::LlmUnavailable)??;
    Ok((plan, req, source))
}
