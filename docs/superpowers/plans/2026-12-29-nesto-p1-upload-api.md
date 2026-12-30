# nesto P1 Upload API: rencana implementasi

> Kerjakan task demi task. Langkah memakai checkbox `- [ ]`.

**Goal:** API kecil yang menerima satu file beserta konfigurasi storage per request, memberi nama UUID v4, opsional mengubah PNG/JPEG ke WebP, menyimpannya ke Neon Object Storage, lalu mengembalikan nama asli, nama baru, dan path. Cakupan: FR-01 sampai FR-10.

**Architecture:** satu crate Rust tanpa database dan tanpa tulis ke disk. Urutan proses: `authenticate → validate storage headers → take upload slot → read multipart → validate fields → convert (optional) → put object → respond`. Kegagalan sebelum "put object" tidak meninggalkan apa pun di storage. Berjalan sebagai container di Render Free; Cloudflare Worker `nesto-keepalive` memanggil `/healthz` tiap 10 menit. Tetap alive bersifat best effort, bukan jaminan.

**Tech Stack:** Rust, axum 0.8 (`multipart`), tokio, `aws-sdk-s3` 1, `aws-smithy-http-client` 1, `bytes`, `image` 0.25 (`png`, `jpeg`), `webp` 0.3, `imagesize` 0.13, `uuid` 1 (`v4`), `sha2` 0.10, `hex`, `subtle`, `regex`, `tracing`, `tracing-subscriber`, `serde_json`, `async-trait`, `tower` (feature `util`); dev: `futures-util`, tokio dengan `io-util` dan `test-util`. Feature `aws-sdk-s3`: `behavior-version-latest`, `default-https-client`, `rt-tokio`. Keepalive: JS polos, `node --test`.

**Commit format:** `type : message`, bahasa Inggris, lowercase, imperative, tanpa titik di akhir. Type: feat, add, del, fix, refactor, chore, docs, style, test, perf, build, ci.

**Branching:** `main` adalah branch default; kerja di `dev` → PR → `main`. Image rilis dibangun GitHub Actions dari tag `vX.Y.Z` yang ada di `main` dan sama dengan versi Cargo.

**Security baseline:** acuan keamanan adalah OWASP ASVS.

**Prerequisites:**
- Rust stable (cargo, rustfmt, clippy), C compiler untuk libwebp, Docker, Node.js.
- Untuk T8: akun GitHub (GHCR), Render, branch `dev` Neon dengan Object Storage; Cloudflare hanya bila memakai domain sendiri atau keepalive.
- Credential yang mungkin pernah terekspos harus dirotasi sebelum dipakai.

> Status: Task 0 sampai 7 sudah diimplementasikan dan diuji secara lokal. Workflow GitHub belum pernah berjalan, belum ada image yang diterbitkan atau deployment, dan belum ada upload dengan kredensial asli; hanya penolakan kredensial palsu oleh Neon yang sudah dicek.

## Shared contract

Route: `GET /healthz` (publik), `POST /v1/neon/upload` (API key). Lainnya 404 dengan body error. Tanpa header CORS.

Header upload:

| Header | Env di sisi pemanggil | Aturan |
|---|---|---|
| `Authorization: Bearer <api key>` | `NESTO_API_KEY` | wajib |
| `X-S3-Endpoint` | `AWS_ENDPOINT_URL_S3` | wajib, lihat T2 |
| `X-S3-Access-Key-Id` | `AWS_ACCESS_KEY_ID` | wajib, maks. 256 karakter |
| `X-S3-Secret-Access-Key` | `AWS_SECRET_ACCESS_KEY` | wajib, maks. 256 karakter |
| `X-S3-Region` | `AWS_REGION` | wajib, sama dengan region di endpoint |
| `X-S3-Bucket` | `BUCKET` | wajib, `^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$`, tanpa akhiran `--op-s3`, `--x-s3`, `--xa-s3`, `--ol-s3`, `-s3alias` |

Nama env di tabel adalah contoh; pemanggil boleh memakai pasangan kredensial selain kredensial utamanya.

Field multipart (urutan bebas; duplikat atau field tak dikenal = `validation`):

| Field | Aturan |
|---|---|
| `file` | wajib, tepat satu, tidak kosong, punya filename |
| `folder` | opsional; kosong = root; 1–5 segmen `[a-z0-9_-]{1,63}` digabung `/` |
| `convert` | opsional; `webp` mengubah; tidak ada, kosong, atau `null` tidak; selain itu `unsupported_convert` |

