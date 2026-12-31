# Desain: nesto

- Date: 2026-12-29
- Status: draft
- Maintainer: Benaleo

Kebutuhan produk ada di [PRD](2026-12-29-nesto-prd.md). Kode P1 ada dan diuji secara lokal; belum ada image yang diterbitkan, paket npm, rilis, atau deployment, dan belum ada upload dengan kredensial asli; hanya penolakan kredensial palsu oleh Neon yang sudah dicek.

## 1. Tujuan

API kecil untuk mengunggah file ke Neon Object Storage: nilai storage dikirim per request, nama file diganti UUID v4, konversi ke WebP opsional. Tanpa database, tanpa state tersimpan, tanpa tulis disk.

`nesto` gratis dan open source dengan lisensi MIT. Tidak ada versi berbayar. Setiap pengguna menjalankan server-nya sendiri; tidak ada layanan publik bersama. `nesto` tidak berafiliasi dengan Neon.

## 2. Pilihan platform

| Opsi | Selalu hidup | Konversi WebP | Masalah utama |
|---|---|---|---|
| Rust di Render Free + cron | best effort | libwebp native, 512 MB, 0.1 CPU | 750 jam per workspace, restart acak |
| Rust di instance Render berbayar | tanpa idle spin-down | sama, CPU lebih besar | berbayar |
| Hono di Workers Free | ya, tanpa cron | tidak realistis: CPU 10 ms per request, 128 MB | konversi |
| Hono di Workers Paid | ya, tanpa cron | mungkin dengan encoder WASM; batas CPU lebih tinggi, memori tetap 128 MB | berbayar, batas piksel lebih rendah, harus diukur |

Rekomendasi: Rust (axum) dalam Docker di Render Free, ditambah Cloudflare Worker cron sebagai keepalive.

Pindah ke Hono di Workers Paid jika paket Workers berbayar bisa diterima, ketersediaan lebih penting daripada gambar besar, dan percobaan menunjukkan ukuran gambar yang diinginkan muat dalam 128 MB. Gambar RGBA 24 megapiksel saja sekitar 96 MB setelah di-decode. Kontrak HTTP di bagian 6 tidak berubah, jadi pemanggil tidak perlu diubah.

## 3. Batas 750 jam per workspace

- Render memberi 750 jam instance gratis per workspace per bulan. Jika habis, Render menyuspend semua service gratis di workspace itu.
- Satu service yang selalu hidup memakai 744 jam dalam bulan 31 hari. Service gratis kedua yang tetap bangun di workspace yang sama menghabiskan sisanya.
- Karena itu: pakai workspace sendiri dengan `nesto` sebagai satu-satunya service gratis yang selalu hidup, atau instance berbayar. Untuk workspace tambahan dan metode pembayaran, lihat dokumentasi Render.
- Apakah instance yang tumpang tindih saat deploy dihitung dua kali: perlu diverifikasi.
- Keepalive opsional bagi operator: tanpa keepalive server tetap bekerja, hanya ada cold start.

Tetap alive bersifat best effort, bukan jaminan:
- service gratis spin down setelah 15 menit tanpa traffic masuk; bangun kembali sekitar satu menit
- Render boleh me-restart service gratis kapan saja
- Render menyarankan instance gratis tidak dipakai untuk production
- Render dapat menyuspend service dengan traffic keluar yang tidak lazim tinggi; upload ke storage termasuk traffic ini
- bandwidth keluar dihitung ke jatah workspace; tanpa metode pembayaran, semua service gratis disuspend saat habis

Pemanggil harus memakai timeout minimal 90 detik dan menangani kegagalan.

## 4. Stack

