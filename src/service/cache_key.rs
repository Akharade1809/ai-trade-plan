//! Plans are per index per next session, not per tick (spec §5.1). The key covers the inputs
//! that change the plan, with LTP in ₹10 buckets so tiny moves don't bust the cache.
//!
//! After market close the last session is final, so every user of an index shares one key.
//! During market hours the last candle moves and the key churns; single-flight and the
//! minimum TTL keep that to one LLM call per change, not one per user.

use sha2::{Digest, Sha256};

use crate::domain::request::TradePlanRequest;

pub const KEY_VERSION: &str = "atp:v1";

pub fn cache_key(req: &TradePlanRequest, plan_for: i64) -> String {
    let last = req.last_session();
    let ltp_bucket = (req.last_traded_price / 10.0).round() as i64;
    let closed = format!("{}:{:.2}:{:.2}:{:.2}", last.timestamp, last.high, last.low, last.close);
    let digest = Sha256::digest(format!("{closed}|{ltp_bucket}"));
    format!("{KEY_VERSION}:{}:{}:{:x}", req.instrument_key, plan_for, digest)
}
