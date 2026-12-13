//! AI Trade Plan backend.
//!
//! The KMM app POSTs a market snapshot; this service asks Claude for a next-session plan,
//! validates it with the same guardrails as the app, caches it and returns it in the app's
//! `BaseRestResponse<TradePlanResponseEntity>` shape. See README.md for the module map.

pub mod api;
pub mod app;
pub mod config;
pub mod domain;
pub mod error;
pub mod generator;
pub mod infra;
pub mod service;

pub use error::AppError;
