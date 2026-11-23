# Spec Delta: Honest AI Pipeline, Active Browser Watcher & Light Monitor UI

Status: implemented

## Objective

1. Loại bỏ hoàn toàn mọi logic hardcode/fallback giả ở backend và desktop (không regex giả AI, không `fallback_explain` tự bịa lời giải thích, không in-memory DB giả PostgreSQL, không số liệu tháng hardcode).
2. Chuyển luồng sử dụng chính của Desktop App từ copy-paste URL thủ công sang **tự động phát hiện tab trình duyệt đang mở theo thời gian thực** (Chrome, Edge, Brave, Cốc Cốc, Firefox, Opera) bằng Windows UI Automation + Z-order tracking, nối trực tiếp vào tầng lọc `POST /api/v1/triage` và `POST /api/v1/scans`.
3. Hoàn thiện đủ 10 User Stories backend/AI (`US-11`, `US-12`, `US-16`..`US-23`), gồm: kiểm tra TLS/SSL thật trong `DomainAgent`, phân tích cả web + chat Zalo/WhatsApp + PDF có che PII trong `ContentAgent`, lưu bền vững `channel_thresholds` và nối `ThreatLookup` cộng đồng vào `DomainAgent`/`RiskFusionPolicy`.
4. Thiết kế lại giao diện desktop theo **Light Theme chuẩn native app** tối giản, không chứa debug chrome hay nhãn thừa.

## Current Behavior

Trước thay đổi này ([SPEC-scam-detectors.md](./SPEC-scam-detectors.md), [SPEC-feedback-intel.md](./SPEC-feedback-intel.md), [SPEC-desktop-watcher.md](./SPEC-desktop-watcher.md)):
- `Orchestrator` có `fallback_explain`, `ContentAgent` có regex hardcode và bỏ qua `Chat.text`, `IntelStore` có `MemoryState` fallback giả PostgreSQL.
- `apps/web` dùng dark theme kèm màn copy-paste URL (`QuickScanPanel`) và thông tin kỹ thuật dư trên header/sidebar.
- `apps/desktop` chưa có background watcher bắt URL trình duyệt thật.

## New Behavior

1. **Honest Error Propagation:** `Orchestrator::analyze` trả `Result<ScanReport, HarnessError>` (`503`/`504`/`429`), `IntelStore` trả `IntelError::DatabaseNotConfigured` (`503`) khi thiếu `DATABASE_URL`, `get_monthly_stats` trả lỗi chưa implement thay vì dữ liệu giả `"2026-11"`.
2. **Full 10-Story Detection Loop:**
   - `DomainAgent` bổ sung live TLS/SSL check (`TLS_CERTIFICATE_INVALID`) và tra cứu `ThreatLookup` cộng đồng (`COMMUNITY_BLACKLIST_MATCH` / `COMMUNITY_WHITELIST_MATCH`).
   - `ContentAgent` phân tích thuần LLM (có `redact_sensitive_text` + `<untrusted_data>`) cho cả Web, Zalo/WhatsApp chat và PDF.
   - `IntelStore` lưu và nạp lại `channel_thresholds` từ PostgreSQL (`0002_adaptive_thresholds.sql`) khi khởi động (`hydrate_from_db`).
3. **Real-Time Active Browser Watcher (`apps/desktop/src-tauri/src/browser_watcher.rs`):**
   - Dùng `x-win` + `uiautomation` (Windows UIA: `Ctrl+L` AccessKey, `ControlType::Document`, `urlbar-input`, `Edit` fallback) + Z-order fallback khi Vergil mở song song; phân biệt chính xác `Brave` với `Cốc Cốc`; dò tiến trình remote-access (`AnyDesk`/`UltraViewer`/`TeamViewer`/`RustDesk`) qua `sysinfo`.
   - Phát sự kiện `vergil://active-browser`, `vergil://scan-started`, `vergil://browser-activity`, `vergil://scan-completed`.
4. **Clean Light-Theme Desktop Shell (`apps/web/src/`):**
   - Bố cục sidebar trái `#f7f8fa` + viewport trắng `#ffffff`, 3 tab **Giám sát** ([MonitorView.tsx](../apps/web/src/views/MonitorView.tsx)), **Lịch sử** ([HistoryView.tsx](../apps/web/src/views/HistoryView.tsx)), **Kết nối AI** ([ProviderSettingsView.tsx](../apps/web/src/views/ProviderSettingsView.tsx)), bỏ hoàn toàn form nhập URL/chat/ảnh/tệp thủ công và thanh trạng thái/endpoint debug.

## Success Criteria

- [x] Không còn `fallback_explain`, regex giả AI, `MemoryState` in-memory fallback, hay preset/mock hardcode trong luồng production.
- [x] E2E live trên Windows 11 với Microsoft Edge thật pass 3/3 kịch bản (`github.com` bỏ qua `0ms`, `example.com` Laya bỏ qua, `momo-vn.com` quét 4 agents → lưu PostgreSQL 16 → `GET /api/v1/scans` → `POST /api/v1/feedback`).
- [x] Unit test xác nhận `brave.exe` / `"Brave Browser"` trả đúng `"Brave"` (không nhầm `"Cốc Cốc"`).
- [x] Toàn bộ Rust workspace tests (`38/38`), Tauri desktop clippy & tests (`2/2`), JS/TS lint/typecheck/tests (`8/8`, 98.52% lines) và `vite build` pass 100%.

## Boundaries

- **Always:** Giữ `redact_sensitive_text` trước mọi lời gọi LLM/Laya; giữ `cargo clippy -- -D warnings` 0 warning.
- **Never:** Lưu nội dung đoạn chat gốc hay ảnh base64 vào PostgreSQL hoặc log; không nuốt lỗi provider/DB bằng dữ liệu giả.