| Bagian | Pilihan | Alasan |
|---|---|---|
| Bahasa, web | Rust, axum 0.8 dengan `multipart`, tokio | multipart bawaan, satu binary |
| Storage client | `aws-sdk-s3` 1, `force_path_style(true)`, checksum `WhenRequired` | client S3 resmi untuk Rust; Neon hanya mendukung path-style dan SigV4 |
| Gambar | `image` 0.25 (png, jpeg), `webp` 0.3, `imagesize` 0.13 | encode dengan libwebp, dimensi bisa dibaca sebelum decode |
| Id | `uuid` 1 feature `v4` | nama acak yang tidak memuat waktu pembuatan |
| Hash | `sha2`, `hex`, perbandingan constant-time dengan `subtle` | API key |
| Log | `tracing`, `tracing-subscriber` | |
| Container | Dockerfile multi-stage, `debian:bookworm-slim`, user non-root | image runtime kecil tanpa root |
| Keepalive | Cloudflare Worker di `ops/keepalive`, JS biasa, `node --test` | tanpa dependency |

Satu crate, tanpa Cargo workspace. Filesystem Render bersifat ephemeral.

## 5. Topologi dan routes

```
server pemanggil ── Bearer key + X-S3-* + file ──▶ nesto (Render) ──▶ Neon Object Storage
Cloudflare Worker nesto-keepalive ── */10 ── GET /healthz ───▶ nesto
```

| Route | Akses | Fungsi |
|---|---|---|
| `GET /healthz` | publik | `{"status":"ok","version":"<cargo version>"}`; tidak menyentuh storage |
| `POST /v1/neon/upload` | API key | upload |
| `POST /v1/neon/delete` | API key | hapus satu file |

- Route lain 404 dengan body error. Tanpa header CORS.
- Domain sendiri opsional (contoh `nesto.example.com`). Jika dipakai: DNS tanpa proxy (CNAME ke host Render), sehingga kredensial storage tidak melewati pihak ketiga; koneksi TLS berakhir di Render, lalu subdomain `onrender.com` dinonaktifkan. Tanpa domain sendiri, subdomain `onrender.com` tetap dipakai.
- Region: pilih yang dekat dengan storage.

## 6. API

### 6.1 Request

`POST /v1/neon/upload`, `Content-Type: multipart/form-data`

| Header | Nama env di sisi pemanggil | Aturan |
|---|---|---|
| `Authorization: Bearer <api key>` | `NESTO_API_KEY` | wajib |
| `X-S3-Endpoint` | `AWS_ENDPOINT_URL_S3` | wajib, lihat 7.1 |
| `X-S3-Access-Key-Id` | `AWS_ACCESS_KEY_ID` | wajib, maksimal 256 karakter |
| `X-S3-Secret-Access-Key` | `AWS_SECRET_ACCESS_KEY` | wajib, maksimal 256 karakter |
| `X-S3-Region` | `AWS_REGION` | wajib, harus sama dengan region di endpoint |
| `X-S3-Bucket` | `BUCKET` | wajib, `^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$`; akhiran `--op-s3`, `--x-s3`, `--xa-s3`, `--ol-s3`, `-s3alias` ditolak karena AWS SDK mengirimnya ke host lain |

Nama env di tabel adalah contoh; pemanggil boleh memakai pasangan kredensial selain kredensial utamanya.

Dipakai header, bukan form field, karena header sudah lengkap sebelum body dibaca (bisa ditolak lebih awal) dan secret terpisah dari data file. Nama memakai tanda hubung karena proxy sering membuang header dengan underscore.

| Form field | Aturan |
|---|---|
| `file` | wajib, tepat satu, tidak kosong, punya filename |
| `folder` | opsional; tidak ada atau kosong = root bucket; 1 sampai 5 segmen `[a-z0-9_-]{1,63}` digabung dengan `/` |
| `convert` | opsional; `webp` mengonversi; tidak ada, kosong, atau `null` tidak; selain itu `unsupported_convert` |

Urutan field bebas. Field ganda atau tidak dikenal menghasilkan `validation`.

