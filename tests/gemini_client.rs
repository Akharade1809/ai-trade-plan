//! GeminiClient against a mock generateContent API.

use ai_trade_plan::{
    config::{LlmProvider, LlmSettings, StructuredOutput},
    generator::llm::LlmClient,
    infra::gemini::GeminiClient,
};
use serde_json::{json, Value};
use wiremock::{
    matchers::{body_partial_json, header, method, path},
    Mock, MockServer, ResponseTemplate,
};

fn settings(base: &str, s: StructuredOutput) -> LlmSettings {
    LlmSettings {
        enabled: true,
        provider: LlmProvider::Gemini,
        model: "gemini-flash-latest".into(),
        effort: "medium".into(),
        max_tokens: 4000,
        timeout_secs: 10,
        max_retries: 0,
        base_url: Some(base.into()),
        structured_output: s,
    }
}

fn reply(finish: &str, text: &str) -> Value {
    json!({
        "candidates": [{ "finishReason": finish, "content": { "parts": [
            { "thought": true, "text": "thinking" }, { "text": text } ] } }],
        "usageMetadata": { "promptTokenCount": 10, "candidatesTokenCount": 5 },
        "modelVersion": "gemini-flash-latest"
    })
}

#[tokio::test]
async fn sends_key_header_and_parses_answer_text() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/models/gemini-flash-latest:generateContent"))
        .and(header("x-goog-api-key", "k"))
        .and(body_partial_json(json!({ "generationConfig": { "responseMimeType": "application/json" } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(reply("STOP", r#"{"bias":"BULLISH"}"#)))
        .mount(&server)
        .await;
    let c = GeminiClient::new(&settings(&server.uri(), StructuredOutput::JsonObject), "k".into()).unwrap();
    assert_eq!(c.complete_json("s", "u", &json!({})).await.unwrap()["bias"], "BULLISH");
}

#[tokio::test]
async fn schema_mode_sends_response_json_schema() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(json!({ "generationConfig": { "responseJsonSchema": { "type": "object" } } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(reply("STOP", "{}")))
        .mount(&server)
        .await;
    let c = GeminiClient::new(&settings(&server.uri(), StructuredOutput::JsonSchema), "k".into()).unwrap();
    assert!(c.complete_json("s", "u", &json!({ "type": "object" })).await.is_ok());
}

#[tokio::test]
async fn non_stop_finish_reason_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(reply("MAX_TOKENS", "{")))
        .mount(&server)
        .await;
    let c = GeminiClient::new(&settings(&server.uri(), StructuredOutput::JsonObject), "k".into()).unwrap();
    assert!(c.complete_json("s", "u", &json!({})).await.is_err());
}
