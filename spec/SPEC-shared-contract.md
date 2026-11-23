# Spec: shared-contract — V1 (Production-Grade Foundation)

## Objective

Thiết lập nền tảng monorepo `vergil` đạt chuẩn production và hợp đồng giao tiếp (API, IPC, Observability, Security, CI/CD) dùng chung giữa 3 luồng làm việc song song: Backend Rust (Khang), Tauri v2 Desktop Native (Kỳ), và Frontend UI / Web Demo (Chương).

**Người dùng của module này:** Cả 3 thành viên phát triển (Khang, Kỳ, Chương), hạ tầng vận hành/CI, và mọi module cấp trên (`agent-harness`, `scam-detectors`, `feedback-intel`, `desktop-watcher`, `ui-web-demo`).

**Vấn đề cần giải quyết ở chuẩn production:**
- Loại bỏ lệch schema giữa Rust backend, Tauri IPC và React/TypeScript frontend bằng bộ golden JSON fixtures và kiểm thử tự động trong CI.
- Xây sẵn hàng rào bảo mật (validation tại biên, chống SSRF, ẩn danh/che PII khỏi log và preview, security headers, CORS chặt, giới hạn payload, rate-limit, tùy chọn `X-API-Key` so sánh constant-time) ngay từ ngày đầu thay vì chắp vá sau.
- Xây sẵn khả năng quan sát (structured JSON logging, `X-Request-Id`, `X-Entry-Point`, liveness/readiness probes, Prometheus RED metrics, graceful shutdown) để có thể chẩn đoán mọi lỗi runtime mà không cần đoán.
- Đảm bảo 3 thành viên build đồng nhất (`rust-toolchain.toml`, workspace lints cấm `unsafe`/`unwrap`/`expect`, Docker multi-stage, PostgreSQL local qua Docker Compose, GitHub Actions CI).

**Phạm vi của V1:**
1. **Monorepo & Tooling chuẩn production:** `Cargo.toml` workspace (với `[workspace.lints]` nghiêm ngặt), `rust-toolchain.toml`, `rustfmt.toml`, `pnpm-workspace.yaml`, `tsconfig.base.json`, `.editorconfig`, `.gitignore`, `.env.example`, `Dockerfile` (multi-stage non-root), `docker-compose.yml` (PostgreSQL 16 + healthcheck), `.github/workflows/ci.yml`, `docs/runbooks/`, và `README.md`.
2. **Crate `crates/shared-contract` (`#[forbid(unsafe_code)]`):** Kiểu dữ liệu miền, `schemaVersion`, REST/IPC schemas, `ApiError` có `requestId` và `FieldViolation`, boundary validation (`validate()`), helper chống SSRF (`validate_public_http_url`), và helper che PII/secret (`redact_sensitive_text`, `build_safe_preview`).
3. **Package `packages/contracts`:** Phản chiếu 1-1 `crates/shared-contract` bằng TypeScript (`strict: true`) + Zod schemas + Branded IDs (`ScanId`, `ClientId`, `FeedbackId`) + `VergilApiError` + Dual-mode client (`VergilClient`: `HttpVergilClient` có timeout/AbortSignal/correlation headers/retry an toàn cho request idempotent + `TauriVergilClient` cho Desktop).
4. **Backend Server Foundation (`crates/backend-server`) + Migrations khởi tạo (`migrations/0001_init_core.sql`):**
   - Axum server hoàn chỉnh middleware production: `X-Request-Id`, `X-Entry-Point`, structured JSON tracing, Prometheus RED metrics (`/metrics`), security headers, strict CORS, body size cap (`10 MB`), per-IP token-bucket rate limiter, optional constant-time `X-API-Key` guard, graceful shutdown (`SIGINT`/`SIGTERM`), fail-fast config loader.
   - Endpoints thực chạy: `GET /api/v1/health/live`, `GET /api/v1/health/ready` (kiểm tra PostgreSQL pool), `GET /api/v1/health`, và route khung trả `501 NOT_IMPLEMENTED` / `422 VALIDATION_ERROR` đúng `ApiError` cho các endpoint chờ module `scam-detectors` & `feedback-intel`.
   - Migration PostgreSQL nền tảng (`scans`, `feedback` với `UNIQUE(idempotency_key)` + `request_hash`, `threats` có index theo `updated_at`) để DB schema sẵn sàng ngay từ đầu.
