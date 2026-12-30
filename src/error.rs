use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::upload::SLOT_WAIT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppError {
    Unauthorized,
    NotFound,
    MethodNotAllowed,
    FileTooLarge,
    Validation,
    UnsupportedConvert,
    UnsupportedImage,
    ImageTooLarge,
    InvalidStorageConfig,
    StorageAccessDenied,
    BucketNotFound,
    Internal,
    StorageUnavailable,
    Busy,
}

#[derive(Clone, Copy)]
pub(crate) struct ErrorCode(pub &'static str);

impl AppError {
    fn parts(self) -> (StatusCode, &'static str, &'static str) {
        use StatusCode as S;
        const INVALID: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;
        match self {
            Self::Unauthorized => (S::UNAUTHORIZED, "unauthorized", "missing or wrong api key"),
            Self::NotFound => (S::NOT_FOUND, "not_found", "no such route"),
            Self::MethodNotAllowed => (
                S::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "method not allowed",
            ),
            Self::FileTooLarge => (S::PAYLOAD_TOO_LARGE, "file_too_large", "file is too large"),
            Self::Validation => (INVALID, "validation", "invalid upload request"),
            Self::UnsupportedConvert => (INVALID, "unsupported_convert", "convert must be webp"),
            Self::UnsupportedImage => (
                INVALID,
                "unsupported_image",
                "not a readable png, jpeg or webp image",
            ),
            Self::ImageTooLarge => (INVALID, "image_too_large", "image dimensions are too large"),
            Self::InvalidStorageConfig => (
                INVALID,
                "invalid_storage_config",
                "storage headers are missing or not allowed",
            ),
            Self::StorageAccessDenied => {
                (INVALID, "storage_access_denied", "storage denied access")
            }
            Self::BucketNotFound => (INVALID, "bucket_not_found", "bucket does not exist"),
            Self::Internal => (S::INTERNAL_SERVER_ERROR, "internal", "internal error"),
            Self::StorageUnavailable => (
                S::BAD_GATEWAY,
                "storage_unavailable",
                "storage is unavailable",
            ),
            Self::Busy => (S::SERVICE_UNAVAILABLE, "busy", "busy, try again later"),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, message) = self.parts();
        let body = Json(json!({ "error": { "code": code, "message": message } }));
        let mut res = (status, body).into_response();
        if self == Self::Busy {
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(SLOT_WAIT.as_secs()));
        }
        res.extensions_mut().insert(ErrorCode(code));
        res
    }
}
