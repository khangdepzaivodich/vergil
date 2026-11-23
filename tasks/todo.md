# Tasks: agent-harness — V1

## Task 1: Config, Error types, and LLM Guardrails (TDD)
- [x] Thêm `async-trait`, `reqwest` vào root `Cargo.toml` và cấu hình `crates/agent-harness/Cargo.toml`
- [x] Triển khai `config.rs` (redacted `Debug`, global + per-agent provider config, budgets, retry policy) và `error.rs`
- [x] Triển khai `guardrails.rs` (PII scrub, `<untrusted_data>` framing + escape thẻ đóng, prompt cap, JSON extraction, `AgentFinding` bounds validation)
- [x] Unit tests trong `tests/guardrails_tests.rs` pass `5/5`

## Task 2: Pluggable Providers (`OpenAiCompatibleProvider`, `CliHarnessProvider`, `ProviderRegistry`) (TDD)
- [x] Triển khai `provider/mod.rs` (`LlmProvider`, `LlmRequest`, `LlmImage`, `LlmJsonResponse`)
- [x] Triển khai `provider/openai_compat.rs` (text + vision multimodal, JSON mode, semaphore, circuit breaker, bounded retry trong deadline, Prometheus metrics)
- [x] Triển khai `provider/cli_harness.rs` (allowlisted `claude`/`codex`/`antigravity`, no shell, stdin prompt, timeout + `kill_on_drop`)
- [x] Triển khai `provider/registry.rs` (default + per-agent override)
- [x] Integration tests (`tests/openai_compat_tests.rs` `3/3`, `tests/cli_harness_tests.rs` `2/2`) pass 100%

## Task 3: Agent Traits, Rule+AI Fusion & Parallel Orchestrator (TDD)
- [x] Triển khai `agent.rs` (`ScamAgent`, `ExplainerAgent`, `AgentContext`, `ExplainerInput`, `ExplainerOutput`)
- [x] Triển khai `fusion.rs` (`ThresholdProvider`, `RiskThresholds`, `RiskFusionPolicy`: whitelist suppression, hard-floor rules, confidence-weighted blend)
- [x] Triển khai `orchestrator.rs` (parallel `JoinSet` `< 3600ms`, partial timeout degradation, deterministic Vietnamese fallback explainer, RED metrics)
- [x] Tests (`tests/orchestrator_tests.rs` `3/3`): chứng minh chạy song song thật, partial timeout degradation, fallback explainer, fusion edge cases

## Checkpoint: Complete & Verified
- [x] `cargo fmt --all -- --check` pass
- [x] `cargo clippy --workspace --all-targets -- -D warnings` pass (0 warning)
- [x] `cargo test --workspace` pass `27/27`
- [x] Cập nhật `spec/capability-map.md`, `.env.example`, và commit sạch lên `main`