5. **Khung sạch cho đồng đội:** `apps/web` (React + TS + Vite + Tailwind + ESLint, tích hợp sẵn `@vergil/contracts` và kiểm tra kết nối health) và `apps/desktop` (Tauri v2 có CSP chặt, `capabilities/default.json` least-privilege, `Cargo.toml` dùng chung `crates/shared-contract`, chữ ký IPC commands chuẩn).
6. **Golden JSON Fixtures (`fixtures/contracts/*.json`):** Kiểm thử chéo 100% giữa Rust `serde` và TypeScript `zod`.

## Tech Stack

- **Rust Toolchain:** Pin tại `rust-toolchain.toml` (`channel = "stable"`, Edition `2021`, components `clippy`, `rustfmt`).
- **Rust Shared Contract (`crates/shared-contract`):**
  - `serde` `1.x` (`derive`), `serde_json` `1.x`
  - `chrono` `0.4` (`serde`, ISO-8601 UTC)
  - `uuid` `1.x` (`v4`, `serde`)
  - `thiserror` `2.x`
  - `url` `2.x`
- **Rust Backend Server (`crates/backend-server`):**
  - `axum` `0.8`, `tokio` `1.x` (`full`, `signal`)
  - `tower` `0.5`, `tower-http` `0.6` (`cors`, `trace`, `limit`, `request-id`, `set-header`, `timeout`)
  - `tracing` `0.1`, `tracing-subscriber` `0.3` (`env-filter`, `json`, `fmt`)
  - `metrics` `0.24`, `metrics-exporter-prometheus` `0.16` (RED metrics)
  - `sqlx` `0.8` (`runtime-tokio`, `tls-rustls`, `postgres`, `chrono`, `uuid`, `migrate`)
  - `subtle` `2.x` (so sánh `X-API-Key` constant-time)
  - `dotenvy` `0.15` (chỉ đọc `.env` trong local dev)
- **Desktop Skeleton (`apps/desktop/src-tauri`):**
  - `tauri` `2.x`, `tauri-build` `2.x`
- **Frontend & Contracts (`pnpm` workspace):**
  - Node.js `>= 22`, `pnpm` `12.x` (pin qua `packageManager` trong root `package.json`)
  - TypeScript `5.x` (`strict: true`, `noUncheckedIndexedAccess: true`, `exactOptionalPropertyTypes: true`)
  - `zod` `4.x` (`>= 4.6.7`), `vitest` `5.x` (`>= 5.1.1`), `@vitest/coverage-v8` `5.x`
  - React `19.x`, Vite `6.x`, Tailwind CSS `4.x`, ESLint `9.x` (flat config)
  - `@tauri-apps/api` `2.x`
- **Infra / Local Dev:**
  - PostgreSQL `16` (Docker Compose + tương thích Supabase), Docker multi-stage (`cargo-chef`).

## Commands

Tất cả lệnh chạy từ thư mục gốc `vergil/`:

```powershell
# --- Rust Backend & Shared Contract ---
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
# Chạy local PostgreSQL (nếu có Docker) và migrate
docker compose up -d postgres
cargo run -p backend-server

# --- TypeScript Contracts & Web Demo ---
pnpm install --frozen-lockfile
pnpm -r lint
pnpm -r typecheck
pnpm --filter @vergil/contracts test -- --coverage
pnpm --filter @vergil/web build
pnpm --filter @vergil/web dev

# --- Security Audit ---
pnpm audit --audit-level=high
cargo audit

# --- Tauri v2 Desktop (Kỳ / máy có WebView2 + Windows SDK) ---
cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml
pnpm --filter @vergil/desktop tauri dev
```

## Project Structure

