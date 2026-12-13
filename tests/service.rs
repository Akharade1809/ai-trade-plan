//! Service orchestration with fake generators (spec §10.5).

mod common;

use std::{sync::Arc, time::Duration};

use ai_trade_plan::{domain::plan::ScenarioType, generator::PlanGenerator, AppError};
use common::FakeGenerator;

#[tokio::test]
async fn primary_failure_uses_fallback() {
    let primary = FakeGenerator::failing("llm");
    let fallback = FakeGenerator::ok("rules", common::good_draft());
    let svc = common::service(Some(primary.clone()), Some(fallback.clone()));

    let (plan, source) = svc.plan(&common::nifty_request()).await.unwrap();
    assert_eq!(source, "rules");
    assert_eq!(plan.plan_for_date, 1_796_236_200_000);
    assert_eq!((primary.calls(), fallback.calls()), (1, 1));
}

#[tokio::test]
async fn primary_failure_without_fallback_is_503() {
    let svc = common::service(Some(FakeGenerator::failing("llm")), None);
    assert!(matches!(
        svc.plan(&common::nifty_request()).await,
        Err(AppError::LlmUnavailable)
    ));
}

#[tokio::test]
async fn invalid_primary_plan_falls_back_or_422s() {
    let mut bad = common::good_draft();
    bad.scenarios.iter_mut().for_each(|s| s.trigger_price = 1.0);

    let svc = common::service(Some(FakeGenerator::ok("llm", bad.clone())), None);
    assert!(matches!(
        svc.plan(&common::nifty_request()).await,
        Err(AppError::NoValidPlan)
    ));

    let svc = common::service(
        Some(FakeGenerator::ok("llm", bad)),
        Some(FakeGenerator::ok("rules", common::good_draft())),
    );
    assert_eq!(svc.plan(&common::nifty_request()).await.unwrap().1, "rules");
}

#[tokio::test]
async fn cache_hit_skips_generator() {
    let primary = FakeGenerator::ok("llm", common::good_draft());
    let svc = common::service(Some(primary.clone()), None);
    let req = common::nifty_request();

    assert_eq!(svc.plan(&req).await.unwrap().1, "llm");
    let (plan, source) = svc.plan(&req).await.unwrap();
    assert_eq!(source, "cache");
    assert_eq!(primary.calls(), 1);
    assert!(plan.scenarios.iter().any(|s| s.kind == ScenarioType::Bullish));
}

#[tokio::test]
async fn small_ltp_moves_share_the_cache_but_new_candles_do_not() {
    let primary = FakeGenerator::ok("llm", common::good_draft());
    let svc = common::service(Some(primary.clone()), None);
    let mut req = common::nifty_request();
    svc.plan(&req).await.unwrap();

    req.last_traded_price += 2.0; // same ₹10 bucket
    assert_eq!(svc.plan(&req).await.unwrap().1, "cache");

    req.sessions[3].close += 5.0; // the live candle moved
    req.sessions[3].high += 5.0;
    assert_eq!(svc.plan(&req).await.unwrap().1, "llm");
    assert_eq!(primary.calls(), 2);
}

#[tokio::test]
async fn concurrent_identical_requests_make_one_generator_call() {
    let primary = FakeGenerator::slow("llm", common::good_draft(), Duration::from_millis(200));
    let svc = Arc::new(common::service(Some(primary.clone() as Arc<dyn PlanGenerator>), None));
    let req = common::nifty_request();

    let handles: Vec<_> = (0..20)
        .map(|_| {
            let svc = Arc::clone(&svc);
            let req = req.clone();
            tokio::spawn(async move { svc.plan(&req).await })
        })
        .collect();
    for h in handles {
        h.await.unwrap().unwrap();
    }
    assert_eq!(primary.calls(), 1);
}
