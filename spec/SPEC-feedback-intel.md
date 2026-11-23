# Spec: feedback-intel — V1

> **Owner:** Khang · **Module id:** `feedback-intel` · **Depends on:** `shared-contract`, `agent-harness`  
> **User Stories:** Hỗ trợ MVP (`US-07`, `US-08`) · Sau MVP (`Should`): `US-22`, API sync cho `US-24`

## Objective

Xây dựng tầng lưu trữ PostgreSQL (`sqlx`) và vòng lặp học từ phản hồi người dùng (`crates/feedback-intel`), đấu nối hoàn chỉnh các endpoint dữ liệu trong `crates/backend-server`:
- Lưu và truy vấn lịch sử quét có phân trang (`GET /api/v1/scans`, `GET /api/v1/scans/{id}`) cho Dashboard cá nhân (`US-07`).
- Tiếp nhận phản hồi `TRUE_POSITIVE` / `FALSE_POSITIVE` (`POST /api/v1/feedback`) với cơ chế **idempotency nguyên tử** bằng `Idempotency-Key` + `request_hash` (`US-08`, `US-22`).
- Tự động điều chỉnh ngưỡng cảnh báo trong biên an toàn (`ThresholdProvider`) và tổng hợp đóng góp danh sách đen/trắng cộng đồng (`GET /api/v1/threats`) có chống đầu độc dữ liệu (anti-poisoning quorum) để đồng bộ về SQLite cục bộ của Desktop App (`US-22`, `US-24`).

## Tech Stack

- **Crate:** `crates/feedback-intel` (`#![forbid(unsafe_code)]`, kế thừa `[workspace.lints]`).
- **Dependencies:**
  - `shared-contract`, `agent-harness` (workspace path)
  - `sqlx` `0.8` (`runtime-tokio`, `tls-rustls`, `postgres`, `chrono`, `uuid`, `migrate`)
  - `serde` `1.x`, `serde_json` `1.x`, `sha2` `0.10`, `hex` `0.4`
  - `chrono` `0.4`, `uuid` `1.x`, `thiserror` `2.x`, `tracing` `0.1`, `metrics` `0.24`
- **Database:** PostgreSQL 16 (local WSL Docker Compose & Supabase PostgreSQL).

## Commands

```powershell
# Khởi chạy PostgreSQL 16 local (WSL Docker)
wsl docker compose up -d --wait postgres

# Kiểm tra lint và chạy unit + DB integration tests
cargo clippy -p feedback-intel -p backend-server --all-targets -- -D warnings
cargo test -p feedback-intel
```

## Project Structure

```text
migrations/
├── 0001_init_core.sql            # Bảng scans, feedback (UNIQUE idempotency_key), threats (đã có)
└── 0002_adaptive_thresholds.sql  # Bảng channel_thresholds + community_votes cho quorum chống poisoning

crates/feedback-intel/
├── Cargo.toml
├── src/
│   ├── lib.rs                    # Public exports & repositories
│   ├── error.rs                  # IntelError (NotFound, IdempotencyKeyReused, Database, ...)
│   ├── scan_repo.rs              # Lưu ScanReport (chỉ targetPreview đã che PII), list phân trang, get by ID
│   ├── feedback_repo.rs          # Atomic Idempotency-Key claim + replay/mismatch check + lưu feedback
│   ├── threat_repo.rs            # Delta sync GET /api/v1/threats (updatedAfter + pagination) + quorum promotion
│   └── threshold_tuner.rs        # Triển khai agent_harness::ThresholdProvider với biên điều chỉnh an toàn
└── tests/
    ├── threshold_tuner_tests.rs  # Unit tests: biên an toàn ±10 điểm, không bao giờ tắt cảnh báo CRITICAL
    └── postgres_repo_tests.rs    # Integration tests trên PostgreSQL thật (idempotency race, replay, delta sync)
```

## Data Model & Behavioral Rules

### 1. Atomic Idempotency cho `POST /api/v1/feedback`
- Tính `request_hash = sha256(canonical_json(scanId, verdict, note, clientId))`.
- Thực thi 1 câu lệnh nguyên tử trong PostgreSQL:
  ```sql
  INSERT INTO feedback (feedback_id, scan_id, client_id, verdict, note, idempotency_key, request_hash)
  VALUES ($1, $2, $3, $4, $5, $6, $7)
  ON CONFLICT (idempotency_key) DO NOTHING
  RETURNING feedback_id, scan_id, verdict, created_at;
  ```
- Nếu trả về dòng mới → trả `201 Created` (`replayed: false`).
- Nếu xung đột (không trả về dòng) → `SELECT` theo `idempotency_key`:
  - Nếu `existing.request_hash == request_hash` → trả `200 OK` với dữ liệu gốc và `replayed: true`.
  - Nếu `existing.request_hash != request_hash` → trả `422 IDEMPOTENCY_KEY_REUSED` (tuyệt đối không âm thầm trả kết quả cũ cho payload khác).
- Nếu `scan_id` không tồn tại (vi phạm FK) → trả `404 NOT_FOUND`.

