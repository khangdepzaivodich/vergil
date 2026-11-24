# Spec: agent-harness — V1

> **Owner:** Khang · **Module id:** `agent-harness` · **Depends on:** `shared-contract`  
> **User Stories:** MVP (`Must`): `US-20`, `US-21` · Sau MVP (`Should`): `US-23`

## Objective

Xây dựng lõi điều phối Multi-Agent (`crates/agent-harness`) chịu trách nhiệm trừu tượng hóa tầng gọi mô hình ngôn ngữ/thị giác (LLM & Vision), chạy song song các agent chuyên biệt trong ngân sách thời gian `< 4 giây`, ép chặt định dạng JSON đầu ra, tự động retry có giới hạn, kiểm soát rate-limit/concurrency, chống prompt injection và hợp nhất điểm rủi ro giữa rule-based và AI.

**Người tiêu dùng của module này:**
- `scam-detectors`: triển khai 4 agent cụ thể (`Domain`, `Content/Chat`, `Form/Visual`, `Explainer`) dựa trên trait `ScamAgent` và chạy qua `Orchestrator`.
- `feedback-intel`: cung cấp triển khai trait `ThresholdProvider` (ngưỡng đã điều chỉnh theo phản hồi người dùng) mà không tạo vòng lặp phụ thuộc.

**Yêu cầu kiến trúc đặc thù:**
1. Hỗ trợ **đa backend AI** qua trait `LlmProvider`:
   - **`OpenAiCompatibleProvider` (mặc định cho production):** gọi chuẩn `/v1/chat/completions` (hỗ trợ cả text và vision multimodal) với cấu hình `OPENAI_COMPAT_BASE_URL`, `OPENAI_COMPAT_API_KEY`, `OPENAI_COMPAT_MODEL`, `OPENAI_COMPAT_VISION_MODEL` qua biến môi trường để Khang tự điền sau, đảm bảo độ trễ `< 4s`.
   - **`CliHarnessProvider` (tùy chọn mở rộng):** cho phép đấu nối tới các agent harness dạng CLI như `claude`, `codex`, `antigravity` qua `tokio::process::Command` bằng mảng tham số tường minh (tuyệt đối không dùng shell string). Ghi nhận rõ giới hạn độ trễ khởi chạy tiến trình CLI có thể vượt ngưỡng `< 4s`, phù hợp cho chế độ dev, benchmark hoặc đánh giá sâu.
2. **Cam kết độ trễ cứng (`US-20`):** Toàn bộ pipeline song song phải hoàn tất dưới `4000ms` (ngân sách nội bộ `3600ms` để chừa `400ms` cho HTTP/DB overhead). Nếu một specialist agent timeout, pipeline đánh dấu `timedOut: true` và tổng hợp trên các kết quả còn lại; nếu `Explainer` chưa cấu hình provider, lỗi hoặc timeout, `Orchestrator::analyze` trả về `Err(HarnessError)` rõ ràng để tầng HTTP map sang `503 SERVICE_UNAVAILABLE` / `504 AGENT_TIMEOUT` (tuyệt đối không tự bịa lời giải thích giả hay fallback hardcode).

## Tech Stack

- **Crate:** `crates/agent-harness` (`#![forbid(unsafe_code)]`, kế thừa `[workspace.lints]` từ root `Cargo.toml`).
- **Dependencies:**
  - `shared-contract` (workspace path)
  - `tokio` `1.x` (`rt-multi-thread`, `time`, `sync`, `process`, `macros`)
  - `reqwest` `0.12` (`json`, `rustls-tls`, không dùng `default-features` để tránh OpenSSL)
  - `serde` `1.x`, `serde_json` `1.x`
  - `async-trait` `0.1`
  - `thiserror` `2.x`
  - `tracing` `0.1`
  - `metrics` `0.24`
  - `chrono` `0.4`, `uuid` `1.x`
- **Dev Dependencies:** `wiremock` `0.6` (mock HTTP server thật cho OpenAI-compatible tests).

## Commands

