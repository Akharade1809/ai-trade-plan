//! Contract tests (spec §10.1): the JSON shapes the KMM app sends and parses.
//! Keep fixtures in sync with DataTest.kt / Fixtures.kt in the app.

mod common;

use std::collections::BTreeSet;

use ai_trade_plan::{
    api::envelope::ApiResponse,
    domain::plan::{MarketBias, ScenarioType, TradePlan},
};
use serde_json::Value;

#[test]
fn request_from_spec_deserializes() {
    let req = common::spec_request();
    assert_eq!(req.instrument_key, "NSE_INDEX|Nifty 50");
    assert_eq!(req.sessions.len(), 4);
    req.validate().expect("spec request is valid");
}

#[test]
fn spec_request_r2_is_off_by_one_rupee() {
    // §2.2 sends r2 = 25416.57 but P + (H − L) = 25415.57. With the spec's 0.5 tolerance the
    // sample request is rejected. Check the app's pivot code before go-live (see README).
    let mut req = common::spec_request();
    assert!(req.verify_and_replace_pivots(0.5).is_err());
    assert!(req.verify_and_replace_pivots(1.01).is_ok());

    let mut fixed = common::nifty_request();
    fixed.verify_and_replace_pivots(0.5).expect("classic pivots match");
}

#[test]
fn response_from_spec_deserializes_and_round_trips() {
    let raw = include_str!("../fixtures/spec_response_data.json");
    let plan: TradePlan = serde_json::from_str(raw).unwrap();
    assert_eq!(plan.bias, MarketBias::Bullish);
    assert_eq!(plan.plan_for_date, 1_796_236_200_000);
    assert_eq!(plan.scenarios[2].kind, ScenarioType::NoTrade);

    let again: TradePlan = serde_json::from_value(serde_json::to_value(&plan).unwrap()).unwrap();
    assert_eq!(plan, again);
}

#[test]
fn serialized_keys_are_a_subset_of_the_spec_example() {
    let spec: Value = serde_json::from_str(include_str!("../fixtures/spec_response_data.json")).unwrap();
    let plan: TradePlan = serde_json::from_value(spec.clone()).unwrap();
    let ours = serde_json::to_value(&plan).unwrap();

    let spec_keys = keys(&spec);
    let our_keys = keys(&ours);
    let extra: Vec<_> = our_keys.difference(&spec_keys).collect();
    assert!(extra.is_empty(), "keys not in the app contract: {extra:?}");
    assert!(!our_keys.contains("riskReward"), "client recomputes riskReward");
}

#[test]
fn envelope_shapes() {
    let ok = serde_json::to_value(ApiResponse::ok(1)).unwrap();
    assert_eq!(ok, serde_json::json!({ "success": true, "data": 1 }));

    let err = serde_json::to_value(ApiResponse::<()>::failure(1001, "Unsupported instrument")).unwrap();
    assert_eq!(
        err,
        serde_json::json!({ "success": false, "error": { "code": 1001, "message": "Unsupported instrument" } })
    );
}

fn keys(v: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    walk(v, &mut out);
    out
}

fn walk(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            for (k, child) in m {
                out.insert(k.clone());
                walk(child, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
        _ => {}
    }
}
