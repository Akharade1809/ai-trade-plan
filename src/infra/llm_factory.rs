//! Picks the concrete `LlmClient` from config. This is the ONLY place that maps
//! `llm.provider` to a type; the rest of the service sees `Arc<dyn LlmClient>`.
//!
//! New provider: add a variant to `config::LlmProvider`, write `infra/<name>.rs` implementing
//! `LlmClient`, add one arm below.

use std::sync::Arc;

use crate::{
    config::{LlmProvider, LlmSettings, Secrets},
    generator::llm::LlmClient,
    infra::{claude::ClaudeClient, gemini::GeminiClient, openai::OpenAiCompatClient},
};

/// `Ok(None)` = LLM disabled or no key configured (the service then runs on rules only).
pub fn build_client(settings: &LlmSettings, secrets: &Secrets) -> anyhow::Result<Option<Arc<dyn LlmClient>>> {
    if !settings.enabled {
        return Ok(None);
    }
    let client: Arc<dyn LlmClient> = match settings.provider {
        LlmProvider::Anthropic => match &secrets.anthropic_api_key {
            Some(key) => Arc::new(ClaudeClient::new(settings, key.clone())?),
            None => {
                tracing::warn!("provider=anthropic but ANTHROPIC_API_KEY not set: LLM generator disabled");
                return Ok(None);
            }
        },
        LlmProvider::Gemini => match &secrets.llm_api_key {
            Some(key) => Arc::new(GeminiClient::new(settings, key.clone())?),
            None => {
                tracing::warn!("provider=gemini but LLM_API_KEY not set: LLM generator disabled");
                return Ok(None);
            }
        },
        LlmProvider::OpenaiCompatible => {
            // A key is optional only when pointing at a local server.
            if secrets.llm_api_key.is_none() && settings.base_url.is_none() {
                tracing::warn!("provider=openai_compatible but LLM_API_KEY not set: LLM generator disabled");
                return Ok(None);
            }
            Arc::new(OpenAiCompatClient::new(settings, secrets.llm_api_key.clone())?)
        }
    };
    tracing::info!(provider = ?settings.provider, model = %settings.model, "LLM generator enabled");
    Ok(Some(client))
}
