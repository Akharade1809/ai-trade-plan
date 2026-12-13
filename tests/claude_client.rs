//! ClaudeClient against a mock Messages API (spec §10.4).

use ai_trade_plan::{
    config::LlmSettings,
    generator::{llm::LlmClient, prompt},
    infra::claude::ClaudeClient,
};
use serde_json::{json, Value};
use wiremock::{
    matchers::{body_partial_json, header, method, path},
    Mock, MockServer, Respond, ResponseTemplate,
};

fn settings(base_url: &str) -> LlmSettings {
    LlmSettings {
        enabled: true,
        provider: Default::default(),
        structured_output: Default::default(),
        model: "claude-opus-5-5".into(),
        effort: "medium".into(),
        max_tokens: 16000,
        timeout_secs: 10,
        max_retries: 2,
        base_url: Some(base_url.into()),
    }
}

fn message(stop_reason: &str, text: &str) -> Value {
    json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-opus-5-5",
        "stop_reason": stop_reason,
        "content": [
            { "type": "thinking", "thinking": "", "signature": "x" },
            { "type": "text", "text": text }
        ],
        "usage": { "input_tokens": 900, "output_tokens": 400, "cache_read_input_tokens": 700, "cache_creation_input_tokens": 0 }
    })
}

async fn call(server: &MockServer) -> anyhow::Result<Value> {
    let client = ClaudeClient::new(&settings(&server.uri()), "test-key".into()).unwrap();
    client
        .complete_json(prompt::SYSTEM_PROMPT, "Snapshot:\n{}", &prompt::plan_schema())
        .await
}

#[tokio::test]
async fn success_sends_expected_request_and_parses_text_block() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", "test-key"))
        .and(header("anthropic-version", "2026-10-21"))
        .and(header("anthropic-beta", "server-side-fallback-2026-07-01"))
        .and(body_partial_json(json!({
            "model": "claude-opus-5-5",
            "fallbacks": "default",
            "output_config": { "effort": "medium", "format": { "type": "json_schema" } }
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(message("end_turn", r#"{"bias":"BULLISH"}"#)))
        .expect(1)
        .mount(&server)
        .await;

    assert_eq!(call(&server).await.unwrap(), json!({ "bias": "BULLISH" }));
}

#[tokio::test]
async fn refusal_is_an_error() {
    let server = MockServer::start().await;
    let mut body = message("refusal", "");
    body["stop_details"] = json!({ "type": "refusal", "category": "cyber" });
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&server)
        .await;
    let err = call(&server).await.unwrap_err().to_string();
    assert!(err.contains("refused"), "{err}");
}

#[tokio::test]
async fn max_tokens_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(message("max_tokens", "{\"bias\":")))
        .mount(&server)
        .await;
    assert!(call(&server).await.unwrap_err().to_string().contains("max_tokens"));
}

#[tokio::test]
async fn malformed_json_text_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(message("end_turn", "not json")))
        .mount(&server)
        .await;
    assert!(call(&server).await.is_err());
}

/// 429 with retry-after on the first call, success on the second.
struct RateLimitedOnce(std::sync::atomic::AtomicUsize);

impl Respond for RateLimitedOnce {
    fn respond(&self, _: &wiremock::Request) -> ResponseTemplate {
        if self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            ResponseTemplate::new(429)
                .insert_header("retry-after", "0")
                .set_body_json(
                    json!({ "type": "error", "error": { "type": "rate_limit_error", "message": "slow down" } }),
                )
        } else {
            ResponseTemplate::new(200).set_body_json(message("end_turn", "{}"))
        }
    }
}

#[tokio::test]
async fn retries_429_honouring_retry_after() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(RateLimitedOnce(Default::default()))
        .expect(2)
        .mount(&server)
        .await;
    assert_eq!(call(&server).await.unwrap(), json!({}));
}

#[tokio::test]
async fn overloaded_529_gives_up_after_max_retries() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(529).set_body_json(json!({ "error": { "message": "overloaded" } })))
        .expect(3) // first try + 2 retries
        .mount(&server)
        .await;
    assert!(call(&server).await.unwrap_err().to_string().contains("529"));
}

#[tokio::test]
async fn client_errors_are_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": { "message": "bad schema" } })))
        .expect(1)
        .mount(&server)
        .await;
    assert!(call(&server).await.unwrap_err().to_string().contains("bad schema"));
}
