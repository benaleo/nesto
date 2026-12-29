# Roadmap nesto

Centang berarti selesai. Repo sudah publik; belum ada image, rilis, atau deployment.

## Dokumen

- [x] [PRD](superpowers/specs/2026-12-29-nesto-prd.md)
- [x] [Design](superpowers/specs/2026-12-29-nesto-design.md)
- [x] [Rencana implementasi P1](superpowers/plans/2026-12-29-nesto-p1-upload-api.md)
- [x] [Deploy](deploy.md) (rencana, belum dijalankan)
- [x] [Kontribusi](../CONTRIBUTING.md), [Keamanan](../SECURITY.md), [Lisensi](../LICENSE.txt)

## P1 Upload API dan rilis open source

Urutan: scaffold dan health → auth dan header storage → upload → konversi → limits → container dan CI → keepalive → secret scan → pengaturan keamanan repo → rilis image → deploy dan pengukuran.

FR-01 sampai FR-07 sudah diimplementasikan dan diuji secara lokal; belum ada upload dengan kredensial asli; hanya penolakan kredensial palsu oleh Neon yang sudah dicek.

- [x] FR-01 Upload file, nama UUID v4, response 201
- [x] FR-02 `convert=webp` opsional
- [x] FR-03 Nilai storage per request, cek endpoint
- [x] FR-04 API key
- [x] FR-05 `folder` opsional
- [x] FR-06 Limits dan error code stabil
- [x] FR-07 `/healthz`
- [ ] FR-08 Docker image publik (bisa ditarik tanpa login) dan deploy pertama
- [ ] FR-09 Keepalive Worker

- [ ] FR-10 Rilis open source: lisensi dan notice dependency, secret scan bersih, `SECURITY.md`, `CONTRIBUTING.md`, pelaporan kerentanan privat

## P2 Client npm

- [ ] FR-11 Client TypeScript `@benaleo/nesto`
- [ ] FR-12 Publikasi npm lewat trusted publishing

## P3 Provider lain (hanya bila diminta)

- [ ] FR-13 R2, AWS S3, atau host dari `ALLOWED_S3_HOSTS`

## Nanti (hanya bila diminta)

- beberapa API key
- presigned PUT atau storage profile
- resize, AVIF
- pindah ke paket berbayar atau Workers
