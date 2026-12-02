# Tasks: Vergil Desktop Protection Completion (V1 Remaining Slices)

> Plan nguồn: [tasks/plan.md](./plan.md) · Trạng thái: **IN PROGRESS (Code complete cho Tasks 1–9 + hợp nhất Desktop-only + embedded backend & đóng gói NSIS `.exe` All-in-One + tab Kiểm tra hàng loạt + danh sách chặn/tin cậy trực tiếp + Self-Learning Loop + Universal Multi-Provider AI API Key & live model discovery + cảnh báo mất kết nối AI + README TheBigThree; còn E2E live Checkpoint 2–3 và review cuối)**

---

## Task 1: Add System Tray icon, menu, and close-to-tray behavior (`US-13`)

**Description:** Thêm biểu tượng Vergil ở Windows System Tray với menu bật/tắt bảo vệ 1 click, mở lại cửa sổ chính, và thoát hẳn ứng dụng; đổi hành vi nút đóng (`X`) của cửa sổ `main` thành ẩn xuống khay hệ thống để bảo vệ nền không bị tắt nhầm.

**Acceptance criteria:**
- [x] Khởi chạy Desktop App hiển thị icon Vergil trong Windows System Tray với menu `Mở Vergil`, `Tạm dừng / Bật bảo vệ`, `Thoát`.
- [x] Bấm `Tạm dừng / Bật bảo vệ` trên tray cập nhật `ProtectionStatus` và phát sự kiện `vergil://protection-changed` đồng bộ ngay với UI.
- [x] Bấm nút `X` trên cửa sổ `main` ẩn cửa sổ xuống tray thay vì thoát tiến trình; bấm `Thoát` ở tray tắt ứng dụng sạch.

**Verification:**
- [x] Lint pass: `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings`
- [x] Tests pass: `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml`
- [x] Manual check: Chạy `pnpm run dev:all`, đóng cửa sổ chính bằng `X`, xác nhận icon vẫn ở tray và bấm mở lại được.

**Dependencies:** None

**Files likely touched:**
- `apps/desktop/src-tauri/Cargo.toml`
- `apps/desktop/src-tauri/src/tray.rs`
- `apps/desktop/src-tauri/src/lib.rs`
- `apps/desktop/src-tauri/tauri.conf.json`

**Estimated scope:** Medium (4 files)

---

## Task 2: Add dedicated Always-on-top Overlay & non-focus-stealing Toast Tauri windows (`US-04`, `US-15`)

**Description:** Tạo module điều phối đa cửa sổ trong Tauri (`window_manager.rs`) để tự động mở cửa sổ `overlay` (Always-on-top, frameless) khi nhận `OVERLAY_BLOCK` ở chế độ `STRICT_GUARD`, và mở cửa sổ `toast` góc dưới phải (`focus: false`) khi nhận `TOAST_WARN` hoặc chế độ `WARN_ONLY`; lưu báo cáo cảnh báo hiện hành để frontend đọc qua IPC.

**Acceptance criteria:**
- [x] Khi `browser_watcher` nhận `ScanReport` mức `OVERLAY_BLOCK` (mode `STRICT_GUARD`), cửa sổ `overlay` hiển thị Always-on-top đè lên trình duyệt với tuyến `/overlay`.
- [x] Khi nhận `TOAST_WARN` hoặc mode `WARN_ONLY`, cửa sổ `toast` hiện góc dưới phải với `focus: false` và không cướp con trỏ gõ phím.
- [x] IPC `resolve_alert(scanId, action)` đóng cửa sổ `overlay`/`toast`, ghi nhớ `CONTINUE_ANYWAY` (15 phút) hoặc kích hoạt đóng tab an toàn cho `CLOSE_AND_BLOCK`.

**Verification:**
- [x] Lint pass: `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings`
- [x] Tests pass: `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml`
- [x] Manual check: Gửi báo cáo `OVERLAY_BLOCK` và `TOAST_WARN` kiểm chứng vị trí, độ ưu tiên z-order và không cướp focus.

**Dependencies:** Task 1

**Files likely touched:**
- `apps/desktop/src-tauri/src/window_manager.rs`
- `apps/desktop/src-tauri/src/browser_watcher.rs`
- `apps/desktop/src-tauri/src/commands.rs`
- `apps/desktop/src-tauri/tauri.conf.json`
- `apps/desktop/src-tauri/capabilities/default.json`

**Estimated scope:** Medium (5 files)

---

## Task 3: Build `/overlay` and `/toast` React views wired to `resolve_alert` (`US-02`, `US-03`, `US-05`)

