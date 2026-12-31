use axum::Json;
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout, timeout_at};
use tracing::Instrument;
use uuid::Uuid;

use crate::AppState;
use crate::error::AppError;
use crate::storage_config::StorageConfig;
use crate::upload::{
    Arrival, BODY_TIMEOUT, NoDrain, PUT_GRACE, REQUEST_DEADLINE, parse_folder, put_timeout,
};

const MAX_BODY: usize = 4096;

pub(crate) async fn delete(
    State(state): State<AppState>,
    req: Request,
) -> Result<Response, AppError> {
    let Arrival(arrival, id) = Arrival::of(&req);
    let storage = StorageConfig::from_headers(req.headers())?;

    let read = timeout_at(
        Instant::now() + BODY_TIMEOUT,
        to_bytes(req.into_body(), MAX_BODY),
    )
    .await;
    let Ok(body) = read else {
        let mut res = AppError::Validation.into_response();
        res.extensions_mut().insert(NoDrain);
        return Ok(res);
    };
    let path = parse_body(&body.map_err(|_| AppError::Validation)?)?;

    let limit = put_timeout(Instant::now(), arrival + REQUEST_DEADLINE)?;
    timeout(
        limit + PUT_GRACE,
        state.store.delete(&storage, &path, limit),
    )
    .instrument(tracing::warn_span!("delete", request_id = %id))
    .await
    .map_err(|_| AppError::StorageUnavailable)??;

    let body = json!({ "path": path, "bucket": storage.bucket, "deleted": true });
    Ok(Json(body).into_response())
}

fn parse_body(body: &[u8]) -> Result<String, AppError> {
    let Ok(Value::Object(mut fields)) = serde_json::from_slice(body) else {
        return Err(AppError::Validation);
    };
    match (fields.remove("path"), fields.is_empty()) {
        (Some(Value::String(path)), true) if is_upload_path(&path) => Ok(path),
        _ => Err(AppError::Validation),
    }
}

/// only keys that upload can produce: `[folder/]{uuid v4}.{ext}`
fn is_upload_path(path: &str) -> bool {
    let name = match path.rsplit_once('/') {
        Some((folder, name)) if matches!(parse_folder(folder), Ok(Some(_))) => name,
        Some(_) => return false,
        None => path,
    };
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    Uuid::try_parse(stem).is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == stem)
        && (1..=10).contains(&ext.len())
        && ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}
