# Implementation Plan: Khang Backend Complete (scam-detectors + feedback-intel + Provider/Harness Manager)

Source specs:
- [spec/SPEC-scam-detectors.md](../spec/SPEC-scam-detectors.md)
- [spec/SPEC-feedback-intel.md](../spec/SPEC-feedback-intel.md)
- [spec/SPEC-agent-harness.md](../spec/SPEC-agent-harness.md) (Runtime BYOK & External Harness Management)

## Overview

Hoàn thiện 100% toàn bộ phần Backend của Khang cùng giao diện quản trị kết nối AI & kiểm thử quét trực tiếp:
1. `scam-detectors`: 4 agents (Domain/Lookalike/Cloaking, Content Web/PDF [không phân tích đoạn chat riêng tư], Form/Visual, Explainer).
2. `feedback-intel`: Lưu lịch sử & phản hồi trên PostgreSQL 16 (có fallback in-memory khi chưa gắn `DATABASE_URL`), atomic `Idempotency-Key`, chỉnh ngưỡng kẹp biên `±10`, chống poisoning cộng đồng (quorum 3 `clientId`).
3. Runtime Provider/Harness Connection Management (`GET/PUT /api/v1/providers`, `POST /api/v1/providers/test`) hỗ trợ hot-swap OpenAI-compatible API key (ẩn khóa, chỉ trả masked hint) và kết nối trực tiếp CLI harnesses (`claude`, `codex`, `antigravity`).
4. Đấu nối live toàn bộ API trong `backend-server`, nối HTTP IPC thật trong `apps/desktop/src-tauri`, và thêm bảng điều khiển kết nối AI + Quick Scan trong `apps/web`.

## Completed Checkpoints
- [x] `shared-contract` + `packages/contracts` mở rộng contract Provider/Harness + golden fixture thứ 11 (`provider_settings.json`)
- [x] `crates/scam-detectors` (5/5 test suite pass, đảm bảo bảo mật bỏ qua `Chat.text`)
- [x] `crates/feedback-intel` + `migrations/0002_adaptive_thresholds.sql` (pass unit + PostgreSQL 16 migrations)
- [x] `crates/backend-server` live endpoints (`POST/GET /api/v1/scans`, `GET /api/v1/scans/{id}`, `POST /api/v1/feedback`, `GET /api/v1/threats`, `GET/PUT /api/v1/providers`, `POST /api/v1/providers/test`)
- [x] `apps/desktop/src-tauri` & `apps/web` (`ProviderHarnessPanel` + `QuickScanPanel`) compile và build sạch 0 warning
