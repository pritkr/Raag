# Self-Hosting `resonance-room-relay`

`resonance-room-relay` is a zero-database, in-memory control relay for Raag's **Listen Together** rooms. It exchanges only lightweight JSON playback/queue state over WebSockets (`/v1/rooms/:code/ws`) and HTTP Long-Poll (`/v1/rooms/:code/poll`)—never audio bytes.

## Quick Deploy Options

### 1. Docker (Recommended)
Run from the repository root:

```sh
docker build -f deploy/room-relay/Dockerfile -t raag-room-relay .
docker run -d --name raag-room-relay \
  --restart unless-stopped \
  -p 8787:8787 \
  -e RUST_LOG=info \
  raag-room-relay
```

Verify liveness:

```sh
curl -fsS http://127.0.0.1:8787/health
```

### 2. Fly.io
Deploy from the repository root:

```sh
fly deploy --config deploy/room-relay/fly.toml --dockerfile deploy/room-relay/Dockerfile
```

### 3. Bare-Metal Linux (`systemd`)
Build and install the release binary:

```sh
cargo build --release -p resonance-room-relay --bin resonance-room-relay
sudo install -m 0755 target/release/resonance-room-relay /usr/local/bin/resonance-room-relay
sudo install -m 0644 deploy/room-relay/resonance-room-relay.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now resonance-room-relay
```

Put Caddy or Nginx in front of `127.0.0.1:8787` with TLS and WebSocket upgrade headers enabled, then paste your `https://<your-relay-host>` URL into Raag's **Listen Together** screen.

## Built-In Limits & Health
- `GET /health` or `GET /healthz` returns `200 OK` with active room count.
- Up to `10,000` concurrent rooms, `32` participants per room, `60 msg/min` per peer rate limit, `45s` host failover promotion, and `30m` idle room eviction.
