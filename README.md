# Vergil — Trợ lý AI Chống lừa đảo & Bảo vệ An ninh mạng trên Windows Desktop

> **Đội thi:** `TheBigThree`  
> **Cuộc thi:** MoMo Tech Contest — *Imagine the Future Workspace (Human Centered. AI Powered)*  
> **Chủ đề dự thi:** **Chống lừa đảo** · **An ninh mạng** · **Trợ lý AI**  
> **Phạm vi người dùng:** Người dùng cá nhân phổ thông trên máy tính Windows, và nhân sự văn phòng / tài chính thường xuyên truy cập liên kết, tiếp nhận hóa đơn chuyển khoản hoặc tệp đính kèm qua trình duyệt và ứng dụng nhắn tin.

---

## Sản phẩm & Tài nguyên Nộp bài

| Hạng mục | Trạng thái / Giá trị | Ghi chú |
|---|---|---|
| **Bộ cài đặt Windows All-in-One (`.exe`)** | `dist-release/Vergil_0.1.0_x64-setup.exe` | Tích hợp sẵn Rust AI Backend bên trong — mở là chạy ngay trên Windows 10/11 (kèm bản portable `dist-release/vergil-desktop.exe`) |
| **Liên kết tải bản `.exe`** | `[Đội cập nhật link tải .exe trước khi nộp]` | Dùng được trực tiếp trên Windows 10/11, không cần cài Docker hay PostgreSQL |
| **Tài khoản / API Key** | Không yêu cầu đăng nhập; không nhúng sẵn API Key | Mở app → vào tab **Kết nối AI** để nhập API Key (tự động lấy model thật cho OpenAI, Google Gemini, Anthropic Claude, OpenRouter, Groq, DeepSeek, Bedrock, Azure, Ollama hoặc gateway tùy chỉnh) hoặc bấm kết nối CLI (`claude` / `codex` / `agy`) |

---

## 1. Vấn đề, Giải pháp & Vai trò cốt lõi của AI

### Vấn đề thực tế
Các chiến dịch lừa đảo trực tuyến tại Việt Nam ngày càng nhắm vào thao tác hằng ngày ngay tại máy tính làm việc và giao dịch số: giả mạo tên miền ngân hàng/ví điện tử/cổng dịch vụ công, che giấu biểu mẫu đánh cắp mật khẩu/OTP khỏi bot kiểm tra (cloaking), gửi hóa đơn chuyển khoản giả hoặc mã QR lừa đảo qua Zalo/Telegram, phát tán tệp thực thi ngụy trang tài liệu (`.pdf.exe`, ký tự ẩn Unicode RLO, link ẩn trong PDF), hoặc dụ nạn nhân mở công cụ điều khiển từ xa (AnyDesk, UltraViewer, TeamViewer) khi đang mở cổng tài chính.

### Giải pháp Vergil
Vergil là **Ứng dụng Desktop Windows gốc (Tauri v2 + Windows UI Automation)** kết hợp **Rust Backend đa tác tử**, giúp phát hiện, khoanh vùng cảnh báo trực tiếp ngay trên màn hình trình duyệt và giải thích rủi ro trước khi người dùng nhập OTP, chuyển tiền hoặc mở tệp nguy hiểm:

```mermaid
flowchart LR
    U["Người dùng Windows (Browser / Zalo / File Downloads)"] --> D["Vergil Desktop App (.exe · Tauri v2 · UIA · File Guard · Alt+Q QR)"]
    D --> B["Rust Backend (Axum · REST & NDJSON Stream)"]
    B --> S1["Tầng 1 (System 1): Laya Multilingual nhúng CPU"]
    S1 -->|"Nghi vấn / Cần phân tích sâu"| S2["Tầng 2 (System 2): 4 Agent song song (< 4s)"]
    S2 --> A1["Domain Agent (Lookalike, RDAP, TLS, Cloaking)"]
    S2 --> A2["Content/Chat Agent (URL, Chat, PDF, Script)"]
    S2 --> A3["Form/Visual Agent (UIA Form, Vision LLM)"]
    A1 & A2 & A3 --> A4["Explainer Agent + RuleFusionPolicy"]
    A4 --> L["Vòng lặp Tự học (Chưng cất kỹ năng, Guard chống injection, Rollback)"]
    B --> PG[("PostgreSQL 16 + SQLite WAL cục bộ")]
```

