mod common;

use std::convert::Infallible;
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::Request;
use bytes::Bytes;
use common::*;
use futures_util::{StreamExt, stream};
use image::{DynamicImage, ImageFormat, RgbImage};
use nesto::error::AppError;
use nesto::{AppState, app};
use tokio::time::{Instant, sleep};
use tower::ServiceExt;

fn store() -> Arc<MemoryStore> {
    Arc::default()
}

async fn post(store: &Arc<MemoryStore>, parts: &[Part<'_>]) -> (u16, serde_json::Value) {
    let req = request().body(Body::from(multipart(parts))).unwrap();
    let (status, _, json) = send(state(store.clone()), req).await;
    (status, json)
}

async fn code(parts: &[Part<'_>]) -> (u16, String) {
    let store = store();
    let (status, json) = post(&store, parts).await;
    assert!(store.puts.lock().unwrap().is_empty());
    (status, json["error"]["code"].as_str().unwrap().into())
}

fn png() -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::new(4, 4))
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

/// body without content-length that arrives after `delay`
fn late(delay: u64, body: Vec<u8>) -> Body {
    Body::from_stream(stream::once(async move {
        sleep(Duration::from_secs(delay)).await;
        Ok::<_, Infallible>(Bytes::from(body))
    }))
}

fn chunked(body: Vec<u8>) -> Body {
    let chunks: Vec<_> = body
        .chunks(100)
        .map(|c| Ok::<_, Infallible>(Bytes::copy_from_slice(c)))
        .collect();
    Body::from_stream(stream::iter(chunks))
}

fn hold_upload_slots(state: &AppState, secs: u64) {
    let permits = state.uploads.clone().try_acquire_many_owned(4).unwrap();
    tokio::spawn(async move {
        sleep(Duration::from_secs(secs)).await;
        drop(permits);
    });
}

#[tokio::test]
async fn healthz_is_public() {
    let req = Request::get("/healthz").body(Body::empty()).unwrap();
    let res = app(state(store())).oneshot(req).await.unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.headers().get("access-control-allow-origin").is_none());
    let body = to_bytes(res.into_body(), 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "ok");
    assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn auth_comes_first() {
    let good = format!("Bearer {KEY}");
    for values in [
        vec![],
        vec![KEY.to_string()],
        vec![format!("Basic {KEY}")],
        vec!["Bearer wrong".to_string()],
        vec![good.clone(), good.clone()],
    ] {
        let mut req = Request::post("/v1/neon/upload");
        for v in &values {
            req = req.header("authorization", v);
        }
        let req = req.body(Body::from("junk")).unwrap();
        let (status, _, json) = send(state(store()), req).await;
        assert_eq!(status, 401, "{values:?}");
        assert_eq!(json["error"]["code"], "unauthorized");
    }
}

#[tokio::test]
async fn unknown_route_and_wrong_method_are_json() {
    for path in ["/nope", "/v1/upload", "/v1/r2/upload"] {
        let req = Request::post(path).body(Body::empty()).unwrap();
        let (status, _, json) = send(state(store()), req).await;
        assert_eq!((status, &json["error"]["code"]), (404, &"not_found".into()));
    }
    for req in [Request::get("/v1/neon/upload"), Request::post("/healthz")] {
        let req = req.body(Body::empty()).unwrap();
        let (status, _, json) = send(state(store()), req).await;
        assert_eq!(status, 405);
        assert_eq!(json["error"]["code"], "method_not_allowed");
    }
}

#[tokio::test]
async fn storage_headers_are_checked_before_the_body() {
    for (name, value) in [
        ("x-s3-bucket", "bucket-marker"),
        ("x-s3-region", "us-east-1"),
    ] {
        let req = request()
            .header(name, value)
            .body(Body::from("junk"))
            .unwrap();
        let (status, _, json) = send(state(store()), req).await;
        assert_eq!(status, 422);
        assert_eq!(json["error"]["code"], "invalid_storage_config");
    }
}

#[tokio::test]
async fn stores_the_file_as_sent() {
    let store = store();
    let (status, json) = post(&store, &[file("foto produk.PNG", b"some bytes")]).await;
    assert_eq!(status, 201);
    let name_fake = json["name_fake"].as_str().unwrap();
    let (id, ext) = name_fake.split_once('.').unwrap();
    assert_eq!(uuid::Uuid::parse_str(id).unwrap().get_version_num(), 4);
    assert_eq!(ext, "png");
    assert_eq!(
        json,
        serde_json::json!({
            "name_real": "foto produk.PNG",
            "name_fake": name_fake,
            "path": name_fake,
            "bucket": "bucket-marker",
            "size": 10,
            "content_type": "application/octet-stream",
            "converted": false,
        })
    );
    let puts = store.puts.lock().unwrap();
    assert_eq!(puts[0].key, name_fake);
    assert_eq!(&puts[0].bytes[..], b"some bytes");
    assert_eq!(puts[0].mime, "application/octet-stream");
    assert_eq!(puts[0].timeout.as_secs(), 60);
}

#[tokio::test]
async fn the_filename_never_reaches_the_key() {
    let store = store();
    let (status, json) = post(&store, &[file("../../a b.PNG", b"x")]).await;
    assert_eq!(status, 201);
    assert_eq!(json["name_real"], "a b.PNG");
    let key = store.puts.lock().unwrap()[0].key.clone();
    assert!(!key.contains("a b") && !key.contains('/'));
}

#[tokio::test]
async fn folders() {
    for folder in ["thumbnails", "a/b_c/d-1/e/f", ""] {
        let store = store();
        let parts = [text("folder", folder), file("a.txt", b"x")];
        let (status, json) = post(&store, &parts).await;
        assert_eq!(status, 201);
        let want = if folder.is_empty() {
            json["name_fake"].as_str().unwrap().to_string()
        } else {
            format!("{folder}/{}", json["name_fake"].as_str().unwrap())
        };
        assert_eq!(json["path"], want.as_str());
    }
    let long = "a".repeat(64);
    for bad in ["..", "/a", "a/", "a//b", "A", "a/b/c/d/e/f", &long] {
        let got = code(&[file("a.txt", b"x"), text("folder", bad)]).await;
        assert_eq!(got, (422, "validation".into()), "{bad}");
    }
}

#[tokio::test]
async fn bad_fields_are_refused() {
    let big = "a".repeat(2000);
    let cases: [&[Part]; 9] = [
        &[],
        &[text("folder", "a")],
        &[file("a.txt", b"x"), file("b.txt", b"y")],
        &[file("a.txt", b"")],
        &[text("file", "x")],
        &[file("", b"x")],
        &[file("a.txt", b"x"), text("extra", "1")],
        &[
            file("a.txt", b"x"),
            text("folder", "a"),
            text("folder", "a"),
        ],
        &[file("a.txt", b"x"), text("convert", &big)],
    ];
    for parts in cases {
        assert_eq!(code(parts).await, (422, "validation".into()));
    }
}

#[tokio::test]
async fn non_multipart_and_truncated_bodies_are_json_validation() {
    let plain = request().body(Body::from("{}")).unwrap();
    let mut wrong_type = plain;
    wrong_type
        .headers_mut()
        .insert("content-type", "application/json".parse().unwrap());
    let mut cut = multipart(&[file("a.txt", b"hello")]);
    cut.truncate(cut.len() - 30);
    let truncated = request().body(Body::from(cut)).unwrap();
    for req in [wrong_type, truncated] {
        let (status, _, json) = send(state(store()), req).await;
        assert_eq!(
            (status, &json["error"]["code"]),
            (422, &"validation".into())
        );
    }
}

#[tokio::test]
async fn convert_values() {
    for value in ["", "null"] {
        let store = store();
        let data = png();
        let (status, json) = post(&store, &[file("a.png", &data), text("convert", value)]).await;
        assert_eq!(status, 201);
        assert_eq!(json["converted"], false);
        assert_eq!(&store.puts.lock().unwrap()[0].bytes[..], &data[..]);
    }
    for bad in ["gif", "WEBP"] {
        let got = code(&[file("a.png", b"x"), text("convert", bad)]).await;
        assert_eq!(got, (422, "unsupported_convert".into()));
    }
}

#[tokio::test]
async fn content_types_ignore_the_client() {
    for (name, data, mime) in [
        ("a.html", &b"<p>"[..], "application/octet-stream"),
        ("a.svg", b"<svg/>", "application/octet-stream"),
        ("a.js", b"1", "application/octet-stream"),
        ("a.pdf", b"x", "application/pdf"),
        ("a.zip", b"x", "application/zip"),
        ("a.txt", b"x", "text/plain"),
        ("a.mp4", b"x", "video/mp4"),
        ("a.webm", b"x", "video/webm"),
        ("a.bin", b"GIF89a", "image/gif"),
        ("a.txt", b"\xff\xd8\xff", "image/jpeg"),
    ] {
        let store = store();
        let (status, json) = post(&store, &[file(name, data)]).await;
        assert_eq!(status, 201);
        assert_eq!(json["content_type"], mime, "{name}");
        assert_eq!(store.puts.lock().unwrap()[0].mime, mime);
    }
}

#[tokio::test]
async fn converts_png_to_webp() {
    for name in ["a.png", "cover"] {
        let store = store();
        let data = png();
        let (status, json) = post(&store, &[text("convert", "webp"), file(name, &data)]).await;
        assert_eq!(status, 201);
        assert_eq!(json["converted"], true);
        assert_eq!(json["content_type"], "image/webp");
        assert!(json["name_fake"].as_str().unwrap().ends_with(".webp"));
        let puts = store.puts.lock().unwrap();
        assert_eq!(&puts[0].bytes[8..12], b"WEBP");
        assert_eq!(json["size"], puts[0].bytes.len());
    }
}

#[tokio::test]
async fn webp_input_is_kept() {
    let data = b"RIFF\x04\0\0\0WEBPrest";
    for (name, convert, ext) in [
        ("cover.jpg", "webp", ".webp"),
        ("cover", "webp", ".webp"),
        ("cover.jpg", "", ".jpg"),
    ] {
        let store = store();
        let parts = [file(name, data), text("convert", convert)];
        let (status, json) = post(&store, &parts).await;
        assert_eq!(status, 201);
        assert_eq!(json["converted"], false);
        assert_eq!(json["content_type"], "image/webp");
        assert!(json["name_fake"].as_str().unwrap().ends_with(ext));
        assert_eq!(&store.puts.lock().unwrap()[0].bytes[..], data);
    }
}

#[tokio::test]
async fn images_that_cannot_be_converted() {
    for data in [&b"just text"[..], b"GIF89a\x01\0\x01\0\0\0\0"] {
        let got = code(&[file("a.png", data), text("convert", "webp")]).await;
        assert_eq!(got, (422, "unsupported_image".into()));
    }
}

#[tokio::test]
async fn huge_dimensions_are_image_too_large() {
    // only the header: refused before anything is decoded
    let data = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\x40\0\0\0\0\x01\x08\x06\0\0\0\0\0\0\0";
    let got = code(&[file("a.png", data), text("convert", "webp")]).await;
    assert_eq!(got, (422, "image_too_large".into()));
}

#[tokio::test]
async fn a_panic_is_a_json_internal_error() {
    let store = Arc::new(MemoryStore {
        panic: true,
        ..Default::default()
    });
    let (status, json) = post(&store, &[file("a.txt", b"x")]).await;
    assert_eq!((status, &json["error"]["code"]), (500, &"internal".into()));
}

#[tokio::test]
async fn the_file_limit_is_exact_with_and_without_content_length() {
    for (size, want) in [(MAX, 201), (MAX + 1, 413)] {
        let data = vec![b'a'; size];
        let body = multipart(&[file("a.txt", &data)]);
        let sized = request()
            .header("content-length", body.len())
            .body(Body::from(body.clone()))
            .unwrap();
        let streamed = request().body(chunked(body)).unwrap();
        for req in [sized, streamed] {
            let store = store();
            let (status, _, json) = send(state(store.clone()), req).await;
            assert_eq!(status, want, "{size}");
            if want == 413 {
                assert_eq!(json["error"]["code"], "file_too_large");
                assert!(store.puts.lock().unwrap().is_empty());
            }
        }
    }
}

#[tokio::test]
async fn a_body_over_the_hard_limit_is_file_too_large() {
    let data = vec![b'a'; MAX + 64 * 1024];
    let body = multipart(&[file("a.txt", &data)]);
    let sized = request()
        .header("content-length", body.len())
        .body(Body::from(body.clone()))
        .unwrap();
    let streamed = request().body(late(0, body)).unwrap();
    for req in [sized, streamed] {
        let (status, _, json) = send(state(store()), req).await;
        assert_eq!(status, 413);
        assert_eq!(json["error"]["code"], "file_too_large");
    }
}

#[tokio::test]
async fn storage_errors_pass_through() {
    for (fail, status) in [(AppError::StorageAccessDenied, 422), (AppError::Busy, 503)] {
        let store = Arc::new(MemoryStore {
            fail: Some(fail),
            ..Default::default()
        });
        let (got, _) = post(&store, &[file("a.txt", b"x")]).await;
        assert_eq!(got, status);
    }
}

async fn timed(
    state: AppState,
    store: &Arc<MemoryStore>,
    body: Body,
    status: u16,
    code: &str,
    secs: u64,
) {
    let start = Instant::now();
    let req = request().body(body).unwrap();
    let (got, headers, json) = send(state, req).await;
    assert_eq!((got, json["error"]["code"].as_str()), (status, Some(code)));
    assert_eq!(start.elapsed().as_secs(), secs);
    assert_eq!(headers.get("retry-after").is_some(), code == "busy");
    if code != "storage_unavailable" {
        assert!(store.puts.lock().unwrap().is_empty());
    }
}

fn small() -> Vec<u8> {
    multipart(&[file("a.txt", b"x")])
}

#[tokio::test(start_paused = true)]
async fn no_upload_slot_is_busy() {
    let store = store();
    let state = state(store.clone());
    let _all = state.uploads.clone().try_acquire_many_owned(4).unwrap();
    let start = Instant::now();
    let req = request().body(Body::from(small())).unwrap();
    let (status, headers, json) = send(state, req).await;
    assert_eq!((status, &json["error"]["code"]), (503, &"busy".into()));
    assert_eq!(headers["retry-after"], "20");
    assert_eq!(start.elapsed().as_secs(), 20);
}

#[tokio::test(start_paused = true)]
async fn a_stalled_body_is_cut_off() {
    let store = store();
    let body = Body::from_stream(stream::pending::<Result<Bytes, Infallible>>().boxed());
    timed(state(store.clone()), &store, body, 422, "validation", 60).await;
}

#[tokio::test(start_paused = true)]
async fn the_deadline_before_the_put_is_busy() {
    let store = store();
    let state = state(store.clone());
    hold_upload_slots(&state, 19);
    timed(state, &store, late(58, small()), 503, "busy", 75).await;
}

#[tokio::test(start_paused = true)]
async fn the_conversion_slot_wait_is_bounded() {
    let store = store();
    let state = state(store.clone());
    let _busy = state.conversions.clone().try_acquire_owned().unwrap();
    let data = png();
    let body = multipart(&[file("a.png", &data), text("convert", "webp")]);
    let again = body.clone();
    timed(state.clone(), &store, Body::from(body), 503, "busy", 20).await;
    hold_upload_slots(&state, 19);
    // 19 s slot + 50 s body leaves 6 s of the 75 s deadline
    timed(state, &store, late(50, again), 503, "busy", 75).await;
}

#[tokio::test(start_paused = true)]
async fn a_stalled_put_is_storage_unavailable() {
    let store = Arc::new(MemoryStore {
        stall: true,
        ..Default::default()
    });
    let body = Body::from(small());
    timed(
        state(store.clone()),
        &store,
        body,
        502,
        "storage_unavailable",
        60,
    )
    .await;

    let body = late(50, small());
    timed(
        state(store.clone()),
        &store,
        body,
        502,
        "storage_unavailable",
        75,
    )
    .await;
    assert_eq!(store.puts.lock().unwrap()[1].timeout.as_secs(), 25);
}