**Description:** Bổ sung định tuyến gọn nhẹ trong `apps/web` cho `/overlay` và `/toast` theo đúng Light Theme chuẩn native desktop: hiển thị `RiskBadge`, giải thích tiếng Việt, bằng chứng, 1–2 câu hỏi tự kiểm chứng và 3 nút hành động (`Đóng trang & Chặn`, `Sao chép hỏi người thân`, `Vẫn tiếp tục`).

**Acceptance criteria:**
- [x] Tuyến `/overlay` render đầy đủ `RiskBadge`, `headlineVi`, `explanationVi`, `reasonsVi`, `verifyQuestions` và 3 nút hành động gắn IPC `resolve_alert` *(kèm badge hàng đợi `1/N`, nút phản hồi đúng/nhầm `US-08`, và xác nhận 2 bước chuyển tệp vào Thùng rác)*.
- [x] Tuyến `/toast` render thẻ cảnh báo gọn có lý do chính, câu hỏi kiểm chứng gọn, nút đóng và mở chi tiết trên cửa sổ chính.
- [x] Có unit tests bằng Vitest kiểm chứng render `OverlayView` / `ToastView` / `HistoryView` (kèm tải xem trước ảnh chụp cục bộ) / `MonitorView` (`apps/web/src/views/AlertViews.test.tsx` — 5/5 test pass).

**Verification:**
- [x] Lint, typecheck & unit tests pass: `pnpm run lint && pnpm run typecheck && pnpm run test`
- [x] Build pass: `pnpm run build:web`
- [ ] Manual check: Mở `http://localhost:5173/#/overlay` và kích hoạt qua Tauri Desktop thật.

**Dependencies:** Task 2

**Files likely touched:**
- `apps/web/src/App.tsx`
- `apps/web/src/views/OverlayView.tsx`
- `apps/web/src/views/ToastView.tsx`

**Estimated scope:** Medium (3 files)

---

## Checkpoint 1: After Tasks 1–3
- [x] `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings` pass 0 warning
- [x] `pnpm run lint`, `pnpm run typecheck`, `pnpm run build:web` pass 100%
- [x] E2E thật trên Windows 11: mở `https://momo-vn.com/qua` trên Brave/Edge → Overlay Always-on-top bật lên, bấm 3 nút hành động hoạt động sạch, đóng `main` ẩn xuống tray không mất bảo vệ
- [ ] Review với Khang trước khi sang Phase 2

---

## Task 4: Implement read-only `Downloads` & `Zalo Received Files` watcher (`US-29`)

**Description:** Dùng `notify` theo dõi chế độ chỉ đọc (read-only) thư mục `%USERPROFILE%\Downloads` và `%USERPROFILE%\Documents\Zalo Received Files`, phát hiện tức thì `< 10ms` tệp đuôi kép nguy hiểm (`.pdf.exe`, `.docx.lnk`, `.doc.scr`, ký tự đảo chiều Unicode RLO `\u{202E}`) và tệp giả `.pdf` có magic bytes `MZ` (PE executable).

**Acceptance criteria:**
- [x] Bỏ qua các tệp tải dở (`.crdownload`, `.part`, `.tmp`) và debounce `300ms`.
- [x] Phát hiện tệp đuôi kép, RLO `\u{202E}`, và header `MZ` trong file mang đuôi `.pdf` → kích hoạt cảnh báo `CRITICAL` / `OVERLAY_BLOCK` ngay mà không sửa/xóa tệp của người dùng.
- [x] Tôn trọng trạng thái `is_enabled == false` (dừng gửi quét khi tạm tắt bảo vệ).

**Verification:**
- [x] Unit tests pass: `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml file_guard`
- [x] Lint pass: `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings`
- [x] Manual check: Tạo file giả `HoaDon.pdf.exe` trong `Downloads` → Overlay bật `< 100ms`.

**Dependencies:** Task 2

**Files likely touched:**
- `apps/desktop/src-tauri/Cargo.toml`
- `apps/desktop/src-tauri/src/file_guard.rs`
- `apps/desktop/src-tauri/src/lib.rs`

**Estimated scope:** Medium (3 files)

---

## Task 5: Add local `.pdf` text & URI extraction wired to `POST /api/v1/scans` (`US-29`)

**Description:** Bổ sung bộ trích xuất cục bộ văn bản (`<= 20_000` ký tự) và URI ẩn bên trong tệp `.pdf` (`<= 20 MB`) vào `file_guard.rs`, gửi `ScanInput::File` lên `POST /api/v1/scans` để Domain Agent & Content Agent phân tích trước khi người dùng mở file.