Response 201: `name_real`, `name_fake` (`{uuid v4}.{ext}`), `path` (object key tanpa bucket dan tanpa `/` depan), `bucket`, `size` (byte tersimpan), `content_type`, `converted`.

Error body `{"error":{"code","message"}}`. `message` tidak pernah berisi endpoint, key id, bucket, atau error mentah storage.

| Code | Status | Kapan |
|---|---|---|
| `unauthorized` | 401 | key hilang atau salah; dicek sebelum header dan body |
| `not_found` | 404 | route tak dikenal |
| `method_not_allowed` | 405 | |
| `file_too_large` | 413 | file melebihi `MAX_UPLOAD_BYTES` |
| `validation` | 422 | multipart, `file`, `folder`, field duplikat atau tak dikenal |
| `unsupported_convert` | 422 | nilai `convert` |
| `unsupported_image` | 422 | bukan PNG, JPEG, WebP yang terbaca |
| `image_too_large` | 422 | batas pixel, sisi, atau ukuran decoded |
| `invalid_storage_config` | 422 | `X-S3-*` hilang atau tidak diizinkan |
| `storage_access_denied` | 422 | storage menjawab 403 |
| `bucket_not_found` | 422 | `NoSuchBucket` |
| `internal` | 500 | |
| `storage_unavailable` | 502 | storage 5xx, timeout, atau gagal koneksi |
| `busy` | 503 | tidak dapat slot, batas total request terlewati sebelum put dimulai, atau storage `SlowDown` atau 429; dengan `Retry-After` |

Konfigurasi server: `NESTO_API_KEY_HASH` (secret), `MAX_UPLOAD_BYTES` (default 10485760), `PORT` (diisi Render, default 10000, bind `0.0.0.0`), `RUST_LOG` (default `info`). Server tidak punya variabel `AWS_*` dan SDK tidak boleh fallback ke credential environment. Semua angka batas adalah nilai awal, disesuaikan setelah pengukuran.

Tipe: `Convert` (`none`, `webp`), `StorageConfig`, `UploadResult`.

## File map

| File | Isi | Task |
|---|---|---|
| `Cargo.toml`, `Cargo.lock` | crate tunggal | T0 |
| `LICENSE.txt`, `CONTRIBUTING.md`, `SECURITY.md` | lisensi dan dokumen repo | sudah ada |
| `src/main.rs`, `src/lib.rs` | start server, router | T0 |
| `src/config.rs`, `src/error.rs`, `src/auth.rs` | env, error, API key | T1 |
| `scripts/gen-key.sh` | key dan hash | T1 |
| `src/storage_config.rs` | header `X-S3-*`, cek endpoint | T2 |
| `src/storage.rs`, `src/upload.rs`, `tests/upload.rs` | `BlobStore`, handler, test router | T3 |
| `src/images.rs` | konversi WebP | T4 |
| `src/serve.rs` | server HTTP, batas koneksi, shutdown | |
| `tests/serve.rs`, `tests/env.rs`, `tests/logs.rs`, `tests/storage.rs`, `tests/common/mod.rs` | test server, env, log, storage, helper | |
| `Dockerfile`, `.dockerignore`, `render.yaml`, `.github/workflows/ci.yml` | container, CI | T6 |
| `about.toml`, `about.hbs`, `.github/workflows/release-image.yml` | notice dependency, rilis image | T6 |
| `ops/keepalive/{wrangler.toml,package.json,src/index.js,src/index.test.js}` | keepalive | T7 |

---

### Task 0: scaffold and /healthz

**Files:** `Cargo.toml`, `src/main.rs`, `src/lib.rs`, `tests/upload.rs`

- [x] `cargo init --name nesto`, tambahkan dependency di Tech Stack (`uuid` dengan `v4` saja). Di `Cargo.toml` set `license = "MIT"`, `repository = "https://github.com/benaleo/nesto"`, `publish = false` (tidak dipublikasikan ke crates.io).
- [x] Tulis test yang gagal di `tests/upload.rs`:

```rust
#[tokio::test]
async fn healthz_is_public() {
    let req = Request::get("/healthz").body(Body::empty()).unwrap();
    let res = nesto::app().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = to_bytes(res.into_body(), 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "ok");
    assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
}
```

- [x] `cargo test` → gagal compile (`nesto::app` belum ada).
- [x] Implementasi:

```rust
pub fn app() -> Router {
    Router::new().route("/healthz", get(healthz))
}

async fn healthz() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") }))
}
```

`main.rs` bind `0.0.0.0:$PORT`. `/healthz` tidak menyentuh storage.

- [x] `cargo test` → pass. `cargo clippy --all-targets -- -D warnings` → tanpa warning.
- [ ] Commit: `feat : add project scaffold and health endpoint`

### Task 1: config, errors, API key

**Files:** `src/config.rs`, `src/error.rs`, `src/auth.rs`, `src/lib.rs`, `scripts/gen-key.sh`

- [x] Test yang gagal: tanpa header, scheme salah, dan key salah → 401 `unauthorized`; route tak dikenal → 404 `not_found`; method salah → 405 `method_not_allowed`; `Config` menolak hash yang hilang, bukan 64 karakter, huruf besar, atau bukan hex.

```rust
#[test]
fn a_bad_hash_is_refused() {
    for bad in [None, Some(""), Some("abc"), Some(&"A".repeat(64)), Some(&"g".repeat(64))] {
        assert!(parse_hash(bad).is_err());
    }
}
```

- [x] `cargo test` → gagal.
- [x] `AppError` berupa enum satu varian per code di Shared contract; `IntoResponse` menghasilkan body error, `Busy` menambah `Retry-After`.
- [x] Config dan auth; server menolak start bila hash hilang atau rusak:

```rust
pub fn parse_hash(v: Option<&str>) -> Result<[u8; 32], ConfigError> {
    let v = v.ok_or(ConfigError::Hash)?;
    if v.len() != 64 || !v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(ConfigError::Hash);
    }
    let mut out = [0; 32];
    hex::decode_to_slice(v, &mut out).map_err(|_| ConfigError::Hash)?;
    Ok(out)
}

pub fn verify(headers: &HeaderMap, expected: &[u8; 32]) -> Result<(), AppError> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let (Some(value), None) = (values.next(), values.next()) else {
        return Err(AppError::Unauthorized);
    };
    let key = value
        .to_str()
        .ok()
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(AppError::Unauthorized)?;
    let got = Sha256::digest(key.as_bytes());
    bool::from(got.as_slice().ct_eq(expected))
        .then_some(())
        .ok_or(AppError::Unauthorized)
}
```

Pasang sebagai `route_layer` pada `/v1/neon/upload` agar berjalan sebelum header lain dan body, dan method salah tetap 405. Body error JSON untuk 404 dan 405 lewat `fallback` dan `method_not_allowed_fallback`.

- [x] `scripts/gen-key.sh` (32 byte acak, base64url; dijalankan operator, hasilnya tidak disimpan di repo):

```bash
#!/usr/bin/env bash
set -euo pipefail
key=$(openssl rand -base64 32 | tr '+/' '-_' | tr -d '=\n')
printf 'NESTO_API_KEY=%s\n' "$key"
printf 'NESTO_API_KEY_HASH=%s\n' "$(printf %s "$key" | sha256sum | cut -d' ' -f1)"
```

- [x] `cargo test` → pass.
- [ ] Commit: `feat : add config, error body and api key check`

### Task 2: storage headers and endpoint check

**Files:** `src/storage_config.rs`

nesto menyambung ke alamat pilihan request, jadi cek ini adalah pertahanan SSRF. Tidak ada saklar untuk mematikannya, termasuk untuk test.

- [x] Test yang gagal (fungsi murni):

```rust
const OK: &str = "https://br-a-b-123.storage.c-2.ap-southeast-1.aws.neon.tech";

#[test]
fn only_neon_storage_endpoints_pass() {
    assert!(check_endpoint(OK, "ap-southeast-1").is_ok());
    assert!(check_endpoint(&format!("{OK}/"), "ap-southeast-1").is_ok());
    let host = &OK["https://".len()..];
    for bad in [
        format!("http://{host}"),
        "https://127.0.0.1".into(),
        "https://169.254.169.254".into(),
        "https://[::1]".into(),
        "https://example.com".into(),
        format!("{OK}.evil.example"),
        format!("https://evil.example/{host}"),
        format!("https://user@{host}"),
        format!("https://{host}@evil.example"),
        format!("{OK}:443"),
        format!("{OK}/path"),
        format!("{OK}?a=1"),
        format!("{OK}#a"),
        format!("{OK}."),
    ] {
        assert!(check_endpoint(&bad, "ap-southeast-1").is_err(), "{bad}");
    }
    assert!(check_endpoint(OK, "us-east-1").is_err());
}
```