```bash
curl -sS --max-time 90 "$NESTO_URL/v1/neon/upload" \
  -H "Authorization: Bearer $NESTO_API_KEY" \
  -H "X-S3-Endpoint: $AWS_ENDPOINT_URL_S3" \
  -H "X-S3-Access-Key-Id: $AWS_ACCESS_KEY_ID" \
  -H "X-S3-Secret-Access-Key: $AWS_SECRET_ACCESS_KEY" \
  -H "X-S3-Region: $AWS_REGION" \
  -H "X-S3-Bucket: $BUCKET" \
  -F "file=@foto produk.png" -F "folder=thumbnails" -F "convert=webp"
```

Nilai header yang diberikan ke `curl` terlihat di daftar proses lokal; pakai contoh ini hanya untuk tes.

### 6.2 Response 201

```json
{
  "name_real": "foto produk.png",
  "name_fake": "3f0c1d0e-6a52-4c1b-9d57-0a4b7f2f7c11.webp",
  "path": "thumbnails/3f0c1d0e-6a52-4c1b-9d57-0a4b7f2f7c11.webp",
  "bucket": "my-bucket",
  "size": 48213,
  "content_type": "image/webp",
  "converted": true
}
```

- `name_real`: base name dari filename yang diunggah, tanpa control character, dipotong ke 255 byte di batas karakter. Hanya dikembalikan, tidak dipakai di key. Pemanggil harus meng-escape saat menampilkannya.
- `name_fake`: `{uuid v4}.{ext}`. Dengan `convert=webp`, `ext` selalu `webp`.
- `path`: object key, tanpa bucket dan tanpa slash di depan.
- `size`: byte yang tersimpan, setelah konversi.

### 6.3 Tipe file dan konversi

- Tanpa `convert`, semua tipe file diterima dan disimpan apa adanya. `ext` adalah ekstensi asli dalam huruf kecil jika cocok `^[a-z0-9]{1,10}$`, selain itu `bin`.
- Content-Type tersimpan: PNG, JPEG, WebP, GIF dari magic bytes; `pdf`, `zip`, `txt`, `mp4`, `webm` dari ekstensi; sisanya, termasuk `html`, `svg`, `js`, menjadi `application/octet-stream` agar bucket `public_read` tidak menyajikan konten aktif tanpa sengaja. Content-Type dari klien diabaikan.
- `convert=webp` menerima PNG, JPEG, WebP berdasarkan magic bytes; selain itu `unsupported_image`.
  - Input WebP disimpan tanpa perubahan byte, `converted: false`.
  - Hasilnya selalu berekstensi `.webp` dengan `content_type` `image/webp`, juga untuk input WebP, apa pun filename aslinya.
  - JPEG: orientasi EXIF diterapkan, lossy quality 85.
  - PNG: lossless sampai 5 megapiksel, di atas itu lossy quality 90.
  - Batas: 12,5 megapiksel (gambar 24 megapiksel RGBA memakai sekitar 590 MB dan menghabiskan memori instance 512 MB; lihat hasil pengukuran di [panduan deploy](../../deploy.md)), 16383 px per sisi, 100 MiB setelah decode; diperiksa dari header gambar sebelum decode. Jika lewat: `image_too_large`.
- PNG animasi hanya menyisakan frame pertama, dan profil warna dibuang saat konversi.
- Nilai awal. Kecepatan pada 0.1 CPU sudah diukur lokal (lihat [panduan deploy](../../deploy.md)), belum di Render.
- PNG/JPEG yang dikonversi kehilangan metadata. File yang disimpan apa adanya mempertahankan metadata, termasuk posisi GPS pada foto.

### 6.4 Errors

Body `{"error":{"code","message"}}`.