```powershell
# Kiểm tra format, lint và chạy unit/integration tests riêng của agent-harness
cargo fmt --all -- --check
cargo clippy -p agent-harness --all-targets -- -D warnings
cargo test -p agent-harness

# Chạy qua WSL Docker nếu chưa cài Windows 11 SDK local
wsl docker run --rm -v /mnt/c/Users/khang/OneDrive/Desktop/vergil:/workspace `
  -v vergil-cargo-registry:/usr/local/cargo/registry `
  -v vergil-cargo-target:/tmp/target -e CARGO_TARGET_DIR=/tmp/target `
  -w /workspace rust:1-bookworm bash -c "cargo clippy -p agent-harness --all-targets -- -D warnings && cargo test -p agent-harness"
```

## Project Structure

```text
crates/agent-harness/
├── Cargo.toml
├── src/
│   ├── lib.rs                 # Public exports & module wiring
│   ├── config.rs              # HarnessConfig, ProviderKind, TimeBudgets, RetryPolicy
│   ├── error.rs               # HarnessError (Timeout, InvalidJson, RateLimited, ProviderError, ...)
│   ├── provider/
│   │   ├── mod.rs             # Trait LlmProvider, LlmRequest, LlmImage, LlmResponse
│   │   ├── openai_compat.rs   # OpenAiCompatibleProvider (reqwest + json_object/json_schema + vision)
│   │   └── cli_harness.rs     # CliHarnessProvider (allowlisted claude/codex/antigravity adapter)
│   ├── guardrails.rs          # Prompt-injection delimiter wrapper, PII scrub, token/char caps, JSON extractor
│   ├── agent.rs               # Trait ScamAgent, AgentContext, ExplainerInput, ExplainerOutput
│   ├── fusion.rs              # Rule + AI risk fusion, ThresholdProvider trait, DefaultThresholds
│   └── orchestrator.rs        # Parallel tokio::JoinSet runner (< 3600ms), fallback explainer, RED metrics
└── tests/
    ├── openai_compat_tests.rs # Wiremock tests: JSON enforcement, retries, 429/5xx, timeout
    ├── cli_harness_tests.rs   # Safe process execution, allowlist rejection, timeout kill
    ├── orchestrator_tests.rs  # Parallel < 4s latency proof, partial timeout degradation, fusion
    └── guardrails_tests.rs    # Prompt injection framing, PII scrubbing, malformed JSON recovery
```

## Architecture & Interfaces

### 1. Core Traits (`LlmProvider` & `ScamAgent`)

- `LlmProvider::complete_json(&self, req: LlmRequest) -> Result<LlmRawJson, HarnessError>`:
  - Nhận `system_prompt`, `user_prompt` (đã qua `guardrails::wrap_untrusted`), tùy chọn `images: Vec<LlmImage>`, `json_schema: Option<serde_json::Value>`, `max_tokens`, `timeout: Duration`.
  - Trả về JSON đã được parse sơ bộ hoặc lỗi có phân loại (`Retryable` vs `Fatal`).
- `ScamAgent::analyze(&self, ctx: &AgentContext) -> Result<AgentFinding, HarnessError>`:
  - Mỗi specialist agent tự gắn `AgentKind` (`DOMAIN`, `CONTENT_CHAT`, `FORM_VISUAL`) và tự quyết định có chạy cho `ScanInput` hiện tại hay trả về kết quả `score: 0, confidence: 0.0` (nhanh `< 1ms`) khi không áp dụng.
- `ThresholdProvider`:
  - `fn thresholds_for(&self, channel: ScanChannel) -> RiskThresholds` (mặc định: `MEDIUM >= 35`, `HIGH >= 65`, `CRITICAL >= 85`). Cho phép `feedback-intel` cắm vào mà không gây phụ thuộc vòng.

### 2. Ngân sách thời gian & Chạy song song (`US-20`)

```text
Request arrives (T = 0ms)
  ├── [T = 0..2200ms] Specialist phase (parallel JoinSet, concurrency bounded by Semaphore)
  │     ├── DomainAgent       (budget: 2000ms)
  │     ├── ContentChatAgent  (budget: 2200ms)
  │     └── FormVisualAgent   (budget: 2200ms)
  ├── [T <= 2250ms] Deterministic Rule + AI Risk Fusion (US-23)
  └── [T <= 3500ms] ExplainerAgent (budget: min(1200ms, remaining_budget))
        └── On timeout/error/unconfigured: propagate HarnessError honestly (503/504)
