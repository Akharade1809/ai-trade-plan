//! OpenAiCompatClient against a mock Chat Completions API.

use ai_trade_plan::{
    config::{LlmProvider, LlmSettings, StructuredOutput},
    generator::{llm::LlmClient, prompt},
    infra::openai::OpenAiCompatClient,
};
use serde_json::{json, Value};
use wiremock::{
    matchers::{body_partial_json, header, method, path},
    Mock, MockServer, ResponseTemplate,
};

fn settings(base_url: &str, structured: StructuredOutput) -> LlmSettings {
    LlmSettings {
        enabled: true,
        provider: LlmProvider::OpenaiCompatible,
        model: "llama3.3".into(),
        effort: "medium".into(),
        max_tokens: 4000,
        timeout_secs: 10,
        max_retries: 1,
        base_url: Some(base_url.into()),
        structured_output: structured,
    }
}

fn completion(finish: &str, content: &str) -> Value {
    json!({
        "model": "llama3.3",
        "choices": [{ "finish_reason": finish, "message": { "role": "assistant", "content": content } }],
        "usage": { "prompt_tokens": 100, "completion_tokens": 50 }
    })
}

#[tokio::test]
async fn returns_parsed_json_and_sends_bearer_and_schema() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(header("authorization", "Bearer k"))
        .and(body_partial_json(json!({ "response_format": { "type": "json_schema" } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(completion("stop", r#"{"bias":"BULLISH"}"#)))
        .mount(&server)
        .await;
    let client = OpenAiCompatClient::new(&settings(&server.uri(), StructuredOutput::JsonSchema), Some("k".into())).unwrap();
    let v = client.complete_json("sys", "user", &prompt::plan_schema()).await.unwrap();
    assert_eq!(v["bias"], "BULLISH");
}

#[tokio::test]
async fn json_object_mode_and_no_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(json!({ "response_format": { "type": "json_object" } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(completion("stop", r#"{"ok":true}"#)))
        .mount(&server)
        .await;
    let client = OpenAiCompatClient::new(&settings(&server.uri(), StructuredOutput::JsonObject), None).unwrap();
    assert_eq!(client.complete_json("sys", "u", &json!({})).await.unwrap()["ok"], true);
}

#[tokio::test]
async fn truncated_output_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(completion("length", "{")))
        .mount(&server)
        .await;
    let client = OpenAiCompatClient::new(&settings(&server.uri(), StructuredOutput::JsonSchema), None).unwrap();
    assert!(client.complete_json("s", "u", &json!({})).await.is_err());
}

#[tokio::test]
async fn retries_429_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(completion("stop", "{}")))
        .mount(&server)
        .await;
    let client = OpenAiCompatClient::new(&settings(&server.uri(), StructuredOutput::JsonSchema), None).unwrap();
    assert!(client.complete_json("s", "u", &json!({})).await.is_ok());
}
