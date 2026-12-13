//! Google Gemini native API (`models/{model}:generateContent`, AI Studio key in `x-goog-api-key`).
//!
//! * JSON via `generationConfig.responseMimeType`. With `structured_output = json_schema` the schema
//!   is also sent as `responseJsonSchema`; with `json_object` it is pasted into the system prompt.
//! * `finishReason` must be `STOP`; `MAX_TOKENS` / `SAFETY` / etc. fail so the caller can fall back.
//! * Same retry policy and overall deadline as the other clients.

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use serde_json::{json, Value};

use crate::{
    config::{LlmSettings, StructuredOutput},
    generator::llm::LlmClient,
    infra::retry::{error_chain, retry_after, with_retries, Attempt},
};

const DEFAULT_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";

pub struct GeminiClient {
    http: reqwest::Client,
    api_key: String,
    url: String,
    max_tokens: u32,
    max_retries: u32,
    deadline: Duration,
    structured: StructuredOutput,
}

impl GeminiClient {
    pub fn new(settings: &LlmSettings, api_key: String) -> anyhow::Result<Self> {
        let deadline = Duration::from_secs(settings.timeout_secs);
        let http = reqwest::Client::builder()
            .timeout(deadline)
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        let base = settings.base_url.as_deref().unwrap_or(DEFAULT_BASE_URL);
        Ok(Self {
            http,
            api_key,
            url: format!("{}/models/{}:generateContent", base.trim_end_matches('/'), settings.model),
            max_tokens: settings.max_tokens,
            max_retries: settings.max_retries,
            deadline,
            structured: settings.structured_output,
        })
    }

    fn body(&self, system: &str, user: &str, schema: &Value) -> Value {
        let mut generation = json!({
            "responseMimeType": "application/json",
            "maxOutputTokens": self.max_tokens
        });
        let system = match self.structured {
            StructuredOutput::JsonSchema => {
                generation["responseJsonSchema"] = schema.clone();
                system.to_owned()
            }
            StructuredOutput::JsonObject => {
                format!("{system}\n\nReply with a single JSON object that matches this JSON Schema:\n{schema}")
            }
        };
        json!({
            "systemInstruction": { "parts": [{ "text": system }] },
            "contents": [{ "role": "user", "parts": [{ "text": user }] }],
            "generationConfig": generation
        })
    }

    async fn send_once(&self, body: &Value) -> Result<Value, Attempt> {
        let resp = self
            .http
            .post(&self.url)
            .header("x-goog-api-key", &self.api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| {
                if e.is_connect() || e.is_timeout() {
                    Attempt::Retry {
                        after: None,
                        err: anyhow!("gemini transport: {}", error_chain(&e)),
                    }
                } else {
                    Attempt::Fatal(anyhow!("gemini transport: {}", error_chain(&e)))
                }
            })?;

        let status = resp.status();
        let after = retry_after(resp.headers());
        let text = resp
            .text()
            .await
            .map_err(|e| Attempt::Fatal(anyhow!("gemini body: {e}")))?;

        if status.is_success() {
            return serde_json::from_str(&text)
                .map_err(|e| Attempt::Fatal(anyhow!("gemini: response is not JSON: {e}")));
        }
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let err = anyhow!("gemini http {status}: {message}");
        if status.as_u16() == 429 || status.is_server_error() {
            Err(Attempt::Retry { after, err })
        } else {
            Err(Attempt::Fatal(err))
        }
    }
}

#[async_trait::async_trait]
impl LlmClient for GeminiClient {
    async fn complete_json(&self, system: &str, user: &str, schema: &Value) -> anyhow::Result<Value> {
        let started = Instant::now();
        let body = self.body(system, user, schema);
        let msg = tokio::time::timeout(
            self.deadline,
            with_retries("gemini", self.max_retries, || self.send_once(&body)),
        )
        .await
        .map_err(|_| anyhow!("gemini: deadline of {:?} exceeded", self.deadline))??;
        let latency_ms = started.elapsed().as_millis() as f64;
        metrics::histogram!("atp_llm_latency_ms").record(latency_ms);

        let usage = &msg["usageMetadata"];
        let candidate = &msg["candidates"][0];
        let finish = candidate["finishReason"].as_str().unwrap_or("missing");
        tracing::info!(
            model = %msg["modelVersion"],
            finish_reason = finish,
            input = %usage["promptTokenCount"],
            output = %usage["candidatesTokenCount"],
            latency_ms,
            "gemini usage"
        );
        for (kind, field) in [("input", "promptTokenCount"), ("output", "candidatesTokenCount")] {
            if let Some(n) = usage[field].as_u64() {
                metrics::counter!("atp_llm_tokens_total", "kind" => kind).increment(n);
            }
        }

        if finish != "STOP" {
            bail!("gemini finishReason {finish} (promptFeedback: {})", msg["promptFeedback"]);
        }
        // Thinking models may emit `thought` parts; keep answer text only.
        let text: String = candidate["content"]["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["thought"] != true)
            .filter_map(|p| p["text"].as_str())
            .collect();
        serde_json::from_str(&text).context("gemini: text is not valid JSON")
    }
}
