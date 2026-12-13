# ai-trade-plan

Backend for the KMM feature `features/feature-ai-tradeplan`. The app POSTs a market snapshot for
one index; this service asks Claude for a next-session plan, validates it with the same guardrails as
the app, caches it, and returns it in the app's `BaseRestResponse<TradePlanResponseEntity>` shape.

If anything fails, the app shows its own rule-based "Sample plan · AI service offline", so this
service can be rolled out gradually.

## Quick start (no setup needed)

Nothing needs to be pre-installed. The scripts install Rust and build tools, create `.env`, build, and run.

- **Mac / Linux:** open Terminal in this folder and run `./start.sh`
- **Windows:** double-click `start.bat`

When asked for a Groq API key, paste it, or press Enter to run on built-in rule plans. Server: http://localhost:8080.

## What you need

| Need | Why | Where |
|---|---|---|
| Rust 1.82+ (stable) | build | `curl https://sh.rustup.rs -sSf \| sh` (or `brew install rustup`) |
| `ANTHROPIC_API_KEY` | LLM generator. Without it the service runs on the rule generator only. | Secret manager → env. Never commit it. |
| Redis (prod only) | shared plan cache across pods | `REDIS_URL=redis://…`, `ATP_ENV=prod` |
| api-orchestrator gateway route | auth + rate limit (20/min/user) sit in the gateway, not here | `POST /api-orchestrator/genai/trade-plan/v1` → this service |
| NSE 2027 holiday list | `planForDate` and cache TTL skip holidays | `config/default.toml` → `[calendar] holidays` (not published as of 12 Dec 2026) |
| Prometheus scrape | metrics | `GET /metrics` |

## Run

```bash
cargo run                                   # http://0.0.0.0:8080, rule plans only
ANTHROPIC_API_KEY=sk-ant-... cargo run      # LLM plans, rules as fallback
cargo test                                  # 43 tests: contract, validator, client, service, HTTP

curl -s -X POST localhost:8080/api-orchestrator/genai/trade-plan/v1 \
  -H 'content-type: application/json' \
  -d @fixtures/nifty_request.json | jq '.success, .data.bias, (.data.scenarios | length)'
```

Docker: `docker build -t ai-trade-plan . && docker run -p 8080:8080 -e ANTHROPIC_API_KEY ai-trade-plan`.

## Configuration

`config/default.toml` → `config/$ATP_ENV.toml` → `ATP_*` env vars (nested keys use `__`, e.g.
`ATP_LLM__EFFORT=high`). Short names from the spec also work:

| Env | Default | |
|---|---|---|
| `ANTHROPIC_API_KEY` | — | secret |
| `ATP_LLM__PROVIDER` | `anthropic` | `anthropic` \| `openai_compatible` (OpenAI, Llama via Ollama/vLLM/Groq...) |
| `ATP_MODEL` | `claude-opus-5-5` | model id of the chosen provider |
| `LLM_API_KEY` | — | key for `openai_compatible` (falls back to `OPENAI_API_KEY`); not needed for local servers |
| `ATP_LLM__BASE_URL` | provider default | e.g. `http://localhost:11434/v1` for Ollama |
| `ATP_LLM__STRUCTURED_OUTPUT` | `json_schema` | `json_object` for servers without schema support |
| `ATP_EFFORT` | `medium` | Opus 5.5's default, set explicitly. Tune with evals. |
| `ATP_RULE_FALLBACK` | `true` (`false` in prod.toml) | `false` → 503 so the app shows its own labelled sample plan |
| `REDIS_URL` | — | needed when `cache.backend = "redis"` |
| `ATP_ENV` | `default` | `prod` loads `config/prod.toml` |
| `RUST_LOG` | `info` | JSON logs |

## Endpoints

| | |
|---|---|
| `POST /api-orchestrator/genai/trade-plan/v1` | the contract in spec §2 |
| `GET /health` | liveness |
| `GET /metrics` | `atp_requests_total{outcome,source}`, `atp_fallback_total`, `atp_validation_dropped_total{reason}`, `atp_llm_latency_ms`, `atp_llm_tokens_total{kind}`, `atp_llm_model_fallback_total` |

Error codes: `1001` bad input (400) · `1002` no valid plan (422) · `1003` generator unavailable (503) · `1000` internal (500).

## Code map (SOLID, as in spec §3)

```
src/
├── main.rs               server start, graceful shutdown
├── app.rs                composition root: picks concrete types for every trait
├── config.rs             figment Settings + Secrets (redacted Debug)
├── error.rs              AppError → status + envelope
├── api/                  router, envelope, POST handler (raw body → envelope on parse errors)
├── domain/
│   ├── request.rs        TradePlanRequest, validate(), pivot recompute + replace
│   ├── plan.rs           response contract (TradePlan…) + generator output (DraftPlan, ATM offsets)
│   ├── validator.rs      PlanValidator: §7 rules + defined-risk + payoff-direction checks
│   └── strikes.rs        StrikeResolver: offsets → strikes
├── service/              TradePlanService, cache key, SingleFlight
├── generator/            trait PlanGenerator; LlmPlanGenerator (trait LlmClient), RulePlanGenerator, prompt + schema
└── infra/                ClaudeClient (reqwest), Moka/Redis PlanCache, NseCalendar
```

Request flow: handler validates + recomputes pivots → cache → single-flight → LLM → (rules if
allowed) → validator → strike resolver → cache (TTL until 09:15 IST on `planForDate`, min 5 min).

## Things to settle before go-live

1. **R2 in the spec example is ₹1 off.** §2.2 sends `r2 = 25416.57`, but `P + (H − L)` from the last
   session is `25415.57`. With the spec's 0.5 tolerance that request is rejected (see
   `tests/contract.rs`). Check the app's pivot code: if it really computes R2 differently, every
   request will fail. `fixtures/nifty_request.json` has the corrected value.
2. **Rule generator vs `MockTradePlanGenerator.kt`.** `generator/rules.rs` is a sensible port from the
   spec, not a line-by-line port of the Kotlin file. Align them so offline and server plans agree.
3. **Strategy-direction rule (§7.6).** "Net-long calls" is ambiguous for a 1:1 bull call spread (net zero
   by count). The validator compares expiry payoff above the highest strike with payoff below the
   lowest. That is direction-correct for spreads, and naked short legs are rejected as undefined-risk.
4. **NULL vs absent fields.** Optional scenario fields are omitted when empty (like the NO_TRADE example);
   `maxProfit/maxLoss/margin` are sent as `null`. Confirm the app's kotlinx config accepts both.
5. **LLM plan that fails validation** falls through to the rule plan when `rule_fallback = true`, and returns
   422 otherwise.
6. **Phase 2** (spec M5): option chain for lot sizes, strike steps, expiries and premiums → `maxProfit` /
   `maxLoss` / `margin`.
7. **Evals (M4)**: 50–100 historical snapshots; compare `effort` low / medium / high on schema-valid
   rate, scenarios surviving validation, cost and latency.

Claude API details used (verified against platform.claude.com docs, Dec 2026): `anthropic-version:
2026-10-21`; `output_config.format` json_schema (no beta header); `output_config.effort`;
`fallbacks: "default"` with beta `server-side-fallback-2026-07-01`; `stop_reason` must be `end_turn`;
enum casing normalised before parsing because structured outputs don't guarantee it.
