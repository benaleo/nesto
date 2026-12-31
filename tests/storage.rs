mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use aws_sdk_s3::config::{HttpClient, RuntimeComponents, SharedHttpClient};
use aws_smithy_runtime_api::client::http::{
    HttpConnector, HttpConnectorFuture, HttpConnectorSettings, SharedHttpConnector,
};
use aws_smithy_runtime_api::client::orchestrator::HttpRequest;
use aws_smithy_runtime_api::client::result::ConnectorError;
use bytes::Bytes;
use common::*;
use nesto::error::AppError;
use nesto::storage::{BlobStore, S3Store};
use nesto::storage_config::StorageConfig;

async fn put(endpoint: &str, timeout: Duration) -> Result<(), AppError> {
    S3Store::new()
        .put(
            &direct(endpoint),
            "folder/name.txt",
            Bytes::from_static(b"stub-body"),
            "text/plain",
            timeout,
        )
        .await
}

const TIMEOUT: Duration = Duration::from_secs(20);

#[tokio::test]
async fn put_is_path_style_with_type_and_body() {
    let server = stub(Some(response("200 OK", "", ""))).await;
    assert_eq!(put(&server.url, TIMEOUT).await, Ok(()));
    let requests = server.requests.lock().unwrap();
    let request = String::from_utf8_lossy(&requests[0]);
    assert!(request.starts_with("PUT /bucket-marker/folder/name.txt"));
    assert!(
        request
            .to_ascii_lowercase()
            .contains("content-type: text/plain\r\n")
    );
    assert!(request.ends_with("\r\n\r\nstub-body"));
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let target = stub(Some(response("200 OK", "", ""))).await;
    let location = format!("Location: {}/bucket-marker/x\r\n", target.url);
    let origin = stub(Some(response("307 Temporary Redirect", &location, ""))).await;
    assert!(put(&origin.url, TIMEOUT).await.is_err());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!origin.requests.lock().unwrap().is_empty());
    assert!(target.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn error_responses_are_mapped() {
    for (status, code, want) in [
        (
            "403 Forbidden",
            "AccessDenied",
            AppError::StorageAccessDenied,
        ),
        ("404 Not Found", "NoSuchBucket", AppError::BucketNotFound),
        ("503 Slow Down", "SlowDown", AppError::Busy),
        (
            "500 Internal Server Error",
            "InternalError",
            AppError::StorageUnavailable,
        ),
    ] {
        let body = format!(
            "<?xml version=\"1.0\"?><Error><Code>{code}</Code><Message>m</Message></Error>"
        );
        let server = stub(Some(response(
            status,
            "Content-Type: application/xml\r\n",
            &body,
        )))
        .await;
        assert_eq!(put(&server.url, TIMEOUT).await, Err(want), "{status}");
    }
}

/// counts what would have gone on the wire, and connects nowhere
#[derive(Clone, Debug, Default)]
struct Recording(Arc<AtomicUsize>);

impl HttpClient for Recording {
    fn http_connector(
        &self,
        _: &HttpConnectorSettings,
        _: &RuntimeComponents,
    ) -> SharedHttpConnector {
        SharedHttpConnector::new(self.clone())
    }
}

impl HttpConnector for Recording {
    fn call(&self, _: HttpRequest) -> HttpConnectorFuture {
        self.0.fetch_add(1, Ordering::SeqCst);
        HttpConnectorFuture::ready(Err(ConnectorError::other("refused".into(), None)))
    }
}

#[tokio::test]
async fn a_request_leaving_the_endpoint_is_never_sent() {
    let server = stub(Some(response("200 OK", "", ""))).await;
    let calls = Recording::default();
    let store = S3Store::with_http_client(SharedHttpClient::new(calls.clone()));
    let mut config = direct(&server.url);
    let send = async |config: &StorageConfig| {
        store
            .put(config, "k", Bytes::from_static(b"x"), "text/plain", TIMEOUT)
            .await
    };

    assert_eq!(send(&config).await, Err(AppError::StorageUnavailable));
    let control = calls.0.load(Ordering::SeqCst);
    assert!(control > 0);

    config.bucket = "test-accessp-e0b1d075431d83bebde8xz5w8ijx1qzlbp3i3kuse10--op-s3".into();
    assert_eq!(send(&config).await, Err(AppError::InvalidStorageConfig));
    assert_eq!(calls.0.load(Ordering::SeqCst), control);
    assert!(server.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn retries_use_the_same_key() {
    let server = stub(Some(response("500 Internal Server Error", "", ""))).await;
    assert_eq!(
        put(&server.url, TIMEOUT).await,
        Err(AppError::StorageUnavailable)
    );
    let requests = server.requests.lock().unwrap();
    assert!(requests.len() > 1);
    for request in requests.iter() {
        assert!(request.starts_with(b"PUT /bucket-marker/folder/name.txt?"));
    }
}

#[tokio::test]
async fn timeout_and_refused_connection_are_unavailable() {
    let server = stub(None).await;
    let got = put(&server.url, Duration::from_millis(500)).await;
    assert_eq!(got, Err(AppError::StorageUnavailable));
    let got = put("http://127.0.0.1:1", TIMEOUT).await;
    assert_eq!(got, Err(AppError::StorageUnavailable));
}

#[tokio::test]
async fn delete_is_path_style_and_maps_errors() {
    let xml = |code: &str| format!("<Error><Code>{code}</Code><Message>m</Message></Error>");
    for (status, body, want) in [
        ("204 No Content", String::new(), Ok(())),
        ("404 Not Found", xml("NoSuchKey"), Ok(())),
        (
            "404 Not Found",
            xml("NoSuchBucket"),
            Err(AppError::BucketNotFound),
        ),
        (
            "403 Forbidden",
            xml("AccessDenied"),
            Err(AppError::StorageAccessDenied),
        ),
    ] {
        let server = stub(Some(response(status, "", &body))).await;
        let got = S3Store::new()
            .delete(&direct(&server.url), "folder/name.txt", TIMEOUT)
            .await;
        assert_eq!(got, want, "{status} {body}");
        let requests = server.requests.lock().unwrap();
        assert!(requests[0].starts_with(b"DELETE /bucket-marker/folder/name.txt"));
    }
}
