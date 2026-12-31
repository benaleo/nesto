use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Json;
use axum::body::{Body, HttpBody};
use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{FromRequest, Multipart, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::{FutureExt, StreamExt};
use http_body::{Frame, SizeHint};
use image::ImageFormat;
use serde_json::json;
use tokio::sync::{Semaphore, oneshot};
use tokio::time::{Instant, timeout, timeout_at};
use tracing::Instrument;
use uuid::Uuid;

use crate::AppState;
use crate::error::{AppError, ErrorCode};
use crate::images::{sniff, to_webp};
use crate::storage_config::StorageConfig;

pub(crate) const MAX_CONCURRENT: usize = 4;
pub(crate) const SLOT_WAIT: Duration = Duration::from_secs(20);
pub(crate) const BODY_TIMEOUT: Duration = Duration::from_secs(60);
const STORAGE_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const REQUEST_DEADLINE: Duration = Duration::from_secs(75);
pub(crate) const FRAMING: usize = 64 * 1024;
const MAX_TEXT_FIELD: usize = 1024;
const UNAUTHORIZED_DRAIN: (usize, Duration) = (1024 * 1024, Duration::from_secs(2));
const DRAIN_TIMEOUT: Duration = Duration::from_secs(10);
// lets the sdk time out first, so its error gets logged
pub(crate) const PUT_GRACE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
enum Convert {
    None,
    Webp,
}

#[derive(Clone, Copy)]
pub(crate) struct Arrival(pub Instant, pub Uuid);

impl Arrival {
    pub(crate) fn of(req: &Request) -> Self {
        req.extensions()
            .get::<Self>()
            .copied()
            .unwrap_or_else(|| Self(Instant::now(), Uuid::new_v4()))
    }
}

/// set when the client stopped sending, so there is nothing to wait for
#[derive(Clone, Copy)]
pub(crate) struct NoDrain;

/// hands the request body back once the handler lets go of it
struct Lent {
    body: Option<Body>,
    polled: bool,
    back: Option<oneshot::Sender<(Body, bool)>>,
}

impl HttpBody for Lent {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        self.polled = true;
        match self.body.as_mut() {
            Some(body) => Pin::new(body).poll_frame(cx),
            None => Poll::Ready(None),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.body.as_ref().is_none_or(HttpBody::is_end_stream)
    }

    fn size_hint(&self) -> SizeHint {
        self.body
            .as_ref()
            .map_or_else(SizeHint::default, HttpBody::size_hint)
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        if let (Some(body), Some(back)) = (self.body.take(), self.back.take()) {
            let _ = back.send((body, self.polled));
        }
    }
}

/// reads and throws away, so a client still sending can get the answer
async fn drain(body: Body, cap: usize, limit: Duration) {
    let mut chunks = body.into_data_stream();
    let _ = timeout(limit, async {
        let mut seen = 0usize;
        while seen <= cap {
            match chunks.next().await {
                Some(Ok(chunk)) => seen = seen.saturating_add(chunk.len()),
                _ => break,
            }
        }
    })
    .await;
}

#[derive(Clone, Copy)]
struct Stored {
    size: usize,
    converted: bool,
}

/// writes on drop, so a request the client abandons is logged too
struct LogLine {
    op: &'static str,
    id: Uuid,
    start: Instant,
    answered: Option<Duration>,
    status: u16,
    code: &'static str,
    size: usize,
    converted: bool,
}

impl Drop for LogLine {
    fn drop(&mut self) {
        tracing::info!(
            request_id = %self.id,
            status = self.status,
            code = self.code,
            duration_ms = self.answered.unwrap_or_else(|| self.start.elapsed()).as_millis() as u64,
            size = self.size,
            converted = self.converted,
            "{}",
            self.op
        );
    }
}

pub(crate) async fn log_request(
    State((state, op)): State<(AppState, &'static str)>,
    req: Request,
    next: Next,
) -> Response {
    let start = Instant::now();
    let mut line = LogLine {
        op,
        id: Uuid::new_v4(),
        start,
        answered: None,
        status: 0,
        code: "cancelled",
        size: 0,
        converted: false,
    };
    // without a poll no "100 continue" went out, so the client sends nothing
    let expects = req.headers().contains_key(header::EXPECT);
    let (back, mut returned) = oneshot::channel();
    let mut req = req.map(|body| {
        Body::new(Lent {
            body: Some(body),
            polled: false,
            back: Some(back),
        })
    });
    req.extensions_mut().insert(Arrival(start, line.id));
    let res = AssertUnwindSafe(next.run(req))
        .catch_unwind()
        .await
        .unwrap_or_else(|_| AppError::Internal.into_response());
    line.answered = Some(start.elapsed());
    line.status = res.status().as_u16();
    line.code = res.extensions().get::<ErrorCode>().map_or("ok", |c| c.0);
    if let Some(stored) = res.extensions().get::<Stored>() {
        line.size = stored.size;
        line.converted = stored.converted;
    }
    let failed = res.status().is_client_error() || res.status().is_server_error();
    if failed
        && res.extensions().get::<NoDrain>().is_none()
        && let Ok((body, polled)) = returned.try_recv()
        && (polled || !expects)
    {
        let (cap, limit) = if res.status() == StatusCode::UNAUTHORIZED {
            UNAUTHORIZED_DRAIN
        } else {
            (
                state.max_upload_bytes.saturating_add(FRAMING),
                DRAIN_TIMEOUT,
            )
        };
        drain(body, cap, limit).await;
    }
    res
}

pub(crate) async fn upload(
    State(state): State<AppState>,
    req: Request,
) -> Result<Response, AppError> {
    let Arrival(arrival, id) = Arrival::of(&req);
    let deadline = arrival + REQUEST_DEADLINE;
    let storage = StorageConfig::from_headers(req.headers())?;

    let _slot = timeout_at(
        deadline.min(Instant::now() + SLOT_WAIT),
        state.uploads.clone().acquire_owned(),
    )
    .await
    .map_err(|_| AppError::Busy)?
    .map_err(|_| AppError::Internal)?;

    let body_limit = Instant::now() + BODY_TIMEOUT;
    let read = timeout_at(
        deadline.min(body_limit),
        read_form(req, state.max_upload_bytes),
    )
    .await;
    let Ok(form) = read else {
        let error = if deadline <= body_limit {
            AppError::Busy
        } else {
            AppError::Validation
        };
        let mut res = error.into_response();
        res.extensions_mut().insert(NoDrain);
        return Ok(res);
    };
    let form = form?;

    let (file, filename) = form.file.ok_or(AppError::Validation)?;
    if file.is_empty() {
        return Err(AppError::Validation);
    }
    let name_real = base_name(&filename);
    if name_real.is_empty() {
        return Err(AppError::Validation);
    }
    let folder = parse_folder(form.folder.as_deref().unwrap_or_default())?;
    let convert = match form.convert.as_deref().unwrap_or_default() {
        "" | "null" => Convert::None,
        "webp" => Convert::Webp,
        _ => return Err(AppError::UnsupportedConvert),
    };

    let mut bytes = Bytes::from(file);
    let mut converted = false;
    if let Convert::Webp = convert {
        match sniff(&bytes) {
            Some(ImageFormat::WebP) => {}
            Some(ImageFormat::Png | ImageFormat::Jpeg) => {
                let input = bytes;
                let out = run_bounded(state.conversions.clone(), deadline, move || to_webp(&input))
                    .await??;
                bytes = out.into();
                converted = true;
            }
            _ => return Err(AppError::UnsupportedImage),
        }
    }

    let ext = match convert {
        Convert::Webp => "webp".to_string(),
        Convert::None => extension(&name_real),
    };
    let name_fake = format!("{}.{ext}", Uuid::new_v4());
    let path = match &folder {
        Some(f) => format!("{f}/{name_fake}"),
        None => name_fake.clone(),
    };
    let mime = content_type(&bytes, &ext);
    let size = bytes.len();

    let limit = put_timeout(Instant::now(), deadline)?;
    let put = state.store.put(&storage, &path, bytes, mime, limit);
    timeout(limit + PUT_GRACE, put)
        .instrument(tracing::warn_span!("put", request_id = %id))
        .await
        .map_err(|_| AppError::StorageUnavailable)??;

    let body = Json(json!({
        "name_real": name_real,
        "name_fake": name_fake,
        "path": path,
        "bucket": storage.bucket,
        "size": size,
        "content_type": mime,
        "converted": converted,
    }));
    let mut res = (StatusCode::CREATED, body).into_response();
    res.extensions_mut().insert(Stored { size, converted });
    Ok(res)
}

#[derive(Default)]
struct Form {
    file: Option<(Vec<u8>, String)>,
    folder: Option<String>,
    convert: Option<String>,
}

async fn read_form(req: Request, max: usize) -> Result<Form, AppError> {
    let mut multipart = Multipart::from_request(req, &())
        .await
        .map_err(|_| AppError::Validation)?;
    let mut form = Form::default();
    while let Some(mut field) = multipart.next_field().await.map_err(bad_multipart)? {
        match field.name() {
            Some("file") if form.file.is_none() => {
                let filename = field.file_name().ok_or(AppError::Validation)?.to_string();
                let file = read_field(&mut field, max, AppError::FileTooLarge).await?;
                form.file = Some((file, filename));
            }
            Some("folder") if form.folder.is_none() => {
                form.folder = Some(read_text(&mut field).await?);
            }
            Some("convert") if form.convert.is_none() => {
                form.convert = Some(read_text(&mut field).await?);
            }
            _ => return Err(AppError::Validation),
        }
    }
    Ok(form)
}

async fn read_field(
    field: &mut Field<'_>,
    max: usize,
    too_large: AppError,
) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(bad_multipart)? {
        if chunk.len() > max - out.len() {
            return Err(too_large);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn read_text(field: &mut Field<'_>) -> Result<String, AppError> {
    let bytes = read_field(field, MAX_TEXT_FIELD, AppError::Validation).await?;
    String::from_utf8(bytes).map_err(|_| AppError::Validation)
}

fn bad_multipart(e: MultipartError) -> AppError {
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
        AppError::FileTooLarge
    } else {
        AppError::Validation
    }
}

/// the permit lives in the blocking task: it stays taken after a timeout
async fn run_bounded<T: Send + 'static>(
    gate: Arc<Semaphore>,
    deadline: Instant,
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AppError> {
    let permit = timeout_at(
        deadline.min(Instant::now() + SLOT_WAIT),
        gate.acquire_owned(),
    )
    .await
    .map_err(|_| AppError::Busy)?
    .map_err(|_| AppError::Internal)?;
    if Instant::now() >= deadline {
        return Err(AppError::Busy);
    }
    let task = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        job()
    });
    timeout_at(deadline, task)
        .await
        .map_err(|_| AppError::Busy)?
        .map_err(|_| AppError::Internal)
}

pub(crate) fn put_timeout(now: Instant, deadline: Instant) -> Result<Duration, AppError> {
    let left = deadline.saturating_duration_since(now);
    if left.is_zero() {
        return Err(AppError::Busy);
    }
    Ok(left.min(STORAGE_TIMEOUT))
}

fn base_name(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut out = String::new();
    for c in base.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > 255 {
            break;
        }
        out.push(c);
    }
    out
}