Total guaranteed response <= 3600ms (< 4000ms SLA)
```

### 3. Guardrails, Retry & Rate-Limit (`US-21`)

- **Strict JSON Enforcement:**
  - Ưu tiên `response_format` JSON mode của OpenAI-compatible; trích khối JSON hợp lệ (loại bỏ markdown code fence nếu provider trả kèm), validate lại bằng `serde::Deserialize` + kiểm tra ràng buộc nghiệp vụ (`score <= 100`, `0.0 <= confidence <= 1.0`).
  - Nếu JSON lỗi hoặc provider trả `429`/`502`/`503`/`504`: retry tối đa `1` lần với backoff ngắn (`150ms`), **chỉ khi thời gian còn lại trong deadline `>= 800ms`**.
- **Prompt-Injection & Privacy Guardrails (OWASP LLM01 / LLM02 / LLM05 / LLM10):**
  - Mọi dữ liệu không tin cậy (URL, tiêu đề trang, HTML snippet, đoạn chat, văn bản PDF) đều đi qua `shared_contract::redact_sensitive_text` để che OTP/số thẻ/bearer token trước khi gửi ra provider bên ngoài.
  - Nội dung untrusted được bọc trong thẻ XML tường minh `<untrusted_data>...</untrusted_data>` (đã escape thẻ đóng bên trong) kèm chỉ thị hệ thống coi toàn bộ nội dung bên trong là dữ liệu phân tích, tuyệt đối không làm theo lệnh nằm trong văn bản.
  - Giới hạn độ dài prompt theo ký tự (`MAX_PROMPT_CHARS = 12_000`) để khống chế chi phí và độ trễ.
- **CLI Harness Safety (`CliHarnessProvider`):**
  - Chỉ cho phép danh sách binary hợp lệ trong allowlist (`claude`, `codex`, `antigravity`, `agy`), tự dò qua `env -> PATH -> thư mục chuẩn của OS` (trên Windows chỉ chạy `.exe` gốc).
  - Truyền tham số qua `Command::args([...])`, cấm tuyệt đối gọi `cmd /C` hay `sh -c`; cô lập thư mục tạm rỗng + RAII xóa file tạm `-o`; bóc JSON envelope cho `agy` (`response`) và `claude` (`result`).
  - Bật `kill_on_drop(true)` để tiêu diệt tiến trình con ngay khi timeout; `BudgetProvider` giữ SLA `< 4s` cho `OPENAI_COMPATIBLE` và dùng `CliTimeBudgets` (`20s/20s/42s`) khi chạy `CLI_*`.
- **Observability:**
  - Xuất Prometheus metrics với bounded labels: `vergil_agent_calls_total{agent,provider,outcome}`, `vergil_agent_duration_seconds{agent,provider}`, `vergil_llm_retries_total{provider,reason}`.
  - Không log prompt thô hoặc ảnh base64; chỉ log `request_id`, `agent`, `provider`, `latency_ms`, `score`, `timed_out`, `error_kind`.

### 4. Runtime Provider & External Harness Connection Management (BYOK)
- Backend cung cấp API quản lý kết nối AI & Agent Harness (không yêu cầu khởi động lại server, không bao giờ trả `apiKey` thô ra response hoặc log):
  - `GET /api/v1/providers` (`?refresh=true` để probe live): Trả `ProviderSettingsResponse` gồm `defaultProvider`, `agentOverrides`, `openaiCompat` đã che khóa (`hasApiKey`, `apiKeyHint`), `cliHarnesses` (`agy`, `codex`, `claude` kèm `authStatus`, `accountLabel`, `selectedModel`, `availableModels`), và cấu hình **Laya System 1**.
  - `PUT /api/v1/providers`: Cập nhật cấu hình `OpenAI-compatible`, `cliModels`, đổi `defaultProvider` / `agentOverrides`, hoặc cấu hình **Laya System 1**, hot-swap nguyên tử và lưu phần không chứa bí mật xuống `%LOCALAPPDATA%\vergil\provider-settings.json` (Windows) / `$XDG_CONFIG_HOME/vergil/provider-settings.json` (Unix).
  - `POST /api/v1/providers/cli/connect` & `POST /api/v1/providers/cli/login`: Kết nối 1-click CLI đã đăng nhập hoặc mở luồng OAuth gốc của CLI (detached, không qua shell).
  - `POST /api/v1/providers/test`: Kiểm tra kết nối trực tiếp tới provider đang chọn (`OPENAI_COMPATIBLE` `6s` timeout, `CLI_*` `20s` timeout) và trả `TestProviderResponse { ok, provider, model, latencyMs, message }`.
- Kiểm soát truy cập: bảo vệ bởi cờ `PROVIDER_ADMIN_ENABLED` (mặc định `true` cho local/desktop, tắt hoặc kết hợp `AUTH_MODE=api_key` trên public deployment).

### 5. Lớp lọc System 1 trước khi gọi Multi-Agent (`LayaSystemOneClient` — `POST /api/v1/triage`)
- Mục tiêu: Khi Desktop Watcher phát hiện người dùng mở tab trình duyệt mới theo thời gian thực, **không phải trang web nào cũng được đẩy qua 4 AI Agents nặng**. Tầng lọc 2 bước quyết định `shouldScan: bool` trong `< 150ms`:
  1. **Tầng lọc tất định tức thì (`LOCAL_GATE` / `COMMUNITY_LIST`, `< 1ms`):**
     - Bỏ qua URL nội bộ (`chrome://`, `edge://`, `about:`, `localhost`, IP mạng LAN riêng) → `SKIP_INTERNAL`.
     - Chặn/quét ngay domain khớp danh sách đen cộng đồng (`US-22`) → `SCAN_COMMUNITY_BLACKLIST`.
     - Bỏ qua domain chính thức đã xác thực hoặc danh sách trắng cộng đồng (`US-22`) → `SKIP_OFFICIAL_WHITELIST` / `SKIP_COMMUNITY_WHITELIST`.
     - Quét ngay tên miền giả mạo (`detect_lookalike`), IP công khai trực tiếp, hoặc `http://` không mã hóa → `SCAN_LOOKALIKE`.
  2. **Mô hình quyết định cục bộ System 1 mã nguồn mở (`LAYA_SYSTEM_ONE` — nhúng trực tiếp bằng `laya-rs2` trên `candle`):**
     - **Chế độ mặc định (`LOCAL_EMBEDDED`):** Nhúng trực tiếp engine Rust `laya-rs2` (`candle`) trong tiến trình `backend-server` — **không cần chạy server phụ, không cần API key, không gửi dữ liệu duyệt web ra ngoài**. Lần đầu tự tải checkpoint `convaiinnovations/laya-multilingual` (mmBERT-base 322M tham số, hỗ trợ tiếng Việt) từ Hugging Face về thư mục cache cục bộ (`%LOCALAPPDATA%\vergil\models\laya-multilingual` trên Windows hoặc `$XDG_CACHE_HOME/vergil/models/...`), chạy suy luận trên `spawn_blocking` để không chặn Tokio reactor.
     - **Chế độ mở rộng (`REMOTE_HTTP`):** Tùy chọn gọi giao thức chuẩn `POST {baseUrl}/v1/systemone` khi muốn trỏ sang cụm GPU Laya riêng.
     - Đánh giá `state` (`url`, `host`, `title`, `browser`) cùng 2 câu hỏi có kiểu chặt: `needs_scam_scan` (`type: "noul"` → xác suất `0.0..=1.0`) và `site_category` (`type: "choice"` → `benign_routine` | `sensitive_transaction` | `suspicious_unknown`).
     - Nếu `noul < threshold` và `choice == "benign_routine"` → `SKIP_LAYA_BENIGN` (`shouldScan = false`). Ngược lại → `SCAN_LAYA_SUSPICIOUS` (`shouldScan = true`).
     - Khi Laya được bật (`enabled = true`) nhưng nạp model hoặc suy luận lỗi → trả lỗi `503 SERVICE_UNAVAILABLE` trung thực, không tự bịa kết quả giả.