Tambahkan test per header: hilang, kosong, access key atau secret 257 karakter, bucket di luar pola → `invalid_storage_config`.

- [x] `cargo test storage_config` → gagal.
- [x] Implementasi. String dicocokkan apa adanya, tanpa URL parser yang menormalkan input:

```rust
static HOST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^br-[a-z0-9-]+\.storage\.c-[0-9]+\.([a-z]{2}(?:-[a-z]+)+-[0-9]+)\.aws\.neon\.tech$")
        .unwrap()
});

pub fn check_endpoint(endpoint: &str, region: &str) -> Result<(), AppError> {
    let rest = endpoint.strip_prefix("https://").ok_or(AppError::InvalidStorageConfig)?;
    let host = rest.strip_suffix('/').unwrap_or(rest);
    let caps = HOST.captures(host).ok_or(AppError::InvalidStorageConfig)?;
    (&caps[1] == region).then_some(()).ok_or(AppError::InvalidStorageConfig)
}

// no Debug derive: carries secrets
pub struct StorageConfig {
    pub endpoint: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub region: String,
    pub bucket: String,
}
```

Bentuk endpoint yang diterima: `https://<branch-id>.storage.c-<N>.<region>.aws.neon.tech`. Bila Neon menambah bentuk lain, ubah kode dengan sengaja.

- [x] `cargo test` → pass.
- [ ] Commit: `feat : validate storage headers and endpoint`

### Task 3: BlobStore trait and upload without conversion

**Files:** `src/storage.rs`, `src/upload.rs`, `src/lib.rs`, `tests/upload.rs`

- [x] Test yang gagal dengan `MemoryStore` (`app(state)` menerima store dan hash dari key test):
  - 201 dengan semua field response; byte tersimpan sama persis, `converted: false`
  - nama pada `name_fake` adalah UUID dengan versi 4
  - filename `../../a b.PNG` → `name_real` = `a b.PNG`, key tidak mengandung filename
  - `folder` = `thumbnails` → `path` diawali `thumbnails/`; `..`, `/a`, `a//b`, `A`, 6 segmen → `validation`
  - `file` hilang, ganda, kosong, tanpa filename; field tak dikenal → `validation`
  - `convert` tidak ada, kosong, `null` → disimpan apa adanya; `gif` → `unsupported_convert`
  - `html`, `svg`, `js` → `application/octet-stream`; Content-Type kiriman klien diabaikan

```rust
let id = name_fake.split('.').next().unwrap();
assert_eq!(uuid::Uuid::parse_str(id).unwrap().get_version_num(), 4);
```

- [x] `cargo test` → gagal.
- [x] Trait. Konfigurasi storage datang per request, jadi ikut di argumen:

```rust
#[async_trait]
pub trait BlobStore: Send + Sync {
    async fn put(&self, c: &StorageConfig, key: &str, bytes: Bytes, mime: &str, timeout: Duration)
        -> Result<(), AppError>;
}
```

- [x] `S3Store::put`: satu HTTP client dipakai bersama semua request, config S3 dibuat per request dengan credential eksplisit. `operation_timeout` sudah mencakup retry:

```rust
let conf = aws_sdk_s3::Config::builder()
    .behavior_version(BehaviorVersion::latest())
    .http_client(self.http.clone())
    .timeout_config(TimeoutConfig::builder().operation_timeout(timeout).build())
    .credentials_provider(Credentials::new(&c.access_key_id, &c.secret_access_key, None, None, "request"))
    .region(Region::new(c.region.clone()))
    .endpoint_url(&c.endpoint)
    .force_path_style(true)
    .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
    .response_checksum_validation(ResponseChecksumValidation::WhenRequired)
    .build();
```

Pemetaan error: 403 → `storage_access_denied`; `NoSuchBucket` → `bucket_not_found`; `SlowDown` → `busy`; 5xx, timeout, koneksi → `storage_unavailable`; lainnya → `internal`. Hanya nama operasi dan service error code yang disimpan. Redirect tidak diikuti (diuji). 429 juga `busy`. Host request diperiksa lagi sebelum dikirim.

- [x] Penamaan dan Content-Type:

```rust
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
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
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

let name_fake = format!("{}.{ext}", Uuid::new_v4());
let path = match &folder {
    Some(f) => format!("{f}/{name_fake}"),
    None => name_fake.clone(),
};
```