pub(crate) fn parse_folder(folder: &str) -> Result<Option<String>, AppError> {
    if folder.is_empty() {
        return Ok(None);
    }
    let segment = |s: &str| {
        (1..=63).contains(&s.len())
            && s.bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    };
    (folder.split('/').count() <= 5 && folder.split('/').all(segment))
        .then(|| Some(folder.to_string()))
        .ok_or(AppError::Validation)
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| (1..=10).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "bin".into())
}

fn content_type(bytes: &[u8], ext: &str) -> &'static str {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "image/webp",
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => "image/gif",
        _ => match ext {
            "pdf" => "application/pdf",
            "zip" => "application/zip",
            "txt" => "text/plain",
            "mp4" => "video/mp4",
            "webm" => "video/webm",
            _ => "application/octet-stream",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_left_means_no_put() {
        let now = Instant::now();
        let secs = Duration::from_secs;
        assert_eq!(put_timeout(now, now), Err(AppError::Busy));
        assert_eq!(put_timeout(now + secs(1), now), Err(AppError::Busy));
        assert_eq!(put_timeout(now, now + secs(5)), Ok(secs(5)));
        assert_eq!(put_timeout(now, now + secs(75)), Ok(secs(60)));
    }

    #[tokio::test]
    async fn a_running_job_keeps_its_permit_after_the_deadline() {
        let gate = Arc::new(Semaphore::new(1));
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let deadline = Instant::now() + Duration::from_millis(50);
        let got = run_bounded(gate.clone(), deadline, move || wait.recv().is_ok()).await;
        assert_eq!(got, Err(AppError::Busy));
        assert_eq!(gate.available_permits(), 0);
        release.send(()).unwrap();
        let _permit = timeout(Duration::from_secs(5), gate.acquire())
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(base_name("../../a b.PNG"), "a b.PNG");
        assert_eq!(base_name("c:\\x\\y\u{7}.txt"), "y.txt");
        assert_eq!(base_name(&"é".repeat(200)).len(), 254);
        assert_eq!(extension("a.PNG"), "png");
        for bad in ["a", "a.", "a.b-c", "a.abcdefghijk"] {
            assert_eq!(extension(bad), "bin", "{bad}");
        }
    }
}
