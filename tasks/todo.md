# Tasks: Khang Backend Complete (`scam-detectors`, `feedback-intel`, BYOK/Harness Connection)

- [x] Cập nhật spec (`SPEC-scam-detectors.md` bảo vệ riêng tư không phân tích `Chat.text`, `SPEC-agent-harness.md` bổ sung API quản lý Provider & External Harnesses)
- [x] Mở rộng `shared-contract` & `packages/contracts` (`ProviderSettingsResponse`, `UpdateProviderSettingsRequest`, `TestProviderResponse`, `mask_api_key_hint`, fixture `provider_settings.json`)
- [x] Triển khai `ProviderManager` hot-swap + auto-detect CLI harnesses (`claude`, `codex`, `antigravity`) trong `crates/agent-harness`
- [x] Triển khai `crates/scam-detectors` (`brands_vn`, `lookalike`, `domain_agent`, `content_agent` privacy-first, `form_visual_agent`, `explainer_agent`, `cloaking`)
- [x] Triển khai `crates/feedback-intel` (`IntelStore` PostgreSQL + in-memory fallback, atomic `Idempotency-Key`, `AdaptiveThresholdProvider`, anti-poisoning quorum) + `migrations/0002_adaptive_thresholds.sql`
- [x] Đấu nối toàn bộ endpoints live vào `crates/backend-server` và cập nhật integration tests
- [x] Nối IPC thật trong `apps/desktop/src-tauri/src/commands.rs` và bổ sung `ProviderHarnessPanel` + `QuickScanPanel` trong `apps/web`
- [x] Verify toàn bộ gates: Rust (`fmt`, `clippy -D warnings`, `test --workspace`, Tauri desktop `check`), JS/TS (`lint`, `typecheck`, `test:coverage`, `build:web`, `audit:js`), và PostgreSQL 16 migrations
