# Spec Delta: One-Click Local CLI Provider Connect (AGY, Codex, Claude)

Status: implemented

## Objective

Giúp người dùng kết nối các AI CLI đã cài sẵn trên máy (**Antigravity `agy`**, **Codex `codex`**, **Claude `claude`**) chỉ bằng **1 cú bấm** ngay trong màn hình Cài đặt AI (giống trải nghiệm Multica / Mausbot), không cần cấu hình biến môi trường thủ công, không cần điền API key, tự nhận diện đúng binary + trạng thái đăng nhập + danh sách model, hỗ trợ mở luồng đăng nhập OAuth gốc của CLI nếu chưa đăng nhập, và lưu cấu hình bền vững giữa các lần khởi động lại backend.

Delta spec này mở rộng [SPEC-agent-harness.md](./SPEC-agent-harness.md) và [SPEC-ui-web-demo.md](./SPEC-ui-web-demo.md).

## Current Behavior

Theo [SPEC-agent-harness.md](./SPEC-agent-harness.md) (§3–§4) và triển khai hiện tại (`crates/agent-harness`, `apps/web/src/views/ProviderSettingsView.tsx`):

1. **Bug tên binary & allowlist cho Antigravity:**
   - `CliHarnessConfig::default()` tìm `"antigravity"` trong khi CLI thực tế trên máy là `"agy"` (`%LOCALAPPDATA%\agy\bin\agy.exe`).
   - `DEFAULT_ALLOWED_BINARIES` chỉ chứa `["claude", "codex", "antigravity"]` (thiếu `"agy"`), khiến việc gọi `agy` bị chặn bởi `HarnessError::DisallowedCliBinary`.
2. **Bug cờ gọi CLI không tương thích với bản CLI thật:**
   - `CliHarnessKind::Antigravity` truyền `--print` không kèm giá trị và pipe stdin → `agy.exe` trả lỗi `EXIT=2` (`flag needs an argument: -print`), và khi bật `--output-format json`, stdout là JSON envelope (`{"status":"SUCCESS","response":"..."}`) cần bóc trường `response`.
   - `CliHarnessKind::Codex` chạy `codex exec -` nạp cả `~/.codex/config.toml` cá nhân (dễ kẹt MCP server ngoài/reasoning `high`), dễ fail ngoài git repo, không dùng `-o <file>` lấy câu trả lời cuối và không bật `--ephemeral`.
3. **Chỉ kiểm tra file tồn tại, không kiểm tra đăng nhập & không có 1-click connect:**
   - `GET /api/v1/providers` chỉ trả `isAvailable: bool` (tồn tại file trên `PATH`), không quét thư mục cài đặt chuẩn của OS, không kiểm tra trạng thái OAuth/đăng nhập (`agy models`, `codex login status`, `claude auth status`), không lấy danh sách model.
   - UI bắt buộc chọn radio → kéo xuống bấm **Lưu** → bấm **Kiểm tra AI**. Không có nút **Kết nối** / **Đăng nhập** 1-click trên từng thẻ provider.
4. **Không bền vững & xung đột timeout:**
   - `ProviderManager::update()` chỉ lưu trong RAM; khởi động lại `backend-server` sẽ quay lại provider mặc định ban đầu.
   - `test_connection` giới hạn `6s`, còn `Orchestrator` ép cứng `specialist = 2200ms` / `total = 3600ms`. Đo thực tế trên Windows: `agy` (`gemini-3.8-flash-low`) mất `~6–9s`, `codex exec --ignore-user-config` mất `~6.8s` → mọi lệnh test/quét qua CLI đều timeout.

## New Behavior

### 1. Auto-Discovery & Allowlist an toàn (`crates/agent-harness`)

- Mở rộng allowlist tường minh thành `["claude", "codex", "antigravity", "agy"]` (không chấp nhận binary ngoài danh sách, tuyệt đối không gọi shell `cmd /C` hay `sh -c`).
- Bộ dò `resolve_cli_binary(kind, configured_bin)` tìm theo thứ tự:
  1. Giá trị tường minh từ env (`CLI_HARNESS_*_BIN`) nếu hợp lệ trong allowlist và tồn tại trên đĩa.
  2. Tìm trong `PATH` (Windows ưu tiên `.exe` trước `.cmd`/`.bat`; `CLI_ANTIGRAVITY` thử `agy` trước rồi `antigravity`).
  3. Quét các đường dẫn cài đặt chuẩn của OS (trường hợp app GUI không kế thừa đủ `PATH`):
     - `CLI_ANTIGRAVITY`: `%LOCALAPPDATA%\agy\bin\agy.exe` (Windows), `~/.local/bin/agy` (Unix).
     - `CLI_CODEX`: `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin\codex.exe` (Windows), `/usr/local/bin/codex`, `~/.local/bin/codex` (Unix).
     - `CLI_CLAUDE`: `%LOCALAPPDATA%\Programs\claude\claude.exe`, `%USERPROFILE%\.local\bin\claude.exe`, `%APPDATA%\npm\claude.cmd` (Windows), `~/.local/bin/claude` (Unix).

