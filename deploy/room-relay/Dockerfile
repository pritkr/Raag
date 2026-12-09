# Multi-stage production build for the zero-DB Listen Together room relay.
# Build from repository root:
#   docker build -f deploy/room-relay/Dockerfile -t raag-room-relay .
# Run:
#   docker run --rm -p 8787:8787 -e RUST_LOG=info raag-room-relay

FROM rust:1.86-slim-bookworm AS builder
WORKDIR /src

RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates/contract crates/contract
COPY crates/core crates/core
COPY crates/room-relay crates/room-relay
COPY src src
COPY platform platform
COPY config config
COPY assets assets

RUN cargo build --release --locked -p resonance-room-relay --bin resonance-room-relay

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --no-create-home --shell /usr/sbin/nologin relay

COPY --from=builder /src/target/release/resonance-room-relay /usr/local/bin/resonance-room-relay

ENV RESONANCE_RELAY_ADDR=0.0.0.0:8787
ENV RUST_LOG=info

USER relay
EXPOSE 8787

HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8787/health >/dev/null || exit 1

ENTRYPOINT ["/usr/local/bin/resonance-room-relay"]
