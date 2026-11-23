# Tasks: shared-contract — V1 (Production-Grade Foundation)

## Task 1: Initialize Git repository and root monorepo configs
- [x] Root `Cargo.toml` workspace + strict `[workspace.lints]` (`unsafe_code = "forbid"`, `unwrap_used = "deny"`, `expect_used = "deny"`, `panic = "deny"`)
- [x] `rust-toolchain.toml`, `rustfmt.toml`, `package.json`, `pnpm-workspace.yaml` (`allowBuilds`), `tsconfig.base.json`, `.editorconfig`, `.gitignore`, `.env.example`

## Task 2: Add PostgreSQL core migration, Docker, CI workflow, runbooks, and README
- [x] `migrations/0001_init_core.sql` verified on PostgreSQL 16 (`scans`, `feedback`, `threats`)
- [x] `Dockerfile` (multi-stage `cargo-chef`, non-root `vergil`, `HEALTHCHECK`) & `docker-compose.yml` (`docker compose config --quiet` passed)
- [x] `.github/workflows/ci.yml`, `docs/runbooks/high-error-rate.md`, `docs/runbooks/db-readiness-failed.md`, `README.md`

## Task 3: Build `crates/shared-contract` and golden JSON fixtures (TDD)
- [x] 10 golden fixtures in `fixtures/contracts/*.json` pass round-trip serialize/deserialize without drift
- [x] Boundary validation, SSRF guard (`validate_public_http_url`), and PII/secret redaction pass (`6/6` tests)
- [x] `cargo clippy --workspace --all-targets -- -D warnings` passes with 0 warnings

## Task 4: Build `packages/contracts` with Zod parity and dual-mode `VergilClient` (TDD)
- [x] Zod v4 (`4.6.7`) schemas parse 100% of `fixtures/contracts/*.json`
- [x] `HttpVergilClient` & `TauriVergilClient` pass `8/8` Vitest tests with `98.21%` line coverage (`>= 85%` gate)
- [x] `pnpm audit --audit-level=high` reports 0 known vulnerabilities

## Checkpoint: Cross-Language Contract Parity
- [x] Rust `shared-contract` and TypeScript `@vergil/contracts` verified against identical golden fixtures

## Task 5: Build production `crates/backend-server` foundation and placeholder backend crates (TDD)
- [x] Placeholder crates (`agent-harness`, `scam-detectors`, `feedback-intel`)
- [x] `backend-server` middleware (JSON/pretty tracing, `X-Request-Id`, `X-Entry-Point`, security headers, strict CORS, `10 MB` body cap, per-IP token-bucket rate limiter, constant-time `X-API-Key`, Prometheus RED `/metrics`, `/health/live`, `/health/ready`, `/health`, graceful shutdown)
- [x] `8/8` Axum integration tests pass (`cargo test --workspace`)

## Task 6: Scaffold `apps/web` (React + TS + Vite + Tailwind + ESLint)
- [x] React 19 + TypeScript + Vite 6 + Tailwind 4 + ESLint 9 consuming `@vergil/contracts`
- [x] `pnpm run lint`, `pnpm run typecheck`, `pnpm run build:web` pass cleanly

## Task 7: Scaffold `apps/desktop` (Tauri v2 shell with strict CSP and IPC stubs)
- [x] `apps/desktop/package.json`, `src-tauri/Cargo.toml` (path dep to `crates/shared-contract`), `tauri.conf.json` (strict CSP), `capabilities/default.json` (least-privilege), typed IPC command stubs, valid `icons/icon.png`
- [ ] Local Windows `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` — pending 1-click install of **Windows 11 SDK** in Visual Studio Installer on this machine (manifest dependency resolution verified; automated on `windows-latest` in GitHub Actions `desktop-check`)

## Checkpoint: Complete & GitHub-Ready
- [x] Rust backend gates (`fmt`, `clippy`, `test`, `build`), JS/TS gates (`lint`, `typecheck`, `test:coverage`, `build:web`, `audit:js`), and PostgreSQL 16 migration all pass
- [x] Clean atomic git commits on `main`, zero secrets tracked, ready to push to GitHub
