#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, request};
use bytes::Bytes;
use nesto::error::AppError;
use nesto::storage::BlobStore;
use nesto::storage_config::StorageConfig;
use nesto::{AppState, app};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tower::ServiceExt;

pub const KEY: &str = "dummy-test-key";
pub const ENDPOINT: &str = "https://br-marker.storage.c-2.ap-southeast-1.aws.neon.tech";
pub const BOUNDARY: &str = "test-boundary";
pub const MAX: usize = 1024;

#[derive(Clone)]
pub struct Put {
    pub key: String,
    pub bytes: Bytes,
    pub mime: String,
    pub timeout: Duration,
}

#[derive(Default)]
pub struct MemoryStore {
    pub puts: Mutex<Vec<Put>>,
    pub deletes: Mutex<Vec<(String, Duration)>>,
    pub fail: Option<AppError>,
    pub stall: bool,
    pub panic: bool,
}

#[async_trait]
impl BlobStore for MemoryStore {
    async fn put(
        &self,
        _: &StorageConfig,
        key: &str,
        bytes: Bytes,
        mime: &str,
        timeout: Duration,
    ) -> Result<(), AppError> {
        self.puts.lock().unwrap().push(Put {
            key: key.into(),
            bytes,
            mime: mime.into(),
            timeout,
        });
        assert!(!self.panic, "panic-marker");
        if self.stall {
            std::future::pending::<()>().await;
        }
        self.fail.map_or(Ok(()), Err)
    }

    async fn delete(
        &self,
        _: &StorageConfig,
        key: &str,
        timeout: Duration,
    ) -> Result<(), AppError> {
        self.deletes.lock().unwrap().push((key.into(), timeout));
        if self.stall {
            std::future::pending::<()>().await;
        }
        self.fail.map_or(Ok(()), Err)
    }
}

pub fn state(store: Arc<MemoryStore>) -> AppState {
    AppState::new(Sha256::digest(KEY).into(), MAX, store)
}

pub struct Part<'a> {
    pub name: &'a str,
    pub filename: Option<&'a str>,
    pub data: &'a [u8],
}

pub fn file<'a>(filename: &'a str, data: &'a [u8]) -> Part<'a> {
    Part {
        name: "file",
        filename: Some(filename),
        data,
    }
}

pub fn text<'a>(name: &'a str, value: &'a str) -> Part<'a> {
    Part {
        name,
        filename: None,
        data: value.as_bytes(),
    }
}

pub fn multipart(parts: &[Part]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in parts {
        out.extend(format!("--{BOUNDARY}\r\n").bytes());
        out.extend(format!("Content-Disposition: form-data; name=\"{}\"", p.name).bytes());
        if let Some(f) = p.filename {
            out.extend(format!("; filename=\"{f}\"").bytes());
            out.extend(b"\r\nContent-Type: text/html");
        }
        out.extend(b"\r\n\r\n");
        out.extend(p.data);
        out.extend(b"\r\n");
    }
    out.extend(format!("--{BOUNDARY}--\r\n").bytes());
    out
}

pub fn request() -> request::Builder {
    with_headers(Request::post("/v1/neon/upload")).header(
        "content-type",
        format!("multipart/form-data; boundary={BOUNDARY}"),
    )
}

pub fn delete_request() -> request::Builder {
    with_headers(Request::post("/v1/neon/delete")).header("content-type", "application/json")
}

fn with_headers(req: request::Builder) -> request::Builder {
    req.header("authorization", format!("Bearer {KEY}"))
        .header("x-s3-endpoint", ENDPOINT)
        .header("x-s3-access-key-id", "AKID-MARKER")
        .header("x-s3-secret-access-key", "SECRET-MARKER")
        .header("x-s3-region", "ap-southeast-1")
        .header("x-s3-bucket", "bucket-marker")
}

/// the same upload as bytes for a real socket
pub fn wire(parts: &[Part]) -> Vec<u8> {
    let body = multipart(parts);
    let (head, ()) = request()
        .header("host", "test")
        .header("content-length", body.len())
        .body(())
        .unwrap()
        .into_parts();
    let mut out = b"POST /v1/neon/upload HTTP/1.1\r\n".to_vec();
    for (name, value) in &head.headers {
        out.extend([name.as_str().as_bytes(), b": ", value.as_bytes(), b"\r\n"].concat());
    }
    out.extend(b"\r\n");
    out.extend(body);
    out
}

pub async fn send(state: AppState, req: Request<Body>) -> (u16, HeaderMap, Value) {
    let res = app(state).oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let headers = res.headers().clone();
    let body = to_bytes(res.into_body(), 1 << 20).await.unwrap();
    let json = serde_json::from_slice(&body).expect("json body");
    (status, headers, json)
}

pub struct Stub {
    pub url: String,
    pub requests: Arc<Mutex<Vec<Vec<u8>>>>,
}

/// plain http server giving one canned response; `None` never answers
pub async fn stub(response: Option<String>) -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (seen, response) = (seen.clone(), response.clone());
            tokio::spawn(async move {
                let mut data = Vec::new();
                let mut buf = [0; 4096];
                let mut continued = false;
                loop {
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    data.extend_from_slice(&buf[..n]);
                    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
                    let length: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    if data.len() >= end + 4 + length {
                        break;
                    }
                    if !continued && head.contains("100-continue") {
                        continued = true;
                        let _ = socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await;
                    }
                }
                seen.lock().unwrap().push(data);
                match response {
                    Some(r) => {
                        let _ = socket.write_all(r.as_bytes()).await;
                        let _ = socket.shutdown().await;
                    }
                    None => std::future::pending().await,
                }
            });
        }
    });
    Stub { url, requests }
}

pub fn response(status: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

pub fn direct(endpoint: &str) -> StorageConfig {
    StorageConfig {
        endpoint: endpoint.into(),
        access_key_id: "AKID-MARKER".into(),
        secret_access_key: "SECRET-MARKER".into(),
        region: "ap-southeast-1".into(),
        bucket: "bucket-marker".into(),
    }
}