```text
vergil/
├── Cargo.toml                         # Root Rust workspace + strict [workspace.lints] (exclude: apps/desktop/src-tauri)
├── Cargo.lock                         # Authoritative Rust lockfile cho backend workspace
├── rust-toolchain.toml                # Pin stable channel + clippy + rustfmt
├── rustfmt.toml                       # Formatting chuẩn toàn repo
├── package.json                       # Root pnpm scripts + packageManager pin
├── pnpm-workspace.yaml                # packages/* và apps/*
├── pnpm-lock.yaml                     # Authoritative JS/TS lockfile
├── tsconfig.base.json                 # Strict TypeScript compiler options dùng chung
├── .editorconfig
├── .env.example                       # Template biến môi trường (zero secrets)
├── .gitignore
├── Dockerfile                         # Multi-stage cargo-chef + non-root runtime + HEALTHCHECK
├── docker-compose.yml                 # Local PostgreSQL 16 với healthcheck
├── README.md                          # Hướng dẫn setup & workflow cho Khang, Kỳ, Chương
├── .github/
│   └── workflows/
│       └── ci.yml                     # Parallel gates: rust-quality, ts-web-quality, desktop-check
├── docs/
│   └── runbooks/
│       ├── high-error-rate.md         # Runbook tối thiểu khi 5xx vượt ngưỡng
│       └── db-readiness-failed.md     # Runbook khi /health/ready trả 503
├── spec/
│   ├── capability-map.md
│   └── SPEC-shared-contract.md
├── tasks/                             # Plans & task lists (plan.md, todo.md)
├── migrations/
│   └── 0001_init_core.sql             # Bảng lõi PostgreSQL: scans, feedback (atomic idempotency), threats
├── fixtures/
│   └── contracts/                     # Golden JSON fixtures kiểm thử chéo Rust <-> TypeScript
├── crates/
│   ├── shared-contract/               # [Khang/Nhóm] Domain types, validation, SSRF/PII redaction, ApiError
│   ├── agent-harness/                 # [Khang] Placeholder crate cho module tiếp theo
│   ├── scam-detectors/                # [Khang] Placeholder crate cho module tiếp theo
│   ├── feedback-intel/                # [Khang] Placeholder crate cho module tiếp theo
│   └── backend-server/                # [Khang] Production axum server foundation (config, middleware, probes, metrics, shutdown)
├── packages/
│   └── contracts/                     # [Khang/Nhóm] TS types, Zod schemas, Branded IDs, VergilClient (HTTP + Tauri)
└── apps/
    ├── web/                           # [Chương] React + TS + Vite + Tailwind (UI chung cho Desktop & Web Demo)
    └── desktop/                       # [Kỳ] Tauri v2 app (CSP, capabilities/default.json, src-tauri/ -> shared-contract)
```

## API, Security & Observability Contract

### 1. Quy ước JSON & Versioning
- Mọi field JSON dùng **`camelCase`**; mọi enum variant dùng **`UPPER_SNAKE_CASE`**.
- Mọi timestamp dùng **ISO-8601 UTC**.
- `ScanReport` và `HealthResponse` mang field `schemaVersion: "1.0"`.
- Mọi mở rộng về sau chỉ được **thêm field tùy chọn** (`Option<T>` + `#[serde(default)]`), không đổi kiểu hay xóa field hiện hữu.

### 2. Error Envelope thống nhất (`ApiError`)

```json
{
  "error": {
    "code": "VALIDATION_ERROR",
    "message": "Request validation failed",
    "requestId": "9a7d0f4e-7f7c-4f2d-9f44-62e235c2a8c0",
    "details": [
      {
        "field": "input.url",
        "code": "INVALID_URL_SCHEME",
        "message": "URL must use http or https scheme"
      }
    ]
  }
}
```

Mã HTTP và mã lỗi chuẩn:
- `400` (`MALFORMED_JSON`): JSON lỗi cú pháp hoặc sai kiểu dữ liệu.
- `401` (`UNAUTHORIZED`): Thiếu hoặc sai `X-API-Key` khi bật `AUTH_MODE=api_key`.
- `404` (`NOT_FOUND`): Không tìm thấy tài nguyên.
- `409` (`CONFLICT` / `IDEMPOTENCY_IN_FLIGHT`): Yêu cầu trùng khóa đang được xử lý.
- `413` (`PAYLOAD_TOO_LARGE`): Request vượt giới hạn `10 MB`.
- `422` (`VALIDATION_ERROR` / `IDEMPOTENCY_KEY_REUSED`): Vi phạm ràng buộc ngữ nghĩa hoặc dùng lại `Idempotency-Key` với payload khác.
- `429` (`RATE_LIMITED`): Vượt giới hạn gọi (kèm header `Retry-After`).
- `500` (`INTERNAL_ERROR`): Lỗi nội bộ (tuyệt đối không lộ stack trace, SQL error hay secret).
- `501` (`NOT_IMPLEMENTED`): Endpoint khung chờ module sau triển khai.
- `503` (`SERVICE_UNAVAILABLE`): DB hoặc dependency bắt buộc chưa sẵn sàng.
- `504` (`AGENT_TIMEOUT`): Quá hạn thực thi agent.

