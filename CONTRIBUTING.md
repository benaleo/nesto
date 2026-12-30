# Berkontribusi

Status: kode P1 ada dan diuji secara lokal; belum ada rilis. CI berjalan di setiap push ke `dev` dan `main`.

## Alur

`main` adalah branch default. Maintainer bekerja di branch `dev`, lalu PR ke `main`. Kontributor luar: fork repo, buat branch sendiri, lalu PR ke `main`.

## Cek

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
(cd ops/keepalive && npm test)
```

## Commit

`type : message`, bahasa Inggris, lowercase, imperative, tanpa titik di akhir. Type: feat, add, del, fix, refactor, chore, docs, style, test, perf, build, ci.

## Aturan

- Jangan taruh secret, endpoint asli, atau nama bucket di issue, test, atau log.
- Perubahan kontrak HTTP dimulai dengan issue.
- Setiap perubahan kontrak HTTP (method, path, header, field, response, error code) ditulis dulu di repo ini: kode, test, dan [design](docs/superpowers/specs/2026-12-29-nesto-design.md) bagian 6. Setelah itu maintainer menyalinnya ke contract `nesto` di Lokapi sebagai draft, untuk direview sebelum dipublikasikan. Kalau keduanya berbeda, repo ini yang benar.
- Kontribusi dilisensikan dengan MIT ([LICENSE.txt](LICENSE.txt)), tanpa CLA.
