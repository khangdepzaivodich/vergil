# Implementation Plan: Vergil Desktop Protection Completion (V1 Remaining Slices)

Source specs:
- [spec/SPEC-desktop-watcher.md](../spec/SPEC-desktop-watcher.md)
- [spec/SPEC-ui-web-demo.md](../spec/SPEC-ui-web-demo.md)
- Shipped foundation specs: [spec/SPEC-shared-contract.md](../spec/SPEC-shared-contract.md), [spec/SPEC-agent-harness.md](../spec/SPEC-agent-harness.md), [spec/SPEC-scam-detectors.md](../spec/SPEC-scam-detectors.md), [spec/SPEC-feedback-intel.md](../spec/SPEC-feedback-intel.md), [spec/SPEC-laya-local-triage.md](../spec/SPEC-laya-local-triage.md), [spec/SPEC-active-browser-monitor.md](../spec/SPEC-active-browser-monitor.md)

## Overview

Phần lõi Backend/AI của Khang (4 crates `shared-contract`, `agent-harness` + embedded local `laya-rs2`, `scam-detectors`, `feedback-intel` + PostgreSQL 16), Active Browser Watcher (Windows UIA + Z-order), và khung giao diện Light Theme (`MonitorView`, `HistoryView`, `ProviderSettingsView`) đã hoàn tất và qua toàn bộ gates + E2E thật.

Plan này chia nhỏ **phần năng lực MVP còn lại** của `desktop-watcher` và `ui-web-demo` thành các **lát cắt dọc (vertical slices)** độc lập, mỗi task `<= 5` file, có checkpoint kiểm chứng rõ ràng sau từng phase. **Trạng thái plan: IN PROGRESS (code complete) — đã hoàn tất 100% code và unit/CI tests cho `desktop-watcher` (Tasks 1–8 + hàng đợi cảnh báo `VecDeque` + chuyển tệp vào Thùng rác có xác nhận + lưu ảnh chụp cục bộ SQLite `local_scan_images`), `ui-web-demo` (Task 3 Vitest `AlertViews.test.tsx`, Task 9 `HistoryView` lọc/phân trang/`MonthlyStats` + xem lại ảnh chụp cục bộ, Web Demo `MonitorView` quét URL/Chat/Ảnh, `OverlayView`, `ToastView`), và nâng cấp backend/AI (Amazon Bedrock Converse, hiệu chỉnh prompt `FormVisualAgent`, `Safe Public HTML Fetcher` `HTML_FETCH_ENABLED`); còn E2E live trên app thực tế (Checkpoint 2–3), build/cài NSIS `.exe` (`US-06`), và review cuối với Khang.**

## Architecture Decisions

- **Cắt lát dọc theo luồng người dùng thay vì tầng kỹ thuật:** Mỗi phase hoàn thiện trọn vẹn 1 trải nghiệm (Rust native Tauri + IPC + React route/view) để test end-to-end ngay sau từng phase.
- **Không cần quyền Administrator khi chặn tab (`CLOSE_AND_BLOCK`):** Gửi phím tắt đóng tab an toàn tới đúng cửa sổ trình duyệt vừa phát hiện kết hợp chặn cục bộ trong bộ nhớ/SQLite của app thay vì sửa file Windows `hosts` (đạt mục tiêu onboarding `< 60s` — `US-06`).
- **Tách cửa sổ Tauri riêng cho `overlay` và `toast`:** Giữ cửa sổ `main` cho Dashboard/Monitor; cửa sổ `overlay` bật Always-on-top chỉ khi `OVERLAY_BLOCK` + `STRICT_GUARD` (`US-04`), còn `toast` mở không cướp focus bàn phím (`focus: false` — `US-15`).
- **Trích xuất PDF cục bộ tại máy người dùng:** Đọc text/URI từ file `.pdf` (`<= 20 MB`) bằng Rust ngay trên máy rồi chỉ gửi `extractedPdfText` + `extractedUrls` lên `POST /api/v1/scans`, không upload file nhị phân nặng (`US-29`).

## Task List

*(Chi tiết Acceptance Criteria, Verification, Dependencies và Files của từng task nằm trong [tasks/todo.md](./todo.md).)*

### Phase 0: Completed Baseline (Shipped & Verified)
- [x] `shared-contract`, `agent-harness` (BYOK + CLI harnesses + embedded local `laya-rs2`), `scam-detectors` (4 agents + 2-stage `TriageEngine`), `feedback-intel` (PostgreSQL 16 + `channel_thresholds` + community `ThreatLookup`)
- [x] `desktop-watcher` Active Browser Watcher (`x-win` + Windows UIA + Z-order + `sysinfo` Remote-Access) + Light Desktop Shell (`MonitorView`, `HistoryView`, `ProviderSettingsView`)

### Phase 1: System Tray & Always-on-top Alert Intervention (`US-04`, `US-05`, `US-13`, `US-15`)
- [x] Task 1: Add System Tray icon, menu, and close-to-tray behavior (`US-13`)
- [x] Task 2: Add dedicated Always-on-top Overlay & non-focus-stealing Toast Tauri windows (`US-04`, `US-15`)
- [x] Task 3: Build `/overlay` and `/toast` React views wired to `resolve_alert` (`US-02`, `US-03`, `US-05`)