**Acceptance criteria:**
- [x] File `.pdf` hợp lệ `<= 20 MB` được trích xuất text và danh sách URL (`<= 20` URL), gửi `ScanInput::File` lên backend và phát `vergil://scan-completed`.
- [x] File `> 20 MB` hoặc `.pdf` lỗi cấu trúc được bỏ qua an toàn có log cảnh báo, không làm crash watcher.
- [x] Unit test dùng fixture PDF nhỏ chứng minh trích đúng text và URL ẩn.

**Verification:**
- [x] Unit tests pass: `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml file_guard`
- [x] Lint pass: `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings`

**Dependencies:** Task 4

**Files likely touched:**
- `apps/desktop/src-tauri/Cargo.toml`
- `apps/desktop/src-tauri/src/file_guard.rs`
- `apps/desktop/src-tauri/src/commands.rs`

**Estimated scope:** Medium (3 files)

---

## Checkpoint 2: After Tasks 4–5
- [x] Toàn bộ unit tests `file_guard` pass (đuôi kép, RLO, `MZ` header, PDF text/URI)
- [ ] Manual check thả file `.pdf` chứa link giả mạo vào `Downloads` → Backend trả `ScanReport` và hiện cảnh báo đúng *(chờ backend có DB + LLM key để test luồng live)*
- [ ] Review với Khang trước khi sang Phase 3

---

## Task 6: Register global shortcut `Alt+Q` and transparent snip capture (`US-28`)

**Description:** Đăng ký phím tắt toàn cục `Alt+Q` (`tauri-plugin-global-shortcut`) mở cửa sổ chụp vùng màn hình trong suốt (`snip`) cho phép người dùng khoanh vùng khung chat Zalo/WhatsApp hoặc ảnh bill chuyển khoản, cắt ảnh vùng chọn bằng `xcap` ra PNG `base64` trong bộ nhớ.

**Acceptance criteria:**
- [x] Nhấn `Alt+Q` từ bất kỳ ứng dụng nào (Zalo PC, WhatsApp, trình duyệt) mở overlay chọn vùng chụp; bấm `Esc` hủy sạch. *(đã xong phần Rust `snip_capture.rs`, global shortcut `Alt+Q` & `SnipView.tsx`)*
- [x] Cắt đúng tọa độ DPI màn hình (hỗ trợ Windows scaling 100%/125%/150%) và giới hạn kích thước `< 5 MB` base64.
- [x] Không gửi hay lưu ảnh chụp thô xuống log hoặc PostgreSQL server *(lưu tối đa 100 ảnh chụp cục bộ trong SQLite `local_scan_images` trên thiết bị để xem lại trong Lịch sử)*.

**Verification:**
- [x] Lint pass: `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings`
- [x] Build web pass: `pnpm run build:web`
- [x] Manual check: Nhấn `Alt+Q`, kéo chọn vùng màn hình và xác nhận trả về PNG hợp lệ.

**Dependencies:** Task 2

**Files likely touched:**
- `apps/desktop/src-tauri/Cargo.toml`
- `apps/desktop/src-tauri/src/snip_capture.rs`
- `apps/desktop/src-tauri/src/lib.rs`
- `apps/web/src/views/SnipView.tsx`
- `apps/web/src/App.tsx`

**Estimated scope:** Medium (5 files)

---

## Task 7: Wire `Alt+Q` capture to `CHAT_IMAGE` scan and Overlay/Toast display (`US-12`, `US-18`, `US-28`)

**Description:** Nối ảnh PNG `base64` từ `snip_capture` sang `POST /api/v1/scans` (`channel: CHAT_IMAGE`, `ScanInput::Chat { imageBase64 }`) để `FormVisualAgent` (Vision LLM) phân tích giao diện/bill giả mạo ngân hàng/MoMo/Shopee và hiển thị kết quả cảnh báo ngay lập tức.

**Acceptance criteria:**
- [x] Hoàn tất khoanh vùng bằng `Alt+Q` tự động gọi `POST /api/v1/scans` và phát `vergil://scan-started` / `vergil://scan-completed`.
- [x] Nếu Vision LLM chưa cấu hình hoặc trả lỗi, hiển thị thông báo lỗi trung thực kèm nút mở **Kết nối AI** (không bịa kết quả).
- [x] Nếu phát hiện rủi ro `HIGH`/`CRITICAL`, bật cửa sổ Overlay với giải thích và 1–2 câu hỏi kiểm chứng.

