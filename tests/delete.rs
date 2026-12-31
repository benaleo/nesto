mod common;

use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use bytes::Bytes;
use common::*;
use futures_util::stream;
use nesto::error::AppError;
use serde_json::{Value, json};
use tokio::time::Instant;

const NAME: &str = "3f0c1d0e-6a52-4c1b-9d57-0a4b7f2f7c11.webp";

async fn delete(store: &Arc<MemoryStore>, body: impl Into<Body>) -> (u16, Value) {
    let req = delete_request().body(body.into()).unwrap();
    let (status, _, json) = send(state(store.clone()), req).await;
    (status, json)
}

#[tokio::test]
async fn deletes_the_path() {
    for path in [NAME.to_string(), format!("a/b_c/d-1/e/f/{NAME}")] {
        let store = Arc::<MemoryStore>::default();
        let (status, json) = delete(&store, json!({ "path": path }).to_string()).await;
        assert_eq!(status, 200);
        assert_eq!(
            json,
            json!({ "path": path, "bucket": "bucket-marker", "deleted": true })
        );
        let deletes = store.deletes.lock().unwrap();
        assert_eq!(deletes.len(), 1);
        assert_eq!(deletes[0].0, path);
        assert_eq!(deletes[0].1.as_secs(), 60);
    }
}

#[tokio::test]
async fn an_uploaded_path_can_be_deleted() {
    let store = Arc::<MemoryStore>::default();
    let parts = [file("cover", b"x"), text("folder", "thumbnails")];
    let req = request().body(Body::from(multipart(&parts))).unwrap();
    let (_, _, uploaded) = send(state(store.clone()), req).await;
    let body = json!({ "path": uploaded["path"] }).to_string();
    assert_eq!(delete(&store, body).await.0, 200);
    let key = store.puts.lock().unwrap()[0].key.clone();
    assert_eq!(store.deletes.lock().unwrap()[0].0, key);
}

#[tokio::test]
async fn bad_bodies_are_refused() {
    let mut bodies = vec![
        String::new(),
        "junk".into(),
        "[]".into(),
        "{}".into(),
        json!({ "path": 1 }).to_string(),
        json!({ "path": NAME, "extra": 1 }).to_string(),
        format!("{}{}", " ".repeat(5000), json!({ "path": NAME })),
    ];
    for path in [
        String::new(),
        "photo.png".into(),
        "folder/".into(),
        format!("/{NAME}"),
        format!("a//{NAME}"),
        format!("../{NAME}"),
        format!("A/{NAME}"),
        format!("a/b/c/d/e/f/{NAME}"),
        format!("{NAME}.png"),
        NAME.to_uppercase(),
        NAME.replace(".webp", ""),
        NAME.replace(".webp", "."),
        NAME.replace('-', ""),
        NAME.replace("-4c1b", "-1c1b"),
    ] {
        bodies.push(json!({ "path": path }).to_string());
    }
    for body in bodies {
        let store = Arc::<MemoryStore>::default();
        let (status, json) = delete(&store, body.clone()).await;
        assert_eq!(
            (status, &json["error"]["code"]),
            (422, &"validation".into()),
            "{body}"
        );
        assert!(store.deletes.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn auth_storage_headers_and_method_are_checked() {
    let no_key = Request::post("/v1/neon/delete");
    let bad_storage = delete_request().header("x-s3-region", "us-east-1");
    let wrong_method = Request::get("/v1/neon/delete");
    for (req, want, code) in [
        (no_key, 401, "unauthorized"),
        (bad_storage, 422, "invalid_storage_config"),
        (wrong_method, 405, "method_not_allowed"),
    ] {
        let store = Arc::<MemoryStore>::default();
        let body = json!({ "path": NAME }).to_string();
        let req = req.body(Body::from(body)).unwrap();
        let (status, _, json) = send(state(store.clone()), req).await;
        assert_eq!((status, &json["error"]["code"]), (want, &code.into()));
        assert!(store.deletes.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn storage_errors_pass_through() {
    for (fail, want) in [
        (AppError::StorageAccessDenied, 422),
        (AppError::BucketNotFound, 422),
        (AppError::Busy, 503),
    ] {
        let store = Arc::new(MemoryStore {
            fail: Some(fail),
            ..Default::default()
        });
        let (status, _) = delete(&store, json!({ "path": NAME }).to_string()).await;
        assert_eq!(status, want);
    }
}

#[tokio::test(start_paused = true)]
async fn stalls_are_cut_off() {
    let store = Arc::new(MemoryStore {
        stall: true,
        ..Default::default()
    });
    let start = Instant::now();
    let (status, json) = delete(&store, json!({ "path": NAME }).to_string()).await;
    assert_eq!(
        (status, &json["error"]["code"]),
        (502, &"storage_unavailable".into())
    );
    assert_eq!(start.elapsed().as_secs(), 60);

    let start = Instant::now();
    let body = Body::from_stream(stream::pending::<Result<Bytes, Infallible>>());
    let (status, json) = delete(&store, body).await;
    assert_eq!(
        (status, &json["error"]["code"]),
        (422, &"validation".into())
    );
    assert_eq!(start.elapsed().as_secs(), 60);
}
