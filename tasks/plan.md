# Implementation Plan: shared-contract — V1 (Production-Grade Foundation)

Source spec: [spec/SPEC-shared-contract.md](../spec/SPEC-shared-contract.md)

## Overview

Khởi tạo toàn bộ nền tảng monorepo `vergil` đạt chuẩn production cho cả 3 thành viên (Khang, Kỳ, Chương): cấu hình workspace Rust + pnpm, hạ tầng Docker/PostgreSQL/CI, crate Rust `crates/shared-contract` kèm golden JSON fixtures, package TypeScript `packages/contracts` với Zod + dual-mode `VergilClient`, nền tảng `crates/backend-server` (security, observability, probes, Prometheus RED metrics, rate-limit, graceful shutdown), và khung biên dịch sạch cho `apps/web` (React + Vite + Tailwind) và `apps/desktop` (Tauri v2).

## Architecture Decisions

- Tách `apps/desktop/src-tauri` ra khỏi root Cargo workspace (`exclude`) để `cargo test --workspace` và CI backend không kéo WebView2/GUI crates, trong khi `src-tauri/Cargo.toml` vẫn dùng path dependency trực tiếp tới `crates/shared-contract`.
- Dùng bộ `fixtures/contracts/*.json` làm nguồn sự thật chung giữa Rust `serde` tests và TypeScript `zod` Vitest tests nhằm chống lệch schema 100%.
- Bật `[workspace.lints]` nghiêm ngặt (`unsafe_code = "forbid"`, `clippy::unwrap_used = "deny"`, `clippy::expect_used = "deny"`, `clippy::panic = "deny"`) ở root `Cargo.toml`.
- Áp dụng `AUTH_MODE=rate_limited_public` mặc định cho Web Demo Ban giám khảo kèm CORS allowlist, giới hạn body `10 MB`, security headers, và per-IP token-bucket rate limiter; hỗ trợ chuyển sang `AUTH_MODE=api_key` (`X-API-Key` constant-time via `subtle`) bằng 1 biến môi trường.
- Mọi HTTP request/response đều mang `X-Request-Id` và `X-Entry-Point`, ghi log JSON qua `tracing`, và xuất RED metrics giới hạn cardinality tại `/metrics`.

## Task List

### Phase 1: Workspace, Tooling & Infra Foundation
- [x] Task 1: Root monorepo configs (Rust Cargo workspace, `rust-toolchain.toml`, `rustfmt.toml`, pnpm workspace, `tsconfig.base.json`, `.gitignore`, `.env.example`, `.editorconfig`)
- [x] Task 2: PostgreSQL core migration (`migrations/0001_init_core.sql`), Docker (`Dockerfile`, `docker-compose.yml`), GitHub Actions CI (`.github/workflows/ci.yml`), Runbooks (`docs/runbooks/`), và `README.md`

### Checkpoint: Foundation
- [x] Cấu trúc repo hợp lệ, không chứa secret, config chuẩn hóa

### Phase 2: Shared Rust Contract & Golden Fixtures (TDD)
- [x] Task 3: Golden JSON fixtures + `crates/shared-contract` (domain types, `ApiError`, boundary validation, SSRF guard, PII redaction, unit & fixture tests)

### Phase 3: TypeScript Contracts & Dual-Mode Client (TDD)
- [x] Task 4: `packages/contracts` (Zod schemas, branded IDs, `VergilApiError`, `HttpVergilClient`, `TauriVergilClient`, Vitest golden parity & client tests với coverage >= 85%)

### Checkpoint: Cross-Language Contract Parity
- [x] Rust contract tests và TypeScript Vitest parity tests cùng pass 100% trên `fixtures/contracts/*.json`

### Phase 4: Production Backend Server Foundation (TDD)
- [x] Task 5: Placeholder backend crates (`agent-harness`, `scam-detectors`, `feedback-intel`) + `crates/backend-server` (config, tracing JSON, correlation & entry-point middleware, security headers, CORS, body limit, rate limiter, optional `X-API-Key`, Prometheus `/metrics`, health probes, stub `/api/v1/*`, graceful shutdown, integration tests)

### Checkpoint: Backend Production Gates
- [x] `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` pass 100%

### Phase 5: Frontend Web Demo & Tauri v2 Desktop Skeletons
- [x] Task 6: `apps/web` (React 19 + TS + Vite 6 + Tailwind 4 + ESLint 9, dùng `@vergil/contracts` kiểm tra health & contract runtime)
- [x] Task 7: `apps/desktop` (Tauri v2 config có CSP chặt, `capabilities/default.json` least-privilege, `src-tauri` phụ thuộc `crates/shared-contract`, khai báo sẵn IPC commands & events)

### Checkpoint: Complete & GitHub-Ready
- [x] Toàn bộ gates Rust (`fmt`, `clippy`, `test`, `build`) + JS/TS (`lint`, `typecheck`, `test:coverage`, `build:web`, `audit:js`) + PostgreSQL 16 migration đều xanh, lịch sử commit sạch sẽ, sẵn sàng `git push` (lưu ý: `cargo check` cho `apps/desktop/src-tauri` trên Windows local cần cài thêm Windows 11 SDK trong Visual Studio Installer; CI `desktop-check` tự chạy trên `windows-latest`)

## Risks and Mitigations

| Risk | Impact | Mitigation |
|------|--------|------------|
| Windows 11 SDK cài đặt cần UAC hoặc mất thời gian | High | Chạy cài đặt Windows SDK song song; thực hiện JS/TS gates trước nếu cần, và chạy verify Rust đầy đủ ngay khi Windows SDK hoàn tất |
| Phiên bản crate Rust (`axum 0.8`, `tower-http 0.6`, `metrics-exporter-prometheus 0.16`, `tauri 2`) có thể khác nhẹ API minor | Med | Kiểm tra trực tiếp bằng `cargo check` / `cargo test` với toolchain thật thay vì đoán |
| Khác biệt serde tag/casing giữa Rust và Zod | High | Dùng golden JSON fixtures chung cho cả hai test suite và khóa trong CI |
| Máy dùng Docker trong WSL | Low | Viết `docker-compose.yml` chuẩn Linux/WSL2 và hướng dẫn chạy `wsl docker compose up -d postgres` trong `README.md` |