| Code | Status | Kapan |
|---|---|---|
| `unauthorized` | 401 | key hilang atau salah; diperiksa sebelum header dan body |
| `not_found` | 404 | route tidak dikenal |
| `method_not_allowed` | 405 | method tidak didukung |
| `file_too_large` | 413 | file melebihi `MAX_UPLOAD_BYTES` |
| `validation` | 422 | multipart, `file`, `folder`, field ganda atau tidak dikenal |
| `unsupported_convert` | 422 | nilai `convert` |
| `unsupported_image` | 422 | bukan PNG, JPEG, WebP yang bisa dibaca |
| `image_too_large` | 422 | batas piksel, sisi, atau ukuran decode |
| `invalid_storage_config` | 422 | `X-S3-*` hilang atau tidak diizinkan |
| `storage_access_denied` | 422 | storage menjawab 403 |
| `bucket_not_found` | 422 | `NoSuchBucket` |
| `internal` | 500 | kesalahan internal |
| `storage_unavailable` | 502 | storage 5xx, timeout, atau gagal koneksi |
| `busy` | 503 | slot tidak tersedia tepat waktu, batas total request terlewati sebelum put dimulai, atau storage `SlowDown` atau 429; disertai `Retry-After` |

- 401 hanya untuk key `nesto`; kredensial storage yang salah menghasilkan 422, sehingga pemanggil bisa membedakannya.
- `message` tidak pernah memuat endpoint, key id, bucket, atau error mentah storage.
- `busy` setelah `SlowDown` jarang, tetapi bisa, meninggalkan object dari percobaan sebelumnya.
- Tidak idempoten: setiap panggilan sukses membuat objek baru. Setelah timeout, koneksi terputus, respons tidak sah, `storage_unavailable`, atau `internal`, objek bisa saja sudah ada tanpa diketahui namanya (orphan). Jangan retry otomatis.

### 6.5 Delete

`POST /v1/neon/delete`, body JSON `{"path":"<path dari response upload>"}`, header sama dengan 6.1 kecuali `Content-Type`.

- `path` harus berbentuk `[folder/]{uuid v4}.{ext}` seperti hasil upload; bentuk lain, field tambahan, atau body di atas 4 KiB menghasilkan `validation`. Object yang tidak dinamai `nesto` tidak bisa dihapus lewat route ini.
- Response 200: `{"path","bucket","deleted":true}`. Object yang sudah tidak ada juga 200, karena S3 tidak membedakannya. Idempoten, jadi boleh diulang.
- Error code sama dengan 6.4. Tidak memakai slot upload.

## 7. Keamanan

Acuan keamanan: OWASP ASVS.

### 7.1 Pemeriksaan endpoint (SSRF)

`nesto` membuka koneksi ke alamat yang dipilih request, jadi aturannya ketat:
- scheme `https`; tanpa port, userinfo, query, atau fragment; path kosong atau `/`
- host huruf kecil harus cocok penuh dengan `^br-[a-z0-9-]+\.storage\.c-[0-9]+\.([a-z]{2}(?:-[a-z]+)+-[0-9]+)\.aws\.neon\.tech$`; region yang ditangkap sama dengan `X-S3-Region`
- bentuk yang terdokumentasi: `https://<branch-id>.storage.c-<N>.<region>.aws.neon.tech`. Jika Neon menambah bentuk lain, ubah kode secara sengaja; tidak ada saklar untuk mematikan pemeriksaan, termasuk untuk tes
- host request diperiksa lagi tepat sebelum dikirim
- redirect tidak diikuti; perilaku ini diuji

### 7.2 Secrets

- API key: 32 byte acak, base64url. Server hanya menyimpan SHA-256 hex huruf kecil di `NESTO_API_KEY_HASH`; hash cepat cukup untuk entropi ini. Perbandingan constant-time. Hash hilang atau malformed: service menolak start.
- Kredensial storage hanya ada di memori selama satu request. Tipenya tanpa `Debug`; header dan body tidak pernah di-log. Log berisi request id, status, error code, durasi, ukuran, converted; untuk put yang gagal ditambah status HTTP dan service code yang dikenal. Koneksi yang terputus setelah body dibaca dicatat sebagai status 0 `cancelled`; terputus saat body dibaca dicatat sebagai `validation`. Panic hanya mencatat file dan baris. Tanpa filename, endpoint, bucket, atau key id.
- Error SDK diringkas menjadi status HTTP dan service error code yang dikenal.
- Kredensial yang disarankan: kredensial Neon terpisah dengan `storage:write` saja (cukup untuk PutObject), opsional dengan masa berlaku maksimal 365 hari. Cakupannya seluruh branch dan juga mengizinkan delete.
- Mengirim kredensial storage berumur panjang di setiap request adalah pilihan desain supaya server tidak menyimpan konfigurasi, dan risiko utama: siapa pun yang menguasai `nesto` atau pemanggil bisa membacanya. Alternatif lebih aman untuk nanti: pemanggil mengirim presigned PUT URL, atau `nesto` menyimpan storage profile bernama.
- Hanya server ke server. API key dan `X-S3-*` tidak boleh sampai ke browser.
- Kredensial yang mungkin pernah terekspos harus dirotasi sebelum dipakai.

