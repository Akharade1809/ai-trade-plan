//! Retry loop shared by the HTTP LLM clients. Only 429 / 5xx / connect errors are retried.

use std::{future::Future, time::Duration};

pub enum Attempt {
    Retry {
        after: Option<Duration>,
        err: anyhow::Error,
    },
    Fatal(anyhow::Error),
}

/// 500ms, 1s, 2s ... plus up to 250ms of jitter so concurrent retries don't line up.
pub fn backoff(attempt: u32) -> Duration {
    let base = 500u64.saturating_mul(1 << attempt.min(5));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    Duration::from_millis(base + u64::from(nanos % 250))
}

/// Parses a `retry-after` header given in seconds.
pub fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(Duration::from_secs_f64)
}

pub async fn with_retries<T, F, Fut>(label: &str, max_retries: u32, mut send_once: F) -> anyhow::Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, Attempt>>,
{
    let mut attempt = 0;
    loop {
        match send_once().await {
            Ok(v) => return Ok(v),
            Err(Attempt::Fatal(e)) => return Err(e),
            Err(Attempt::Retry { after, err }) => {
                if attempt >= max_retries {
                    return Err(err);
                }
                let wait = after.unwrap_or_else(|| backoff(attempt));
                tracing::warn!(error = %err, attempt, wait_ms = wait.as_millis() as u64, "{label} call failed, retrying");
                tokio::time::sleep(wait).await;
                attempt += 1;
            }
        }
    }
}

/// `Display` of a reqwest error stops at "error sending request"; this appends the underlying
/// causes (DNS failure, connection refused, TLS, proxy...) so the log says why.
pub fn error_chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut src = e.source();
    while let Some(s) = src {
        out.push_str(": ");
        out.push_str(&s.to_string());
        src = s.source();
    }
    out
}
