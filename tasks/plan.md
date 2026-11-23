# Implementation Plan: agent-harness — V1

Source spec: [spec/SPEC-agent-harness.md](../spec/SPEC-agent-harness.md)

## Overview

Triển khai lõi điều phối Multi-Agent (`crates/agent-harness`) đạt chuẩn production: tầng cấu hình & guardrails chống prompt injection / che PII, trait `LlmProvider` hỗ trợ cả `OpenAiCompatibleProvider` (HTTP `< 4s`, JSON mode, Vision, semaphore, circuit breaker, bounded retry) lẫn `CliHarnessProvider` (allowlisted subprocess adapter cho `claude`, `codex`, `antigravity`), cơ chế `ProviderRegistry` hỗ trợ mặc định toàn cục + override từng agent, bộ hợp nhất Rule + AI (`RiskFusionPolicy` + `ThresholdProvider`), và `Orchestrator` chạy song song `< 3600ms` kèm deterministic Vietnamese fallback explainer.

## Architecture Decisions

- **Global + Per-Agent Provider Resolution:** `LLM_PROVIDER` đặt mặc định toàn cục (`openai_compatible` | `cli_claude` | `cli_codex` | `cli_antigravity`), cho phép ghi đè từng agent qua `LLM_PROVIDER_DOMAIN`, `LLM_PROVIDER_CONTENT_CHAT`, `LLM_PROVIDER_FORM_VISUAL`, `LLM_PROVIDER_EXPLAINER`.
- **No-dilution Risk Fusion (`US-23`):** Các agent không áp dụng (`confidence == 0.0` hoặc `timed_out`) không kéo tụt điểm của agent phát hiện rủi ro thực sự; hard-floor rules bảo vệ tuyệt đối các ca nghiêm trọng (`.pdf.exe`, `AnyDesk` + ngân hàng, `lookalike` + OTP).
- **Resilience under `< 4s` SLA (`US-20`):** Ngân sách tổng `3600ms` (specialist `2200ms`, explainer `1200ms`), retry tối đa `1` lần chỉ khi còn `>= 800ms` và chỉ cho lỗi transient; circuit breaker ngắt nhanh sau `5` lỗi 5xx/network liên tiếp trong `15s`.
- **Safe CLI Execution:** `CliHarnessProvider` dùng `tokio::process::Command` với mảng tham số + `stdin` + `kill_on_drop(true)` + allowlist tên binary, cấm tuyệt đối shell interpolation.

## Task List

### Phase 1: Config, Error & Guardrails (TDD)
- [x] Task 1: Workspace deps + `config.rs`, `error.rs`, `guardrails.rs` + `guardrails_tests.rs`

### Phase 2: Pluggable LLM & CLI Harness Providers (TDD)
- [x] Task 2: `provider/{mod,openai_compat,cli_harness,registry}.rs` + `openai_compat_tests.rs` & `cli_harness_tests.rs`

### Checkpoint: Providers & Guardrails
- [x] `wiremock` HTTP tests và safe subprocess CLI tests pass 100%

### Phase 3: Agent Traits, Rule+AI Fusion & Parallel Orchestrator (TDD)
- [x] Task 3: `agent.rs`, `fusion.rs`, `orchestrator.rs` + `orchestrator_tests.rs` (chứng minh chạy song song `< 4s`, partial timeout degradation, fallback explainer tiếng Việt, rule+AI fusion)

### Checkpoint: Complete & Verified
- [x] `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` pass 100% với 0 warning
- [x] Cập nhật `spec/capability-map.md`, `tasks/todo.md`, `.env.example`, và commit nguyên tử trên `main`

## Risks and Mitigations

| Risk | Impact | Mitigation |
|------|--------|------------|
| Model trả JSON bọc markdown fence hoặc sai kiểu số | High | `extract_json_value` bóc tách an toàn + `serde` strict validation + 1 retry nếu còn ngân sách |
| CLI harness khởi chạy chậm vượt `< 4s` | Med | Mặc định production dùng `openai_compatible`; `CliHarnessProvider` có timeout cứng + `kill_on_drop(true)` |
| Một agent treo làm kẹt toàn bộ pipeline | High | Cắt timeout từng specialist riêng (`2200ms`), đánh dấu `timedOut: true`, vẫn tổng hợp và trả `ScanReport` `< 3600ms` |
