# Ectovox

A configurable, headless RAG server written in Rust (`axum` + `rig-core` + `rusqlite`/`sqlite-vec` + `FTS5`) with an embedded Vue 3 + Tailwind CSS v4 admin console.

Successive rewrite of `solorium-agent` with:
- **Multi-source ingestion**: Ghost CMS (paginated Content API) and Quartz static sites (`static/contentIndex.json` or local directory)
- **Per-source tag filtering**: switch between **Exclude** (e.g. `#no-ai`) and **Include only** (e.g. `#ai-index`) hidden-tag rules
- **Runtime embedding selection**: curated `fastembed` presets, custom Hugging Face ONNX models, or OpenAI-compatible `/v1/embeddings` APIs — cached in `/data/models` instead of baked into the container
- **Custom model registry**: map frontend display names to any OpenAI-compatible or Anthropic endpoint (via `rig-core`)
- **Encrypted secrets at rest**: AES-256-GCM via `ECTOVOX_MASTER_KEY` (or auto-generated `/data/.master_key`)
- **Built-in web UI (`/admin/`)**: password-protected (`Argon2id` + `HttpOnly` cookie), full-height sticky sidebar, Auto/Light/Dark appearance popover

## Quick Start (Local)

```bash
cp .env.example .env
# Set ECTOVOX_ADMIN_PASSWORD and optionally ECTOVOX_MASTER_KEY (openssl rand -base64 32)

npm --prefix web install
npm --prefix web run build
cargo run
```

Open `http://127.0.0.1:8000/admin/` and sign in with `ECTOVOX_ADMIN_PASSWORD`.

## Verification

```bash
cargo fmt --check
cargo test
npm --prefix web run typecheck && npm --prefix web run build
```

## Public API (compatible with `solorium`)

- `GET /health` — liveness check
- `GET /ready` — index readiness and counts
- `GET /chat/models` — `{ default, models: ["<id>"], model_details: [{ id, display_name, context_limit }] }`
- `POST /chat` — SSE streaming chat endpoint (`delta`, `rate_limit`, `done`, `error`)
- `POST /admin/refresh` — webhook-triggered re-index (`X-Refresh-Secret` header or `?secret=`)

## Reverse Proxy & TLS Notes

- Ectovox marks session cookies `Secure` by default (`ECTOVOX_COOKIE_SECURE=false` only for plain-HTTP LAN testing).
- When running behind nginx, Caddy, or Traefik, add the proxy IP or CIDR (e.g. `172.17.0.0/16`) under **Limits & Access → Trusted reverse proxy IPs**. Ectovox walks `X-Forwarded-For` from right to left and ignores spoofed client-supplied headers from untrusted peers.
