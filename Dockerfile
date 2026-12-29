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
