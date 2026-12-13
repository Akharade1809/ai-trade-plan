//! One error type for the whole service. It maps to the app's error envelope and HTTP status (spec §2.3).

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};

use crate::api::envelope::ApiResponse;

/// Error codes the app can see in `error.code`.
pub mod codes {
    pub const INTERNAL: u32 = 1000;
    pub const INVALID_INPUT: u32 = 1001;
    pub const NO_VALID_PLAN: u32 = 1002;
    pub const LLM_UNAVAILABLE: u32 = 1003;
    pub const RATE_LIMITED: u32 = 1004;
}

// Clone is needed because single-flight hands the same result to every waiting request.
#[derive(Debug, Clone, thiserror::Error)]
pub enum AppError {
    #[error("Unsupported instrument: {0}")]
    Unsupported(&'static str),
    #[error("Invalid request: {0}")]
    BadRequest(String),
    #[error("No valid plan could be produced")]
    NoValidPlan,
    #[error("Plan generator unavailable")]
    LlmUnavailable,
    #[error("Rate limited")]
    RateLimited,
    #[error("Internal error")]
    Internal(String),
}

impl AppError {
    pub fn internal(e: impl std::fmt::Display) -> Self {
        Self::Internal(e.to_string())
    }

    pub fn status(&self) -> StatusCode {
        match self {
            Self::Unsupported(_) | Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::NoValidPlan => StatusCode::UNPROCESSABLE_ENTITY,
            Self::LlmUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn code(&self) -> u32 {
        match self {
            Self::Unsupported(_) | Self::BadRequest(_) => codes::INVALID_INPUT,
            Self::NoValidPlan => codes::NO_VALID_PLAN,
            Self::LlmUnavailable => codes::LLM_UNAVAILABLE,
            Self::RateLimited => codes::RATE_LIMITED,
            Self::Internal(_) => codes::INTERNAL,
        }
    }

    /// Short label for metrics and logs.
    pub fn outcome(&self) -> &'static str {
        match self {
            Self::Unsupported(_) | Self::BadRequest(_) => "bad_request",
            Self::NoValidPlan => "no_valid_plan",
            Self::LlmUnavailable => "llm_unavailable",
            Self::RateLimited => "rate_limited",
            Self::Internal(_) => "internal",
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        if let Self::Internal(detail) = &self {
            // Detail goes to logs only; the client gets the generic message.
            tracing::error!(%detail, "internal error");
        }
        let body = ApiResponse::<()>::failure(self.code(), self.to_string_for_client());
        (self.status(), Json(body)).into_response()
    }
}

impl AppError {
    fn to_string_for_client(&self) -> String {
        match self {
            Self::Internal(_) => "Internal error".to_owned(),
            other => other.to_string(),
        }
    }
}
