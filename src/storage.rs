use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use aws_sdk_s3::config::interceptors::BeforeTransmitInterceptorContextRef;
use aws_sdk_s3::config::retry::RetryConfig;
use aws_sdk_s3::config::timeout::TimeoutConfig;
use aws_sdk_s3::config::{
    BehaviorVersion, ConfigBag, Credentials, Intercept, Region, RequestChecksumCalculation,
    ResponseChecksumValidation, RuntimeComponents, SharedHttpClient,
};
use aws_sdk_s3::error::{BoxError, ProvideErrorMetadata, SdkError};
use aws_sdk_s3::primitives::ByteStream;
use aws_smithy_http_client::{Builder, tls};
use axum::http::Uri;
use bytes::Bytes;

use crate::error::AppError;
use crate::storage_config::StorageConfig;

#[async_trait]
pub trait BlobStore: Send + Sync {
    async fn put(
        &self,
        c: &StorageConfig,
        key: &str,
        bytes: Bytes,
        mime: &str,
        timeout: Duration,
    ) -> Result<(), AppError>;

    async fn delete(&self, c: &StorageConfig, key: &str, timeout: Duration)
    -> Result<(), AppError>;
}

pub struct S3Store {
    http: SharedHttpClient,
}

impl S3Store {
    pub fn new() -> Self {
        let tls = tls::Provider::Rustls(tls::rustls_provider::CryptoMode::AwsLc);
        Self::with_http_client(Builder::new().tls_provider(tls).build_https())
    }

    pub fn with_http_client(http: SharedHttpClient) -> Self {
        Self { http }
    }

    fn client(
        &self,
        c: &StorageConfig,
        timeout: Duration,
    ) -> (aws_sdk_s3::Client, Arc<AtomicBool>) {
        let blocked = Arc::new(AtomicBool::new(false));
        let conf = aws_sdk_s3::Config::builder()
            .interceptor(SameOrigin {
                want: origin(&c.endpoint),
                blocked: blocked.clone(),
            })
            .behavior_version(BehaviorVersion::latest())
            .http_client(self.http.clone())
            .timeout_config(TimeoutConfig::builder().operation_timeout(timeout).build())
            .retry_config(RetryConfig::standard())
            .credentials_provider(Credentials::new(
                &c.access_key_id,
                &c.secret_access_key,
                None,
                None,
                "request",
            ))
            .region(Region::new(c.region.clone()))
            .endpoint_url(&c.endpoint)
            .force_path_style(true)
            .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
            .response_checksum_validation(ResponseChecksumValidation::WhenRequired)
            .build();
        (aws_sdk_s3::Client::from_conf(conf), blocked)
    }
}

type Origin = (String, String, u16);

fn origin(url: &str) -> Option<Origin> {
    let uri: Uri = url.parse().ok()?;
    let scheme = uri.scheme_str()?;
    let port = uri.port_u16().or(match scheme {
        "https" => Some(443),
        "http" => Some(80),
        _ => None,
    })?;
    Some((scheme.into(), uri.host()?.to_ascii_lowercase(), port))
}

/// the sdk's endpoint rules can override the configured endpoint
#[derive(Debug)]
struct SameOrigin {
    want: Option<Origin>,
    blocked: Arc<AtomicBool>,
}

impl Intercept for SameOrigin {
    fn name(&self) -> &'static str {
        "SameOrigin"
    }

    fn read_before_transmit(
        &self,
        context: &BeforeTransmitInterceptorContextRef<'_>,
        _: &RuntimeComponents,
        _: &mut ConfigBag,
    ) -> Result<(), BoxError> {
        if self.want.is_some() && origin(context.request().uri()) == self.want {
            return Ok(());
        }
        self.blocked.store(true, Ordering::Relaxed);
        Err("request leaves the configured endpoint".into())
    }
}

