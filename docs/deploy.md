# Deploy nesto

Status: rencana, belum dijalankan. Kode sudah ada, tetapi belum ada image yang diterbitkan, rilis, atau deployment.

Panduan ini untuk siapa pun yang menjalankan instance sendiri. Bagian rilis image hanya untuk maintainer.

Urutan: rilis image → key dan hash → service Render → smoke test → domain (opsional) → keepalive (opsional).

## Rilis image

Hanya maintainer.

Repo publik, jadi setiap push langsung terlihat. Sebelum push, pastikan tidak ada secret dan `.env` tidak terlacak.

- [ ] Sebelum rilis: secret scan atas seluruh riwayat bersih.
- [ ] Aktifkan private vulnerability reporting.
- [ ] Aktifkan secret scanning dengan push protection.
- [ ] Aktifkan proteksi `main`; tambahkan check wajib `ci-ok` setelah workflow CI pernah berjalan.

Push tag `vX.Y.Z` (dari `main`, sama dengan versi Cargo) menjalankan `.github/workflows/release-image.yml`, yang membangun dan mendorong `ghcr.io/benaleo/nesto:vX.Y.Z` untuk `linux/amd64`. Workflow ini menjalankan test sebelum build dan menolak menimpa tag image yang sudah ada; bila pengecekan tag gagal karena sebab lain (termasuk `denied`), workflow berhenti. Workflow ini belum pernah berjalan.

GHCR bisa menjawab `denied` untuk package yang belum ada (perlu diverifikasi). Bila rilis pertama gagal karena itu, dorong satu image dengan tangan (tag selain `vX.Y.Z`, misalnya `bootstrap`), beri repo ini akses write di pengaturan package, lalu jalankan ulang workflow.

Package GHCR baru awalnya private; jadikan publik manual. Apakah pengaturan itu bisa dibatalkan: perlu diverifikasi.

Operator juga bisa membangun sendiri:

```bash
docker build -t nesto .
```

Hentikan dengan `docker stop -t 30 <container>`: upload yang sedang jalan diberi waktu sampai 25 s untuk selesai.

## Key dan hash

```bash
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
| `MAX_UPLOAD_BYTES` | opsional, default 10485760, maksimum 104857600. Empat upload paralel menahan filenya di memori; jangan dinaikkan pada 512 MB |
| `RUST_LOG` | opsional, default `info` |

`PORT` diisi Render. Jangan set variabel `AWS_*`. `render.yaml` hanya referensi.

## Smoke test

Pakai branch `dev` Neon. Disarankan credential terpisah dengan `storage:write` saja, bila perlu diberi masa berlaku; credential ini berlaku se-branch dan juga bisa menghapus.

Set `NESTO_URL` (`https://<host>`), `NESTO_API_KEY`, `AWS_ENDPOINT_URL_S3`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, dan `BUCKET`, lalu:

```bash
scripts/smoke.sh
```

Skrip mengecek `/healthz`, key salah (401), endpoint bukan Neon (422 `invalid_storage_config`), upload tanpa dan dengan `convert=webp` (201), serta delete (200). Ia meninggalkan satu object kecil di bucket. Cek juga object ada di bucket dan log server tidak berisi nilai header atau nama file.

## Domain (opsional)

1. Tambah custom domain, misalnya `nesto.example.com`, di service Render.
2. DNS: CNAME ke `<service>.onrender.com` tanpa proxy (di Cloudflare: **DNS only**), supaya credential storage tidak lewat pihak ketiga. TLS berakhir di Render.
3. Tunggu sertifikat terbit, ulangi smoke test.
4. Matikan subdomain `onrender.com` di Render. Langkah ini hanya bila memakai domain sendiri.

## Keepalive (opsional)

Tanpa keepalive server tetap bekerja, hanya ada cold start. Tetap alive bersifat best effort, bukan jaminan.

```bash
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

Belum ada pengukuran di Render. Angka di bawah diukur lokal pada 2026-12-29 dengan container yang CPU-nya dibatasi 0,1; gambar uji berisi noise, durasi termasuk panggilan ke storage yang ditolak.

| Input | Durasi (0,1 CPU) | Memori puncak |
|---|---|---|
| JPEG 1920x1080 | 7,7 s | 33 MB |
| PNG RGBA 2500x2000 (lossless) | 4,7 s | 98 MB |
| PNG RGBA 4000x3000 (lossy) | 26,8 s | 298 MB |
| JPEG 4000x3000 | 29,2 s | 157 MB |

Dengan 512 MB dan 0,1 CPU, empat upload paralel (satu konversi PNG 12,2 megapiksel dan tiga file 10 MB) memuncak di 352 MB tanpa OOM.

Tanpa batas CPU, PNG RGBA 6000x4000 memakai 586 MB. Karena itu batas konversi 12,5 megapiksel.
