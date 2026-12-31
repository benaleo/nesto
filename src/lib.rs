pub mod auth;
pub mod config;
mod delete;
pub mod error;
pub mod images;
pub mod serve;
pub mod storage;
pub mod storage_config;
pub mod upload;

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::{Json, Router, middleware};
use serde_json::json;
use tokio::sync::Semaphore;
use tracing::{Level, Subscriber};
use tracing_subscriber::filter::{EnvFilter, filter_fn};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Layer, SubscriberExt};

use crate::error::AppError;
use crate::storage::BlobStore;

#[derive(Clone)]
pub struct AppState {
    pub key_hash: [u8; 32],
    pub max_upload_bytes: usize,
    pub store: Arc<dyn BlobStore>,
    pub uploads: Arc<Semaphore>,
    pub conversions: Arc<Semaphore>,
}

impl AppState {
    pub fn new(key_hash: [u8; 32], max_upload_bytes: usize, store: Arc<dyn BlobStore>) -> Self {
        Self {
            key_hash,
            max_upload_bytes,
            store,
            uploads: Arc::new(Semaphore::new(upload::MAX_CONCURRENT)),
            conversions: Arc::new(Semaphore::new(1)),
        }
    }
}

pub fn app(state: AppState) -> Router {
    // the last layer added runs first: log, auth, body limit
    let upload = post(upload::upload)
        .route_layer(DefaultBodyLimit::max(
            state.max_upload_bytes.saturating_add(upload::FRAMING),
        ))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require))
        .route_layer(middleware::from_fn_with_state(
            (state.clone(), "upload"),
            upload::log_request,
        ));
    let delete = post(delete::delete)
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require))
        .route_layer(middleware::from_fn_with_state(
            (state.clone(), "delete"),
            upload::log_request,
        ));
    Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/neon/upload", upload)
        .route("/v1/neon/delete", delete)
        .fallback(async || AppError::NotFound)
        .method_not_allowed_fallback(async || AppError::MethodNotAllowed)
        .with_state(state)
}

async fn healthz() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") }))
}

/// location only: a panic message can carry request data
pub fn panic_hook(info: &std::panic::PanicHookInfo<'_>) {
    let (file, line) = info.location().map_or(("", 0), |l| (l.file(), l.line()));
    tracing::error!(file, line, "panic");
}

pub fn subscriber<W>(rust_log: &str, writer: W) -> impl Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let rust_log = if rust_log.trim().is_empty() {
        "info"
    } else {
        rust_log
    };
    // dependencies can log headers and urls, so no directive may raise them
    let cap = filter_fn(|meta| {
        let noisy = ["aws", "hyper", "rustls", "h2"]
            .iter()
            .any(|p| meta.target().starts_with(p));
        !noisy || *meta.level() <= Level::WARN
    });
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(writer)
                .with_filter(cap),
        )
        .with(EnvFilter::builder().parse_lossy(rust_log))
}
