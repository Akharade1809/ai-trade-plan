//! Plan cache. Moka for a single node / dev, Redis for a shared prod cache.
//! A cache problem never fails a request: errors and timeouts count as a miss.

use std::time::{Duration, Instant};

use moka::{future::Cache, Expiry};
use redis::{aio::ConnectionManager, AsyncCommands};

use crate::domain::plan::TradePlan;

#[async_trait::async_trait]
pub trait PlanCache: Send + Sync {
    async fn get(&self, key: &str) -> Option<TradePlan>;
    async fn put(&self, key: &str, plan: &TradePlan, ttl: Duration);
}

// ------------------------------------------------------------------------------- moka

#[derive(Clone)]
struct Entry {
    plan: TradePlan,
    ttl: Duration,
}

/// Each entry carries its own TTL (until the next market open), so expiry is per entry.
struct PerEntryTtl;

impl Expiry<String, Entry> for PerEntryTtl {
    fn expire_after_create(&self, _key: &String, value: &Entry, _now: Instant) -> Option<Duration> {
        Some(value.ttl)
    }
}

pub struct MokaPlanCache {
    inner: Cache<String, Entry>,
}

impl MokaPlanCache {
    pub fn new(max_entries: u64) -> Self {
        Self {
            inner: Cache::builder()
                .max_capacity(max_entries)
                .expire_after(PerEntryTtl)
                .build(),
        }
    }
}

#[async_trait::async_trait]
impl PlanCache for MokaPlanCache {
    async fn get(&self, key: &str) -> Option<TradePlan> {
        self.inner.get(key).await.map(|e| e.plan)
    }

    async fn put(&self, key: &str, plan: &TradePlan, ttl: Duration) {
        self.inner
            .insert(
                key.to_owned(),
                Entry {
                    plan: plan.clone(),
                    ttl,
                },
            )
            .await;
    }
}

// ------------------------------------------------------------------------------ redis

pub struct RedisPlanCache {
    conn: ConnectionManager,
    timeout: Duration,
}

impl RedisPlanCache {
    pub async fn connect(url: &str, timeout: Duration) -> anyhow::Result<Self> {
        let client = redis::Client::open(url)?;
        let conn = tokio::time::timeout(Duration::from_secs(5), ConnectionManager::new(client)).await??;
        Ok(Self { conn, timeout })
    }
}

#[async_trait::async_trait]
impl PlanCache for RedisPlanCache {
    async fn get(&self, key: &str) -> Option<TradePlan> {
        let mut conn = self.conn.clone();
        match tokio::time::timeout(self.timeout, conn.get::<_, Option<String>>(key)).await {
            Ok(Ok(Some(json))) => serde_json::from_str(&json)
                .inspect_err(|e| tracing::warn!(error = %e, "cached plan failed to parse"))
                .ok(),
            Ok(Ok(None)) => None,
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "redis get failed");
                None
            }
            Err(_) => {
                tracing::warn!("redis get timed out");
                None
            }
        }
    }

    async fn put(&self, key: &str, plan: &TradePlan, ttl: Duration) {
        let Ok(json) = serde_json::to_string(plan) else { return };
        let mut conn = self.conn.clone();
        let ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX).max(1);
        match tokio::time::timeout(self.timeout, conn.pset_ex::<_, _, ()>(key, json, ms)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!(error = %e, "redis put failed"),
            Err(_) => tracing::warn!("redis put timed out"),
        }
    }
}