### 7.3 Lisensi dan image publik

- `LICENSE.txt` di root berisi teks MIT. `Cargo.toml`: `license = "MIT"`, `repository`, `publish = false` (tidak dipublikasikan ke crates.io).
- Image publik memuat dependency terkompilasi, termasuk libwebp, jadi membawa `LICENSE.txt` dan `THIRD-PARTY-LICENSES.txt` hasil generate di `/usr/share/doc/nesto/`. Tool: `cargo-about`; teks libwebp yang dibundel tidak tercakup, jadi `COPYING` dan `PATENTS`-nya ditambahkan di Dockerfile.

### 7.4 Provider lain (P3)

Hanya bila diminta. P1 menerima Neon saja.

| Provider | Pola host | Aturan region |
|---|---|---|
| `neon` (P1) | seperti di 7.1 | sama dengan region di host |
| `r2` | `^[0-9a-f]{32}(\.(eu\|fedramp))?\.r2\.cloudflarestorage\.com$`, host jurisdiction perlu diverifikasi | `auto` |
| `aws-s3` | `^s3\.([a-z]{2}(?:-[a-z]+)+-[0-9]+)\.amazonaws\.com$` | sama dengan region di host |
| `custom` | nama host persis yang terdaftar di env `ALLOWED_S3_HOSTS` | nilai apa pun yang cocok `^[a-z0-9-]{1,63}$` |

- Tabel provider di kode menggantikan pola tunggal. Tiap provider punya route sendiri (`/v1/{provider}/upload`, misalnya `/v1/r2/upload`), dan endpoint harus cocok dengan pola provider di route itu; selain itu `invalid_storage_config`. Header, form field, response, dan error code sama di semua route.
- `ALLOWED_S3_HOSTS`: nama host persis dipisah koma, hanya diisi operator; tanpa wildcard, alamat IP, atau port; default kosong. Request tidak bisa memperluasnya, karena SSRF. Aturan 7.1 lainnya tetap berlaku (https, tanpa userinfo, path, redirect).
- Sebelum sebuah provider diaktifkan, periksa: dukungan path-style, pengaturan checksum, error code (`SlowDown`, 403, bucket tidak ada), kredensial write-only, dan smoke test manual di storage asli.
- Urutan mengikuti kebutuhan; kandidat pertama default R2.

## 8. Resource limits

