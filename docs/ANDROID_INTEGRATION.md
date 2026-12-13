# AI Trade Plan: Android integration guide

Audience: Android / KMM developers wiring `features/feature-ai-tradeplan` to the `ai-trade-plan` backend.

The app POSTs a market snapshot for one index. The backend returns a next-session trade plan inside the standard `BaseRestResponse<T>` envelope. If the call fails for any reason, the app falls back to its own rule-based plan, labelled "Sample plan · AI service offline".

Not verified here: the app-side module and file names below (`TradePlanRequestEntity`, `MockTradePlanGenerator.kt`, `BaseRestResponse`) come from the backend README and code comments. Adjust to the real names in the KMM repo.

---

## 1. Quick start

### Run the backend locally

```bash
cd ai-trade-plan
./run.sh            # http://0.0.0.0:8080 (rule plans only without ANTHROPIC_API_KEY)
./run.sh --smoke    # one-shot request against fixtures/nifty_request.json
```

Set `ANTHROPIC_API_KEY` in `.env` to get LLM plans. Without it, `source` is `rules` (still a valid plan).

### Point the app at it

| Target | Base URL |
|---|---|
| Android emulator -> host machine | `http://10.0.2.2:8080` |
| Physical device, same Wi-Fi | `http://<mac-lan-ip>:8080` |
| Staging / prod | via api-orchestrator gateway (auth + 20 req/min/user live there) |

Local HTTP is cleartext. For debug builds only, allow it via `network_security_config.xml`:

```xml
<network-security-config>
  <domain-config cleartextTrafficPermitted="true">
    <domain includeSubdomains="false">10.0.2.2</domain>
  </domain-config>
</network-security-config>
```

Reference it from the debug manifest: `android:networkSecurityConfig="@xml/network_security_config"`. Never ship it in release.

---

## 2. API contract

```
POST /api-orchestrator/genai/trade-plan/v1
Content-Type: application/json
```

The gateway adds auth. The service itself has no auth when run locally.

### 2.1 Request

Example: `fixtures/nifty_request.json`.

| Field | Type | Rules |
|---|---|---|
| `instrumentKey` | String | `SEGMENT\|Name`, segment must end in `_INDEX` (e.g. `NSE_INDEX\|Nifty 50`). Indices only. Max 64 chars. |
| `lastTradedPrice` | Double | > 0, finite |
| `sessions` | List<Session> | **Exactly 4**, oldest first, timestamps strictly ascending. During market hours the last one is today's incomplete candle. |
| `sessions[].timestamp` | Long | Epoch millis, IST day start |
| `sessions[].open/high/low/close` | Double | > 0; `low <= min(open, close)` and `high >= max(open, close)` |
| `indicators.ema20`, `ema50`, `rsi14` | Double? | Nullable. `rsi14` must be 0..100. |
| `indicators.trend` | Enum | `UPTREND` \| `DOWNTREND` \| `SIDEWAYS` |
| `pivotLevels` | `pivot, r1, r2, s1, s2` (Double) | **Must match classic floor pivots of the last session within 0.5.** Server recomputes and rejects otherwise. |
| `structure` | `rangeHigh, rangeLow` (Double); `higherHighs, higherLows, lowerHighs, lowerLows` (Int, 0..255) | |

Pivot formulas (last session H, L, C):

```
P  = (H + L + C) / 3
R1 = 2P - L      S1 = 2P - H
R2 = P + (H - L) S2 = P - (H - L)
```

> Known issue: the spec example sends `r2 = 25416.57` but the formula gives `25415.57`. That request is rejected with 1001. Make sure the app uses the formula above. Use `fixtures/nifty_request.json` (corrected) for testing.

Also enforced server-side: every level must sit within +-3% of LTP. Body limit 16 KB.

### 2.2 Response (success)

```json
{
  "success": true,
  "data": {
    "planForDate": 1796236200000,
    "bias": "BULLISH",
    "confidence": 82,
    "scenarios": [ ... ],
    "rationale": ["...", "..."]
  }
}
```

