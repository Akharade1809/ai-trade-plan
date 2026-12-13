//! OpenAI-compatible Chat Completions client. One implementation covers OpenAI and every server
//! that copies its API, so Llama (Ollama / vLLM / Groq / Together...) needs only config, not code.
//!
//! * Structured output via `response_format` (`json_schema`, or `json_object` + schema in the prompt).
//! * `finish_reason` must be `stop`; `length` / `content_filter` fail so the caller can fall back.
//! * Same retry policy and overall deadline as the Claude client.

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use serde_json::{json, Value};

use crate::{
    config::{LlmSettings, StructuredOutput},
    generator::llm::LlmClient,
    infra::retry::{error_chain, retry_after, with_retries, Attempt},
};

const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

pub struct OpenAiCompatClient {
    http: reqwest::Client,
    api_key: Option<String>,
    url: String,
    model: String,
    max_tokens: u32,
    max_retries: u32,
    deadline: Duration,
    structured: StructuredOutput,
}

impl OpenAiCompatClient {
    /// `api_key` is optional: local servers (Ollama, vLLM, LM Studio) don't need one.
    pub fn new(settings: &LlmSettings, api_key: Option<String>) -> anyhow::Result<Self> {
        let deadline = Duration::from_secs(settings.timeout_secs);
        let http = reqwest::Client::builder()
            .timeout(deadline)
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        let base = settings.base_url.as_deref().unwrap_or(DEFAULT_BASE_URL).trim_end_matches('/');
        // Forgiving: a base_url pasted with the full endpoint must not become .../chat/completions/chat/completions.
        let base = base.strip_suffix("/chat/completions").unwrap_or(base);
        Ok(Self {
            http,
            api_key,
            url: format!("{base}/chat/completions"),
            model: settings.model.clone(),
            max_tokens: settings.max_tokens,
            max_retries: settings.max_retries,
            deadline,
            structured: settings.structured_output,
        })
    }

    fn body(&self, system: &str, user: &str, schema: &Value) -> Value {
        let (system, response_format) = match self.structured {
            StructuredOutput::JsonSchema => (
                system.to_owned(),
                json!({ "type": "json_schema", "json_schema": { "name": "trade_plan", "strict": true, "schema": schema } }),
            ),
            StructuredOutput::JsonObject => (
                format!("{system}\n\nReply with a single JSON object that matches this JSON Schema:\n{schema}"),
                json!({ "type": "json_object" }),
            ),
        };
        json!({
            "model": self.model,
            "max_completion_tokens": self.max_tokens,
            "response_format": response_format,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user }
            ]
        })
    }

    async fn send_once(&self, body: &Value) -> Result<Value, Attempt> {
        let mut req = self.http.post(&self.url).json(body);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.map_err(|e| {
            if e.is_connect() || e.is_timeout() {
                Attempt::Retry {
                    after: None,
                    err: anyhow!("llm transport: {}", error_chain(&e)),
                }
            } else {
                Attempt::Fatal(anyhow!("llm transport: {}", error_chain(&e)))
            }
        })?;

        let status = resp.status();
        let after = retry_after(resp.headers());
        let text = resp
            .text()
            .await
            .map_err(|e| Attempt::Fatal(anyhow!("llm body: {e}")))?;

        if status.is_success() {
            return serde_json::from_str(&text).map_err(|e| Attempt::Fatal(anyhow!("llm: response is not JSON: {e}")));
        }
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let err = anyhow!("llm http {status}: {message}");
        if status.as_u16() == 429 || status.is_server_error() {
            Err(Attempt::Retry { after, err })
        } else {
            Err(Attempt::Fatal(err))
        }
    }
}

#[async_trait::async_trait]
impl LlmClient for OpenAiCompatClient {
    async fn complete_json(&self, system: &str, user: &str, schema: &Value) -> anyhow::Result<Value> {
        let started = Instant::now();
        let body = self.body(system, user, schema);
        let msg = tokio::time::timeout(
            self.deadline,
            with_retries("llm", self.max_retries, || self.send_once(&body)),
        )
        .await
        .map_err(|_| anyhow!("llm: deadline of {:?} exceeded", self.deadline))??;
        let latency_ms = started.elapsed().as_millis() as f64;
        metrics::histogram!("atp_llm_latency_ms").record(latency_ms);

        let usage = &msg["usage"];
        let choice = &msg["choices"][0];
        let finish = choice["finish_reason"].as_str().unwrap_or("missing");
        tracing::info!(
            model = %msg["model"],
            finish_reason = finish,
            input = %usage["prompt_tokens"],
            output = %usage["completion_tokens"],
            latency_ms,
            "llm usage"
        );
        for (kind, field) in [("input", "prompt_tokens"), ("output", "completion_tokens")] {
            if let Some(n) = usage[field].as_u64() {
                metrics::counter!("atp_llm_tokens_total", "kind" => kind).increment(n);
            }
        }

        if finish != "stop" {
            bail!("llm finish_reason {finish}");
        }
        if let Some(refusal) = choice["message"]["refusal"].as_str() {
            bail!("llm refused: {refusal}");
        }
        let text = choice["message"]["content"].as_str().unwrap_or_default();
        serde_json::from_str(text).context("llm: message content is not valid JSON")
    }
}