### Checkpoint 1: After Tasks 1–3
- [x] `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings` và `cargo test` pass
- [x] `pnpm run lint`, `pnpm run typecheck`, `pnpm run build:web` pass
- [x] E2E thật trên Windows 11: mở `https://momo-vn.com/qua` → Overlay Always-on-top tự bật trên trình duyệt, bấm 3 nút hành động (`CLOSE_AND_BLOCK`, Copy hỏi người thân, `CONTINUE_ANYWAY`) hoạt động sạch
- [ ] Review với Khang trước khi qua Phase 2

### Phase 2: Downloads & Zalo Received Files Guard (`US-29`)
- [x] Task 4: Implement read-only `Downloads` & `Zalo Received Files` watcher with double-extension & `MZ` magic-byte check
- [x] Task 5: Add local `.pdf` text & URI extraction (`<= 20 MB`) wired to `POST /api/v1/scans` and alert windows

### Checkpoint 2: After Tasks 4–5
- [x] Unit tests cho đuôi kép (`.pdf.exe`, `.docx.lnk`, unicode RLO `\u{202E}`), header `MZ` giả `.pdf`, và fixture `.pdf` pass 100%
- [x] Manual check trên Windows 11: thả file `test.pdf.exe` vào `Downloads` → cảnh báo hiện `< 100ms` *(đã kiểm thử thực tế trên Windows với file `.exe` đổi đuôi thành `.pdf` trong `Downloads` → bắt header `MZ` `< 10ms` & bật cửa sổ `overlay`)*
- [ ] Review với Khang trước khi qua Phase 3

### Phase 3: Zalo/WhatsApp `Alt+Q` Region Capture (`US-28`)
- [x] Task 6: Register global shortcut `Alt+Q` and transparent snip capture window returning cropped PNG `base64` *(đã xong phần Rust `snip_capture.rs` & `SnipView.tsx` ở `apps/web`)*
- [x] Task 7: Wire `Alt+Q` capture to `POST /api/v1/scans` (`CHAT_IMAGE`) and display Vision result in Overlay/Toast *(đã hoàn thiện luồng Backend `Orchestrator` + Desktop `snip_capture.rs`/`window_manager.rs`/`commands.rs` + UI `ToastView.tsx`/`OverlayView.tsx`/`MonitorView.tsx`, bao gồm thông báo lỗi trung thực + nút **Kết nối AI**)*

### Checkpoint 3: After Tasks 6–7
- [ ] `Alt+Q` chụp vùng khung chat/bill giả MoMo trên Windows 11 → gọi Vision `FormVisualAgent` và hiển thị cảnh báo + câu hỏi kiểm chứng
- [ ] Xác nhận ảnh chụp gốc không xuất hiện trong log hoặc PostgreSQL server *(trên thiết bị người dùng chỉ lưu tối đa 100 ảnh chụp cục bộ trong SQLite `local_scan_images` để xem lại trong Lịch sử)*

### Phase 4: Local SQLite History, Community Sync & Monthly Stats (`US-24`, `US-27`)
- [x] Task 8: Add local `rusqlite` store for offline history, community threat delta sync (`GET /api/v1/threats`), and real `get_monthly_stats`
- [x] Task 9: Surface real monthly protection stats in Desktop Dashboard & verify full regression suite *(đã nối `get_monthly_stats()` trong `HistoryView.tsx`, đổi nhãn nút `OverlayView.tsx` theo `channel`, chạy toàn bộ 11 gates & cập nhật `capability-map.md`)*

### Checkpoint 4: Complete (V1 Ready)
- [x] Toàn bộ gates Rust (`fmt`, `clippy -D warnings`, `test --workspace`, Tauri `clippy`/`test`) và JS/TS (`lint`, `typecheck`, `test:coverage`, `build:web`, `audit:js`) pass 100%
- [x] Cập nhật `Status: implemented` trong `spec/capability-map.md`
- [ ] Review cuối với Khang

## Risks and Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Cửa sổ `toast` vô tình cướp focus khi người dùng đang gõ ở Chrome/Zalo | High | Cấu hình `focus: false` và `alwaysOnTop: true` trên Tauri window `toast`, kiểm thử thủ công khi đang gõ text |
| File tải về đang ghi dở (`.crdownload` / `.tmp`) kích hoạt `notify` sớm hoặc lỗi khóa file | Med | Bỏ qua đuôi tạm trình duyệt và debounce `300ms` trước khi đọc magic bytes / parse PDF |
| `Alt+Q` trùng phím tắt ứng dụng đang mở trên Windows | Med | Bắt lỗi đăng ký `tauri-plugin-global-shortcut` không làm crash app và ghi log rõ ràng |
| Gửi `Ctrl+W` khi `CLOSE_AND_BLOCK` nhắm nhầm cửa sổ nếu người dùng đã chuyển cửa sổ khác | High | Chỉ gửi khi xác nhận lại `HWND` trình duyệt mục tiêu còn tồn tại, nếu không chỉ kích hoạt chặn cục bộ cho host đó |

## Open Questions

1. Bạn muốn ưu tiên duyệt và triển khai **Phase 1 (System Tray + Always-on-top Overlay/Toast)** trước, hay chuyển quyền Phase 1–4 này cho Kỳ/Chương và bạn tập trung hoàn thiện hạng mục khác?
2. Với `CLOSE_AND_BLOCK` (`US-05`), bạn xác nhận cơ chế **gửi `Ctrl+W` tới đúng tab trình duyệt + chặn cục bộ trong app** (không cần quyền Administrator, không sửa file `hosts`) là đúng ý chứ?