### 2. Probe trạng thái thật (Installed + Auth + Models)

- Mở rộng `CliHarnessStatus` trong `shared-contract` và `packages/contracts` (tương thích ngược bằng `#[serde(default)]` / Zod `.default(...)`):
  - `authStatus`: `"AUTHENTICATED" | "NEEDS_LOGIN" | "NOT_INSTALLED" | "UNAVAILABLE"`
  - `accountLabel?: string` (vd `"Logged in using ChatGPT"`, `"Antigravity CLI"` — tuyệt đối không lộ token/email bí mật nếu không cần)
  - `selectedModel?: string` (model đang chọn cho CLI đó)
  - `availableModels: string[]` (danh sách model đọc từ CLI hoặc mặc định hợp lệ)
  - `statusMessage?: string` (lý do ngắn gọn nếu `NEEDS_LOGIN` hoặc `UNAVAILABLE`, vd binary lỗi OS)
- Thực thi probe song song với timeout ngắn (`<= 3s`/CLI, `kill_on_drop(true)`):
  - `CLI_ANTIGRAVITY`: chạy `agy models`. Exit 0 và có ít nhất 1 model → `AUTHENTICATED`, trích danh sách model (ưu tiên chọn mặc định `gemini-3.8-flash-low` nếu có).
  - `CLI_CODEX`: chạy `codex login status`. Exit 0 và chứa `"Logged in"` → `AUTHENTICATED` + lưu nhãn phương thức đăng nhập; exit lỗi / `"Not logged in"` → `NEEDS_LOGIN`.
  - `CLI_CLAUDE`: kiểm tra chạy binary (`claude auth status` / `claude --version`); nếu hỏng binary (vd lỗi OS platform) trả `UNAVAILABLE` kèm thông báo rõ.
- `GET /api/v1/providers` trả trạng thái probe có cache ngắn trong RAM (hoặc làm mới ngay khi có `?refresh=true` / sau khi gọi connect/login) để UI mở tức thì.

### 3. API 1-Click Connect & Native Login (`crates/backend-server`)

Bảo vệ bởi `PROVIDER_ADMIN_ENABLED` (giống `/api/v1/providers`):

- `POST /api/v1/providers/cli/connect` (`{ provider: ProviderKindDto, model?: string }`):
  1. Tự dò binary và probe auth thực tế cho `provider`.
  2. Nếu `AUTHENTICATED`: đặt `defaultProvider = provider`, cập nhật `selectedModel` (nếu có), tự động lưu cấu hình không nhạy cảm xuống file cục bộ, và trả `{ ok: true, authStatus: "AUTHENTICATED", settings: ProviderSettingsResponse, message }`.
  3. Nếu `NEEDS_LOGIN` / `NOT_INSTALLED` / `UNAVAILABLE`: không đổi provider hiện tại, trả `{ ok: false, authStatus, message }` trung thực.
- `POST /api/v1/providers/cli/login` (`{ provider: ProviderKindDto }`):
  - Khởi chạy lệnh đăng nhập gốc của CLI ở chế độ detached không qua shell (`codex login`, `claude auth login`; với `agy` trả hướng dẫn chạy `agy` login nếu CLI không có subcommand login riêng) để người dùng tự hoàn tất OAuth trên trình duyệt thật của mình.
  - Trả `{ started: true, provider, message }` ngay; UI tự poll `GET /api/v1/providers?refresh=true` mỗi `2s` (tối đa `90s`) và tự kích hoạt kết nối khi `authStatus` chuyển sang `AUTHENTICATED`.
- Cập nhật `PUT /api/v1/providers` cho phép đổi `cliModels` (map `ProviderKindDto -> model`) song song với các trường hiện có.

### 4. Gọi CLI Non-Interactive ổn định & bóc JSON Envelope (`crates/agent-harness`)