| Field | Type | Notes |
|---|---|---|
| `planForDate` | Long | Epoch millis, IST midnight of the next trading day (skips weekends and holidays) |
| `bias` | Enum | `BULLISH` \| `BEARISH` \| `NEUTRAL` |
| `confidence` | Int | 0..100 |
| `scenarios` | List<Scenario> | Typically 3: bullish, bearish, no-trade |
| `rationale` | List<String> | Bullet points to show the user |

**Scenario**

| Field | Type | Present when |
|---|---|---|
| `type` | Enum `BULLISH` \| `BEARISH` \| `NO_TRADE` | always |
| `triggerCondition` | Enum `SUSTAIN_ABOVE` \| `SUSTAIN_BELOW` \| `RANGE_BOUND` | always |
| `triggerPrice` | Double | always |
| `upperBound` | Double? | `NO_TRADE` / `RANGE_BOUND` (lower = `triggerPrice`) |
| `target1`, `target2`, `stopLoss` | Double? | directional scenarios |
| `note` | String? | optional |
| `strategy` | Strategy? | directional scenarios; absent for `NO_TRADE` |

**Strategy**: `name` (String), `legs` (List<Leg>), `maxProfit`, `maxLoss`, `margin` (Double?, **currently always `null`**, phase 2: hide in UI when null).

**Leg**: `side` (`BUY`\|`SELL`), `optionType` (`CE`\|`PE`), `strike` (Double), `expiryType` (`WEEKLY`\|`MONTHLY`), `lots` (Int, 1..10).

Notes for the client:
- Optional scenario fields are **omitted** (not `null`) when empty. `maxProfit/maxLoss/margin` are sent as explicit `null`. Your JSON config must accept both (`explicitNulls = false`, defaults on every nullable).
- `riskReward` is **not** sent. Compute it in the app: `abs(target1 - triggerPrice) / abs(triggerPrice - stopLoss)`.
- Strategies are defined-risk only (spreads); no naked short legs.
- Unknown enum values: map to a safe default or fail the parse so the fallback plan shows (`coerceInputValues = true` with defaults, or `ignoreUnknownKeys = true` for extra fields).

### 2.3 Response (error)

```json
{ "success": false, "error": { "code": 1001, "message": "Invalid request: need 4 sessions" } }
```

| code | HTTP | Meaning | App action |
|---|---|---|---|
| 1001 | 400 | Bad input (shape, indices-only, pivots mismatch) | Log; this is an app bug. Show fallback plan. |
| 1002 | 422 | No valid plan produced | Show fallback plan |
| 1003 | 503 | Generator unavailable (LLM down, fallback off in prod) | Show fallback plan |
| 1004 | 429 | Rate limited (gateway, 20/min/user) | Show fallback plan, don't retry immediately |
| 1000 | 500 | Internal | Show fallback plan; retry once with backoff |

Rule: **any failure -> existing rule-based plan with the "AI service offline" label.** Never block the screen.

### 2.4 Caching and latency

- Server caches per instrument + inputs until 09:15 IST of `planForDate` (min 5 min). Repeat calls are cheap (`cache_hit`).
- LLM path can take several seconds (server timeout 45-50 s). Rule path ~1 ms.
- Set client read timeout to **>= 55 s**, show a loading/skeleton state, and make the call cancellable with the screen's scope.
- Cache the last successful plan in the app keyed by `instrumentKey + planForDate`; don't re-call within the same session unless the user refreshes.

---

## 3. Kotlin models (kotlinx.serialization)

