# Tasks: One-Click Local CLI Provider Connect (AGY, Codex, Claude)

> Plan nguồn: [tasks/plan-one-click-cli-connect.md](./plan-one-click-cli-connect.md) · Spec: [spec/SPEC-one-click-cli-connect.md](../spec/SPEC-one-click-cli-connect.md) · Trạng thái: **COMPLETED & VERIFIED**

---

## Task 1: Extend Rust & TypeScript contracts for CLI auth/model probe and 1-click connect/login

**Description:** Mở rộng DTO trong `shared-contract` và Zod schemas + HTTP/Tauri client trong `packages/contracts` để hỗ trợ `CliAuthStatus`, thông tin auth/model trong `CliHarnessStatus`, `cliModels` trong `UpdateProviderSettingsRequest`, `ConnectCliProviderRequest/Response`, `CliLoginRequest/Response`, tham số `?refresh=true`, và timeout phù hợp cho các lời gọi CLI dài hơn HTTP.

**Acceptance criteria:**
- [x] `CliHarnessStatus` có thêm `authStatus`, `accountLabel`, `selectedModel`, `availableModels`, `statusMessage` với default tương thích ngược.
- [x] `shared-contract` và `@vergil/contracts` khớp 100% camelCase/enum cho `ConnectCliProvider*`, `CliLogin*`, và `cliModels`.
- [x] `HttpVergilClient` và `TauriVergilClient` hỗ trợ `getProviderSettings({ refresh })`, `connectCliProvider(...)`, `startCliLogin(...)` với per-call timeout (`25s` test/connect, `40s` scan).

**Verification:**
- [x] `cargo test -p shared-contract`
- [x] `pnpm --filter @vergil/contracts run typecheck && pnpm --filter @vergil/contracts run test`

**Dependencies:** None

**Files likely touched:**
- `crates/shared-contract/src/provider_config.rs`
- `crates/shared-contract/src/lib.rs`
- `packages/contracts/src/schemas.ts`
- `packages/contracts/src/client.ts`
- `packages/contracts/src/schemas.test.ts`

**Estimated scope:** Medium (5 files)

---

## Task 2: Implement CLI discovery, live probe, real `agy`/`codex`/`claude` invocation, dynamic budgets & persistence

**Description:** Nâng cấp `crates/agent-harness`: mở rộng allowlist thêm `"agy"`, dò binary trên `env -> PATH -> standard OS dirs`, viết lại `CliHarnessProvider` chạy đúng cờ cho `agy` (temp dir rỗng + `-p=<prompt>` + bóc JSON envelope `response`), `codex` (`--ignore-user-config --skip-git-repo-check --ephemeral -s read-only -o <raii_file>`), và `claude` (`--print --output-format json` + bóc `result`), thêm probe song song `<= 3s` có cache, `connect_cli`/`start_cli_login`, `BudgetProvider` tách SLA HTTP `< 4s` vs CLI `35s`, và lưu bền vững nguyên tử xuống `provider-settings.json` (không chứa bí mật).

**Acceptance criteria:**
- [x] Allowlist chấp nhận `agy` và vẫn chặn `sh`/`cmd.exe`/`powershell`/shell metacharacters.
- [x] Unit tests chứng minh bóc đúng JSON envelope của `agy` (`{"status":"SUCCESS","response":"..."}`) và `claude` (`{"result":"..."}`), đọc đúng output file của `codex`, và RAII guard xóa file tạm.
- [x] Unit tests chứng minh `provider-settings.json` lưu/nạp lại đúng `defaultProvider`/`cliModels`/`layaTriage`, phục hồi sạch khi JSON hỏng, và tuyệt đối không ghi `apiKey`.
- [x] `Orchestrator` giữ đúng `< 4s` khi dùng `OPENAI_COMPATIBLE` và tự nới sang CLI budgets khi provider là `CLI_*`.

**Verification:**
- [x] `cargo clippy -p agent-harness --all-targets -- -D warnings`
- [x] `cargo test -p agent-harness`

**Dependencies:** Task 1

**Files likely touched:**
- `crates/agent-harness/src/config.rs`
- `crates/agent-harness/src/provider/cli_harness.rs`
- `crates/agent-harness/src/provider/manager.rs`
- `crates/agent-harness/src/provider/registry.rs`
- `crates/agent-harness/src/orchestrator.rs`

**Estimated scope:** Medium (5 files + tests)

---

## Checkpoint 1: After Tasks 1–2
- [x] `shared-contract`, `agent-harness`, và `@vergil/contracts` clippy/typecheck/tests pass 100%

---

## Task 3: Wire backend routes, startup persistence loading, dynamic budgets & desktop timeouts

