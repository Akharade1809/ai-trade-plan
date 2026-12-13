//! Claude Messages API over raw HTTP (there is no official Rust SDK). Spec §6.4.
//!
//! * Structured output via `output_config.format` (json_schema): no regex parsing.
//! * `output_config.effort` set explicitly (Opus 5.5 defaults to medium; thinking is always on).
//! * Server-side refusal fallback: `fallbacks: "default"` + `server-side-fallback-2026-07-01`.
//! * `stop_reason` is checked before content is read; only `end_turn` is accepted.
//! * Retries only 429 / 5xx / connect errors, max `max_retries`, honouring `retry-after`,
//!   all inside one overall deadline so a slow call never outlives the handler.

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use serde_json::{json, Value};

use crate::{
    config::LlmSettings,
    generator::llm::LlmClient,
    infra::retry::{error_chain, retry_after, with_retries, Attempt},
};

const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";

pub const API_VERSION: &str = "2026-10-21";
pub const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

pub struct ClaudeClient {
    http: reqwest::Client,
    api_key: String,
    url: String,
    model: String,
    effort: String,
    max_tokens: u32,
    max_retries: u32,
    deadline: Duration,
}

impl ClaudeClient {
    pub fn new(settings: &LlmSettings, api_key: String) -> anyhow::Result<Self> {
        let deadline = Duration::from_secs(settings.timeout_secs);
        let http = reqwest::Client::builder()
            .timeout(deadline)
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            http,
            api_key,
            url: format!(
                "{}/v1/messages",
                settings.base_url.as_deref().unwrap_or(DEFAULT_BASE_URL).trim_end_matches('/')
            ),
            model: settings.model.clone(),
            effort: settings.effort.clone(),
            max_tokens: settings.max_tokens,
            max_retries: settings.max_retries,
            deadline,
        })
    }

    fn body(&self, system: &str, user: &str, schema: &Value) -> Value {
        json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "fallbacks": "default",
            "system": [{ "type": "text", "text": system, "cache_control": { "type": "ephemeral", "ttl": "1h" } }],
            "output_config": {
                "effort": self.effort,
                "format": { "type": "json_schema", "schema": schema }
            },
            "messages": [{ "role": "user", "content": user }]
        })
    }

    async fn send_once(&self, body: &Value) -> Result<Value, Attempt> {
        let resp = self
            .http
            .post(&self.url)
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", API_VERSION)
            .header("anthropic-beta", FALLBACK_BETA)
            .json(body)
            .send()
            .await
            .map_err(|e| {
                if e.is_connect() || e.is_timeout() {
                    Attempt::Retry {
                        after: None,
                        err: anyhow!("claude transport: {}", error_chain(&e)),
                    }
                } else {
                    Attempt::Fatal(anyhow!("claude transport: {}", error_chain(&e)))
                }
            })?;

        let status = resp.status();
        let retry_after = retry_after(resp.headers());
        let text = resp
            .text()
            .await
            .map_err(|e| Attempt::Fatal(anyhow!("claude body: {e}")))?;

        if status.is_success() {
            return serde_json::from_str(&text)
                .map_err(|e| Attempt::Fatal(anyhow!("claude: response is not JSON: {e}")));
        }
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let err = anyhow!("claude http {status}: {message}");
        if status.as_u16() == 429 || status.is_server_error() {
            Err(Attempt::Retry {
                after: retry_after,
                err,
            })
        } else {
            Err(Attempt::Fatal(err))
        }
    }

    async fn send_with_retries(&self, body: &Value) -> anyhow::Result<Value> {
        with_retries("claude", self.max_retries, || self.send_once(body)).await
    }
}

#[async_trait::async_trait]
impl LlmClient for ClaudeClient {
    async fn complete_json(&self, system: &str, user: &str, schema: &Value) -> anyhow::Result<Value> {
        let started = Instant::now();
        let body = self.body(system, user, schema);
        let msg = tokio::time::timeout(self.deadline, self.send_with_retries(&body))
            .await
            .map_err(|_| anyhow!("claude: deadline of {:?} exceeded", self.deadline))??;
        let latency_ms = started.elapsed().as_millis() as f64;
        metrics::histogram!("atp_llm_latency_ms").record(latency_ms);

        let usage = &msg["usage"];
        let fallback_ran = usage["iterations"]
            .as_array()
            .is_some_and(|its| its.iter().any(|i| i["type"] == "fallback_message"));
        let stop_reason = msg["stop_reason"].as_str().unwrap_or("missing");
        tracing::info!(
            model = %msg["model"],
            stop_reason,
            fallback_ran,
            input = %usage["input_tokens"],
            output = %usage["output_tokens"],
            cache_read = %usage["cache_read_input_tokens"],
            cache_write = %usage["cache_creation_input_tokens"],
            latency_ms,
            "claude usage"
        );
        for (kind, field) in [
            ("input", "input_tokens"),
            ("output", "output_tokens"),
            ("cache_read", "cache_read_input_tokens"),
            ("cache_write", "cache_creation_input_tokens"),
        ] {
            if let Some(n) = usage[field].as_u64() {
                metrics::counter!("atp_llm_tokens_total", "kind" => kind).increment(n);
            }
        }
        if fallback_ran {
            metrics::counter!("atp_llm_model_fallback_total").increment(1);
        }

        // Check stop_reason before reading content: refusal / max_tokens / anything else fails.
        match stop_reason {
            "end_turn" => {}
            "refusal" => bail!("claude refused (category {})", msg["stop_details"]["category"]),
            other => bail!("claude stop_reason {other}"),
        }

        // Content can also hold thinking and fallback blocks: keep text blocks only.
        let text: String = msg["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        serde_json::from_str(&text).context("claude: text block is not valid JSON")
    }
}