- API key dan `X-S3-*` diperiksa sebelum body dibaca. Body punya batas keras, juga tanpa `Content-Length`.
- Paling banyak 4 upload sekaligus dan 1 konversi sekaligus (permit dipegang blocking task); menunggu lebih dari 20 s menghasilkan `busy`.
- Timeout baca body 60 s, timeout storage 60 s.
- Batas total 75 s per request, dihitung sejak sampai di `nesto`, di atas batas tunggal; lewat sebelum put dimulai = `busy`. Setelah put dimulai, timeout selalu `storage_unavailable`, karena object mungkin sudah tersimpan. Timeout storage adalah yang lebih kecil dari 60 s dan sisa waktu (`operation_timeout`, mencakup retry); put tidak dimulai kalau sisa nol. Konversi yang sedang jalan tidak bisa dihentikan: permit dipegang sampai selesai, hasilnya dibuang.
- Pemanggil membangunkan service dengan `GET /healthz` dulu, lalu upload dengan timeout minimal 90 detik.
- Satu HTTP client dipakai bersama semua request; config S3 dibuat per request dengan kredensial eksplisit.
- Timeout baca header 120 s, sekaligus batas koneksi keep-alive yang menganggur; dibuat lebih panjang dari umumnya proxy agar koneksi tidak ditutup lebih dulu oleh server. Paling banyak 256 koneksi.
- Setelah error, sisa body masih dibaca lalu dibuang: untuk 401 sampai 1 MiB atau 2 s, lainnya sampai batas upload atau 10 s. Tidak ada pembacaan sisa setelah timeout baca body, atau bila `Expect: 100-continue` dikirim dan body tidak pernah dibaca.
- Shutdown paling lama 25 s.
- `MAX_UPLOAD_BYTES` paling besar 104857600.
- Tanpa rate limit per pemanggil di P1: satu key tepercaya, batas di atas membatasi beban.

Angka di bagian ini berupa konstanta. Semua angka adalah nilai awal yang disesuaikan setelah diukur di Render Free.

## 9. Env names

| Nama | Jenis | Arti |
|---|---|---|
| `NESTO_API_KEY_HASH` | secret | SHA-256 hex dari API key |
| `MAX_UPLOAD_BYTES` | variable | default 10485760 (10 MiB) |
| `PORT` | variable, opsional | default 10000; di Render diisi otomatis; bind `0.0.0.0` |
| `RUST_LOG` | variable | default `info` |
| `HEALTH_URL` | variable Worker | placeholder `https://nesto.example.com/healthz` di `wrangler.toml` |
| `ALLOWED_S3_HOSTS` | variable (P3) | host S3 tambahan, lihat 7.4; default kosong |

URL asli diberikan saat deploy: `npm run deploy -- --var HEALTH_URL:https://<host>/healthz` (perlu diverifikasi).

`nesto` tidak punya variable `AWS_*`; nama itu milik pemanggil. SDK tidak boleh fallback ke kredensial env: selalu berikan kredensial eksplisit.

## 10. Urutan pemrosesan

`authenticate → validate storage headers → take upload slot → read multipart → validate fields → convert (optional) → put object → respond`

Kegagalan sebelum "put object" tidak meninggalkan apa pun di storage.

Tipe:
- `Convert`: `none`, `webp`
- `StorageConfig`: `endpoint`, `access_key_id`, `secret_access_key`, `region`, `bucket`
- `UploadResult`: field di 6.2

## 11. Testing dan delivery

```
nesto/
  Cargo.toml  Cargo.lock  Dockerfile  .dockerignore  render.yaml
  src/{main,lib,serve,config,error,auth,storage_config,storage,images,upload,delete}.rs
  tests/{upload,delete,serve,env,logs,storage}.rs  tests/common/mod.rs
  ops/keepalive/{wrangler.toml,package.json,src/index.js,src/index.test.js}
  scripts/gen-key.sh             # prints a new key and its hash
  scripts/smoke.sh               # checks a running instance
  LICENSE.txt  CONTRIBUTING.md  SECURITY.md
  about.toml  about.hbs          # third-party notices
  packages/client/               # P2
  .github/workflows/{ci,release-image}.yml
  docs/{ROADMAP.md,deploy.md,superpowers/{specs,plans}}
```

Testing:
- Trait `BlobStore` dengan fake di memori; pemeriksaan endpoint diuji sebagai pure function. Storage asli hanya disentuh smoke test manual dengan branch Neon `dev`.
- Kasus wajib: auth, tiap aturan header, endpoint berbahaya (IP, domain lain, trik suffix, userinfo, port, http, region tidak cocok), `convert` tidak ada/kosong/`null`/`webp`/lainnya, UUID versi 4, traversal di filename dan folder, batas ukuran dengan dan tanpa `Content-Length`, batas piksel dari header gambar, secret tidak muncul di error dan log.
- CI check `ci-ok`: fmt, clippy dengan warning sebagai error, tes, Docker build, tes keepalive. Runner standar GitHub gratis untuk repo publik. Setelah workflow CI pernah berjalan, `ci-ok` dijadikan check wajib pada `main`.

