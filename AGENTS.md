# Ectovox — Agent Instructions

## Overview
Ectovox is a configurable, headless RAG server written in Rust (`axum` + `rig-core` + `rusqlite`/`sqlite-vec` + `fastembed` + `hf-hub`/`ort`) with an embedded Vue 3 + Vite + Tailwind CSS v4 admin console (`web/`). It indexes Ghost CMS sites (paginated Content API) and Quartz static sites (`static/contentIndex.json` or local directory) with per-source exclude/include hidden-tag rules.

## Commands
- Backend check & tests: `cargo check && cargo test`
- Backend lint: `cargo clippy --all-targets`
- Backend format: `cargo fmt`
- Frontend dev: `npm --prefix web run dev`
- Frontend typecheck & build: `npm --prefix web run typecheck && npm --prefix web run build`

## Conventions
- Keep commits atomic, compilable, and focused on one logical change (`<type>: <summary>`).
- Reuse established crates/packages before writing custom implementations for non-trivial logic.
- Store all secrets (LLM API keys, Ghost Content API keys, HF tokens, webhook secrets) encrypted at rest via `crate::crypto` (AES-256-GCM) and never return raw secrets from public or admin `GET` endpoints.
- Follow the `College Debt` light (`#f0efed`/`#ffffff`/`#0e7490`) and Onyx dark (`#131416`/`#1c1e22`/`#22d3ee`) design tokens in `web/src/styles/tokens.css` (Inter + monospace only, no Minecraft fonts).
- Keep the public SSE contract compatible with `solorium` (`GET /chat/models` returning `{ default, models: ["<id>"], model_details: [{ id, display_name, context_limit }] }`, and `POST /chat` emitting `delta`, `rate_limit`, `done`, `error`).
