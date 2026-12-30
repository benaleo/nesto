mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use nesto::serve::{ServeOptions, serve};
use nesto::{AppState, app};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const MIB: usize = 1024 * 1024;

async fn start(
    max: usize,
    options: ServeOptions,
) -> (SocketAddr, oneshot::Sender<()>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let store = Arc::new(MemoryStore::default());
    let state = AppState::new(Sha256::digest(KEY).into(), max, store);
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve(listener, app(state), options, async {
        let _ = stopped.await;
    }));
    (addr, stop, server)
}

/// writes the whole request before reading anything
async fn raw(addr: SocketAddr, key: &str, region: &str, size: usize) -> String {
    let body = multipart(&[file("a.txt", &vec![b'a'; size])]);
    let head = format!(
        "POST /v1/neon/upload HTTP/1.1\r\nhost: test\r\nauthorization: Bearer {key}\r\n\
         content-type: multipart/form-data; boundary={BOUNDARY}\r\n\
         x-s3-endpoint: {ENDPOINT}\r\nx-s3-access-key-id: a\r\n\
         x-s3-secret-access-key: b\r\nx-s3-region: {region}\r\n\
         x-s3-bucket: bucket-marker\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let mut socket = TcpStream::connect(addr).await.unwrap();
    socket.write_all(head.as_bytes()).await.unwrap();
    socket.write_all(&body).await.expect("body was cut off");
    let mut out = Vec::new();
    socket.read_to_end(&mut out).await.unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test]
async fn early_errors_reach_a_client_that_is_still_sending() {
    let (addr, _stop, _server) = start(4 * MIB, ServeOptions::default()).await;
    for (key, region, size, status, code) in [
        ("wrong", "ap-southeast-1", MIB / 2, "401", "unauthorized"),
        (KEY, "us-east-1", 4 * MIB, "422", "invalid_storage_config"),
        (KEY, "ap-southeast-1", 6 * MIB, "413", "file_too_large"),
    ] {
        let got = timeout(Duration::from_secs(20), raw(addr, key, region, size))
            .await
            .unwrap();
        assert!(got.starts_with(&format!("HTTP/1.1 {status}")), "{got}");
        assert!(got.contains(code), "{got}");
    }
}

fn short() -> ServeOptions {
    ServeOptions {
        header_timeout: Duration::from_millis(300),
        drain_timeout: Duration::from_millis(300),
        max_connections: 2,
    }
}

async fn half_sent(addr: SocketAddr) -> TcpStream {
    let mut socket = TcpStream::connect(addr).await.unwrap();
    socket
        .write_all(b"GET /healthz HTTP/1.1\r\nho")
        .await
        .unwrap();
    socket
}

#[tokio::test]
async fn a_half_sent_header_is_closed() {
    let (addr, _stop, _server) = start(MAX, short()).await;
    let mut socket = half_sent(addr).await;
    let mut out = Vec::new();
    timeout(Duration::from_secs(5), socket.read_to_end(&mut out))
        .await
        .expect("still open")
        .ok();
}

#[tokio::test]
async fn shutdown_finishes_with_a_half_sent_header_open() {
    let options = ServeOptions {
        header_timeout: Duration::from_secs(60),
        ..short()
    };
    let (addr, stop, server) = start(MAX, options).await;
    let _socket = half_sent(addr).await;
    sleep(Duration::from_millis(100)).await;
    stop.send(()).unwrap();
    timeout(Duration::from_secs(5), server)
        .await
        .expect("still running")
        .unwrap();
    assert!(TcpStream::connect(addr).await.is_err());
}

async fn answer(socket: &mut TcpStream) -> String {
    let mut buf = [0; 1024];
    let n = socket.read(&mut buf).await.unwrap();
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

#[tokio::test]
async fn a_client_over_the_cap_waits_for_a_free_slot() {
    let options = ServeOptions {
        header_timeout: Duration::from_secs(60),
        ..short()
    };
    let (addr, _stop, _server) = start(MAX, options).await;
    let ask = async || {
        let mut socket = TcpStream::connect(addr).await.unwrap();
        socket
            .write_all(b"GET /healthz HTTP/1.1\r\nhost: test\r\n\r\n")
            .await
            .unwrap();
        socket
    };
    let limit = Duration::from_secs(5);
    let mut held = Vec::new();
    for _ in 0..2 {
        let mut socket = ask().await;
        let got = timeout(limit, answer(&mut socket)).await.unwrap();
        assert!(got.starts_with("HTTP/1.1 200"), "{got}");
        held.push(socket);
    }
    let mut third = ask().await;
    let early = timeout(Duration::from_millis(300), answer(&mut third)).await;
    assert!(early.is_err(), "{early:?}");
    held.pop();
    let got = timeout(limit, answer(&mut third)).await.unwrap();
    assert!(got.starts_with("HTTP/1.1 200"), "{got}");
}

#[tokio::test]
async fn shutdown_lets_a_running_upload_finish() {
    let (addr, stop, server) = start(MAX, ServeOptions::default()).await;
    let data = wire(&[file("a.txt", b"x")]);
    let (first, rest) = data.split_at(data.len() - 20);
    let mut socket = TcpStream::connect(addr).await.unwrap();
    socket.write_all(first).await.unwrap();
    sleep(Duration::from_millis(100)).await;
    stop.send(()).unwrap();
    sleep(Duration::from_millis(100)).await;
    assert!(!server.is_finished());
    socket.write_all(rest).await.unwrap();
    let mut out = Vec::new();
    timeout(Duration::from_secs(5), socket.read_to_end(&mut out))
        .await
        .unwrap()
        .unwrap();
    let got = String::from_utf8_lossy(&out);
    assert!(got.starts_with("HTTP/1.1 201"), "{got}");
    timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}