Delivery:
- Image dibuat oleh GitHub Actions (`release-image.yml`) dari tag `vX.Y.Z` yang berada di `main` dan sama dengan versi Cargo, lalu didorong ke `ghcr.io/benaleo/nesto:vX.Y.Z`. Build-nya terlihat publik dan tidak butuh token pribadi. Workflow ini belum pernah berjalan.
- Hanya `linux/amd64`; platform lain build dari source. Operator juga boleh build sendiri: `docker build -t nesto .`
- Paket GHCR baru awalnya private dan harus dijadikan publik secara manual; apakah bisa dibatalkan: perlu diverifikasi.
- Render "Existing Image" menarik image publik tanpa kredensial registry. `render.yaml` hanya konfigurasi referensi. Rollback: deploy image lama.
- Keepalive (opsional): Worker `nesto-keepalive`, cron `*/10 * * * *`, timeout 60 s, 2 percobaan, hanya 2xx dihitung, https saja, tanpa route publik. Workers Free membatasi 5 cron trigger per akun.
- Urutan rilis pertama: secret scan → pengaturan keamanan repo → PR ke `main` → tag → image dari Actions → paket publik → service Render dengan health check `/healthz` → smoke test → domain (opsional) → keepalive (opsional) → pengukuran.
- Setiap push langsung terlihat publik: tidak boleh ada secret dan `.env` tidak terlacak. Pengaturan repo yang masih harus dikerjakan maintainer: pelaporan kerentanan privat, secret scanning dengan push protection, dan proteksi `main`; statusnya ada di checklist [panduan deploy](../../deploy.md).
- Rotasi key: hash baru di Render, key baru di pemanggil; upload gagal di antaranya karena hanya satu key yang berlaku.
- `main` adalah branch default. Kerja di `dev` → PR → `main`. Commit `type : message`, bahasa Inggris huruf kecil.

## 12. Client npm

Fase P2, belum dibuat dan belum dipublikasikan. Client TypeScript kecil di `packages/client`, nama npm `@benaleo/nesto` (sudah diputuskan; `nesto` sudah dipakai paket lain yang tidak terkait). Apakah scope `@benaleo` bisa diklaim: perlu diverifikasi (Q7). Server Rust tidak ada di npm.

```ts
import { createNesto, NestoError } from "@benaleo/nesto";

const nesto = createNesto({
  url: process.env.NESTO_URL!,
  apiKey: process.env.NESTO_API_KEY!,
  storage: { endpoint, region, bucket, accessKeyId, secretAccessKey },
});
await nesto.wake();
const result = await nesto.upload(file, { folder: "thumbnails", convert: "webp" });
```

