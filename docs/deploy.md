# Deploy nesto

Status: rencana, belum dijalankan. Repo publik, tetapi belum ada kode, image, atau rilis.

Panduan ini untuk siapa pun yang menjalankan instance sendiri. Bagian rilis image hanya untuk maintainer.

Urutan: rilis image → key dan hash → service Render → smoke test → domain (opsional) → keepalive (opsional).

## Rilis image

Hanya maintainer.

Repo publik, jadi setiap push langsung terlihat. Sebelum push, pastikan tidak ada secret dan `.env` tidak terlacak.

- [ ] Sebelum rilis: secret scan atas seluruh riwayat bersih.
- [ ] Aktifkan private vulnerability reporting.
- [ ] Aktifkan secret scanning dengan push protection.
- [ ] Aktifkan proteksi `main`; tambahkan check wajib `ci-ok` setelah workflow CI ada dan pernah berjalan.

Push tag `vX.Y.Z` (dari `main`, sama dengan versi Cargo) menjalankan `.github/workflows/release-image.yml`, yang membangun dan mendorong `ghcr.io/benaleo/nesto:vX.Y.Z` untuk `linux/amd64`. Workflow ini belum dibuat dan belum dijalankan.

Package GHCR baru awalnya private; jadikan publik manual. Apakah pengaturan itu bisa dibatalkan: perlu diverifikasi.

Operator juga bisa membangun sendiri:

```bash
# rencana, belum tersedia
docker build -t nesto .
```

## Key dan hash

```bash
# rencana, belum tersedia
scripts/gen-key.sh
```

`NESTO_API_KEY` disimpan di password manager dan di pemanggil. Server hanya menerima `NESTO_API_KEY_HASH`. Jangan commit keduanya.

## Service Render

Host lain juga bisa, asal menjalankan container, diberi `NESTO_API_KEY_HASH` (`PORT` opsional, default 10000), dan ada TLS di depannya.

> **Jam gratis Render.** Ada 750 free instance hours per workspace per bulan. Satu service yang selalu bangun memakai 744 jam pada bulan 31 hari. Service free kedua yang tetap bangun di workspace yang sama menghabiskan sisanya, lalu Render men-suspend semua free service di situ. Jadi pakai workspace tersendiri, jadikan nesto satu-satunya free service yang selalu aktif, atau pakai instance berbayar. Apakah instance yang tumpang tindih saat deploy dihitung dua kali: perlu diverifikasi. Soal workspace tambahan dan metode pembayaran: lihat dokumentasi Render.

Instance free juga spin down bila tidak ada trafik masuk, bisa di-restart kapan saja, dan tidak disarankan Render untuk production.

1. New Web Service → Existing Image → `ghcr.io/benaleo/nesto:vX.Y.Z` (rencana, belum tersedia). Image publik, tidak perlu credential registry.
2. Pilih region dekat storage, instance Free, health check path `/healthz`.
3. Environment:

| Nama | Jenis |
|---|---|
| `NESTO_API_KEY_HASH` | secret |
| `MAX_UPLOAD_BYTES` | opsional, default 10485760 |
| `RUST_LOG` | opsional, default `info` |

`PORT` diisi Render. Jangan set variabel `AWS_*`. `render.yaml` hanya referensi.

## Smoke test

Jalankan terhadap host service (`NESTO_URL=https://<host>`). Pakai branch `dev` Neon. Disarankan credential terpisah dengan `storage:write` saja, bila perlu diberi masa berlaku; credential ini berlaku se-branch dan juga bisa menghapus.

```bash
curl -fsS --max-time 90 "$NESTO_URL/healthz"

curl -sS --max-time 90 -w '\n%{http_code} %{time_total}\n' "$NESTO_URL/v1/upload" \
  -H "Authorization: Bearer $NESTO_API_KEY" \
  -H "X-S3-Endpoint: $AWS_ENDPOINT_URL_S3" \
  -H "X-S3-Access-Key-Id: $AWS_ACCESS_KEY_ID" \
  -H "X-S3-Secret-Access-Key: $AWS_SECRET_ACCESS_KEY" \
  -H "X-S3-Region: $AWS_REGION" \
  -H "X-S3-Bucket: $BUCKET" \
  -F "file=@test.png" -F "convert=webp"
```

Harapan: 200 lalu 201. Cek juga key salah → 401, endpoint bukan Neon → 422 `invalid_storage_config`, object ada di bucket, dan log server tidak berisi nilai header atau nama file. Nilai header `curl` terlihat di daftar proses lokal, jadi pakai untuk tes saja.

## Domain (opsional)

1. Tambah custom domain, misalnya `nesto.example.com`, di service Render.
2. DNS: CNAME ke `<service>.onrender.com` tanpa proxy (di Cloudflare: **DNS only**), supaya credential storage tidak lewat pihak ketiga. TLS berakhir di Render.
3. Tunggu sertifikat terbit, ulangi smoke test.
4. Matikan subdomain `onrender.com` di Render. Langkah ini hanya bila memakai domain sendiri.

## Keepalive (opsional)

Tanpa keepalive server tetap bekerja, hanya ada cold start. Tetap alive bersifat best effort, bukan jaminan.

```bash
# rencana, belum tersedia
cd ops/keepalive
npm test
npm run deploy -- --var HEALTH_URL:https://<host>/healthz
npx wrangler tail nesto-keepalive
```

`HEALTH_URL` di `wrangler.toml` hanya placeholder; override lewat `--var` perlu diverifikasi. Sertakan `--var` di setiap deploy; tanpa itu Worker kembali memanggil placeholder. Cron `*/10 * * * *`, tanpa route publik. Workers Free membatasi 5 cron trigger per akun. Harapan di log: `keepalive 200`.

## Rotasi key

1. Jalankan `scripts/gen-key.sh`.
2. Ganti `NESTO_API_KEY_HASH` di Render, deploy ulang.
3. Ganti `NESTO_API_KEY` di pemanggil.

Hanya satu key yang berlaku, jadi upload gagal di antara langkah 2 dan 3.

## Rollback

Ubah image service ke tag sebelumnya, deploy, ulangi smoke test. Tidak ada database atau migrasi.

## Troubleshooting

| Gejala | Cek |
|---|---|
| service tidak start | `NESTO_API_KEY_HASH` harus SHA-256 hex huruf kecil |
| image gagal ditarik | tag, platform, package belum publik |
| semua service workspace disuspend | jam gratis atau bandwidth habis |
| request pertama lambat atau timeout | instance spin down; cek log keepalive |
| 401 | key pemanggil tidak cocok dengan hash |
| 422 `invalid_storage_config` | bentuk endpoint, region, nama bucket, header hilang (proxy dapat membuang header) |
| 422 `storage_access_denied` / `bucket_not_found` | credential, scope, masa berlaku, bucket di branch yang benar |
| 502 `storage_unavailable` | status Neon |
| 503 `busy` | hormati `Retry-After` |
| restart saat konversi | memori 512 MB; perkecil gambar dan catat |

Setelah timeout, koneksi terputus, respons tidak sah, `storage_unavailable`, atau `internal`, object bisa saja sudah tersimpan tanpa diketahui namanya. Jangan retry otomatis.

## Hasil pengukuran

Belum ada. Diisi maintainer setelah deploy pertama.
