//! Request body (`TradePlanRequestEntity.kt`, spec §2.2) and its validation.

use serde::{Deserialize, Serialize};

use crate::AppError;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TradePlanRequest {
    pub instrument_key: String,
    pub last_traded_price: f64,
    /// Exactly 4, oldest first. During market hours the last one is today's incomplete candle.
    pub sessions: Vec<Session>,
    pub indicators: Indicators,
    pub pivot_levels: PivotLevels,
    pub structure: Structure,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct Session {
    /// Epoch millis, IST day start.
    pub timestamp: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Trend {
    Uptrend,
    Downtrend,
    Sideways,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Indicators {
    pub ema20: Option<f64>,
    pub ema50: Option<f64>,
    pub rsi14: Option<f64>,
    pub trend: Trend,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct PivotLevels {
    pub pivot: f64,
    pub r1: f64,
    pub r2: f64,
    pub s1: f64,
    pub s2: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Structure {
    pub range_high: f64,
    pub range_low: f64,
    pub higher_highs: u8,
    pub higher_lows: u8,
    pub lower_highs: u8,
    pub lower_lows: u8,
}

impl PivotLevels {
    /// Classic floor pivots from one session.
    pub fn classic(s: &Session) -> Self {
        let p = (s.high + s.low + s.close) / 3.0;
        let range = s.high - s.low;
        Self {
            pivot: p,
            r1: 2.0 * p - s.low,
            s1: 2.0 * p - s.high,
            r2: p + range,
            s2: p - range,
        }
    }

    /// Largest absolute difference between two sets of levels.
    pub fn max_diff(&self, other: &Self) -> f64 {
        [
            self.pivot - other.pivot,
            self.r1 - other.r1,
            self.r2 - other.r2,
            self.s1 - other.s1,
            self.s2 - other.s2,
        ]
        .into_iter()
        .map(f64::abs)
        .fold(0.0, f64::max)
    }
}

impl TradePlanRequest {
    pub fn last_session(&self) -> &Session {
        // validate() guarantees exactly 4 sessions; this is only reached after it.
        self.sessions.last().expect("validated request has sessions")
    }

    /// Segment part of `SEGMENT|name`, e.g. `NSE_INDEX`.
    pub fn segment(&self) -> &str {
        self.instrument_key.split('|').next().unwrap_or_default()
    }

    /// Shape and sanity checks. Run before anything else touches the request.
    pub fn validate(&self) -> Result<(), AppError> {
        let mut parts = self.instrument_key.split('|');
        let segment = parts.next().unwrap_or_default();
        let name = parts.next().unwrap_or_default();
        if !segment.ends_with("_INDEX") {
            return Err(AppError::Unsupported("indices only"));
        }
        if name.trim().is_empty() || self.instrument_key.len() > 64 {
            return Err(AppError::BadRequest("bad instrumentKey".into()));
        }
        if self.sessions.len() != 4 {
            return Err(AppError::BadRequest("need 4 sessions".into()));
        }
        if !self.sessions.windows(2).all(|w| w[0].timestamp < w[1].timestamp) {
            return Err(AppError::BadRequest("sessions must be oldest first".into()));
        }
        for s in &self.sessions {
            let finite = [s.open, s.high, s.low, s.close]
                .iter()
                .all(|v| v.is_finite() && *v > 0.0);
            if !finite || !(s.low <= s.open.min(s.close) && s.high >= s.open.max(s.close)) {
                return Err(AppError::BadRequest("inconsistent OHLC".into()));
            }
        }
        if !self.last_traded_price.is_finite() || self.last_traded_price <= 0.0 {
            return Err(AppError::BadRequest("bad LTP".into()));
        }
        let optional = [self.indicators.ema20, self.indicators.ema50, self.indicators.rsi14];
        if optional.iter().flatten().any(|v| !v.is_finite()) {
            return Err(AppError::BadRequest("bad indicators".into()));
        }
        if let Some(rsi) = self.indicators.rsi14 {
            if !(0.0..=100.0).contains(&rsi) {
                return Err(AppError::BadRequest("rsi14 out of range".into()));
            }
        }
        Ok(())
    }

    /// Don't trust the client's pivots (spec §4): recompute from the last session, reject if
    /// they differ by more than `tolerance`, and use the server's values from here on so
    /// tampered numbers never reach the LLM prompt.
    pub fn verify_and_replace_pivots(&mut self, tolerance: f64) -> Result<(), AppError> {
        let server = PivotLevels::classic(self.last_session());
        let diff = server.max_diff(&self.pivot_levels);
        if !diff.is_finite() || diff > tolerance {
            tracing::warn!(
                instrument = %self.instrument_key,
                diff,
                "client pivots differ from server recomputation"
            );
            return Err(AppError::BadRequest("pivot levels do not match last session".into()));
        }
        self.pivot_levels = server;
        Ok(())
    }
}
