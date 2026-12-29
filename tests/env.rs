// one test per process: it changes the environment
mod common;

use std::time::Duration;

use bytes::Bytes;
use common::*;
use nesto::storage::{BlobStore, S3Store};

#[test]
fn aws_environment_variables_are_ignored() {
    for (name, value) in [
        ("AWS_ENDPOINT_URL", "http://127.0.0.1:1"),
        ("AWS_ENDPOINT_URL_S3", "http://127.0.0.1:1"),
        ("AWS_ACCESS_KEY_ID", "ENV-MARKER"),
        ("AWS_SECRET_ACCESS_KEY", "ENV-MARKER"),
        ("AWS_SESSION_TOKEN", "ENV-MARKER"),
        ("AWS_REGION", "env-marker-1"),
        ("AWS_DEFAULT_REGION", "env-marker-1"),
        ("AWS_PROFILE", "env-marker"),
    ] {
        // no other thread exists yet
        unsafe { std::env::set_var(name, value) };
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let server = stub(Some(response("200 OK", "", ""))).await;
        let got = S3Store::new()
            .put(
                &direct(&server.url),
                "k",
                Bytes::from_static(b"x"),
                "text/plain",
                Duration::from_secs(20),
            )
            .await;
        assert_eq!(got, Ok(()));
        let request = String::from_utf8_lossy(&server.requests.lock().unwrap()[0]).into_owned();
        assert!(request.contains("AKID-MARKER/"));
        assert!(request.contains("/ap-southeast-1/s3/"));
        assert!(!request.to_ascii_lowercase().contains("env-marker"));
    });
}