```kotlin
@Serializable
data class TradePlanRequestEntity(
    val instrumentKey: String,
    val lastTradedPrice: Double,
    val sessions: List<SessionEntity>,
    val indicators: IndicatorsEntity,
    val pivotLevels: PivotLevelsEntity,
    val structure: StructureEntity,
)

@Serializable
data class SessionEntity(
    val timestamp: Long,
    val open: Double, val high: Double, val low: Double, val close: Double,
)

@Serializable
data class IndicatorsEntity(
    val ema20: Double? = null,
    val ema50: Double? = null,
    val rsi14: Double? = null,
    val trend: Trend,
)

@Serializable
enum class Trend { UPTREND, DOWNTREND, SIDEWAYS }

@Serializable
data class PivotLevelsEntity(
    val pivot: Double, val r1: Double, val r2: Double, val s1: Double, val s2: Double,
)

@Serializable
data class StructureEntity(
    val rangeHigh: Double, val rangeLow: Double,
    val higherHighs: Int, val higherLows: Int, val lowerHighs: Int, val lowerLows: Int,
)

// ---- response ----

@Serializable
data class BaseRestResponse<T>(
    val success: Boolean,
    val data: T? = null,
    val error: ApiError? = null,
)

@Serializable
data class ApiError(val code: Int, val message: String)

@Serializable
data class TradePlanResponseEntity(
    val planForDate: Long,
    val bias: MarketBias,
    val confidence: Int,
    val scenarios: List<ScenarioEntity>,
    val rationale: List<String> = emptyList(),
)

@Serializable enum class MarketBias { BULLISH, BEARISH, NEUTRAL }
@Serializable enum class ScenarioType { BULLISH, BEARISH, NO_TRADE }
@Serializable enum class TriggerCondition { SUSTAIN_ABOVE, SUSTAIN_BELOW, RANGE_BOUND }
@Serializable enum class Side { BUY, SELL }
@Serializable enum class OptionType { CE, PE }
@Serializable enum class ExpiryType { WEEKLY, MONTHLY }

@Serializable
data class ScenarioEntity(
    val type: ScenarioType,
    val triggerCondition: TriggerCondition,
    val triggerPrice: Double,
    val upperBound: Double? = null,
    val target1: Double? = null,
    val target2: Double? = null,
    val stopLoss: Double? = null,
    val note: String? = null,
    val strategy: StrategyEntity? = null,
)

@Serializable
data class StrategyEntity(
    val name: String,
    val legs: List<LegEntity>,
    val maxProfit: Double? = null,
    val maxLoss: Double? = null,
    val margin: Double? = null,
)

@Serializable
data class LegEntity(
    val side: Side,
    val optionType: OptionType,
    val strike: Double,
    val expiryType: ExpiryType = ExpiryType.WEEKLY,
    val lots: Int = 1,
)
```

Json config:

```kotlin
val json = Json {
    ignoreUnknownKeys = true   // server may add fields
    explicitNulls = false      // omit null on request, tolerate absent on response
    coerceInputValues = true   // unknown enum -> default (only for enums with defaults)
}
```

`@Serializable` enums use the constant name as the wire value, which already matches the server (`UPTREND`, `NO_TRADE`, `SUSTAIN_ABOVE`, ...).

---

## 4. Network layer (Ktor example)

Use whatever the app already has (Retrofit/OkHttp or Ktor). Ktor shape:

```kotlin
interface TradePlanApi {
    suspend fun getTradePlan(req: TradePlanRequestEntity): BaseRestResponse<TradePlanResponseEntity>
}

class TradePlanApiImpl(private val client: HttpClient) : TradePlanApi {
    override suspend fun getTradePlan(req: TradePlanRequestEntity) =
        client.post("api-orchestrator/genai/trade-plan/v1") {
            contentType(ContentType.Application.Json)
            setBody(req)
            timeout { requestTimeoutMillis = 55_000 }
        }.body<BaseRestResponse<TradePlanResponseEntity>>()
}
```

Retrofit equivalent:

```kotlin
interface TradePlanService {
    @POST("api-orchestrator/genai/trade-plan/v1")
    suspend fun getTradePlan(@Body req: TradePlanRequestEntity): BaseRestResponse<TradePlanResponseEntity>
}
```

Note: 4xx/5xx responses **still carry the JSON envelope**. With Retrofit/Ktor, read the error body (`HttpException.response()?.errorBody()`, or Ktor `expectSuccess = false`) and parse `BaseRestResponse` so `error.code` is available. If parsing fails, treat as 1000.

---

## 5. Repository + fallback

```kotlin
class TradePlanRepository(
    private val api: TradePlanApi,
    private val offline: MockTradePlanGenerator,   // existing rule-based generator
) {
    suspend fun plan(input: TradePlanInput): TradePlanResult = try {
        val res = api.getTradePlan(input.toRequest())
        val data = res.data
        if (res.success && data != null && data.scenarios.isNotEmpty()) {
            TradePlanResult.Ai(data)
        } else {
            TradePlanResult.Sample(offline.generate(input), reason = res.error?.code)
        }
    } catch (e: CancellationException) {
        throw e                                     // never swallow cancellation
    } catch (e: Exception) {
        TradePlanResult.Sample(offline.generate(input), reason = null)
    }
}

sealed interface TradePlanResult {
    data class Ai(val plan: TradePlanResponseEntity) : TradePlanResult
    data class Sample(val plan: TradePlan, val reason: Int?) : TradePlanResult  // show "AI service offline"
}
```

