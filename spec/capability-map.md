# Capability Map: Vergil (Anti-Scam Desktop Guardian & Multi-Agent Core)

## Tầm nhìn hệ thống

Vergil là hệ thống phát hiện và ngăn chặn lừa đảo trực tuyến thời gian thực cho người dùng Việt Nam, kết hợp ứng dụng desktop chạy ngầm viết bằng **Tauri v2 (Rust)**, giao diện dùng chung cho **Desktop & Web Demo**, và **Multi-Agent AI Backend viết bằng Rust**.

- **Nhóm phát triển:**
  - **Khang:** Backend Rust, Multi-Agent Core, Harness, API & Shared Contract.
  - **Kỳ:** Tauri v2 Desktop Native (Rust UIA, System Tray, Overlay Window, Clipboard/Snip, File Watcher, Local SQLite).
  - **Chương:** Frontend UI (Desktop Alert/Overlay, Dashboard lịch sử, Feedback, Settings) và Web Demo trực tuyến cho Ban giám khảo.
- **Mục tiêu V1 (MVP):** Hoàn thiện đầy đủ các User Story mức `Must` (hạn 25/11–28/11). Các story `Should` và `Could` được tách rõ vào phần Deferred hoặc phase tiếp theo.

## Quyết định kiến trúc đã chốt

1. **Cấu trúc repository:** Monorepo chung cho cả 3 thành viên (`vergil`), tách riêng workspace Rust backend và Tauri desktop để làm song song không xung đột, ưu tiên hoàn thiện spec và code phần Backend/AI của Khang trước.
2. **Backend stack:** Rust (`axum`, `tokio`, `sqlx`), cơ sở dữ liệu **PostgreSQL** (tương thích Supabase).
3. **Frontend stack:** React + TypeScript + Vite (`pnpm`) + Tailwind CSS, dùng chung một codebase UI cho cả Tauri v2 Desktop và Web Demo.
4. **LLM & Agent Backend (`agent-harness`):** Thiết kế theo trait đa backend:
   - Mặc định hỗ trợ chuẩn **OpenAI-compatible HTTP API** (cấu hình `BASE_URL`, `API_KEY`, `MODEL` qua biến môi trường để Khang điền sau, tối ưu độ trễ `< 4s` cho luồng song song).
   - Hỗ trợ mở rộng **CLI / External Agent Harness Adapter** để có thể gọi qua các harness như `antigravity`, `claude`, `codex` (chủ yếu dùng cho chế độ dev/benchmark hoặc tác vụ không ràng buộc cứng SLA `< 4s`).
5. **Hệ điều hành đích (Desktop):** Windows 10/11 (hỗ trợ Windows UI Automation, Zalo PC, trình duyệt Chrome/Edge/Firefox/Cốc Cốc).

## Bản đồ Module (Approved)

| Module id | Responsibility | Owner | User Stories (MVP / Deferred) | Depends on |
|---|---|---|---|---|
| `shared-contract` | Khung monorepo, Rust types & TypeScript/Zod schemas chung (`ScanRequest`, `ScanResponse`, `RiskLevel`, `Evidence`, `VerifyQuestion`, `Feedback`, `ThreatEntry`), chuẩn REST API và Tauri IPC contract | Khang (nhóm) | Nền tảng cho `US-02`, `US-03`, `US-05`, `US-21` | — |
| `agent-harness` | Trait `LlmProvider` (OpenAI-compatible + CLI harness adapters cho `antigravity`/`claude`/`codex`), `Agent` trait, bộ điều phối chạy song song `< 4s`, ép JSON schema, retry, rate-limit, guardrail, kết hợp rule-based + AI | Khang | MVP: `US-20`, `US-21` / Sau MVP: `US-23` | `shared-contract` |
| `scam-detectors` | 4 agents chuyên biệt (Domain/Lookalike/Cloaking, Content/Chat/PDF, Form/Visual/OTP/Bill giả, Explainer tiếng Việt + câu hỏi kiểm chứng) và Rust HTTP server (`axum`) | Khang | MVP: `US-10`, `US-11`, `US-12`, `US-16`, `US-17`, `US-18`, `US-19` / Sau MVP: `US-09` | `shared-contract`, `agent-harness` |
| `feedback-intel` | Lưu lịch sử quét và phản hồi đúng/sai trên PostgreSQL, điều chỉnh ngưỡng cảnh báo, cung cấp API đồng bộ danh sách blacklist/whitelist cộng đồng | Khang | Sau MVP: `US-22`, API sync cho `US-24` | `shared-contract`, `agent-harness` |
| `desktop-watcher` | Nhân Rust trong Tauri v2: System Tray bật/tắt nhanh, bắt URL trình duyệt (UIA), Clipboard + phím tắt `Alt+Q` chụp vùng chat, canh thư mục `Zalo Received Files`/`Downloads` + quét link trong PDF, Always-on-top Overlay, bộ lọc local `< 10ms`, SQLite cache, Remote-Access Guard | Kỳ | MVP: `US-01`, `US-04`, `US-06`, `US-13`, `US-28`, `US-29` / Sau MVP: `US-24`, `US-25`, `US-26`, `US-30` | `shared-contract` |
| `ui-web-demo` | Giao diện dùng chung cho Tauri Desktop và Web Demo trực tuyến: cửa sổ cảnh báo & Overlay, Risk Badge, giải thích + 1–2 câu hỏi kiểm chứng, nút hành động, Dashboard lịch sử, Feedback, Settings | Chương | MVP: `US-02`, `US-03`, `US-05`, `US-07`, `US-15` / Sau MVP: `US-08`, `US-14`, `US-27` | `shared-contract` |

## Thứ tự xây dựng (Build Order)

```text
shared-contract
  ├── agent-harness ──→ scam-detectors ──→ feedback-intel   [Luồng ưu tiên của Khang]
  ├── desktop-watcher                                       [Kỳ phát triển song song]
  └── ui-web-demo                                           [Chương phát triển song song]
```

## Chỉ mục Spec theo Module

- [SPEC-shared-contract.md](./SPEC-shared-contract.md) — Status: `implemented`
- [SPEC-agent-harness.md](./SPEC-agent-harness.md) — Status: `draft` (Khang — chờ duyệt)
- [SPEC-scam-detectors.md](./SPEC-scam-detectors.md) — Status: `draft` (Khang — chờ duyệt)
- [SPEC-feedback-intel.md](./SPEC-feedback-intel.md) — Status: `draft` (Khang — chờ duyệt)
- [SPEC-desktop-watcher.md](./SPEC-desktop-watcher.md) — Status: `draft` (Kỳ — chờ duyệt)
- [SPEC-ui-web-demo.md](./SPEC-ui-web-demo.md) — Status: `draft` (Chương — chờ duyệt)
