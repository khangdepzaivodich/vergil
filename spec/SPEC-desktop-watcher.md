# Spec: desktop-watcher — V1

> **Owner:** Kỳ · **Module id:** `desktop-watcher` · **Depends on:** `shared-contract`  
> **User Stories:** MVP (`Must`): `US-01`, `US-04`, `US-06`, `US-13`, `US-28`, `US-29` · Sau MVP (`Should`/`Could`): `US-24`, `US-25`, `US-26`, `US-30`

## Objective

Xây dựng nhân native Windows bằng Rust trong ứng dụng **Tauri v2** (`apps/desktop/src-tauri`) chạy ngầm siêu nhẹ ở System Tray để bảo vệ người dùng theo thời gian thực trên cả **Trình duyệt Web**, **Ứng dụng nhắn tin (Zalo PC / WhatsApp Desktop / Telegram)** và **Thư mục file tải về**, kết nối với Rust Backend theo đúng contract trong `crates/shared-contract` và điều khiển giao diện `apps/web` qua Tauri IPC.

**Người dùng cuối:** Người dùng phổ thông tại Việt Nam dùng Windows 10/11 (cài đặt và bật bảo vệ trong `< 60 giây` — `US-06`).

**Các năng lực lõi cần giao ở V1 (MVP):**
1. **System Tray & Điều khiển nhanh (`US-01`, `US-13`):** Biểu tượng khay hệ thống hiển thị trạng thái Đang bảo vệ / Tạm tắt, menu bật/tắt 1 click, mở Dashboard, thoát an toàn, hỗ trợ khởi chạy cùng Windows.
2. **Bắt URL trình duyệt thời gian thực + Lớp lọc System 1 (`US-01`, `US-25`, `US-26`):**
   - Dùng `x-win` kết hợp Windows UI Automation (`uiautomation`) trên OS thread riêng đọc cửa sổ trình duyệt đang active (Chrome, Edge, Cốc Cốc, Brave, Firefox, Opera) và trích URL thanh địa chỉ độc lập ngôn ngữ hệ thống, có debounce (`400ms`) và cache TTL (`5 phút`) chống quét trùng cùng 1 URL.
   - Gửi `(url, windowTitle, browserName)` qua lớp lọc 2 bước `POST /api/v1/triage` (tầng lọc local/whitelist cộng đồng + mô hình quyết định **Laya System 1** `/v1/systemone`) để quyết định trang nào thực sự cần quét. Chỉ khi `shouldScan == true` mới gọi `POST /api/v1/scans` (đính kèm `activeRemoteTools` dò qua `sysinfo`), đồng thời phát sự kiện `vergil://browser-activity` và `vergil://scan-completed` ra giao diện Desktop theo thời gian thực.
3. **Can thiệp Always-on-top Overlay (`US-04`):** Khi `ScanReport.recommendedAction == OVERLAY_BLOCK` (ở chế độ `STRICT_GUARD`), bật cửa sổ Overlay phủ đè lên trình duyệt trước khi người dùng nhập OTP/thẻ; hỗ trợ `resolve_alert`: `CLOSE_AND_BLOCK` (gửi `Ctrl+W` an toàn tới đúng cửa sổ trình duyệt vừa phát hiện + chặn tạm domain cục bộ), `CONTINUE_ANYWAY` (tạm cho qua domain trong 15 phút), `DISMISS`.
4. **Quét nhanh Zalo PC / WhatsApp qua Clipboard & `Alt+Q` (`US-28`):**
   - Lắng nghe sự kiện copy clipboard trên Windows (chỉ kích hoạt quét khi nội dung chứa URL hoặc từ khóa/mẫu nghi ngờ để tránh làm phiền khi người dùng copy văn bản làm việc thông thường).
   - Phím tắt toàn cục `Alt+Q` mở chế độ chụp vùng màn hình (region snip) để chụp đoạn chat/bill/QR gửi `ScanInput::Chat` (`imageBase64`) đi phân tích ngay.