### Building the request

```kotlin
fun TradePlanInput.toRequest(): TradePlanRequestEntity {
    val last = sessions.last()
    val p = (last.high + last.low + last.close) / 3.0
    val range = last.high - last.low
    return TradePlanRequestEntity(
        instrumentKey = instrumentKey,
        lastTradedPrice = ltp,
        sessions = sessions.map { SessionEntity(it.timestamp, it.open, it.high, it.low, it.close) },
        indicators = IndicatorsEntity(ema20, ema50, rsi14, trend),
        pivotLevels = PivotLevelsEntity(
            pivot = p, r1 = 2 * p - last.low, r2 = p + range, s1 = 2 * p - last.high, s2 = p - range,
        ),
        structure = structure,
    )
}
```

Checklist before sending (otherwise 1001):
- Index instruments only. Hide the AI plan entry point for stocks/F&O.
- Exactly 4 sessions, oldest first, valid OHLC.
- Pivots from the **last** session (including today's incomplete candle during market hours) with the formulas above.

---

## 6. UI mapping

| Data | UI |
|---|---|
| `bias` + `confidence` | Header chip (Bullish / Bearish / Neutral) + confidence % |
| `scenarios[]` | One card per scenario; order as received |
| `triggerCondition` | `SUSTAIN_ABOVE` -> "Sustains above {triggerPrice}", `SUSTAIN_BELOW` -> "Sustains below {triggerPrice}", `RANGE_BOUND` -> "Range {triggerPrice} to {upperBound}" |
| `target1/2`, `stopLoss` | Level rows; compute risk:reward client-side |
| `strategy.legs` | Leg table: `BUY 25300 CE Weekly x1` |
| `maxProfit/maxLoss/margin` | Show only when non-null (always null for now) |
| `rationale` | Bullet list under "Why" |
| `planForDate` | "Plan for {date}" formatted in IST |
| `Sample` result | Existing "Sample plan · AI service offline" label |

Add a disclaimer near the plan: not investment advice, educational/informational.

Format prices with the app's existing price formatter, 2 decimals. Server levels are already rounded to the index tick.

---

## 7. Testing

1. **Contract test**: parse `fixtures/spec_response_data.json` (wrapped in `{"success":true,"data":...}`) and the live smoke output with the `Json` config above. Check absent optional fields and `null` strategy fields both parse.
2. **Happy path**: `./run.sh`, emulator, call with `fixtures/nifty_request.json` values. Expect `success=true`, 3 scenarios, `bias=BULLISH`.
3. **Fallback paths**: stop the server (connection refused), return 1001 (send 3 sessions), return 1003. All must show the sample plan.
4. **Pivot mismatch**: tweak `r2` by 1.0, expect 1001. Confirms the app's pivot code matches the server.
5. **Cancellation**: leave the screen mid-request; no crash, no stale UI update.
6. **Timeout**: throttle network; loading state persists, then fallback after the timeout.

curl for manual checks:

```bash
curl -s -X POST localhost:8080/api-orchestrator/genai/trade-plan/v1 \
  -H 'content-type: application/json' -d @fixtures/nifty_request.json | jq .
```

---

## 8. Open items to settle with backend

1. R2 formula mismatch (see 2.1): confirm the app's pivot code before go-live.
2. Rule generator parity: backend `generator/rules.rs` is not a line-by-line port of `MockTradePlanGenerator.kt`, so offline and server plans may differ.
3. NULL vs absent: confirm the app's kotlinx config accepts both (section 3 does).
4. `maxProfit/maxLoss/margin`: null until phase 2 (option chain + margin API).
5. Prod config: `rule_fallback = false`, so failures return 503 and the app shows its own sample plan.
6. NSE 2027 holiday list not yet configured; `planForDate` may land on a holiday after 2026-12-31.
7. Gateway route `POST /api-orchestrator/genai/trade-plan/v1` -> this service must exist before the app can call staging/prod.
