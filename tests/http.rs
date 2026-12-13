//! End to end through the axum router, with the LLM generator backed by a fake model.

mod common;

use std::{sync::Arc, time::Duration};

use ai_trade_plan::{
    api::{self, AppState},
    generator::{llm::LlmClient, llm::LlmPlanGenerator, rules::RulePlanGenerator, PlanGenerator},
};
use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

/// A fake model that answers like Claude would, with lower-case enums to exercise normalisation.
struct FakeModel;

#[async_trait::async_trait]
impl LlmClient for FakeModel {
    async fn complete_json(&self, _: &str, user: &str, _: &Value) -> anyhow::Result<Value> {
        assert!(user.starts_with("Snapshot:\n"));
        Ok(json!({
            "bias": "bullish",
            "confidence": 78,
            "rationale": ["EMA 20 is above EMA 50.", "RSI 14 is 67."],
            "scenarios": [
                { "type": "BULLISH", "triggerCondition": "SUSTAIN_ABOVE", "triggerPrice": 25368.09, "upperBound": null,
                  "target1": 25415.57, "target2": 25463.05, "stopLoss": 25277.24, "note": "Long above R1.",
                  "strategy": { "name": "Bull Call Spread", "legs": [
                    { "side": "BUY", "optionType": "CE", "atmOffsetSteps": 0, "expiryType": "WEEKLY", "lots": 1 },
                    { "side": "SELL", "optionType": "ce", "atmOffsetSteps": 4, "expiryType": "WEEKLY", "lots": 1 } ] } },
                { "type": "BEARISH", "triggerCondition": "SUSTAIN_BELOW", "triggerPrice": 25229.76, "upperBound": null,
                  "target1": 25138.91, "target2": null, "stopLoss": 25277.24, "note": "Short below S1.",
                  "strategy": { "name": "Bear Put Spread", "legs": [
                    { "side": "BUY", "optionType": "PE", "atmOffsetSteps": 0, "expiryType": "WEEKLY", "lots": 1 },
                    { "side": "SELL", "optionType": "PE", "atmOffsetSteps": -4, "expiryType": "WEEKLY", "lots": 1 } ] } },
                { "type": "NO_TRADE", "triggerCondition": "RANGE_BOUND", "triggerPrice": 25229.76, "upperBound": 25368.09,
                  "target1": null, "target2": null, "stopLoss": null, "note": "Stay out inside the range.", "strategy": null }
            ]
        }))
    }
}

fn app(primary: Option<Arc<dyn PlanGenerator>>, fallback: Option<Arc<dyn PlanGenerator>>) -> Router {
    let state = AppState {
        service: Arc::new(common::service(primary, fallback)),
        pivot_tolerance: 0.5,
        handler_timeout: Duration::from_secs(5),
        metrics: None,
    };
    api::router(state, 16 * 1024)
}

async fn post(app: Router, body: impl Into<Body>) -> (StatusCode, Value) {
    let resp = app
        .oneshot(
            Request::post(api::trade_plan::PATH)
                .header("content-type", "application/json")
                .body(body.into())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn llm_plan_round_trip() {
    let gen: Arc<dyn PlanGenerator> = Arc::new(LlmPlanGenerator::new(Arc::new(FakeModel)));
    let (status, body) = post(app(Some(gen), None), include_str!("../fixtures/nifty_request.json")).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["success"], true);
    let data = &body["data"];
    assert_eq!(data["bias"], "BULLISH");
    assert_eq!(data["planForDate"], 1_796_236_200_000_i64);
    assert_eq!(data["scenarios"].as_array().unwrap().len(), 3);
    assert_eq!(data["scenarios"][0]["strategy"]["legs"][1]["strike"], 25500.0);
    assert_eq!(data["scenarios"][0]["strategy"]["legs"][1]["optionType"], "CE");
    assert!(data["scenarios"][2].get("strategy").is_none());
    assert!(data["scenarios"][0].get("riskReward").is_none());
}

#[tokio::test]
async fn rule_plan_when_no_llm() {
    let (status, body) = post(
        app(None, Some(Arc::new(RulePlanGenerator))),
        include_str!("../fixtures/nifty_request.json"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["scenarios"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn no_generator_is_503_envelope() {
    let (status, body) = post(app(None, None), include_str!("../fixtures/nifty_request.json")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        body,
        json!({ "success": false, "error": { "code": 1003, "message": "Plan generator unavailable" } })
    );
}

#[tokio::test]
async fn stock_is_rejected_with_1001() {
    let mut req: Value = serde_json::from_str(include_str!("../fixtures/nifty_request.json")).unwrap();
    req["instrumentKey"] = json!("NSE_EQ|INE002A01018");
    let (status, body) = post(app(None, Some(Arc::new(RulePlanGenerator))), req.to_string()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["success"], false);
    assert_eq!(body["error"]["code"], 1001);
}

#[tokio::test]
async fn garbage_body_gets_an_envelope() {
    let (status, body) = post(app(None, Some(Arc::new(RulePlanGenerator))), "{nope").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], 1001);
}

#[tokio::test]
async fn tampered_pivots_are_rejected() {
    let mut req: Value = serde_json::from_str(include_str!("../fixtures/nifty_request.json")).unwrap();
    req["pivotLevels"]["r1"] = json!(26000.0);
    let (status, _) = post(app(None, Some(Arc::new(RulePlanGenerator))), req.to_string()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
