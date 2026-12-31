# nesto

`nesto` (alias dari Neon Storage) adalah API kecil untuk mengunggah dan menghapus file di Neon Object Storage. Pemanggil mengirim file dan konfigurasi storage di setiap request; nesto memberi nama baru UUID v4, bisa mengubah gambar ke WebP jika diminta, menyimpan file, lalu mengembalikan nama asli, nama baru, dan path.

`nesto` gratis dan open source dengan lisensi MIT. Tidak ada versi berbayar. Setiap pengguna menjalankan server-nya sendiri; tidak ada layanan publik bersama.

`nesto` tidak berafiliasi dengan Neon.

> Siapa pun yang menjalankan sebuah instance bisa membaca kredensial storage yang dikirim ke instance itu. Kirim hanya ke instance yang Anda jalankan sendiri atau Anda percaya.

## Status

Kode API sudah ada dan diuji secara lokal. Belum ada image yang diterbitkan, paket npm, rilis, atau deployment, dan belum ada upload dengan kredensial asli; hanya penolakan kredensial palsu oleh Neon yang sudah dicek. Workflow GitHub Actions sudah ada tetapi belum pernah berjalan.

## Lisensi

MIT, lihat [LICENSE.txt](LICENSE.txt).

## Self-hosting

Setelah rilis pertama, siapa pun bisa menjalankan instance sendiri, dengan API key dan storage Neon sendiri. Host-nya bebas, asal bisa menjalankan container dan ada TLS di depannya; Render hanya contoh yang didokumentasikan. Instance Anda tidak bergantung pada instance atau akun maintainer.

## Menjalankan

Image belum diterbitkan, jadi build dari source. Perlu Docker, `openssl`, dan `curl`.

```bash
docker build -t nesto .
scripts/gen-key.sh   # mencetak NESTO_API_KEY dan NESTO_API_KEY_HASH
export NESTO_API_KEY_HASH=<hash>
docker run --rm -e NESTO_API_KEY_HASH -p 10000:10000 nesto
```

Simpan `NESTO_API_KEY` di password manager; server hanya menerima hash-nya.

`scripts/smoke.sh` menguji instance yang sedang jalan terhadap storage Neon asli. Set `NESTO_URL` (misalnya `http://localhost:10000`), `NESTO_API_KEY`, `AWS_ENDPOINT_URL_S3`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, dan `BUCKET`, lalu jalankan. Skrip meninggalkan satu object kecil di bucket.

Setelah rilis pertama (belum tersedia):

```bash
docker pull ghcr.io/benaleo/nesto:vX.Y.Z
```

Detail di [panduan deploy](docs/deploy.md).

## API

| Route | Akses |
|---|---|
| `GET /healthz` | publik |
| `POST /v1/neon/upload` | API key |
| `POST /v1/neon/delete` | API key |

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

Response 201:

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

Hapus file dengan `path` dari response upload dan header yang sama:

```bash
curl -sS --max-time 90 "$NESTO_URL/v1/neon/delete" \
  -H "Authorization: Bearer $NESTO_API_KEY" \
  -H "X-S3-Endpoint: $AWS_ENDPOINT_URL_S3" \
  -H "X-S3-Access-Key-Id: $AWS_ACCESS_KEY_ID" \
  -H "X-S3-Secret-Access-Key: $AWS_SECRET_ACCESS_KEY" \
  -H "X-S3-Region: $AWS_REGION" \
  -H "X-S3-Bucket: $BUCKET" \
  --json '{"path":"thumbnails/3f0c1d0e-6a52-4c1b-9d57-0a4b7f2f7c11.webp"}'
```

Response 200: `{"path":"...","bucket":"my-bucket","deleted":true}`. Hanya path berbentuk `[folder/]{uuid v4}.{ext}` yang diterima. File yang sudah tidak ada juga dijawab 200, jadi aman diulang.

Perhatikan:
- Hanya untuk server ke server. API key dan `X-S3-*` tidak boleh sampai ke browser.
- Nilai header di `curl` terlihat di daftar proses lokal; pakai contoh ini untuk tes saja.
- Bangunkan service dengan `GET /healthz` dulu, lalu upload dengan timeout minimal 90 detik dan tangani kegagalan. Upload tidak idempotent; jangan retry otomatis setelah timeout.
- File yang disimpan tanpa konversi tetap membawa metadata, termasuk posisi GPS pada foto.
- Tetap alive bersifat best effort, bukan jaminan.

## Client TypeScript

Direncanakan di P2, belum dipublikasikan. Jangan memasang paket dengan nama ini sebelum rilisnya diumumkan di repo ini. Paket `@benaleo/nesto` di `packages/client`, hanya untuk sisi server, Node >= 22.

```bash
# rencana, belum tersedia
npm install @benaleo/nesto
```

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

Upload tidak pernah diulang otomatis. Setelah `NestoError` dengan `code` `timeout`, `network`, `invalid_response`, `storage_unavailable`, atau `internal`, object mungkin sudah tersimpan.

## Dokumen

- [PRD](docs/superpowers/specs/2026-12-29-nesto-prd.md)
- [Design](docs/superpowers/specs/2026-12-29-nesto-design.md)
- [Rencana implementasi P1](docs/superpowers/plans/2026-12-29-nesto-p1-upload-api.md)
- [Roadmap](docs/ROADMAP.md)
- [Deploy](docs/deploy.md)
- [Kontribusi](CONTRIBUTING.md)
- [Keamanan](SECURITY.md)
- [Lisensi](LICENSE.txt)
