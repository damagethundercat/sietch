FROM rust:bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY apps/desktop/src-tauri/ apps/desktop/src-tauri/
RUN cargo build --locked --release -p sietch-relay && strip target/release/sietch-relay

FROM debian:bookworm-slim
COPY --from=builder /src/target/release/sietch-relay /usr/local/bin/sietch-relay
USER 65532:65532
EXPOSE 8787
ENTRYPOINT ["/usr/local/bin/sietch-relay"]