- **`CLI_ANTIGRAVITY` (`agy`):**
  - Chạy trong thư mục tạm rỗng (`current_dir(temp_dir)`) để tránh CLI quét nhầm workspace.
  - Cờ: `--output-format json --disable-slash-commands --effort low [--model <model>] -p=<prompt>` (kiểm tra giới hạn độ dài prompt an toàn trên Windows `< 28_000` ký tự trước khi spawn).
  - Parse JSON envelope đầu ra: nếu `status == "SUCCESS"` và có trường string `response`, chạy `extract_json_value(response)`.
- **`CLI_CODEX` (`codex`):**
  - Chạy `codex exec - --ignore-user-config --skip-git-repo-check --ephemeral -s read-only -c model_reasoning_effort="low" [--model <model>] -o <temp_file>` và ghi prompt vào `stdin`.
  - Đọc nội dung `<temp_file>` (luôn xóa file tạm bằng guard RAII kể cả khi lỗi/timeout), rồi chạy `extract_json_value`.
- **`CLI_CLAUDE` (`claude`):**
  - Chạy `claude --print --output-format json [--model <model>]` qua `stdin`, bóc trường `result` nếu là JSON envelope, rồi chạy `extract_json_value`.
- **Ngân sách thời gian tách biệt giữa HTTP và CLI:**
  - `OPENAI_COMPATIBLE`: giữ nguyên tuyệt đối SLA `< 4000ms` (`specialist = 2200ms`, `explainer = 1200ms`, `total = 3600ms`, test `6s`).
  - `CLI_*`: áp dụng `CliTimeBudgets` riêng (mặc định `specialist = 20_000ms`, `explainer = 20_000ms`, `total = 42_000ms`, test `20_000ms`) khi agent gọi qua CLI để quét thực tế không bị timeout oan.

### 5. Lưu cấu hình cục bộ bền vững

- Khi người dùng kết nối CLI hoặc bấm **Lưu**, `ProviderManager` lưu nguyên tử (`.tmp` → `rename`) phần cấu hình **không chứa bí mật** (`defaultProvider`, `agentOverrides`, `cliModels`, `layaTriage` mode/variant/threshold/enabled, `openaiCompat` `baseUrl`/`model`/`visionModel`) vào `%LOCALAPPDATA%\vergil\provider-settings.json` (Windows) hoặc `$XDG_CONFIG_HOME/vergil/provider-settings.json` (Unix).
- Khi `backend-server` khởi động, tự nạp file này đè lên default (nhưng vẫn tôn trọng các env bí mật như `OPENAI_COMPAT_API_KEY` / `LAYA_API_KEY`). **Tuyệt đối không ghi `apiKey` dạng plain text xuống file JSON.**

### 6. Giao diện Cài đặt 1-Click (`apps/web/src/views/ProviderSettingsView.tsx`)

- Giữ nguyên Light Theme tối giản native desktop (`#ffffff` / `#f7f8fa`, nút `#18181b`, không chữ thừa).
- Khu **Provider phân tích** hiển thị thẻ gọn cho từng provider:
  - **Antigravity CLI (`agy`)**, **Codex CLI (`codex`)**, **Claude CLI (`claude`)**: mỗi thẻ hiển thị tên, badge trạng thái thật (`Đang dùng` / `Sẵn sàng` / `Cần đăng nhập` / `Chưa cài` / `Lỗi binary`), thông tin ngắn (`accountLabel` hoặc chọn `model` khi đang dùng), và **1 nút hành động trực tiếp**:
    - `AUTHENTICATED` + chưa chọn → nút **Kết nối** (1 cú bấm là nối & lưu ngay).
    - `AUTHENTICATED` + đang dùng → hiện badge **Đang dùng** + chọn model nhanh + nút **Kiểm tra**.
    - `NEEDS_LOGIN` → nút **Đăng nhập** (mở OAuth trình duyệt + tự chuyển sang Đang dùng khi xong).
    - `NOT_INSTALLED` / `UNAVAILABLE` → nút **Quét lại** + lý do ngắn.
  - **OpenAI-Compatible API**: thẻ chọn riêng; chỉ mở form `Base URL / API Key / Model / Vision Model` khi người dùng chọn thẻ này (hoặc mở rộng), tránh làm rối màn hình khi đang dùng CLI.

## Success Criteria