const KNOWN_CODES: [&str; 14] = [
    "AccessDenied",
    "AuthorizationHeaderMalformed",
    "EntityTooLarge",
    "ExpiredToken",
    "InternalError",
    "InvalidAccessKeyId",
    "InvalidRequest",
    "NoSuchBucket",
    "NoSuchKey",
    "RequestTimeTooSkewed",
    "RequestTimeout",
    "ServiceUnavailable",
    "SignatureDoesNotMatch",
    "SlowDown",
];

fn known(code: Option<&str>) -> &'static str {
    KNOWN_CODES
        .into_iter()
        .find(|k| Some(*k) == code)
        .unwrap_or("other")
}

impl Default for S3Store {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl BlobStore for S3Store {
    async fn put(
        &self,
        c: &StorageConfig,
        key: &str,
        bytes: Bytes,
        mime: &str,
        timeout: Duration,
    ) -> Result<(), AppError> {
        let (client, blocked) = self.client(c, timeout);
        client
            .put_object()
            .bucket(&c.bucket)
            .key(key)
            .content_type(mime)
            .body(ByteStream::from(bytes))
            .send()
            .await
            .map(drop)
            .map_err(|e| failure("put", &e, &blocked))
    }

    async fn delete(
        &self,
        c: &StorageConfig,
        key: &str,
        timeout: Duration,
    ) -> Result<(), AppError> {
        let (client, blocked) = self.client(c, timeout);
        match client
            .delete_object()
            .bucket(&c.bucket)
            .key(key)
            .send()
            .await
        {
            Ok(_) => Ok(()),
            // s3 answers 204 for a missing key, so treat this the same
            Err(SdkError::ServiceError(s)) if s.err().code() == Some("NoSuchKey") => Ok(()),
            Err(e) => Err(failure("delete", &e, &blocked)),
        }
    }
}

fn failure<E: ProvideErrorMetadata>(
    op: &'static str,
    e: &SdkError<E>,
    blocked: &AtomicBool,
) -> AppError {
    let (http_status, code) = match e {
        SdkError::ServiceError(s) => (s.raw().status().as_u16(), s.err().code()),
        SdkError::ResponseError(r) => (r.raw().status().as_u16(), None),
        _ => (0, None),
    };
    tracing::warn!(
        http_status,
        service_code = known(code),
        "storage {op} failed"
    );
    if blocked.load(Ordering::Relaxed) {
        return AppError::InvalidStorageConfig;
    }
    match e {
        SdkError::ServiceError(s) => classify(http_status, code, s.err().message()),
        SdkError::ResponseError(_) => match http_status {
            200..=299 => AppError::StorageUnavailable,
            status => classify(status, None, None),
        },
        SdkError::TimeoutError(_) | SdkError::DispatchFailure(_) => AppError::StorageUnavailable,
        _ => AppError::Internal,
    }
}

fn classify(status: u16, code: Option<&str>, message: Option<&str>) -> AppError {
    let slow = |s: &str| s.to_ascii_lowercase().contains("slow down");
    match (status, code) {
        (_, Some("NoSuchBucket")) => AppError::BucketNotFound,
        (_, Some("SlowDown")) | (429, _) => AppError::Busy,
        (503, _) if message.is_some_and(slow) => AppError::Busy,
        (403, _) => AppError::StorageAccessDenied,
        (500.., _) => AppError::StorageUnavailable,
        _ => AppError::Internal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_errors_are_mapped() {
        use AppError::*;
        for (status, code, message, want) in [
            (404, Some("NoSuchBucket"), None, BucketNotFound),
            (404, Some("NoSuchKey"), None, Internal),
            (404, None, None, Internal),
            (503, Some("SlowDown"), None, Busy),
            (503, None, Some("Please Slow Down"), Busy),
            (503, Some("ServiceUnavailable"), None, StorageUnavailable),
            (403, Some("AccessDenied"), None, StorageAccessDenied),
            (500, Some("InternalError"), None, StorageUnavailable),
            (307, None, None, Internal),
            (429, None, None, Busy),
        ] {
            assert_eq!(classify(status, code, message), want, "{status} {code:?}");
        }
    }
}