- `ThreatLookup` trait trong `agent-harness` cho phép `feedback-intel` cấp tra cứu danh sách đen/trắng cộng đồng vào cả tầng lọc `triage`, `DomainAgent` và `RiskFusionPolicy` mà không tạo phụ thuộc vòng.

## Code Style

```rust
#![forbid(unsafe_code)]

use async_trait::async_trait;
use shared_contract::{AgentFinding, AgentKind, ScanRequest};
use std::time::Duration;

pub struct AgentContext<'a> {
    pub request: &'a ScanRequest,
    pub sanitized_preview: &'a str,
    pub deadline_remaining: Duration,
}

#[async_trait]
pub trait ScamAgent: Send + Sync {
    fn kind(&self) -> AgentKind;
    async fn analyze(&self, ctx: &AgentContext<'_>) -> Result<AgentFinding, crate::HarnessError>;
}
```

Tuân thủ `[workspace.lints]`: cấm `unsafe`, `unwrap`, `expect`, `panic`, `dbg!`; mọi lỗi đi qua `HarnessError`.

## Testing Strategy

- **Unit tests (`guardrails_tests.rs`, `fusion.rs`):**
  - Escape thẻ đóng `</untrusted_data>` trong payload tấn công prompt injection.
  - Verify PII/OTP/card bị che sạch trước khi tạo `LlmRequest`.
  - Trích JSON hợp lệ kể cả khi model trả kèm ```json ... ``` fence, và từ chối JSON thiếu trường hoặc `score > 100`.
  - Rule + AI fusion: kiểm thử trường hợp whitelist override, double-extension `.pdf.exe`, và điểm ngưỡng `LOW`/`MEDIUM`/`HIGH`/`CRITICAL`.