- [x] Trên máy Windows đang cài sẵn `agy.exe` và `codex.exe`, mở màn hình Cài đặt AI tự nhận diện **cả Antigravity (`agy`) và Codex (`codex`)** ở trạng thái `AUTHENTICATED` cùng danh sách model / tài khoản thật mà không cần chỉnh `.env`.
- [x] Bấm **Kết nối** trên thẻ **Antigravity CLI** hoặc **Codex CLI** kích hoạt provider đó ngay trong 1 lần bấm, gọi `POST /api/v1/providers/test` trả `ok: true` với JSON thật từ CLI.
- [x] Khởi động lại `backend-server`: `defaultProvider` và `selectedModel` vừa chọn được giữ nguyên từ `provider-settings.json`, không bị reset; file JSON không chứa bất kỳ `apiKey` nào.
- [x] Quét thật 1 URL qua `POST /api/v1/scans` khi đang chọn `CLI_ANTIGRAVITY` hoặc `CLI_CODEX` trả `ScanReport` hợp lệ (không bị timeout bởi ngân sách `2200ms` của HTTP).
- [x] **Không làm hỏng hành vi cũ:** `OPENAI_COMPATIBLE` vẫn giữ nguyên SLA `< 4000ms` (`3600ms` pipeline budget), `Laya System 1` vẫn chạy bình thường, allowlist vẫn chặn mọi binary lạ (kể cả shell injection), và toàn bộ test suites (`cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `pnpm run lint`, `pnpm run typecheck`, `pnpm run test:coverage`, `pnpm run build:web`) pass 100%.

## Boundaries

- **Always:** Thực thi mọi CLI bằng mảng tham số trực tiếp (`tokio::process::Command::args`) với `kill_on_drop(true)`; xóa mọi file tạm `-o` sau khi đọc; che PII (`redact_sensitive_text`) trước khi gửi prompt sang CLI; trả lỗi trung thực khi CLI không có/lỗi/chưa đăng nhập.
- **Ask first:** Mở rộng allowlist thêm CLI thứ 4 (vd `gemini`, `opencode`), đổi sang lưu API key vào Windows Credential Manager, hoặc chạy persistent background daemon (`agy acp` / `codex app-server`).
- **Never:** Gọi `cmd /C`, `powershell -Command`, `sh -c`; ghi `apiKey` hay OAuth token vào file JSON hoặc log; chặn hoặc giả mạo OAuth flow của CLI; làm nới SLA `< 4s` đối với `OPENAI_COMPATIBLE`.

## Out of Scope (Deferred)

- **Persistent CLI daemon (`agy acp` / `codex app-server`) để giữ session ấm giảm độ trễ xuống `< 3s`:** Đẩy sang V2 sau khi 1-click connect V1 chạy ổn định, vì cần quản lý vòng đời process nền, phục hồi crash và cách ly ngữ cảnh giữa các lần quét.
- **Truyền ảnh chụp màn hình (`Form/Visual`) qua cờ `-i <file>` của Codex CLI:** Đẩy sang V2; V1 giữ thông báo rõ CLI chưa hỗ trợ ảnh base64 thô.
- **Tự động cài đặt CLI (`winget`/`npm install`) từ trong Vergil:** Đẩy sang V2 để tránh yêu cầu quyền hệ thống và rủi ro chuỗi cung ứng.

## Resolved Decisions

1. **Nơi lưu cấu hình bền vững (Production-grade):** Lưu nguyên tử (`.tmp` → `rename`) các tùy chọn không chứa bí mật (`version: 1`, `defaultProvider`, `agentOverrides`, `cliModels`, `layaTriage`, `openaiCompat` `baseUrl`/`model`/`visionModel`) vào `%LOCALAPPDATA%\vergil\provider-settings.json` (Windows) hoặc `$XDG_CONFIG_HOME/vergil/provider-settings.json` (Unix). Hoạt động độc lập với PostgreSQL, gắn đúng workstation chứa CLI, tự phục hồi an toàn nếu file hỏng, tuyệt đối không lưu `apiKey`.
2. **Độ trễ CLI vs SLA `< 4s` (Production-grade):** Giữ nguyên SLA cứng `< 4000ms` (`3600ms` budget) cho `OPENAI_COMPATIBLE`. Tách `CliTimeBudgets` riêng (`specialist = 18_000ms`, `explainer = 15_000ms`, `total = 35_000ms`, test `20_000ms`) khi provider hoạt động là `CLI_*`, chạy subprocess cách ly với `kill_on_drop(true)` và RAII cleanup thay vì daemon nền chưa kiểm soát trạng thái.