5. **Canh gác thư mục tải file & quét PDF (`US-29`):** Dùng `notify` theo dõi `%USERPROFILE%\Downloads` và thư mục `Zalo Received Files` (tự dò đường dẫn mặc định `Documents\Zalo Received Files` và cho phép cấu hình thêm):
   - Phát hiện tức thì file giả đuôi kép (`.pdf.exe`, `.docx.scr`, `.jpg.lnk`, `.bat`, `.vbs`, `.cmd`, `.hta`) và kiểm tra magic bytes (ví dụ file mang đuôi `.pdf` nhưng header là `MZ` PE executable) → cảnh báo ngay trong `< 10ms`.
   - Với file `.pdf` hợp lệ (`<= 20 MB`): trích văn bản (`<= 20_000` ký tự) và mọi URL ẩn bên trong rồi gửi `ScanInput::File` lên backend trước khi người dùng mở.
6. **Bộ cài nhẹ & Onboarding `< 60s` (`US-06`):** Build bundle NSIS/MSI gọn nhẹ, kiểm tra sẵn quyền & trạng thái backend ngay lần mở đầu.

## Tech Stack

- **Framework:** Tauri v2 (`tauri 2.x`, `tauri-build 2.x`) tại `apps/desktop/src-tauri`.
- **Shared Contract:** `shared-contract = { path = "../../../crates/shared-contract" }` (dùng chung 100% kiểu dữ liệu với Backend).
- **Plugins & Native Rust Crates (Windows 10/11):**
  - `tauri-plugin-global-shortcut` `2.x` (phím tắt `Alt+Q` — `US-28`)
  - `tauri-plugin-notification` `2.x` (thông báo hệ thống nhẹ khi rủi ro thấp)
  - `tauri-plugin-autostart` `2.x` (tùy chọn chạy cùng Windows — `US-06`)
  - `uiautomation` `0.18+` hoặc `windows` `0.58+` (Win32 UIA đọc URL trình duyệt, lấy foreground window, Clipboard listener)
  - `notify` `7.x` (theo dõi thư mục `Downloads` và `Zalo Received Files` — `US-29`)
  - `lopdf` hoặc `pdf-extract` (trích text & URI annotation trong `.pdf` — `US-29`)
  - `xcap` `0.3+` (chụp vùng màn hình cho `Alt+Q` — `US-28`)
  - `arboard` `3.x` (đọc clipboard text/ảnh an toàn — `US-28`)
  - `reqwest` `0.12` (`json`, `rustls-tls`) — gọi REST API backend với `X-Entry-Point: DESKTOP_APP` và `X-Request-Id`
  - `rusqlite` `0.32` (`bundled`) — lưu lịch sử cục bộ & bảng blacklist/whitelist cache (`US-07`, `US-24`, `US-26`)
  - `sysinfo` `0.33+` — phát hiện AnyDesk/UltraViewer/TeamViewer (`US-30`, V1.1)

## Commands

```powershell
# Kiểm tra compile và unit tests phần Rust Tauri (yêu cầu Windows 11 SDK + MSVC)
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml

# Chạy Desktop App dev (tự bật @vergil/web tại http://localhost:5173)
pnpm --filter @vergil/desktop tauri dev

# Build bộ cài Windows (NSIS / MSI)
pnpm --filter @vergil/desktop tauri build
```

## Project Structure

