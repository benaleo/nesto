// one test per process: the subscriber is global
mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use bytes::Bytes;
use common::*;
use nesto::app;
use nesto::error::AppError;
use nesto::serve::{ServeOptions, serve};
use nesto::storage::{BlobStore, S3Store};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn logs_and_errors_carry_no_secrets() {
    let capture = Capture::default();
    let writer = capture.clone();
    let filter =
        "debug,aws_sdk_s3=trace,aws_smithy_runtime=debug,hyper=trace,h2=debug,rustls=debug";
    tracing::subscriber::set_global_default(nesto::subscriber(filter, move || writer.clone()))
        .unwrap();

    tracing::debug!(target: "aws_sdk_s3::operation", "hidden-marker");
    tracing::info!(target: "aws_runtime", "hidden-marker");
    tracing::debug!(target: "hyper::proto", "hidden-marker");
    tracing::debug!(target: "hyper_util::client", "hidden-marker");
    tracing::debug!(target: "rustls::client", "hidden-marker");
    tracing::debug!(target: "h2::codec", "hidden-marker");
    tracing::warn!(target: "hyper::proto", "shown-warning");
    tracing::debug!(target: "nesto", "shown-debug");

    let parts = [file("file-marker.txt", b"x")];
    let mut bodies = String::new();
    let mut run = async |fail: Option<AppError>, parts: &[Part<'_>]| {
        let store = Arc::new(MemoryStore {
            fail,
            ..Default::default()
        });
        let req = request().body(Body::from(multipart(parts))).unwrap();
        let (status, _, json) = send(state(store), req).await;
        if status != 201 {
            bodies.push_str(&json.to_string());
        }
    };
    run(None, &parts).await;
    run(Some(AppError::StorageAccessDenied), &parts).await;
    run(Some(AppError::StorageUnavailable), &parts).await;
    run(None, &[file("file-marker.txt", b"x"), text("folder", "A")]).await;

    let name = "3f0c1d0e-6a52-4c1b-9d57-0a4b7f2f7c11.txt";
    let body = serde_json::json!({ "path": name }).to_string();
    let req = delete_request().body(Body::from(body)).unwrap();
    assert_eq!(send(state(Arc::default()), req).await.0, 200);

    // real client, so sdk and http logging is exercised too
    let denied = stub(Some(response("403 Forbidden", "", ""))).await;
    for endpoint in [&denied.url, "http://127.0.0.1:1"] {
        let got = S3Store::new()
            .put(
                &direct(endpoint),
                "k",
                Bytes::from_static(b"x"),
                "text/plain",
                Duration::from_secs(20),
            )
            .await;
        assert!(got.is_err());
    }

    let logs = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert_eq!(logs.matches(" delete request_id=").count(), 1, "{logs}");
    assert!(!logs.contains(name));
    assert!(logs.contains("shown-warning") && logs.contains("shown-debug"));
    assert!(!logs.contains("hidden-marker"));
    assert_eq!(logs.matches(" upload request_id=").count(), 4, "{logs}");
    for field in [
        "status=201",
        "code=\"ok\"",
        "duration_ms=",
        "size=1",
        "converted=false",
    ] {
        assert!(logs.contains(field), "{field}: {logs}");
    }
    assert!(logs.contains("code=\"storage_access_denied\""));
    assert!(logs.contains("http_status=403") && logs.contains("service_code=\"other\""));

    // a panic is logged by location only
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(nesto::panic_hook));
    let store = Arc::new(MemoryStore {
        panic: true,
        ..Default::default()
    });
    let req = request().body(Body::from(multipart(&parts))).unwrap();
    let (status, _, _) = send(state(store), req).await;
    std::panic::set_hook(previous);
    assert_eq!(status, 500);

    // the client leaves while the put is running
    let store = Arc::new(MemoryStore {
        stall: true,
        ..Default::default()
    });
    let app_state = state(store.clone());
    let slots = app_state.uploads.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve(
        listener,
        app(app_state),
        ServeOptions::default(),
        std::future::pending(),
    ));
    let mut socket = TcpStream::connect(addr).await.unwrap();
    socket.write_all(&wire(&parts)).await.unwrap();
    timeout(Duration::from_secs(5), async {
        while store.puts.lock().unwrap().is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(slots.available_permits(), 3);
    drop(socket);
    timeout(Duration::from_secs(5), async {
        while slots.available_permits() != 4 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    let logs = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert_eq!(logs.matches(" upload request_id=").count(), 6, "{logs}");
    assert!(logs.contains("code=\"internal\""), "{logs}");
    assert!(logs.contains("code=\"cancelled\""), "{logs}");
    assert!(logs.contains("common/mod.rs") && !logs.contains("panic-marker"));

    for secret in [
        KEY,
        "AKID-MARKER",
        "SECRET-MARKER",
        "bucket-marker",
        "file-marker",
        "br-marker",
        &denied.url,
    ] {
        assert!(!logs.contains(secret), "{secret} in logs: {logs}");
        assert!(!bodies.contains(secret), "{secret} in bodies");
    }
}
