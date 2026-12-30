use axum::extract::{Request, State};
use axum::http::{HeaderMap, header};
use axum::middleware::Next;
use axum::response::Response;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::AppState;
use crate::error::AppError;

pub fn verify(headers: &HeaderMap, expected: &[u8; 32]) -> Result<(), AppError> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let (Some(value), None) = (values.next(), values.next()) else {
        return Err(AppError::Unauthorized);
    };
    let key = value
        .to_str()
        .ok()
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(AppError::Unauthorized)?;
    let got = Sha256::digest(key.as_bytes());
    bool::from(got.as_slice().ct_eq(expected))
        .then_some(())
        .ok_or(AppError::Unauthorized)
}

pub(crate) async fn require(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, AppError> {
    verify(req.headers(), &state.key_hash)?;
    Ok(next.run(req).await)
}