`name_real`: bagian setelah `/` atau `\` terakhir, karakter kontrol dibuang, dipotong ke 255 byte pada batas karakter. Hanya dikembalikan, tidak dipakai di key.

- [x] `cargo test` → pass.
- [ ] Commit: `feat : add file upload to neon object storage`

### Task 4: WebP conversion

**Files:** `src/images.rs`, `src/upload.rs`

- [x] Test yang gagal (fixture dibuat di test; `empty_png` di bawah berisi header valid tanpa data pixel):
  - PNG kecil → lossless (`VP8L`); PNG di atas 5 megapixel → lossy (`VP8 `)
  - JPEG dengan EXIF orientation → dimensi hasil sudah diputar
  - input WebP → byte sama, `converted: false`
  - byte WebP dengan filename `cover.jpg` dan `cover` (tanpa ekstensi) → `name_fake` berakhiran `.webp`, `content_type` `image/webp`, byte sama
  - teks atau GIF dengan `convert=webp` → `unsupported_image`
  - header PNG 16384 px per sisi, atau 5000×2501, tanpa data pixel → `image_too_large` (ditolak sebelum decode)
  - semua `convert=webp` yang sukses: `name_fake` berakhiran `.webp`, `content_type` `image/webp`, apa pun filename aslinya

```rust
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, &b| {
        (0..8).fold(crc ^ u32::from(b), |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg()))
    })
}

fn empty_png(width: u32, height: u32, depth: u8) -> Vec<u8> {
    let mut ihdr = b"IHDR".to_vec();
    ihdr.extend(width.to_be_bytes());
    ihdr.extend(height.to_be_bytes());
    ihdr.extend([depth, 6, 0, 0, 0]);
    let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\x0d".to_vec();
    v.extend(&ihdr);
    v.extend(crc32(&ihdr).to_be_bytes());
    v.extend(b"\0\0\0\0IDAT");
    v.extend(crc32(b"IDAT").to_be_bytes());
    v
}
```

```rust
#[test]
fn a_side_over_the_webp_limit_is_refused() {
    assert!(matches!(to_webp(&empty_png(16384, 1, 8)), Err(AppError::ImageTooLarge)));
}
```

- [x] `cargo test images` → gagal.
- [x] Implementasi:

```rust
const MAX_PIXELS: u64 = 12_500_000;
const MAX_SIDE: u64 = 16383;
const MAX_DECODED: u64 = 100 * 1024 * 1024;
const MAX_LOSSLESS_PIXELS: u64 = 5_000_000;

// decode_error: ImageError::Limits -> ImageTooLarge, the rest -> UnsupportedImage
// magic bytes -> format, then imagesize::blob_size for the header caps
let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
let mut limits = Limits::default();
limits.max_alloc = Some(MAX_DECODED);
reader.limits(limits);
let mut decoder = reader.into_decoder().map_err(decode_error)?;
if decoder.total_bytes() > MAX_DECODED {
    return Err(AppError::ImageTooLarge);
}
let orientation = decoder.orientation().map_err(decode_error)?;
let mut img = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
// by value, so the decoded source is freed before encoding
img = if img.color().has_alpha() {
    DynamicImage::ImageRgba8(img.into_rgba8())
} else {
    DynamicImage::ImageRgb8(img.into_rgb8())
};
if format == ImageFormat::Jpeg {
    img.apply_orientation(orientation);
}
let (lossless, quality) = match format {
    ImageFormat::Jpeg => (false, 85.0),
    _ if pixels <= MAX_LOSSLESS_PIXELS => (true, 75.0),
    _ => (false, 90.0),
};
let encoder = if img.color().has_alpha() {
    webp::Encoder::from_rgba(img.as_bytes(), img.width(), img.height())
} else {
    webp::Encoder::from_rgb(img.as_bytes(), img.width(), img.height())
};
let out = encoder.encode_simple(lossless, quality).map_err(|_| AppError::Internal)?;
```

Untuk lossless, `quality` hanya mengatur usaha kompresi. Konversi berjalan di `spawn_blocking` dengan satu permit yang dipegang task blocking:

```rust
let permit = timeout(SLOT_WAIT, gate.acquire_owned())
    .await
    .map_err(|_| AppError::Busy)?
    .map_err(|_| AppError::Internal)?;