- `upload(file: File | Blob, options?)`: `folder`, `convert` (`"webp"`), `filename` (wajib untuk `Blob` tanpa nama), `timeoutMs` (default 90000), `signal`. Mengembalikan body 201 apa adanya, dengan nama field yang sama.
- `wake({ timeoutMs = 90000 })`: `GET /healthz`; boleh diulang oleh pemanggil.
- `NestoError`: `code`, `status` (null tanpa response), `retryAfter` (null atau detik). `code` adalah code dari server atau `timeout`, `network`, `invalid_response`. Message tidak pernah memuat key, kredensial, endpoint, atau bucket.
- Upload tidak pernah diulang otomatis. `busy` biasanya berarti tidak ada yang tersimpan, kecuali percobaan put sebelumnya di dalam SDK sudah tersimpan sebelum storage menjawab `SlowDown`; setelah `timeout`, `network`, `invalid_response`, `storage_unavailable`, atau `internal` objek mungkin sudah ada.
- Tanpa runtime dependency (`fetch` dan `FormData` bawaan), ESM, types disertakan, Node >= 22. `url` harus https, kecuali `localhost` dan `127.0.0.1`. `redirect: "error"`, jadi header tidak pernah mengikuti redirect. Menolak jalan jika `window` ada: hanya sisi server.
- `package.json`: `"license": "MIT"`, `"files": ["dist"]`, `"engines": { "node": ">=22" }`, `"publishConfig": { "access": "public" }`, `repository` dengan `directory: "packages/client"`. `packages/client/LICENSE.txt` salinan file root; CI membandingkannya; `npm pack --dry-run` harus mencantumkannya.
- Versi sendiri dengan tag `client-vX.Y.Z`; server tetap `vX.Y.Z`. README paket menyebut HTTP API yang didukung (`/v1`).
- Publikasi: workflow `publish-client.yml` dengan npm trusted publishing: `id-token: write`, npm >= 11.5.1, Node >= 22.14.0, tanpa token npm tersimpan, provenance otomatis untuk repo publik. Trusted publisher diatur di npmjs.com pada pengaturan paket, jadi publikasi pertama kemungkinan manual dengan 2FA: perlu diverifikasi. Provenance dan trusted publishing berlaku untuk rilis setelah publikasi pertama.
- Tes: stub HTTP lokal untuk header, form field, tiap jenis error, timeout, tidak ada request kedua setelah gagal, tidak ada secret di error. Job CI `client` masuk `ci-ok` di P2.

## 13. Risiko

| Risiko | Penanganan |
|---|---|
| Kebocoran kredensial storage yang dikirim per request | kredensial terbatas, tidak di-log, DNS tanpa proxy, server ke server |
| SSRF lewat `X-S3-Endpoint` | allowlist pola host di 7.1, redirect tidak diikuti |
| Workspace disuspend karena jam atau bandwidth habis | workspace sendiri atau instance berbayar, pantau pemakaian |
| Cold start atau restart | `GET /healthz` dulu, timeout upload minimal 90 detik |
| Objek orphan | tanpa retry otomatis |
| Memori atau CPU tidak cukup saat konversi | batas piksel, 1 konversi sekaligus, ukur di Render |
| Secret ikut terbit di repo publik | secret scan, `.env` tidak dilacak, push protection, lihat 11 |
| Operator memakai instance milik orang lain | peringatan di README: instance itu bisa membaca kredensial yang dikirim |
| Host yang salah di `ALLOWED_S3_HOSTS` membuka akses ke layanan internal (P3) | hanya operator, nama host persis, lihat 7.4 |

## 14. Milestones

- P1 Upload API dan rilis open source (FR-01 sampai FR-10). Urutan: scaffold dan health → auth dan header storage → upload → konversi → limits → container, CI, dan workflow image → keepalive → rilis, deploy, dan pengukuran.
- P2 Client npm (FR-11, FR-12), dengan plan sendiri nanti.
- P3 Provider lain, hanya bila diminta (FR-13).
- Nanti, hanya jika diminta: beberapa API key, presigned PUT atau storage profile, resize, AVIF, pindah ke paket berbayar atau Workers.

## 15. FR mapping

| ID | Requirement | Bagian desain |
|---|---|---|
| FR-01 | Upload, nama UUID v4, response | 6.1, 6.2, 10 |
| FR-02 | `convert=webp` opsional | 6.3 |
| FR-03 | Nilai storage per request, pemeriksaan endpoint | 6.1, 7.1 |
| FR-04 | API key | 7.2, 9 |
| FR-05 | `folder` opsional | 6.1 |
| FR-06 | Limits dan error code stabil | 6.4, 8 |
| FR-07 | `/healthz` | 5 |
| FR-08 | Docker image, deploy pertama | 4, 11 |
| FR-09 | Keepalive Worker | 5, 11 |
| FR-10 | Rilis open source | 7.3, 11 |
| FR-11 | Client TypeScript | 12 |
| FR-12 | Publikasi npm | 12 |
| FR-13 | Provider lain | 7.4 |
| FR-14 | Hapus file | 6.5 |