```text
apps/desktop/
├── package.json
└── src-tauri/
    ├── Cargo.toml
    ├── build.rs
    ├── tauri.conf.json               # Cấu hình windows (main, overlay, toast, snip) + CSP chặt
    ├── capabilities/
    │   ├── default.json              # Quyền tối thiểu cho cửa sổ main
    │   └── overlay.json              # Quyền tối thiểu cho cửa sổ overlay/toast/snip
    ├── icons/
    └── src/
        ├── main.rs
        ├── lib.rs                    # Khởi tạo Tauri, System Tray, plugins, background tasks
        ├── commands.rs               # 8 Tauri IPC commands theo đúng contract shared-contract
        ├── api_client.rs             # HTTP client gọi backend (X-Entry-Point: DESKTOP_APP, timeout 5s)
        ├── tray.rs                   # System Tray icon, menu bật/tắt nhanh (US-13)
        ├── window_manager.rs         # Điều phối cửa sổ Overlay Always-on-top (US-04) & Toast không cướp focus (US-15)
        ├── watchers/
        │   ├── mod.rs
        │   ├── browser_uia.rs        # Windows UIA đọc URL Chrome/Edge/Cốc Cốc/Firefox (US-01, US-25)
        │   ├── clipboard_snip.rs     # Clipboard watcher + Alt+Q region capture (US-28)
        │   ├── file_guard.rs         # notify watcher Downloads + Zalo Received Files + PDF parser (US-29)
        │   └── remote_guard.rs       # [V1.1 / US-30] sysinfo phát hiện AnyDesk/UltraViewer/TeamViewer
        └── local_store/
            ├── mod.rs
            ├── sqlite.rs             # Lưu lịch sử cục bộ + cache blacklist/whitelist sync (US-07, US-24)
            └── prefilter.rs          # [V1.1 / US-26] Bộ lọc local < 10ms (cache, đuôi kép, lookalike nhanh)
```

## IPC & Multi-Window Contract (khớp 100% `packages/contracts`)

- **Commands (`invoke`):**
  - `get_protection_status() -> ProtectionStatus`
  - `set_protection_enabled(enabled: bool) -> ProtectionStatus`
  - `set_protection_mode(mode: ProtectionMode) -> ProtectionStatus`
  - `trigger_manual_scan(request: ScanRequest) -> ScanReport`
  - `resolve_alert(scanId: String, action: AlertUserAction) -> ()`
  - `list_local_history(query: ScanHistoryQuery) -> PaginatedResult<ScanReport>`
  - `submit_feedback(request: FeedbackRequest, idempotencyKey: String) -> FeedbackResponse`
  - `get_monthly_stats() -> MonthlyStats`
- **Events (`emit` → `apps/web` `listen`):**
  - `vergil://scan-started` → `ScanStartedEvent`
  - `vergil://scan-completed` → `ScanReport`
  - `vergil://protection-changed` → `ProtectionStatus`
- **Các cửa sổ Tauri (`tauri.conf.json`):**
  - `main`: Dashboard & Settings (`1080x720`, ẩn xuống tray khi bấm X thay vì tắt hẳn bảo vệ).
  - `overlay`: Always-on-top, frameless, mở tuyến `/overlay` chỉ khi `recommendedAction == OVERLAY_BLOCK` và `mode == STRICT_GUARD`.
  - `toast`: Góc dưới phải màn hình, `focus: false` (không cướp thao tác người dùng — `US-15`), mở tuyến `/toast` khi `TOAST_WARN` hoặc `mode == WARN_ONLY`.
  - `snip`: Toàn màn hình trong suốt mở khi bấm `Alt+Q` để người dùng khoanh vùng chat (`US-28`).

## Code Style

- Tái sử dụng 100% struct từ `shared_contract` cho mọi command IPC và payload gửi Backend; không định nghĩa lại bản sao struct trong `src-tauri`.
- Không dùng `.unwrap()`/`.expect()` trong luồng watcher nền (lỗi COM/UIA hoặc quyền đọc file phải được bắt và log `tracing::warn!`, không làm crash tray app).
- Cô lập code Win32/UIA trong `#[cfg(target_os = "windows")]` để giữ kiến trúc rõ ràng và dễ viết unit test logic thuần.

## Testing Strategy

- **Unit tests (chạy thuần Rust, không cần GUI):**
  - `file_guard`: kiểm thử nhận diện đuôi kép (`.pdf.exe`, `.docx.lnk`, `.doc.scr`, unicode RLO `\u{202E}` giả đuôi), kiểm thử phát hiện header `MZ` giả mạo `.pdf`, và trích link ẩn từ file PDF fixture nhỏ.
  - `prefilter`: kiểm thử phản hồi `< 10ms` cho cache hit và đuôi kép; kiểm thử debounce URL chống gửi lặp trong `3s`.
  - `sqlite`: kiểm thử lưu/đọc phân trang lịch sử và đếm `MonthlyStats` theo Web/Chat/File.