### AI là thành phần cốt lõi
1. **Tiền lọc AI tốc độ cao (`Laya System 1`):** Chạy mô hình ngôn ngữ `laya-multilingual` nhúng trực tiếp trong tiến trình Rust trên CPU (`laya-rs2` / `candle`), phân loại trang web hoặc đoạn chat đáng ngờ chỉ trong hàng chục mili-giây trước khi gọi LLM lớn.
2. **Đa tác tử phân tích song song (`System 2` — 4 Agents):** Điều phối song song `DomainAgent`, `ContentChatAgent`, `FormVisualAgent` (Vision LLM), và `ExplainerAgent` với cơ chế tổng hợp `RuleFusionPolicy` và ngân sách thời gian `< 4s`, đưa ra điểm rủi ro `0–100`, bằng chứng cụ thể và câu hỏi tự kiểm chứng bằng tiếng Việt.
3. **Vòng lặp Tự học (Self-Learning Loop):** Chưng cất bài học từ phản hồi *"Cảnh báo đúng / Báo nhầm"* hoặc dạy thủ công thành kỹ năng Markdown (`SKILL.md`) và bộ nhớ (`MEMORY.md` / `USER.md`) bằng BM25 + Full-Text Search, có lớp kiểm duyệt bảo mật chống prompt injection và rollback từng phiên bản.

### Tính năng chính trong Desktop App
- **Giám sát trình duyệt không cần extension:** Đọc URL thanh địa chỉ qua Windows UI Automation (tuyệt đối không đọc giá trị ô nhập mật khẩu/OTP), dwell `800ms`, tự hủy quét nếu người dùng đóng hoặc chuyển tab; phát hiện cloaking và khoanh đỏ trực tiếp form nghi ngờ bằng cửa sổ Overlay trong suốt kéo thả tự do.
- **Bảo vệ tệp tải về (`Downloads` / `Zalo Received Files`):** Phát hiện đuôi kép (`.pdf.exe`), ký tự đảo ngược Unicode RLO, giả mạo magic-byte (`MZ`, `LNK`, `ELF`), mã băm `SHA-256`, trích văn bản & đường dẫn ẩn trong PDF (`lopdf`), hỗ trợ đưa vào Thùng rác an toàn 2 bước.
- **Chụp vùng `Alt+Q` & Giải mã QR cục bộ:** Giải mã VietQR / mã QR trực tiếp trong bộ nhớ RAM; chặn tức thì nếu trùng tên miền độc hại trong SQLite cục bộ.
- **Tab `Kiểm tra` hàng loạt:** Dán liên tiếp nhiều ảnh (`Ctrl+V` cộng dồn không ghi đè), kéo thả hàng loạt tệp tin tự do từ Explorer (ảnh, PDF, text/script, tệp thực thi), tách nhiều URL mỗi dòng, chạy hàng đợi tối đa 2 luồng song song ngay trong giao diện chính.
- **Tab `Tự học`, `Lịch sử` & `Kết nối AI`:** Quản lý đề xuất học kỹ năng, tra cứu lịch sử kèm ảnh chụp cục bộ, nhận cảnh báo ngay khi chưa kết nối AI, che khóa mặc định kèm nút ẩn/hiện, và tự động lấy danh sách model mới nhất trực tiếp từ API Key của mọi nhà cung cấp (OpenAI, Google Gemini, Anthropic Claude, OpenRouter, Groq, DeepSeek, Bedrock, Azure, Ollama, gateway tùy chỉnh) hoặc CLI harness.

---

## 2. Cấu trúc Monorepo

