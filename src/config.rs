//! Settings loaded with figment: config/default.toml → config/<ATP_ENV>.toml → ATP_* env vars.

use figment::{
    providers::{Env, Format, Toml},
    Figment,
};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Settings {
    pub server: ServerSettings,
    pub llm: LlmSettings,
    pub plan: PlanSettings,
    pub cache: CacheSettings,
    pub calendar: CalendarSettings,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerSettings {
    pub bind: String,
    pub handler_timeout_secs: u64,
    pub body_limit_bytes: usize,
}

/// Which wire protocol the model speaks. Add a variant here, a client in `infra/`, and one arm in
/// `infra/llm_factory.rs` to support a new family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmProvider {
    /// Claude Messages API.
    #[default]
    Anthropic,
    /// Chat Completions API: OpenAI, and anything that copies it (Ollama / vLLM / LM Studio for
    /// Llama, Groq, Together, Fireworks, OpenRouter, Gemini's compat endpoint, Azure OpenAI...).
    #[serde(alias = "openai")]
    OpenaiCompatible,
    /// Google Gemini native API (AI Studio key).
    Gemini,
}

/// How an OpenAI-compatible server is asked for JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StructuredOutput {
    /// `response_format: json_schema` (OpenAI, recent Ollama / vLLM).
    #[default]
    JsonSchema,
    /// `response_format: json_object` + schema pasted into the prompt (older / weaker servers).
    JsonObject,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LlmSettings {
    pub enabled: bool,
    #[serde(default)]
    pub provider: LlmProvider,
    pub model: String,
    /// Claude only (`output_config.effort`). Ignored by other providers.
    pub effort: String,
    pub max_tokens: u32,
    pub timeout_secs: u64,
    pub max_retries: u32,
    /// Endpoint root. Unset = the provider's default (api.anthropic.com / api.openai.com/v1).
    #[serde(default)]
    pub base_url: Option<String>,
    /// OpenAI-compatible only.
    #[serde(default)]
    pub structured_output: StructuredOutput,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlanSettings {
    pub rule_fallback: bool,
    pub pivot_tolerance: f64,
    pub level_band_pct: f64,
    pub max_offset_steps: i32,
    pub max_lots: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheBackend {
    Moka,
    Redis,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CacheSettings {
    pub backend: CacheBackend,
    pub min_ttl_secs: u64,
    pub redis_timeout_ms: u64,
    pub moka_max_entries: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CalendarSettings {
    pub holidays: Vec<chrono::NaiveDate>,
}

/// Secrets and endpoints that come only from the environment.
#[derive(Clone)]
pub struct Secrets {
    pub anthropic_api_key: Option<String>,
    /// Key for OpenAI-compatible providers (`LLM_API_KEY`, else `OPENAI_API_KEY`). Local servers need none.
    pub llm_api_key: Option<String>,
    pub redis_url: Option<String>,
}

// Hand-written so the key can never end up in a log line via {:?}.
impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secrets")
            .field("anthropic_api_key", &self.anthropic_api_key.as_ref().map(|_| "***"))
            .field("llm_api_key", &self.llm_api_key.as_ref().map(|_| "***"))
            .field("redis_url", &self.redis_url.as_ref().map(|_| "***"))
            .finish()
    }
}

impl Settings {
    pub fn load() -> Result<Self, Box<figment::Error>> {
        let env = std::env::var("ATP_ENV").unwrap_or_else(|_| "default".to_owned());
        let mut figment = Figment::new().merge(Toml::file("config/default.toml"));
        if env != "default" {
            figment = figment.merge(Toml::file(format!("config/{env}.toml")));
        }
        // ATP_MODEL / ATP_EFFORT / ATP_RULE_FALLBACK are the short names from the spec (§9).
        figment = figment
            .merge(Env::prefixed("ATP_").split("__").ignore(&["ENV"]))
            .merge(Env::raw().only(&["ATP_PROVIDER"]).map(|_| "llm.provider".into()))
            .merge(Env::raw().only(&["ATP_MODEL"]).map(|_| "llm.model".into()))
            .merge(Env::raw().only(&["ATP_EFFORT"]).map(|_| "llm.effort".into()))
            .merge(
                Env::raw()
                    .only(&["ATP_RULE_FALLBACK"])
                    .map(|_| "plan.rule_fallback".into()),
            );
        figment.extract().map_err(Box::new)
    }
}

impl Secrets {
    pub fn from_env() -> Self {
        let non_empty = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Self {
            anthropic_api_key: non_empty("ANTHROPIC_API_KEY"),
            llm_api_key: non_empty("LLM_API_KEY").or_else(|| non_empty("OPENAI_API_KEY")),
            redis_url: non_empty("REDIS_URL"),
        }
    }
}