### 3. Danh sách REST Endpoints

| Method | Path | Mục đích | Request / Headers / Query | Response (`2xx`) |
|---|---|---|---|---|
| `GET` | `/api/v1/health/live` | Liveness probe (không gọi DB) | — | `200 { status: "OK" }` |
| `GET` | `/api/v1/health/ready` | Readiness probe (kiểm tra PostgreSQL `SELECT 1`) | — | `200` hoặc `503` |
| `GET` | `/api/v1/health` | Tóm tắt trạng thái hệ thống | — | `200 HealthResponse` |
| `GET` | `/metrics` | Prometheus RED metrics (tắt/mở qua `METRICS_ENABLED`) | — | `200 text/plain` |
| `POST` | `/api/v1/scans` | Phân tích sự kiện lừa đảo bằng Multi-Agent | `ScanRequest`, optional `X-Request-Id`, `X-Entry-Point` | `200 ScanReport` |
| `GET` | `/api/v1/scans` | Danh sách lịch sử quét có phân trang (`US-07`) | `?page=1&pageSize=20&channel=&riskLevel=` | `200 PaginatedResult<ScanReport>` |
| `GET` | `/api/v1/scans/:id` | Chi tiết 1 kết quả quét | Path `id: Uuid` | `200 ScanReport` |
| `POST` | `/api/v1/feedback` | Gửi phản hồi đúng/sai (`US-08`, `US-22`) | `FeedbackRequest` + **bắt buộc `Idempotency-Key`** | `201 FeedbackResponse` |
| `GET` | `/api/v1/threats` | Đồng bộ danh sách blacklist/whitelist cộng đồng (`US-24`) | `?updatedAfter=&listKind=&page=1&pageSize=100` | `200 PaginatedResult<ThreatEntry>` |

### 4. Cấu trúc dữ liệu lõi & Boundary Validation (`shared-contract`)

- **`RiskLevel`:** `LOW` | `MEDIUM` | `HIGH` | `CRITICAL`.
- **`RecommendedAction`:** `ALLOW` | `TOAST_WARN` | `OVERLAY_BLOCK`.
- **`ScanChannel`:** `WEB_URL` | `CHAT_TEXT` | `CHAT_IMAGE` | `FILE_DOWNLOAD` | `REMOTE_ACCESS`.
- **`AgentKind`:** `DOMAIN` | `CONTENT_CHAT` | `FORM_VISUAL` | `EXPLAINER`.
- **`EntryPoint`:** `DESKTOP_APP` | `WEB_DEMO` | `API_CLIENT` | `CLI`.
- **`ScanInput`** (Discriminated Union theo `type`):
  - `URL`: `{ url, pageTitle?, htmlSnippet?, extractedText?, screenshotBase64?, activeRemoteTools[] }`
  - `CHAT`: `{ text?, extractedUrls[], imageBase64?, sourceApp? }`
  - `FILE`: `{ fileName, sha256?, extractedUrls[], extractedPdfText?, isDoubleExtension }`
- **`ScanRequest`:** `{ clientId?, channel, input, clientLatencyMs? }`.
- **`AgentFinding`:** `{ agent, score (0..=100), confidence (f64, 0.0..=1.0), signals[], summaryVi, latencyMs, timedOut }`.
- **`VerifyQuestion`:** `{ questionVi, safeAnswerHintVi }`.
- **`ScanReport`:** `{ schemaVersion, scanId, createdAt, channel, targetPreview, riskLevel, riskScore, recommendedAction, headlineVi, explanationVi, reasonsVi[], verifyQuestions[], shareableSummaryVi, agentFindings[], totalLatencyMs }`.
- **`FeedbackRequest` / `FeedbackResponse`:** `{ scanId, verdict: TRUE_POSITIVE | FALSE_POSITIVE, note?, clientId? }`.
- **`ThreatEntry`:** `{ id, listKind: BLACKLIST | WHITELIST, indicatorType: DOMAIN | URL | FILE_HASH | PHONE_OR_ACCOUNT, indicatorValue, reasonVi?, confidence, updatedAt, isActive }`.
- **Validation & Security Helpers tại biên:**
  - `URL`: chỉ chấp nhận `http` hoặc `https`, độ dài `<= 2048`, cấm userinfo (`user:pass@host`). Helper `validate_public_http_url()` từ chối loopback (`127.0.0.0/8`, `::1`, `localhost`), RFC1918 private, link-local (`169.254.0.0/16`, `fe80::/10`), và CGNAT (`100.64.0.0/10`) trước khi backend thực hiện bất kỳ outbound HTTP fetch nào (chống SSRF).
  - `CHAT`: bắt buộc có ít nhất một trong `text` (không rỗng sau trim), `extractedUrls` (không rỗng), hoặc `imageBase64`.
  - `text` / `extractedPdfText`: `<= 20_000` ký tự; `htmlSnippet`: `<= 30_000` ký tự; `screenshotBase64` / `imageBase64`: `<= 7_000_000` ký tự (~5 MB raw); `extractedUrls`: `<= 20` phần tử.
  - `PaginationQuery`: `page >= 1`, `pageSize` trong `1..=100` (mặc định `20`).
  - **PII/Secret Redaction (`redact_sensitive_text`, `build_safe_preview`):** Tự động che chuỗi 13–19 chữ số dạng số thẻ, mã OTP 4–8 số đi kèm từ khóa `otp`/`mã xác thực`/`mã xác nhận`, và các query params nhạy cảm (`token`, `key`, `secret`, `password`, `otp`, `auth`, `code`) trước khi ghi vào `targetPreview` hoặc structured logs.