| Đường dẫn | Thành phần |
|---|---|
| `crates/shared-contract` | Kiểu dữ liệu Rust dùng chung, kiểm tra hợp lệ, chặn SSRF, ẩn danh PII/OTP, `ApiError` |
| `crates/agent-harness` | Multi-agent orchestrator (`OpenAI-compatible`, Bedrock Converse, CLI adapters), fusion policy, Laya runner |
| `crates/scam-detectors` | 4 tác tử chuyên trách (`Domain`, `Content/Chat/PDF`, `Form/Visual`, `Explainer`), cloaking, safe HTML fetcher |
| `crates/feedback-intel` | Lưu trữ lịch sử PostgreSQL, phản hồi idempotent, tự chỉnh ngưỡng, danh sách chặn/tin cậy Vergil |
| `crates/self-learning` | Vòng lặp tự học (BM25 + PostgreSQL FTS, chưng cất kỹ năng, security guard, rollback) |
| `crates/backend-server` | Axum API Server (CORS allowlist, rate limit, `/metrics`, `/api/v1/health/*`, streaming NDJSON) |
| `apps/desktop` | Ứng dụng Windows Desktop hợp nhất: giao diện React/Vite (`src/`) + nhân Tauri v2 (`src-tauri/`: System Tray, UIA, Overlay/Toast/Progress, `Alt+Q`, File Guard, Batch Dropzone) |
| `packages/contracts` | TypeScript + Zod schemas đồng bộ 1-1 với Rust, `TauriVergilClient` |
| `fixtures/contracts` | Golden JSON fixtures khóa tương thích schema Rust ↔ TypeScript |
| `migrations/` | SQL migrations (`0001` → `0004`) cho PostgreSQL 16 |
| `scripts/` | Script `dev.ps1`, `test.ps1`, `build-release.ps1` |
| `dist-release/` | Thư mục xuất file đóng gói `.exe` Windows (`Vergil_0.1.0_x64-setup.exe`, `vergil-desktop.exe`, `SHA256SUMS.txt`) |

---

## 3. Hướng dẫn Cài đặt & Cách chạy

### Yêu cầu môi trường (khi chạy hoặc build từ mã nguồn)
- **Windows 10/11** (bắt buộc cho Vergil Desktop do sử dụng Windows UI Automation, System Tray, `xcap`) kèm **WebView2 Runtime** và **Visual Studio C++ Build Tools (Desktop development with C++ / Windows 11 SDK)**.
- **Node.js `>= 22`** và **`pnpm 12.x`**.
- **Rust stable** (`rust-toolchain.toml` tự động chọn `stable`, `clippy`, `rustfmt`).
- **PostgreSQL 16** (Docker / WSL Docker Compose hoặc Supabase PostgreSQL — tùy chọn khi chạy backend đầy đủ).
- **API Key LLM:** Ứng dụng **không nhúng sẵn API Key** trong mã nguồn hay file `.exe`. Người dùng hoặc Ban giám khảo tự điền API Key của nhà cung cấp AI bất kỳ (hoặc kết nối CLI / Ollama local) trong tab **Kết nối AI** của Desktop App (hoặc trong `.env` khi tự chạy backend).