**Description:** Thêm endpoint `POST /api/v1/providers/cli/connect`, `POST /api/v1/providers/cli/login` và query `?refresh=true` trên `GET /api/v1/providers` trong `backend-server`; nạp cấu hình cục bộ bền vững khi `AppState` khởi động; nối `BudgetProvider` từ `ProviderManager` vào `Orchestrator` trong `scam-detectors`; cập nhật timeout HTTP tổng ở `backend-server` (`45s`) và desktop watcher (`40s` scan / `8s` triage).

**Acceptance criteria:**
- [x] `GET /api/v1/providers?refresh=true`, `POST /api/v1/providers/cli/connect`, `POST /api/v1/providers/cli/login` hoạt động và tôn trọng `provider_admin_enabled`.
- [x] Integration tests trong `backend-server` kiểm chứng các endpoint mới (gồm từ chối `401` khi tắt `provider_admin_enabled`).
- [x] Desktop `browser_watcher` dùng `40s` timeout cho `/api/v1/scans` và `8s` cho `/api/v1/triage`.

**Verification:**
- [x] `cargo clippy --workspace --all-targets -- -D warnings`
- [x] `cargo test --workspace`
- [x] `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings && cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml`

**Dependencies:** Task 2

**Files likely touched:**
- `crates/scam-detectors/src/lib.rs`
- `crates/backend-server/src/routes.rs`
- `crates/backend-server/src/state.rs`
- `crates/backend-server/src/config.rs`
- `apps/desktop/src-tauri/src/browser_watcher.rs`

**Estimated scope:** Medium (5 files)

---

## Task 4: Upgrade `ProviderSettingsView.tsx` to 1-click connect, OAuth login polling & model picker

**Description:** Thiết kế lại khu **Provider phân tích** trong `ProviderSettingsView.tsx` theo phong cách Multica/Mausbot tối giản (Light Theme): mỗi CLI (`Antigravity`, `Codex`, `Claude`) là 1 thẻ có trạng thái thật, nút 1-click **Kết nối** / **Đăng nhập** (tự poll `2s` tối đa `90s` rồi tự nối) / **Quét lại**, chọn model nhanh ngay trên thẻ đang dùng, nút **Kiểm tra**, và gập gọn form OpenAI-Compatible khi không chọn OpenAI-Compatible.

**Acceptance criteria:**
- [x] Bấm **Kết nối** gọi thẳng `connectCliProvider` và cập nhật UI sang `Đang dùng` ngay trong 1 lần bấm.
- [x] Bấm **Đăng nhập** gọi `startCliLogin`, hiện trạng thái chờ đăng nhập trình duyệt, tự poll `?refresh=true` và tự kết nối khi `AUTHENTICATED`, dọn sạch timer khi unmount.
- [x] Đổi model CLI trên thẻ đang dùng lưu ngay lập tức.
- [x] Lint, typecheck, unit tests (`@vergil/contracts` + `@vergil/web`), và production web build pass 100%.

**Verification:**
- [x] `pnpm run lint && pnpm run typecheck && pnpm run test:coverage && pnpm run build:web`

**Dependencies:** Task 3

**Files likely touched:**
- `apps/web/src/views/ProviderSettingsView.tsx`

**Estimated scope:** Small (1–2 files)

---

## Checkpoint 2: After Tasks 3–4
- [x] Toàn bộ gates Rust, Tauri Desktop, và JS/TS pass 100%

---

## Task 5: Live Windows E2E proof (`agy` & `codex`), restart persistence check & spec closure

**Description:** Chạy `backend-server` thật trên Windows, xác minh trực tiếp end-to-end với `agy.exe` và `codex.exe` thật (probe -> 1-click connect -> test connection -> restart persistence -> real `POST /api/v1/scans`), xác nhận `provider-settings.json` sạch bí mật, rồi cập nhật `Status: implemented` cho `SPEC-one-click-cli-connect.md`, `SPEC-agent-harness.md`, và `spec/capability-map.md`.

**Acceptance criteria:**
- [x] Live E2E pass 100% với `agy.exe` (connect + test + real scan `ScanReport`) và `codex.exe` (connect + test).
- [x] Khởi động lại `backend-server` giữ nguyên provider & model đã chọn; `provider-settings.json` không chứa `apiKey`.
- [x] `SPEC-one-click-cli-connect.md` đánh dấu `Status: implemented` và đồng bộ `spec/capability-map.md` + `spec/SPEC-agent-harness.md`.

**Verification:**
- [x] Full gate run + live E2E log proof.

**Dependencies:** Task 4

**Files likely touched:**
- `spec/SPEC-one-click-cli-connect.md`
- `spec/SPEC-agent-harness.md`
- `spec/capability-map.md`
- `tasks/todo-one-click-cli-connect.md`

**Estimated scope:** Small (4 doc files)
