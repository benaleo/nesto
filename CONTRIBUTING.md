# Berkontribusi

Status: kode P1 ada dan diuji secara lokal; belum ada rilis. Workflow CI belum pernah berjalan.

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
- Kontribusi dilisensikan dengan MIT ([LICENSE.txt](LICENSE.txt)), tanpa CLA.