### Cách 1: Chạy trực tiếp bản đóng gói All-in-One Windows (`.exe` — Khuyên dùng)
1. Cài đặt bằng **`dist-release/Vergil_0.1.0_x64-setup.exe`** hoặc chạy thẳng bản portable **`dist-release/vergil-desktop.exe`**.
2. Khi mở ứng dụng, **Vergil Desktop tự động khởi chạy Rust AI Backend nhúng sẵn tại `http://127.0.0.1:8080`** ở chế độ độc lập cục bộ (lưu dữ liệu vào `%LOCALAPPDATA%\vergil\` và SQLite trên máy — **không cần mở terminal, không cần Docker hay PostgreSQL**).
3. Mở tab **Kết nối AI**, chọn nhà cung cấp (OpenAI, Google Gemini, Anthropic Claude, OpenRouter, Groq, DeepSeek, Bedrock, Azure, Ollama hoặc Tùy chỉnh), dán API Key (được che mặc định) để ứng dụng tự tải danh sách model khả dụng và chọn model muốn dùng — hoặc bấm kết nối CLI (`claude`, `codex`, `agy`).
4. *(Tùy chọn nâng cao)* Nếu muốn trỏ sang một backend từ xa, thiết lập `VERGIL_BACKEND_URL` trước khi mở app (app sẽ tự bỏ qua việc bật backend nhúng):
   ```powershell
   $env:VERGIL_BACKEND_URL = "https://<dia-chi-server>"
   .\vergil-desktop.exe
   ```

### Cách 2: Chạy Backend + PostgreSQL bằng Docker Compose
```powershell
Copy-Item .env.example .env
# (Tùy chọn) Mở .env điền OPENAI_COMPAT_BASE_URL, OPENAI_COMPAT_API_KEY, OPENAI_COMPAT_MODEL
docker compose up --build -d
```
Khởi chạy đồng thời:
- **PostgreSQL 16:** `127.0.0.1:5432` (tự động nạp `migrations/`)
- **Rust Backend:** `http://127.0.0.1:8080` (`/api/v1/health/live`, `/api/v1/health/ready`, `/metrics`)

Sau khi backend sẵn sàng, mở `vergil-desktop.exe` (hoặc bản đã cài đặt).

### Cách 3: Chạy phát triển Local từ mã nguồn (Backend + Desktop App)
```powershell
pnpm install --frozen-lockfile
Copy-Item .env.example .env
pnpm run dev:all
```
Lệnh `pnpm run dev:all` tự khởi chạy PostgreSQL (Docker / WSL), build và chạy `backend-server` native Windows, đợi `/api/v1/health/ready`, rồi mở **Vergil Desktop (Tauri v2)**.

<details>
<summary>Chạy riêng từng thành phần khi phát triển</summary>

1. **Chỉ chạy Backend Rust:**
   ```powershell
   cargo run -p backend-server
   ```
2. **Chỉ chạy Desktop App (cần Backend đang chạy ở cổng 8080):**
   ```powershell
   pnpm run dev:desktop
   ```

</details>

### Cách 4: Chạy toàn bộ Kiểm thử & Tự đóng gói `.exe`
```powershell
# Chạy toàn bộ Rust Backend (6 crates) + Contracts + Desktop UI + Tauri Rust (fmt, clippy, lint, typecheck, test, build)
pnpm run test:all
# Hoặc chạy từng phần:
.\scripts\test.ps1 -RustOnly
.\scripts\test.ps1 -UiOnly
.\scripts\test.ps1 -DesktopOnly

# Đóng gói bản Windows Release (.exe NSIS installer + portable exe) vào thư mục dist-release/
pnpm run build:exe

# Hoặc đóng gói .exe trỏ mặc định tới server từ xa kèm build backend-server.exe:
.\scripts\build-release.ps1 -BackendUrl "https://<domain-server>" -IncludeBackend
```

---

## 4. Công nghệ sử dụng

| Tầng | Công nghệ & Nền tảng | Vai trò |
|---|---|---|
| **Desktop Shell & OS Integration** | **Tauri v2 (Rust)**, WebView2, Win32 / Windows UI Automation (`uiautomation`, `x-win`, `xcap`) | Đọc URL trình duyệt & cấu trúc form, khoanh Overlay vùng viewport, khay hệ thống, phím tắt `Alt+Q`, canh thư mục `Downloads` & `Zalo Received Files`, kéo thả tệp native |
| **Backend API** | **Rust** (`axum 0.8`, `tokio`, `tower-http`, `sqlx 0.8`) | API hiệu năng cao, streaming tiến độ NDJSON, rate-limit, bảo vệ SSRF, kiểm soát timeout đa tác tử |
| **AI & Học thích nghi** | **Laya (`laya-rs2` / `candle`)**, **Universal LLM Connector** (`OpenAI`, `Gemini Native`, `Anthropic`, `Bedrock`, `Azure`, `Ollama`, Custom JSON), **BM25 + PostgreSQL FTS** | Tiền lọc System 1 trên CPU, điều phối 4 Agent song song (gồm Vision), tự dò danh sách model qua API Key (`POST /api/v1/providers/models`), chưng cất và nạp kỹ năng tự học |
| **Desktop UI** | **React 19**, **TypeScript 5.8** (`strict`), **Vite 6**, **Tailwind CSS v4**, **Zod 4** | Giao diện bên trong cửa sổ Desktop App & cửa sổ Overlay/Toast/Progress/Snip |
| **Lưu trữ dữ liệu** | **SQLite (`rusqlite`, WAL mode)** trên Desktop + **PostgreSQL 16** trên Backend | Lưu lịch sử quét, ảnh bằng chứng cục bộ, danh sách chặn/tin cậy đồng bộ delta, dữ liệu tự học |
| **Đóng gói & Kiểm thử** | **NSIS (Tauri Bundler)**, **Docker Compose**, `cargo clippy/test`, **Vitest**, **Testing Library**, **ESLint** | Đóng gói `.exe`, chạy container backend/DB, kiểm thử tự động đồng bộ Rust ↔ TypeScript |

---

## 5. Khai báo Dữ liệu & Bảo mật (Điều 12 khoản 4)

- **Dữ liệu sử dụng:** Sản phẩm không thu thập hay sử dụng dữ liệu cá nhân thật của bên thứ ba hoặc dữ liệu nội bộ doanh nghiệp. Các mẫu kiểm thử (`fixtures/contracts/`, test suites) là dữ liệu tổng hợp do đội tự tạo phục vụ mô phỏng kịch bản lừa đảo.
- **Bảo vệ quyền riêng tư theo thiết kế:**
  - Bộ đọc UIA cố tình bỏ qua thuộc tính giá trị ô nhập (`UIProperty::ValueValue`), tuyệt đối không đọc mật khẩu hay mã OTP người dùng đang gõ.
  - Không tự động chụp ảnh màn hình trên danh sách tên miền ngân hàng, ví điện tử và cổng dịch vụ công chính thức Việt Nam.
  - Mọi văn bản gửi lên mô hình AI đều đi qua hàm ẩn danh PII/OTP/số thẻ (`redact_sensitive_text`).

---

## 6. Tài sản có sẵn (Existing Assets — Điều 28 khoản 1)

| Tên tài sản | Nguồn / Vị trí | Mục đích & Căn cứ sử dụng |
|---|---|---|
| **Mô hình tiền lọc `convaiinnovations/laya-multilingual`** | Hugging Face (tải tự động qua thư viện `laya-rs2`) | Tiền lọc đa ngôn ngữ System 1 phát hiện URL/chat đáng ngờ trước khi gọi LLM |
| **Bộ biểu tượng trình duyệt thương hiệu** | Thư viện mã nguồn mở `simple-icons` | Hiển thị icon trình duyệt (Chrome, Edge, Cốc Cốc, Firefox, Brave...) trong màn hình Giám sát |
| **Biểu tượng giao diện UI (`Lucide icons`)** | Thư viện mã nguồn mở `lucide-react` | Hệ thống icon nhất quán trong toàn bộ giao diện React |
| **Bộ icon ứng dụng Vergil** | `apps/desktop/src-tauri/icons/`, `apps/desktop/src/assets/app-icon.png` | Tài sản đồ họa nhận diện ứng dụng Desktop (do đội tạo cho sản phẩm) |
| **Bộ kỹ năng hạt giống & danh sách đối chiếu VN** | `crates/self-learning/src/seed_skills.rs`, `crates/scam-detectors/`, `fixtures/contracts/` | 5 kỹ năng chống lừa đảo tiếng Việt khởi tạo, danh sách tên miền ngân hàng/ví/gov Việt Nam chính thức phục vụ phát hiện lookalike và bộ golden JSON test fixtures (do đội biên soạn trong thời gian cuộc thi) |

---

## 7. Thư viện Mã nguồn mở đã sử dụng (Điều 28 khoản 3)

### Backend & Core Workspace (Rust — `Cargo.toml`)
| Thư viện | Phiên bản | Giấy phép | Vai trò |
|---|---|---|---|
| `axum` | `0.8` | MIT | Web framework HTTP & routing API |
| `tokio` / `tokio-stream` | `1.x` / `0.1` | MIT | Runtime bất đồng bộ & streaming NDJSON |
| `tower` / `tower-http` | `0.5` / `0.6` | MIT | Middleware CORS, timeout, trace, limit body, request-id |
| `sqlx` | `0.8` | MIT / Apache-2.0 | Truy vấn PostgreSQL bất đồng bộ & migration |
| `reqwest` | `0.12` | MIT / Apache-2.0 | HTTP client (rustls-tls) gọi LLM, Fetcher & RDAP |
| `laya-rs2` | `0.4` | Apache-2.0 | Suy luận mô hình Laya System 1 trên CPU (`candle`) |
| `serde` / `serde_json` | `1.x` | MIT / Apache-2.0 | Tuần tự hóa JSON schema |
| `chrono` | `0.4` | MIT / Apache-2.0 | Xử lý dấu thời gian UTC |
| `uuid` | `1.x` | Apache-2.0 / MIT | Sinh định danh UUIDv4 cho phiên quét & đề xuất |
| `url` / `idna` | `2.x` / `1.x` | MIT / Apache-2.0 | Phân tích URL & Punycode phát hiện giả mạo IDN |
| `strsim` | `0.11` | MIT | Tính độ tương đồng chuỗi tên miền lookalike |
| `regex` | `1.x` | MIT / Apache-2.0 | Trích xuất URL, tín hiệu văn bản & ẩn danh PII |
| `sha2` / `hex` / `subtle` | `0.10` / `0.4` / `2.x` | MIT / Apache-2.0 / BSD-3-Clause | Băm SHA-256, idempotency key & so sánh API key hằng thời gian |
| `tracing` / `tracing-subscriber` | `0.1` / `0.3` | MIT | Structured logging (JSON / Pretty) |
| `metrics` / `metrics-exporter-prometheus` | `0.24` / `0.16` | MIT | Thu thập và xuất Prometheus metrics tại `/metrics` |
| `async-trait`, `thiserror`, `dotenvy` | `0.1` / `2.x` / `0.15` | MIT / Apache-2.0 | Trait async, định nghĩa lỗi & nạp `.env` |

### Ứng dụng Desktop Windows (Rust — `apps/desktop/src-tauri/Cargo.toml`)
| Thư viện | Phiên bản | Giấy phép | Vai trò |
|---|---|---|---|
| `tauri` | `2.x` | Apache-2.0 / MIT | Framework đóng gói Desktop đa cửa sổ & System Tray |
| `tauri-plugin-global-shortcut`, `tauri-plugin-single-instance` | `2.x` | Apache-2.0 / MIT | Phím tắt toàn cục `Alt+Q` & giới hạn đơn phiên |
| `uiautomation` | `0.25` | MIT | Đọc thanh địa chỉ & tọa độ phần tử giao diện Windows |
| `x-win` | `5.x` | MIT | Lấy thông tin cửa sổ đang hoạt động |
| `xcap` | `0.3` | Apache-2.0 | Chụp ảnh màn hình / vùng viewport cho `Alt+Q` & Vision |
| `image` | `0.25` | MIT / Apache-2.0 | Giải mã, resize & nén ảnh PNG/JPEG/WebP |
| `rqrr` | `0.9` | MIT / Apache-2.0 | Giải mã mã QR / VietQR thuần Rust trong bộ nhớ |
| `lopdf` | `0.34` | MIT | Trích văn bản và liên kết URI ẩn trong tệp PDF |
| `notify` | `7.x` | CC0-1.0 / Artistic-2.0 | Theo dõi tệp mới trong `Downloads` & `Zalo Received Files` |
| `rusqlite` | `0.32` | MIT | Cơ sở dữ liệu SQLite cục bộ (bundled) |
| `arboard`, `sysinfo`, `trash`, `dirs`, `base64` | `3`/`0.33`/`5`/`7`/`0.22` | MIT / Apache-2.0 | Clipboard, phát hiện tiến trình điều khiển từ xa, chuyển Thùng rác an toàn, Base64 |

### Giao diện Desktop UI & Contracts (`apps/desktop/package.json` & `packages/contracts/package.json`)
| Thư viện | Phiên bản | Giấy phép | Vai trò |
|---|---|---|---|
| `react` / `react-dom` | `19.0` | MIT | Xây dựng giao diện người dùng trong cửa sổ Desktop |
| `@tauri-apps/api` / `@tauri-apps/cli` | `2.12` | Apache-2.0 / MIT | Giao tiếp IPC UI ↔ Rust Desktop & CLI đóng gói `.exe` |
| `zod` | `4.6` | MIT | Xác thực schema runtime đồng bộ Rust ↔ TypeScript |
| `vite` / `tailwindcss` / `@tailwindcss/vite` | `6.4` / `4.3` | MIT | Công cụ build UI & hệ thống CSS utility |
| `lucide-react` / `simple-icons` | `1.77` / `16.38` | ISC / CC0-1.0 | Biểu tượng giao diện & thương hiệu trình duyệt |
| `typescript`, `vitest`, `@testing-library/react`, `eslint`, `jsdom` | `5.8` / `5.1` / `16.3` / `9.22` | Apache-2.0 / MIT | Kiểm tra kiểu tĩnh, unit/UI test và kiểm tra chất lượng mã |

---

## 8. Công cụ AI đã sử dụng (Điều 28 khoản 4)

1. **AI vận hành trong lõi sản phẩm (Runtime):**
   - **Laya (`convaiinnovations/laya-multilingual` qua `laya-rs2`):** Mô hình AI tiền lọc chạy cục bộ trên CPU phục vụ đánh giá nhanh URL và tin nhắn.
   - **Mô hình ngôn ngữ lớn (LLM) đa nhà cung cấp (`Universal HTTP Connector`):** Hỗ trợ linh hoạt OpenAI Chat/Responses, Google Gemini Native & OpenAI-compat, Anthropic Claude Messages, Amazon Bedrock Converse, Azure OpenAI, OpenRouter, Groq, DeepSeek, Ollama Local và gateway JSON tùy chỉnh cho 4 tác tử (`Domain`, `Content/Chat`, `Form/Visual`, `Explainer`), Vision và Self-Learning *(API Key & model do người dùng tự nhập tại tab `Kết nối AI` và được che mặc định)*.
   - **CLI Harness Adapters (tùy chọn):** Hỗ trợ kết nối cục bộ với `claude`, `codex`, hoặc `agy` CLI khi không dùng HTTP API Key.
2. **Công cụ AI hỗ trợ phát triển (Development):**
   - **Google Antigravity (Gemini):** Hỗ trợ gợi ý kiến trúc, rà soát mã nguồn, tối ưu giao diện và viết test tự động trong quá trình phát triển *(mọi mã nguồn đều được đội TheBigThree kiểm tra, chỉnh sửa và kiểm chứng bằng bộ test tự động)*.
   - **Kiro (AWS):** Hỗ trợ rà soát tiến độ và kiểm chứng tính năng bằng cách chạy thử thực tế, sửa lỗi CLI harness, xây dựng luồng hiển thị tiến độ quét, tích hợp Laya cho tin nhắn chat, vá lỗ hổng phụ thuộc và viết test tự động *(mọi mã nguồn đều được đội TheBigThree kiểm tra, chỉnh sửa và kiểm chứng bằng bộ test tự động)*.
