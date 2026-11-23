# Spec Delta: Embedded Local Laya System 1 Pre-Filter

Status: implemented

## Objective

Thêm lớp lọc System 1 siêu nhẹ trước khi gọi pipeline 4 AI Agents nặng để tránh quét lặp các trang web thông thường (đọc báo, blog, tài liệu, video) khi Desktop Watcher phát hiện tab trình duyệt theo thời gian thực. Nhúng trực tiếp engine Rust thuần (`laya-rs2` trên `candle`) vào `backend-server` để chạy 100% local không cần server phụ hay API key, đồng thời giữ tùy chọn `REMOTE_HTTP` (`/v1/systemone`).

## Current Behavior

Trước thay đổi này ([SPEC-agent-harness.md](./SPEC-agent-harness.md), [SPEC-scam-detectors.md](./SPEC-scam-detectors.md)):
- Mọi URL đều đi trực tiếp vào `POST /api/v1/scans` và kích hoạt song song 3 specialist agents + Explainer LLM.
- Chưa có endpoint `POST /api/v1/triage` hay tích hợp mô hình quyết định System 1 cục bộ.

## New Behavior

1. **Contract (`shared-contract` + `packages/contracts`):**
   - Bổ sung `TriageRequest`, `TriageResponse`, `TriageDecision`, `TriageSource`, `TestLayaResponse`, và `LayaModeDto` (`LOCAL_EMBEDDED` | `REMOTE_HTTP`) trong `ProviderSettingsResponse` / `UpdateProviderSettingsRequest`.
2. **Embedded Local Engine (`crates/agent-harness/src/triage.rs`):**
   - Tích hợp `laya-rs2 = "0.4"` (`default-features = false`, `candle-core`, `candle-nn`, `tokenizers`).
   - Tự tải nguyên tử (`.part` → `rename`) checkpoint `convaiinnovations/laya-multilingual` (322M tham số, hỗ trợ tiếng Việt) một lần duy nhất về `%LOCALAPPDATA%\vergil\models\laya-multilingual` (Windows) hoặc `$XDG_CACHE_HOME/vergil/models/...` (Linux/macOS), tự warmup nền khi `backend-server` khởi động, chạy suy luận trên `tokio::task::spawn_blocking`.
   - Cấu hình `opt-level = 3` trong `[profile.dev.package.*]` cho `candle-core`, `candle-nn`, `gemm*`, `laya-rs2` để giữ tốc độ suy luận cục bộ ổn định ở dev mode.
3. **2-Stage Triage Gate (`crates/scam-detectors/src/triage_gate.rs` + `POST /api/v1/triage`):**
   - Tầng 1 (`< 1ms`): bỏ qua trang nội bộ/LAN (`SKIP_INTERNAL`), bỏ qua domain chính thức & phổ biến tin cậy (`SKIP_OFFICIAL_WHITELIST`), áp dụng whitelist/blacklist cộng đồng (`US-22`), đẩy quét ngay domain lookalike/IP trực tiếp/`http://` (`SCAN_LOOKALIKE`).
   - Tầng 2 (`LAYA_SYSTEM_ONE`): dùng `LocalLayaRuntime` (hoặc `LayaSystemOneClient` nếu chọn `REMOTE_HTTP`) phân loại `benign_routine` vs `sensitive_financial` / `scam_or_phishing`. Trang thông thường trả `SKIP_LAYA_BENIGN`; trang nhạy cảm/lừa đảo trả `SCAN_LAYA_SUSPICIOUS`.
4. **Runtime Settings UI (`apps/web/src/views/ProviderSettingsView.tsx`):**
   - Bổ sung mục **Lớp lọc Laya System 1** cho phép bật/tắt, chọn `Chạy Local (nhúng Rust)` vs `HTTP API`, chọn checkpoint (`multilingual` / `typed-decisions`), đặt ngưỡng kích hoạt, xem trạng thái `đã tải trên máy`, và bấm **Kiểm tra Laya** (`POST /api/v1/triage/test`).

## Success Criteria

- [x] `POST /api/v1/triage` bỏ qua trang nội bộ & domain tin cậy trong `< 5ms` (`LOCAL_GATE`).
- [x] `LocalLayaRuntime` tải và nạp thành công `convaiinnovations/laya-multilingual` hoàn toàn cục bộ không cần API key hay tiến trình phụ.
- [x] Benchmark thực tế trên 6 URL mẫu (docs EN, nấu ăn VN, tin tức VN, đăng nhập ngân hàng, lừa đảo OTP VN, chuyển khoản gấp VN) phân loại chính xác 6/6 (`~925–1070ms` trên CPU).
- [x] `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `pnpm run test:coverage` pass 100%, không phá vỡ `POST /api/v1/scans` hiện có.

## Boundaries

- **Always:** Che PII trước khi đưa URL/tiêu đề vào Laya; propagate lỗi `503` trung thực khi Laya bật nhưng nạp/suy luận lỗi.
- **Never:** Tải weights trong unit tests mặc định (CI chạy offline/nhanh); không bịa kết quả Laya giả khi model lỗi.