### 2. Điều chỉnh ngưỡng an toàn (`US-22`)
- Tính tỷ lệ báo nhầm (`FALSE_POSITIVE / total_feedback`) trên cửa sổ trượt 7 ngày gần nhất cho từng `ScanChannel` (chỉ áp dụng khi số mẫu `>= 20`), lưu bền vững vào bảng `channel_thresholds` (`migrations/0002_adaptive_thresholds.sql`) và nạp lại vào bộ nhớ khi server khởi động (`hydrate_from_db()`).
- **Biên an toàn cứng (Guardrail):**
  - Mức dịch chuyển tối đa `±10` điểm so với ngưỡng chuẩn (`MEDIUM: 35`, `HIGH: 65`, `CRITICAL: 85`).
  - Không bao giờ nâng ngưỡng `CRITICAL` vượt quá `92` hoặc hạ ngưỡng `MEDIUM` xuống dưới `25`.
  - Các tín hiệu mức nguy hiểm tuyệt đối (ví dụ `.pdf.exe`, exact lookalike + OTP) luôn bỏ qua dịch chuyển ngưỡng giảm.

### 3. Danh sách cảnh báo cộng đồng chống đầu độc (`US-22`, `US-24`)
- Một domain/URL chỉ được tự động kích hoạt vào bảng `threats` (`BLACKLIST` hoặc `WHITELIST`) khi đạt tối thiểu **3 phản hồi cùng chiều từ 3 `clientId` khác nhau** trong vòng 7 ngày và không nằm trong danh sách bảo vệ ngược (ví dụ không cho phép cộng đồng đẩy domain chính thức `momo.vn`/`vietcombank.com.vn` vào `BLACKLIST`).
- `IntelStore` triển khai trait `agent_harness::ThreatLookup` (cache TTL ngắn đồng bộ từ bảng `threats`) để `POST /api/v1/triage`, `DomainAgent` và `RiskFusionPolicy` áp dụng trực tiếp blacklist/whitelist cộng đồng theo thời gian thực.
- `GET /api/v1/threats?updatedAfter=...&listKind=...&page=1&pageSize=100` sắp xếp ổn định theo `(updated_at ASC, threat_id ASC)` để Desktop App đồng bộ tăng dần (incremental sync) không bỏ sót bản ghi.

### 4. Bảo vệ quyền riêng tư & Lưu trữ dữ liệu
- Bảng `scans` chỉ lưu `target_preview` đã qua `shared_contract::build_safe_preview()`, không lưu `screenshotBase64`, `imageBase64` hay raw `htmlSnippet`.
- Chính sách lưu giữ (retention): cấu hình TTL mặc định `90 ngày` cho lịch sử quét và cung cấp hàm xóa theo `client_id` để phục vụ quyền xóa dữ liệu.

## Code Style

- Mọi truy vấn dùng parameterized queries qua `sqlx::query` / `sqlx::query_as` — tuyệt đối không nối chuỗi SQL.
- Không lộ chi tiết lỗi SQL (`sqlx::Error`) ra response HTTP; map sạch sang `IntelError` → `ApiError`.

## Testing Strategy

- **Unit tests (`threshold_tuner_tests.rs`):** Kiểm thử đủ mẫu vs chưa đủ mẫu (`< 20`), kẹp biên an toàn `±10`, chống đưa domain chính thức vào blacklist.
- **PostgreSQL integration tests (`postgres_repo_tests.rs`):**
  - Lưu & phân trang `scans`, lọc theo `channel` và `riskLevel`.
  - Gửi 2 request `POST /api/v1/feedback` đồng thời cùng `Idempotency-Key` (chứng minh không race condition); gửi lại đúng payload trả `replayed: true`; gửi lại khác payload trả `422 IDEMPOTENCY_KEY_REUSED`.
  - Quorum 3 `clientId` khác nhau tự đẩy entry vào `threats`, và `GET /api/v1/threats?updatedAfter=...` trả đúng phần chênh lệch.

## Boundaries

- **Always:** Dùng parameterized SQL (`sqlx`), giữ idempotency claim nguyên tử bằng unique constraint, bảo vệ danh sách domain chính thức khỏi bị cộng đồng đầu độc.
- **Ask first:** Thay đổi cột/ràng buộc trên migration đã phát hành (`0001_init_core.sql`), hoặc thay đổi số lượng quorum cộng đồng.
- **Never:** Lưu ảnh chụp/HTML thô/OTP vào bảng `scans`; nối chuỗi vào SQL; cho phép sửa ngưỡng làm vô hiệu hóa cảnh báo rủi ro cao.

## Success Criteria

1. `GET /api/v1/scans`, `GET /api/v1/scans/{id}`, `POST /api/v1/feedback`, `GET /api/v1/threats` hoạt động đầy đủ trên PostgreSQL thật (Supabase & WSL Docker).
2. Kiểm thử đồng thời `Idempotency-Key` pass 100% (atomic claim, replay, mismatch `422`).
3. Adaptive thresholds bị kẹp cứng trong `±10` điểm và chống poisoning cộng đồng pass unit + integration tests.
4. `cargo clippy --workspace --all-targets -- -D warnings` và `cargo test --workspace` pass 100%.

## Out of Scope (Deferred)

- Giao diện quản trị duyệt thủ công community threats (Admin Portal): để V2.
- Distributed cache Redis cho danh sách threats: để V2 (V1 dùng PostgreSQL index + in-memory cache ngắn hạn trên backend).

## Resolved Decisions

1. Khi chưa cấu hình `DATABASE_URL`, các endpoint lưu trữ (`GET /api/v1/scans`, `GET /api/v1/scans/{id}`, `POST /api/v1/feedback`, `GET /api/v1/threats`) trả lỗi rõ ràng `503 SERVICE_UNAVAILABLE` (`IntelError::DatabaseNotConfigured`), không dùng bộ nhớ tạm ẩn (no silent in-memory fallback).