- **Manual / Integration checks trên Windows 10/11:**
  - Mở Chrome/Edge/Cốc Cốc truy cập URL test `https://momo-vn.com` → xác nhận bắt URL tự động `< 500ms` và bật Overlay khi Backend trả `OVERLAY_BLOCK`.
  - Bấm `Alt+Q` khoanh vùng cửa sổ Zalo PC → nhận `ScanReport` trên UI.
  - Thả file `test.pdf.exe` vào `Downloads` → cảnh báo hiện tức thì `< 100ms`.

## Boundaries

- **Always:** Chỉ đọc (read-only) khi quét nền thư mục `Downloads` và `Zalo Received Files`; tôn trọng trạng thái tắt bảo vệ (`isEnabled = false` phải dừng hoàn toàn việc gửi dữ liệu đi quét); gắn header `X-Entry-Point: DESKTOP_APP`.
- **Ask first:** Thêm Tauri plugin cần quyền hệ thống cao (filesystem rộng, shell execute), hoặc thay đổi phím tắt mặc định `Alt+Q`.
- **Never:** Tự ý xóa vĩnh viễn hoặc tự động xóa/đổi tên file trong máy người dùng khi không có xác nhận rõ ràng (chỉ cho phép chuyển đúng tệp vừa bị cảnh báo `FILE_DOWNLOAD` vào Thùng rác `Recycle Bin` khi người dùng bấm xác nhận 2 bước qua `move_alert_file_to_trash`); gửi toàn bộ nội dung clipboard nhạy cảm không lọc lên mạng; ghi log nội dung clipboard/ảnh chụp gốc; cướp focus bàn phím khi mức rủi ro là `LOW` hoặc `MEDIUM` (`TOAST_WARN`).

## Success Criteria

1. App Tauri v2 chạy ngầm ở System Tray, bật/tắt bảo vệ 1 click (`US-13`), cài đặt và kích hoạt trong `< 60s` (`US-06`).
2. Tự bắt URL trên Chrome và Edge qua Windows UIA (`US-01`) không làm giật/lag trình duyệt (CPU nền `< 2%` khi idle).
3. Bật được cửa sổ Overlay Always-on-top khi nhận `OVERLAY_BLOCK` (`US-04`) và xử lý sạch 3 hành động `resolve_alert` (`US-05`).
4. `Alt+Q` chụp vùng chat (`US-28`) và watcher `Downloads`/`Zalo Received Files` cảnh báo file `.pdf.exe` + trích link `.pdf` (`US-29`) hoạt động ổn định.
5. `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings` và `cargo test` pass 100%.

## Out of Scope (Deferred)

- **SQLite community blacklist/whitelist auto-sync (`US-24`), local pre-filter `< 10ms` đầy đủ (`US-26`), hỗ trợ đầy đủ Firefox/Telegram (`US-25`), Remote-Access Guard AnyDesk/UltraViewer/TeamViewer (`US-30`):** Triển khai ở V1.1 (hạn 30/11–01/12) ngay sau khi luồng MVP chạy thông suốt.
- **Hỗ trợ macOS / Linux Desktop:** Ngoài phạm vi V1 (hệ điều hành đích là Windows 10/11).

## Open Questions

1. Khi người dùng bấm **"Đóng trang & Chặn"** (`CLOSE_AND_BLOCK` — `US-05`) trên Overlay, Kỳ muốn chặn cục bộ trong bộ nhớ/SQLite của app (hiện lại Overlay ngay nếu mở lại URL đó) thay vì sửa file `C:\Windows\System32\drivers\etc\hosts` (để app **không cần chạy quyền Administrator**)? *(Khuyến nghị: Chặn ở tầng app + gửi `Ctrl+W` đóng tab trình duyệt, không yêu cầu quyền Admin để đạt onboarding `< 60s`.)*