### 5. Threat Model, Security & Observability Controls (`backend-server`)

- **Threat Model (STRIDE trọng yếu ở tầng nền):**
  - *Spoofing / Abuse:* Bật `AUTH_MODE=rate_limited_public` (cho Web Demo công khai kèm rate limit theo IP) hoặc `AUTH_MODE=api_key` (kiểm tra `X-API-Key` constant-time bằng `subtle`).
  - *DoS:* Giới hạn body cứng `10 MB` ở tầng HTTP, request timeout `15s` mặc định, per-IP token-bucket rate limiter (mặc định `60 req/phút`, burst `20`, cấu hình được qua env; ghi chú chuyển sang store chia sẻ Redis/Postgres khi scale nhiều instance).
  - *Information Disclosure:* Mọi lỗi 5xx chỉ trả `INTERNAL_ERROR` + `requestId`, không lộ chi tiết nội bộ; không log raw body/base64/PII; bật đủ headers `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Cache-Control: no-store`.
  - *CORS:* Allowlist tường minh từ `CORS_ALLOWED_ORIGINS` (không dùng wildcard `*`).
  - *Idempotency (`POST /api/v1/feedback`):* Bảng `feedback` có `UNIQUE(idempotency_key)` và cột `request_hash` (SHA-256 payload) để module `feedback-intel` thực thi atomic claim, trả `422 IDEMPOTENCY_KEY_REUSED` nếu dùng lại khóa với payload khác.
- **Observability (4 câu hỏi on-call cần trả lời):**
  1. Tỷ lệ lỗi `4xx`/`5xx` và p95/p99 latency của từng route là bao nhiêu? → Prometheus RED histogram `vergil_http_request_duration_seconds` + counter `vergil_http_requests_total` (chỉ gắn labels giới hạn cardinality: `method`, `route`, `status_class`).
  2. Vì sao một request cụ thể thất bại? → Structured JSON logs (`tracing`) mang `requestId`, `entryPoint`, `route`, `status`, `latencyMs`.
  3. Traffic đến từ Desktop App hay Web Demo? → Header `X-Entry-Point` được gán ngay tại HTTP boundary và gắn vào span của mọi log line.
  4. DB có đang khỏe không? → `GET /api/v1/health/ready` thực thi `SELECT 1` với timeout `2s`.

### 6. Tauri v2 IPC Contract (`desktop-watcher` ↔ `ui-web-demo`)

- **Commands (`invoke`):** `get_protection_status`, `set_protection_enabled`, `set_protection_mode`, `trigger_manual_scan`, `resolve_alert`, `list_local_history`, `submit_feedback`, `get_monthly_stats`.
- **Events (`listen`):** `vergil://scan-started`, `vergil://scan-completed`, `vergil://protection-changed`.
- **Tauri Security (`apps/desktop/src-tauri`):**
  - `tauri.conf.json`: cấu hình CSP chặt (`default-src 'self'; connect-src 'self' http://127.0.0.1:* http://localhost:* https:; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'`).
  - `capabilities/default.json`: chỉ cấp quyền tối thiểu cho cửa sổ chính (`core:default`), không mở quyền shell/fs bừa bãi.