tokio::task::spawn_blocking(move || {
    let _permit = permit;
    to_webp(&bytes)
})
```

Ekstensi ditentukan `convert`, bukan hanya filename, termasuk saat input sudah WebP (`converted: false`):

```rust
let ext = match convert {
    Convert::Webp => "webp".to_string(),
    Convert::None => extension(&name_real),
};
```

PNG/JPEG hasil konversi kehilangan metadata. File yang disimpan apa adanya tetap membawanya, termasuk posisi GPS pada foto.

- [x] `cargo test` → pass.
- [ ] Commit: `feat : add optional webp conversion`

### Task 5: limits, timeouts, log checks

**Files:** `src/upload.rs`, `src/lib.rs`, `src/main.rs`, `src/error.rs`, `tests/upload.rs`

- [x] Test yang gagal:
  - file melebihi `MAX_UPLOAD_BYTES` → 413 `file_too_large`, dengan dan tanpa `Content-Length` (body stream)
  - semua slot terpakai lebih dari 20 s → 503 `busy` + `Retry-After` (`#[tokio::test(start_paused = true)]`)
  - body macet → dihentikan setelah 60 s; storage macet → `storage_unavailable`
  - total melewati 75 s sebelum put → `busy` dan store tidak dipanggil; put yang kehabisan sisa waktu → `storage_unavailable`; konversi yang masih jalan tetap memegang permit
  - key, secret, endpoint, bucket, dan filename penanda tidak muncul di body error maupun log yang ditangkap

```rust
for secret in ["AKID-MARKER", "SECRET-MARKER", "bucket-marker", "file-marker", "br-marker"] {
    assert!(!logs.contains(secret) && !body.contains(secret));
}
```

- [x] `cargo test` → gagal.
- [x] Implementasi:

```rust
const MAX_CONCURRENT: usize = 4;
const SLOT_WAIT: Duration = Duration::from_secs(20);
const BODY_TIMEOUT: Duration = Duration::from_secs(60);
const STORAGE_TIMEOUT: Duration = Duration::from_secs(60);
const REQUEST_DEADLINE: Duration = Duration::from_secs(75);
const FRAMING: usize = 64 * 1024;

post(upload).layer(DefaultBodyLimit::max(config.max_upload_bytes + FRAMING))

while let Some(chunk) = field.chunk().await.map_err(bad_multipart)? {
    if file.len() + chunk.len() > max {
        return Err(AppError::FileTooLarge);
    }
    file.extend_from_slice(&chunk);
}
```

Field teks (`folder`, `convert`) juga dibatasi ukurannya. Timeout baca body dijawab `validation`. `REQUEST_DEADLINE` dihitung sejak request sampai di nesto, di atas batas tunggal lain; lewat sebelum put dimulai = `busy`. Setelah put dimulai, timeout selalu `storage_unavailable`, karena object mungkin sudah tersimpan. Timeout put adalah yang lebih kecil dari `STORAGE_TIMEOUT` dan sisa waktu, diteruskan sebagai `operation_timeout`; kalau sisa nol, put tidak dimulai. Konversi yang sedang jalan tidak bisa dihentikan: permit dipegang sampai selesai dan hasilnya dibuang. `Retry-After` memakai nilai `SLOT_WAIT`.

- [x] Log satu baris per request: request id, status, error code, durasi, size, converted; put yang gagal ditambah status HTTP dan service code yang dikenal, koneksi terputus status 0 `cancelled`, panic hanya file dan baris. Tidak pernah filename, endpoint, bucket, key id, header, atau body. Filter `tracing` harus menahan crate `aws_*` dan `hyper` di `warn` walaupun `RUST_LOG=debug`; pastikan lewat test.
- [x] `cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check` → pass.
- [ ] Commit: `feat : enforce upload limits and safe logging`

### Task 6: Dockerfile, CI with ci-ok, image release

**Files:** `Dockerfile`, `.dockerignore`, `render.yaml`, `about.toml`, `about.hbs`, `.github/workflows/ci.yml`, `.github/workflows/release-image.yml`

- [x] Cek yang gagal: `docker build -t nesto:local .` → gagal karena Dockerfile belum ada.
- [x] Dockerfile:

```dockerfile
FROM lukemathwalker/cargo-chef:0.1.79-rust-1.100.1-slim-bookworm AS chef
WORKDIR /app

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS build
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --recipe-path recipe.json
RUN cargo install cargo-about --locked --version 0.9.3 --features cli
COPY . .
RUN cargo build --release --locked
RUN cargo about generate --fail about.hbs -o THIRD-PARTY-LICENSES.txt
# cargo-about only sees the MIT licence of the libwebp-sys wrapper, not the bundled libwebp
RUN for d in "$CARGO_HOME"/registry/src/*/libwebp-sys-*/vendor; do \
      { printf '\n%s: bundled libwebp, COPYING\n\n' "$(basename "$(dirname "$d")")" \
        && cat "$d/COPYING" \
        && printf '\n%s: bundled libwebp, PATENTS\n\n' "$(basename "$(dirname "$d")")" \
        && cat "$d/PATENTS"; } >> THIRD-PARTY-LICENSES.txt || exit 1; \
    done

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd -r -u 10001 nesto
COPY --from=build /app/target/release/nesto /usr/local/bin/nesto
COPY --from=build /app/LICENSE.txt /app/THIRD-PARTY-LICENSES.txt /usr/share/doc/nesto/
USER nesto
ENV RUST_LOG=info PORT=10000
EXPOSE 10000
CMD ["nesto"]
```

`.dockerignore`: `target`, `.git`, `.env`, `.env.*`, `.omc`, `ops`, `docs`. `render.yaml` hanya referensi konfigurasi.

`THIRD-PARTY-LICENSES.txt` dibuat di stage build dan tidak di-commit; `about.toml` memuat daftar lisensi yang diterima, `about.hbs` templatnya. `cargo-about` tidak mencakup teks lisensi libwebp bawaan, jadi Dockerfile menambahkannya.

- [x] CI:

```yaml
name: ci
on:
  pull_request:
  push:
    branches: [main, dev]
permissions:
  contents: read
jobs:
  rust:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - run: rustup component add rustfmt clippy
      - run: cargo fmt --check
      - run: cargo clippy --all-targets --locked -- -D warnings
      - run: cargo test --locked
  docker:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - run: docker build .
  keepalive:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - run: npm test
        working-directory: ops/keepalive
  ci-ok:
    if: always()
    needs: [rust, docker, keepalive]
    runs-on: ubuntu-latest
    steps:
      - run: test "${{ contains(needs.*.result, 'failure') || contains(needs.*.result, 'cancelled') || contains(needs.*.result, 'skipped') }}" = "false"
```

Job `keepalive` baru hijau setelah T7. Setelah workflow ini pernah berjalan, jadikan `ci-ok` check wajib pada `main` (T8).

- [x] Rilis image di `.github/workflows/release-image.yml`. Workflow ini belum dijalankan. Hanya `linux/amd64`; platform lain build dari source.

```yaml
name: release-image
on:
  push:
    tags: ["v*"]
permissions:
  contents: read
  packages: write
jobs:
  image:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7
        with:
          persist-credentials: false
      - name: tag equals crate version and is on main
        run: |
          git fetch origin main --depth=1000
          git merge-base --is-ancestor "$GITHUB_SHA" origin/main
          test "v$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)" = "$GITHUB_REF_NAME"
      - run: cargo test --locked
      - run: echo "$GITHUB_TOKEN" | docker login ghcr.io -u "$GITHUB_ACTOR" --password-stdin
        env:
          GITHUB_TOKEN: ${{ github.token }}
      - name: refuse to overwrite an existing tag
        run: |
          if docker manifest inspect "ghcr.io/benaleo/nesto:$GITHUB_REF_NAME" >/dev/null 2>&1; then
            echo "image tag already exists" >&2
            exit 1
          fi
      - run: docker build -t "ghcr.io/benaleo/nesto:$GITHUB_REF_NAME" .
      - run: docker push "ghcr.io/benaleo/nesto:$GITHUB_REF_NAME"
```

- [x] `docker build -t nesto:local .` → sukses; `docker run --rm -e NESTO_API_KEY_HASH -p 10000:10000 nesto:local` (variabel berisi hash key uji di shell) lalu `curl -fsS localhost:10000/healthz` → `"status":"ok"`.
- [ ] Commit: `ci : add container image and checks`

### Task 7: keepalive Worker

**Files:** `ops/keepalive/{wrangler.toml,package.json,src/index.js,src/index.test.js}`

- [x] `package.json`:

```json
{
  "name": "nesto-keepalive",
  "private": true,
  "type": "module",
  "scripts": { "test": "node --test", "deploy": "npx --yes wrangler@4.177.0 deploy" }
}
```

- [x] Test yang gagal:

