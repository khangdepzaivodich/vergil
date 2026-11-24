# Implementation Plan: One-Click Local CLI Provider Connect (AGY, Codex, Claude)

Source spec: [spec/SPEC-one-click-cli-connect.md](../spec/SPEC-one-click-cli-connect.md) (`Status: implemented`)

## Overview

Nâng cấp toàn diện tầng kết nối CLI AI (`agy`, `codex`, `claude`) theo chuẩn production-grade từ contract (`shared-contract` + `@vergil/contracts`), runtime harness (`agent-harness`), HTTP server (`backend-server` + `scam-detectors` + timeout desktop), tới giao diện 1-click Light Theme (`ProviderSettingsView.tsx`), đồng thời giữ nguyên 100% SLA `< 4s` cho `OPENAI_COMPATIBLE` và không ghi đè plan bảo vệ desktop trong `tasks/plan.md`.

## Architecture Decisions

- **Allowlist mở rộng có kiểm soát:** Cho phép `["claude", "codex", "antigravity", "agy"]`; ưu tiên binary `.exe` thật trên Windows, dò theo thứ tự `env -> PATH -> standard OS install paths`, tuyệt đối không gọi shell.
- **Probe song song + cache ngắn trong RAM:** `probe_cli_harnesses()` chạy song song 3 CLI với timeout cứng `3s`/`kill_on_drop(true)`, cache `30s` và cho phép làm mới tức thì qua `?refresh=true` hoặc sau mỗi lệnh `connect`/`login`.
- **Dynamic `BudgetProvider` cho `Orchestrator`:** Thay vì đóng cứng `TimeBudgets` lúc khởi động, `Orchestrator` hỏi `BudgetProvider` (mặc định dùng `ProviderManager`) tại mỗi lượt `analyze()`: nếu tất cả agent dùng `OPENAI_COMPATIBLE` thì giữ đúng `3600ms` SLA; nếu có agent dùng `CLI_*` thì chuyển sang `CliTimeBudgets` (`18s / 15s / 35s`).
- **Bền vững nguyên tử không lưu bí mật:** Lưu `ProviderSettingsStore` (`version: 1`) xuống `%LOCALAPPDATA%\vergil\provider-settings.json` qua ghi file tạm `.tmp` rồi `rename`; bỏ qua hoàn toàn `apiKey` và tự fallback sạch về env defaults nếu file hỏng.
- **Không phá vỡ timeout đầu cuối:** Nâng `ServerConfig::default().request_timeout_secs` lên `45s`, `HttpVergilClient` timeout riêng theo hành động (`25s` cho connect/test, `40s` cho scan), và Desktop watcher `call_backend_scan` `40s` trong khi vẫn giữ `triage` ở `8s`.

## Task List

*(Chi tiết Acceptance Criteria, Verification, Dependencies và Files xem tại [tasks/todo-one-click-cli-connect.md](./todo-one-click-cli-connect.md).)*

### Phase 1: Contracts & Core CLI Harness
- [x] Task 1: Extend Rust & TypeScript contracts for CLI auth/model probe and 1-click connect/login
- [x] Task 2: Implement CLI auto-discovery, live probe, real `agy`/`codex`/`claude` invocation, dynamic CLI budgets, and atomic local persistence in `agent-harness`

### Checkpoint 1: After Tasks 1–2
- [x] `cargo clippy -p shared-contract -p agent-harness --all-targets -- -D warnings` và `cargo test -p shared-contract -p agent-harness` pass 100%
- [x] `pnpm --filter @vergil/contracts run typecheck` và `pnpm --filter @vergil/contracts run test` pass 100%

### Phase 2: Backend Routes, Orchestrator Wiring & 1-Click UI
- [x] Task 3: Wire `/api/v1/providers?refresh=true`, `/api/v1/providers/cli/connect`, `/api/v1/providers/cli/login`, dynamic budgets, and end-to-end timeouts
- [x] Task 4: Upgrade `ProviderSettingsView.tsx` to 1-click connect / OAuth login polling / inline model picker cards

### Checkpoint 2: After Tasks 3–4
- [x] Full Rust workspace + Tauri desktop + JS/TS lint/typecheck/test/build/audit pass 100%

### Phase 3: Live Windows Verification & Spec Closure
- [x] Task 5: Run real E2E against live `agy.exe` & `codex.exe` on Windows, verify restart persistence, and fold delta spec into living specs

## Risks and Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| `agy` đọc thư mục workspace hiện tại kéo hàng chục nghìn token ngữ cảnh | High | Luôn tạo thư mục tạm rỗng làm `current_dir` khi gọi `agy` và dọn sạch bằng RAII guard |
| `codex` nạp `~/.codex/config.toml` chứa MCP server chết khiến `exec` thoát lỗi | High | Truyền `--ignore-user-config --skip-git-repo-check --ephemeral -s read-only -o <tmp_file>` |
| File tạm `-o` hoặc thư mục tạm bị rò rỉ khi timeout/panic | Med | Dùng RAII `Drop` guard cho cả thư mục tạm lẫn file tạm |
| `OPENAI_COMPATIBLE` vô tình bị nới timeout khi thêm CLI budget | High | `BudgetProvider` kiểm tra provider thực tế tại runtime; unit test chứng minh `OPENAI_COMPATIBLE` vẫn bị cắt đúng `< 4000ms` |
| File `provider-settings.json` vô tình lưu `apiKey` | High | Struct `PersistedProviderSettings` không chứa trường `api_key` ở mức kiểu dữ liệu; unit test kiểm chứng nội dung JSON không chứa key |