## Code Style

### Rust (`crates/shared-contract`)

```rust
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const SCHEMA_VERSION: &str = "1.0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldViolation {
    pub field: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiErrorBody {
    pub code: String,
    pub message: String,
    pub request_id: Uuid,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<FieldViolation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub error: ApiErrorBody,
}
```

### TypeScript (`packages/contracts`)

```typescript
import { z } from "zod";

export const SCHEMA_VERSION = "1.0" as const;

export type ScanId = string & { readonly __brand: "ScanId" };
export type ClientId = string & { readonly __brand: "ClientId" };

export const FieldViolationSchema = z.object({
  field: z.string().min(1),
  code: z.string().min(1),
  message: z.string().min(1),
});

export const ApiErrorSchema = z.object({
  error: z.object({
    code: z.string().min(1),
    message: z.string().min(1),
    requestId: z.string().uuid(),
    details: z.array(FieldViolationSchema).default([]),
  }),
});
export type ApiError = z.infer<typeof ApiErrorSchema>;
```

**Quy ước cốt lõi:**
- Root `Cargo.toml` đặt `[workspace.lints.rust]` (`unsafe_code = "forbid"`) và `[workspace.lints.clippy]` (`unwrap_used = "deny"`, `expect_used = "deny"`, `panic = "deny"`, `dbg_macro = "deny"`). Trong module `#[cfg(test)]` được phép cho test assertions.
- TypeScript bật `strict: true`, `noUncheckedIndexedAccess: true`, không dùng `any`, mọi dữ liệu đi qua HTTP/IPC đều parse bằng Zod.
- `crates/shared-contract` không chứa HTTP client, LLM SDK hay SQL query.

## Testing Strategy

- **Rust Unit & Contract Tests (`crates/shared-contract`):**
  - Round-trip serialize/deserialize mọi golden fixture trong `fixtures/contracts/*.json`.
  - Test toàn bộ edge cases validation + abuse cases: URL `javascript:`/`file://`/userinfo, SSRF (`127.0.0.1`, `169.254.169.254`, `10.0.0.1`, `::1`, `localhost`), `CHAT` rỗng, base64 vượt 5 MB, `pageSize` ngoài `1..=100`.
  - Test PII/secret redaction: số thẻ 16 số, mã OTP 6 số, query `?token=abc&otp=123456`.
- **Backend Server Integration Tests (`crates/backend-server/tests/`):**
  - Test `GET /api/v1/health/live` (`200`), `GET /api/v1/health` (`200` + security headers + `X-Request-Id` echo).
  - Test `POST /api/v1/scans` với malformed JSON (`400`), payload sai schema (`422` + `FieldViolation` + `requestId`), payload quá lớn (`413`), rate limit vượt ngưỡng (`429` + `Retry-After`), và `AUTH_MODE=api_key` thiếu/sai key (`401`) vs đúng key.
  - Test `GET /metrics` phát sinh series `vergil_http_requests_total` và `vergil_http_request_duration_seconds` với bounded labels.
- **TypeScript Parity & Client Tests (`packages/contracts/tests/` — Vitest, coverage >= 85%):**
  - Parse 100% `fixtures/contracts/*.json` bằng Zod, xác nhận trùng khớp tuyệt đối với Rust.
  - Test `HttpVergilClient` (timeout, `X-Request-Id`, `X-Entry-Point`, parse `ApiError` thành `VergilApiError`, retry chỉ áp dụng cho `GET` / idempotent request lỗi `503`/`504`, không retry `422`/`POST /api/v1/scans`).
- **Web & Desktop Build Verification:**
  - `pnpm --filter @vergil/web lint`, `typecheck`, và `build` ra `apps/web/dist` sạch.
  - `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` sạch (nếu máy có đủ Windows SDK).

## Boundaries

