# Vergil — Anti-Scam Desktop Guardian & Multi-Agent Core

Monorepo cho hệ thống phát hiện và ngăn chặn lừa đảo trực tuyến thời gian thực (Web + Zalo/WhatsApp + File Downloads), xây dựng bằng **Tauri v2 (Rust)**, **React + TypeScript + Vite + Tailwind**, và **Rust Backend (`axum` + `tokio` + PostgreSQL)**.

## Cấu trúc Monorepo & Phân công

| Đường dẫn | Module | Phụ trách |
|---|---|---|
| `crates/shared-contract` | Rust domain types, validation, SSRF guard, PII redaction, `ApiError` | Khang (chung cả nhóm) |
| `packages/contracts` | TypeScript + Zod schemas 1-1 với Rust, `VergilClient` (HTTP + Tauri IPC) | Khang (chung cả nhóm) |
| `fixtures/contracts` | Golden JSON fixtures khóa đồng bộ schema Rust ↔ TypeScript | Chung cả nhóm |
| `crates/agent-harness` | Multi-Agent harness (`OpenAI-compatible` + CLI harness adapters), `< 4s` parallel runner | Khang |
| `crates/scam-detectors` | 4 agents: Domain/Lookalike, Content/Chat/PDF, Form/Visual, Explainer | Khang |
| `crates/feedback-intel` | PostgreSQL feedback loop, ngưỡng cảnh báo & community threat list | Khang |
| `crates/backend-server` | Production Axum API server (security headers, CORS, rate-limit, probes, `/metrics`) | Khang |
| `apps/desktop` | Tauri v2 Desktop App (System Tray, UIA, Overlay, Clipboard/`Alt+Q`, File Watcher) | Kỳ |
| `apps/web` | Shared UI cho Tauri Desktop + Web Demo trực tuyến cho Ban giám khảo | Chương |
| `spec/` & `tasks/` | Capability Map, module specs (`SPEC-*.md`), plans và task checklists | Chung cả nhóm |

## Yêu cầu môi trường

- **Node.js `>= 22`** và **`pnpm 12.x`**
- **Rust stable** (`rust-toolchain.toml` tự động chọn `stable` + `clippy` + `rustfmt`)
- **Windows (cho Tauri v2 Desktop & build Rust native):** Visual Studio C++ Build Tools kèm **Windows 11 SDK** và WebView2 Runtime.
- **PostgreSQL 16:** Chạy local qua Docker trong WSL (`wsl docker compose up -d postgres`) hoặc dùng Supabase PostgreSQL.

## Quickstart (1 lệnh)

### Cách A: Chạy toàn bộ Server Stack + Web Demo bằng Docker Compose (1 lệnh)

```powershell
Copy-Item .env.example .env
wsl docker compose up --build -d
```

Khởi chạy đồng thời:
- **PostgreSQL 16** (`127.0.0.1:5432`, tự chạy `migrations/0001_init_core.sql`)
- **Rust Backend** (`http://127.0.0.1:8080`: `/api/v1/health/live`, `/api/v1/health/ready`, `/api/v1/health`, `/metrics`)
- **Web Demo UI** (`http://localhost:5173`, proxy `/api/*` sang `backend:8080`)

### Cách B: Chạy toàn bộ Backend + Desktop App Tauri v2 trên Windows (1 lệnh)

> Tauri v2 Desktop App cần chạy native trên Windows host (không đặt trong Linux Docker container vì cần WebView2, System Tray, Windows UI Automation và canh thư mục `Downloads`/`Zalo Received Files`).

```powershell
pnpm run dev:all
```

Lệnh này tự tạo `.env` nếu chưa có, khởi chạy `postgres` trong WSL Docker, chạy `backend-server` native trên Windows, chờ `/api/v1/health/ready` xanh, rồi mở luôn cửa sổ **Tauri v2 Desktop App** (và tự dừng backend khi đóng app).

### Chạy riêng từng phần khi phát triển

1. **Backend Rust (Khang):**
   ```powershell
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   cargo run -p backend-server
   ```
2. **TypeScript Contracts & Web Demo (Chương):**
   ```powershell
   pnpm install --frozen-lockfile
   pnpm run lint
   pnpm run typecheck
   pnpm run test:coverage
   pnpm run dev:web
   ```
3. **Tauri v2 Desktop App (Kỳ):**
   ```powershell
   pnpm install --frozen-lockfile
   cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml
   pnpm run dev:desktop
   ```

## Tài liệu kỹ thuật & Specs theo thành viên

- [Capability Map (Tổng thể 6 module)](spec/capability-map.md)
- [Spec: shared-contract (V1 — Implemented)](spec/SPEC-shared-contract.md)
- [Spec: agent-harness (Khang — Implemented)](spec/SPEC-agent-harness.md)
- [Spec: scam-detectors (Khang — Implemented)](spec/SPEC-scam-detectors.md)
- [Spec: feedback-intel (Khang — Implemented)](spec/SPEC-feedback-intel.md)
- [Spec: desktop-watcher (Kỳ — Draft)](spec/SPEC-desktop-watcher.md)
- [Spec: ui-web-demo (Chương — Draft)](spec/SPEC-ui-web-demo.md)
- [Runbook: High Error Rate](docs/runbooks/high-error-rate.md)
- [Runbook: DB Readiness Failed](docs/runbooks/db-readiness-failed.md)