**Verification:**
- [x] Lint & test pass: `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings && pnpm run lint && pnpm run typecheck`
- [ ] Manual check: Dùng `Alt+Q` chụp một ảnh giao diện/bill thử nghiệm và xác nhận kết quả hiển thị đầy đủ.

**Dependencies:** Task 3, Task 6

**Files likely touched:**
- `apps/desktop/src-tauri/src/snip_capture.rs`
- `apps/desktop/src-tauri/src/commands.rs`
- `apps/web/src/views/SnipView.tsx`

**Estimated scope:** Small (3 files)

---

## Checkpoint 3: After Tasks 6–7
- [ ] Luồng `Alt+Q` → Vision `FormVisualAgent` → Overlay/Toast hoạt động end-to-end trên Windows 11
- [ ] Xác nhận ảnh gốc không xuất hiện trong log hoặc PostgreSQL
- [ ] Review với Khang trước khi sang Phase 4

---

## Task 8: Add local SQLite cache, community threat delta sync & real `get_monthly_stats` (`US-24`, `US-27`)

**Description:** Tích hợp `rusqlite` (`bundled`) trong Desktop App để lưu lịch sử quét cục bộ, đồng bộ tăng dần danh sách đen/trắng cộng đồng qua `GET /api/v1/threats?updatedAfter=...`, và thay thế `get_monthly_stats()` đang trả lỗi bằng truy vấn SQLite thật theo tháng hiện tại (`YYYY-MM`).

**Acceptance criteria:**
- [x] `local_store.rs` tạo bảng `local_scans`, `local_threats`, `sync_cursor` và pass unit tests lưu/đọc/đếm theo `Web`/`Chat`/`File`.
- [x] Tác vụ nền định kỳ đồng bộ `GET /api/v1/threats` lưu cursor `updatedAfter` để không tải lại toàn bộ.
- [x] `get_monthly_stats()` trả đúng `MonthlyStats` cho tháng hiện tại từ SQLite thật (không hardcode).

**Verification:**
- [x] Unit tests pass: `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml local_store`
- [x] Lint pass: `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings`

**Dependencies:** Task 2

**Files likely touched:**
- `apps/desktop/src-tauri/Cargo.toml`
- `apps/desktop/src-tauri/src/local_store.rs`
- `apps/desktop/src-tauri/src/commands.rs`
- `apps/desktop/src-tauri/src/lib.rs`

**Estimated scope:** Medium (4 files)

---

## Task 9: Surface real monthly stats in Desktop UI & run full regression verification (`US-27`)

**Description:** Hiển thị số liệu thật từ `get_monthly_stats()` một cách tinh gọn trong `HistoryView` (khi chạy ở chế độ Desktop) và chạy toàn bộ regression gates (Rust workspace, Tauri desktop, TypeScript contracts/web, E2E) + cập nhật trạng thái hoàn thành trong `spec/capability-map.md`.

**Acceptance criteria:**
- [x] `HistoryView` hiển thị đúng tổng mối đe dọa đã chặn tháng hiện tại theo dữ liệu thật từ `get_monthly_stats()` (ẩn gọn nếu ở Web mode hoặc lỗi).
- [x] Toàn bộ gates CI (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, Tauri `clippy` & `test`, `pnpm run lint`, `typecheck`, `test:coverage`, `build:web`, `audit:js`) pass 100%.
- [x] Cập nhật `spec/capability-map.md` phản ánh đúng trạng thái `implemented`.

**Verification:**
- [x] Full Rust + Tauri + JS/TS verification suite pass 0 warning / 0 error.

**Dependencies:** Task 8

**Files likely touched:**
- `apps/web/src/views/HistoryView.tsx`
- `spec/capability-map.md`

**Estimated scope:** Small (2 files)

---

## Checkpoint 4: Complete (V1 Ready)
- [x] Toàn bộ 9 tasks đã hoàn thiện code và pass toàn bộ gates tự động (`cargo fmt --all -- --check`, `cargo clippy --workspace` & desktop `-D warnings`, `cargo test --workspace` 55 passed / 2 ignored live-only, Tauri desktop 44/44 passed, `pnpm run lint`, `typecheck`, `test` 10+5 passed, `build:web`) *(lưu ý các mục kiểm thử thủ công E2E Checkpoint 2–3 vẫn giữ `- [ ]` chờ chạy live)*
- [ ] Không có fallback/hardcode giả, không lộ secret, mọi spec khớp code 100% *(chờ chạy kiểm chứng live + review cuối với Khang)*
- [ ] Review cuối cùng với Khang