- **Always:**
  - Cập nhật đồng bộ `crates/shared-contract`, `packages/contracts`, và `fixtures/contracts/*.json` trong cùng một thay đổi.
  - Validate mọi external input tại biên và che PII/secret trước khi lưu hoặc ghi log.
  - Chạy đủ quality gates (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace`, `pnpm -r lint`, `pnpm -r typecheck`, `pnpm --filter @vergil/contracts test`, `pnpm --filter @vergil/web build`) trước khi kết thúc.
- **Ask first:**
  - Breaking change trên `ScanRequest`, `ScanReport`, `ApiError`, hoặc Tauri IPC commands.
  - Thêm dependency mới hoặc thay đổi `AUTH_MODE` / CORS / CSP / Tauri capabilities.
  - Chỉnh sửa migration đã từng áp dụng lên môi trường shared/Supabase.
- **Never:**
  - Commit `.env`, API key, connection string thật, hoặc dữ liệu thật của người dùng.
  - Tắt lint (`#[allow(clippy::...)]` bừa bãi, `@ts-ignore`, `eslint-disable`) hoặc xóa/sửa test để ép pass CI.
  - Để lộ stack trace, chi tiết SQL hay thông điệp lỗi nội bộ trong HTTP response.

## Success Criteria

1. Monorepo đầy đủ cấu trúc production-grade (`rust-toolchain.toml`, workspace lints, `Dockerfile`, `docker-compose.yml`, `.github/workflows/ci.yml`, `docs/runbooks/`, `migrations/0001_init_core.sql`, `.env.example`, `.gitignore`).
2. `crates/shared-contract` pass 100% `cargo test -p shared-contract` (bao gồm golden fixtures, SSRF guard, PII redaction, boundary validation) và `cargo clippy --workspace --all-targets -- -D warnings` với `#[forbid(unsafe_code)]`.
3. `crates/backend-server` pass 100% integration tests cho health probes, security headers, CORS, body limit, rate limiting, `X-API-Key` mode, `X-Request-Id` / `X-Entry-Point`, Prometheus `/metrics`, và graceful shutdown.
4. `packages/contracts` pass 100% `pnpm --filter @vergil/contracts test -- --coverage` (coverage >= 85%) trên toàn bộ `fixtures/contracts/*.json` và `HttpVergilClient` tests.
5. `apps/web` pass `lint`, `typecheck`, `build` và gọi được `GET /api/v1/health` qua `HttpVergilClient` từ `@vergil/contracts`.
6. `apps/desktop/src-tauri` có cấu hình Tauri v2 chuẩn bảo mật (CSP + `capabilities/default.json`), import `crates/shared-contract`, và pass `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` (khi đủ Windows SDK).

## Out of Scope (Deferred)

- **Triển khai `LlmProvider` (OpenAI-compatible & CLI harness adapters cho `antigravity`/`claude`/`codex`), parallel runner `< 4s`, retry/guardrail LLM:** Thuộc `SPEC-agent-harness.md`.
- **4 AI Agents (`Domain`, `Content/Chat/PDF`, `Form/Visual`, `Explainer`) và handler đầy đủ cho `POST /api/v1/scans`:** Thuộc `SPEC-scam-detectors.md`.
- **PostgreSQL repository đầy đủ cho `scans`, `feedback` (atomic idempotency) và `threats` sync + học ngưỡng:** Thuộc `SPEC-feedback-intel.md`.
- **Desktop Native Watchers (UIA, Tray, Overlay, Clipboard/`Alt+Q`, File Watcher, Local SQLite, Remote-Access Guard):** Thuộc `SPEC-desktop-watcher.md` (Kỳ).
- **UI hoàn chỉnh (Alert/Overlay, Dashboard, Feedback UI, Web Demo):** Thuộc `SPEC-ui-web-demo.md` (Chương).
- **Distributed rate-limiter bằng Redis & OpenTelemetry OTLP collector:** Mở rộng ở V2 khi chạy nhiều backend replicas; V1 dùng in-memory token bucket + Prometheus `/metrics` + structured JSON logs.

## Open Questions

1. **PostgreSQL trong lúc phát triển local:** Máy hiện chưa có `docker` trong PATH. Bạn dự định kết nối thẳng vào **Supabase PostgreSQL** (điền `DATABASE_URL` vào `.env`) hay cài Docker Desktop sau? (Server vẫn khởi chạy được `/health/live` và chạy unit/integration tests không cần DB sống khi chưa gán `DATABASE_URL`, còn `/health/ready` sẽ báo `503` rõ ràng khi DB chưa kết nối.)
2. **Mức bảo vệ API mặc định:** Bạn có đồng ý để mặc định `AUTH_MODE=rate_limited_public` (cho Web Demo Ban giám khảo chạy mượt, bảo vệ bằng CORS allowlist + rate limit + body cap `10 MB`) và sẵn sàng bật `AUTH_MODE=api_key` (`X-API-Key` constant-time) chỉ bằng 1 biến môi trường không?