```js
import test from 'node:test';
import assert from 'node:assert/strict';
import { ping } from './index.js';

const url = 'https://example.test/healthz';
const log = () => {};

test('rejects http', async () => {
  let calls = 0;
  const fetchImpl = async () => ({ status: (calls++, 200) });
  await assert.rejects(ping('http://example.test', { fetchImpl, log }), /must be https/);
  assert.equal(calls, 0);
});

test('only 2xx counts, two attempts', async () => {
  let calls = 0;
  const fetchImpl = async () => ({ status: (calls++, 302) });
  await assert.rejects(ping(url, { fetchImpl, log }));
  assert.equal(calls, 2);
});

test('second attempt can succeed', async () => {
  const statuses = [503, 200];
  await ping(url, { fetchImpl: async () => ({ status: statuses.shift() }), log });
});
```

- [x] `npm test` → gagal.
- [x] `src/index.js`:

```js
const TIMEOUT_MS = 60_000;
const ATTEMPTS = 2;

export async function ping(url, { fetchImpl = fetch, log = console.log } = {}) {
  if (new URL(url).protocol !== 'https:') throw new Error('health url must be https');

  for (let attempt = 1; attempt <= ATTEMPTS; attempt++) {
    const started = Date.now();
    let status;
    try {
      const res = await fetchImpl(url, {
        cache: 'no-store',
        redirect: 'manual',
        headers: { 'user-agent': 'nesto-keepalive' },
        signal: AbortSignal.timeout(TIMEOUT_MS),
      });
      status = res.status;
      // a failed cancel must not fail a healthy ping
      res.body?.cancel().catch(() => {});
    } catch (err) {
      status = err?.name === 'TimeoutError' ? 'timeout' : 'error';
    }
    log(`keepalive ${status} ${Date.now() - started}ms`);
    if (status >= 200 && status < 300) return;
  }
  throw new Error('keepalive failed');
}

export default {
  scheduled(event, env, ctx) {
    ctx.waitUntil(ping(env.HEALTH_URL));
  },
  fetch() {
    return new Response('Not found', { status: 404 });
  },
};
```
- [x] `wrangler.toml`:

```toml
name = "nesto-keepalive"
main = "src/index.js"
compatibility_date = "2026-12-01"
workers_dev = false
preview_urls = false

[triggers]
crons = ["*/10 * * * *"]

[vars]
HEALTH_URL = "https://nesto.example.com/healthz"
```

`HEALTH_URL` di atas placeholder; operator memberikan nilai asli saat deploy dengan `npm run deploy -- --var HEALTH_URL:https://<host>/healthz` (perlu diverifikasi).

- [x] `npm test` → pass. Jangan deploy di task ini.
- [ ] Commit: `feat : add keepalive worker`

### Task 8: deploy, smoke test, measurement on Render Free

Langkah rinci ada di [deploy.md](../../deploy.md).

- [ ] Sebelum rilis: semua cek lokal pass.
- [ ] **manual** Secret scan atas seluruh riwayat bersih dan `.env` tidak terlacak.
- [ ] **manual** Aktifkan di pengaturan repo, bila belum: private vulnerability reporting, secret scanning dengan push protection, dan proteksi `main` dengan check wajib `ci-ok`.
- [ ] PR `dev` → `main`.
- [ ] Tag `vX.Y.Z` sama dengan versi Cargo; image dibangun GitHub Actions.
- [ ] **manual** Jadikan package GHCR publik.
- [ ] **manual** Jalankan `scripts/gen-key.sh`, simpan key di password manager.
- [ ] **manual** Buat service Render di workspace tersendiri, set env.
- [ ] **manual** Smoke test di host Render dengan branch `dev` Neon → `/healthz` 200, upload 201, key salah 401.
- [ ] **manual** Opsional: pasang domain dan DNS (DNS only), ulangi smoke test, matikan subdomain `onrender.com`.
- [ ] **manual** Opsional: deploy keepalive, cek log menunjukkan `keepalive 200`.
- [ ] **manual** Ukur di Render Free dan catat di bagian "Hasil pengukuran" deploy.md: durasi konversi JPEG, PNG lossless dekat 5 megapixel, PNG dan JPEG dekat 12,5 megapixel; memori puncak; restart atau OOM; waktu bangun setelah spin down; upload paralel.
- [ ] Sesuaikan konstanta di T4/T5 bila hasil ukur menuntut, dengan test.
- [ ] Centang FR di ROADMAP hanya untuk yang terbukti.
- [ ] Commit: `docs : record first deploy measurements`