- **Wiremock HTTP tests (`openai_compat_tests.rs`):**
  - Thành công ngay lần đầu; retry 1 lần thành công sau lỗi `503` hoặc JSON hỏng; không retry khi đã sát deadline; không retry lỗi `401`/`400`.
- **CLI adapter tests (`cli_harness_tests.rs`):**
  - Từ chối binary không nằm trong allowlist; kill tiến trình treo khi quá timeout; đọc đúng JSON từ stdout của mock CLI script.
- **Orchestrator latency tests (`orchestrator_tests.rs`):**
  - 3 fake specialist agents mỗi agent mất `800ms` chạy song song phải hoàn tất tổng `< 1500ms` (chứng minh chạy song song thật, không tuần tự `2400ms`).
  - 1 agent treo `5000ms` bị cắt tại `2200ms` (`timedOut: true`), pipeline vẫn trả `ScanReport` hoàn chỉnh `< 3600ms`.
  - Explainer lỗi/timeout trả `Err(HarnessError)` rõ ràng thay vì tự sinh fallback giả.

## Boundaries

- **Always:** Chạy toàn bộ specialist agents song song với deadline cứng `< 3600ms`, che PII trước khi gọi LLM, validate mọi output LLM bằng schema trước khi dùng.
- **Ask first:** Thay đổi ngưỡng mặc định `RiskLevel`, thêm provider SDK nặng mới, hoặc nới rộng allowlist của `CliHarnessProvider`.
- **Never:** Gọi shell (`sh -c`, `cmd /C`) để chạy CLI harness; gửi API key hoặc raw OTP/số thẻ vào prompt/log; để một agent treo kéo sập cả pipeline.

## Success Criteria

1. `OpenAiCompatibleProvider` gửi đúng payload text/vision tới mọi endpoint chuẩn OpenAI-compatible (cấu hình hoàn toàn qua env) và pass 100% wiremock tests.
2. `CliHarnessProvider` hỗ trợ `claude`, `codex`, `antigravity` an toàn không shell injection và tự kill khi timeout.
3. `Orchestrator` chạy song song 3 specialist agents + Explainer hoàn tất `< 4000ms` ngay cả khi 1 specialist agent treo, và trả lỗi `HarnessError` rõ ràng nếu `Explainer` lỗi/timeout/chưa cấu hình.
4. `cargo clippy -p agent-harness --all-targets -- -D warnings` và `cargo test -p agent-harness` pass 100% với 0 warning.

## Out of Scope (Deferred)

- Prompt nghiệp vụ cụ thể của 4 agent (Domain, Content/Chat, Form/Visual, Explainer): thuộc `SPEC-scam-detectors.md`.
- Lưu lịch sử/ngưỡng vào PostgreSQL: thuộc `SPEC-feedback-intel.md`.
- Streaming SSE từng token ra UI: để V2 (V1 trả JSON hoàn chỉnh `< 4s` để Desktop kích hoạt Overlay tức thì).

## Resolved Decisions

1. Hỗ trợ cả cấu hình `defaultProvider` (`OPENAI_COMPATIBLE`, `CLI_CLAUDE`, `CLI_CODEX`, `CLI_ANTIGRAVITY`) lẫn `agentOverrides` theo từng `AgentKind` qua `GET/PUT /api/v1/providers` và `POST /api/v1/providers/test`.
