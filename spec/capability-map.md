# Capability Map: Vergil (Anti-Scam Desktop Guardian & Multi-Agent Core)

## Tầm nhìn hệ thống

Vergil là hệ thống phát hiện và ngăn chặn lừa đảo trực tuyến thời gian thực cho người dùng Việt Nam, kết hợp ứng dụng desktop chạy ngầm viết bằng **Tauri v2 (Rust)**, giao diện light-theme tối giản dùng chung cho **Desktop & Web Demo**, lớp lọc **Laya System 1 nhúng cục bộ (`laya-rs2` / `candle`)**, và **Multi-Agent AI Backend viết bằng Rust**.

- **Nhóm phát triển:**
  - **Khang:** Backend Rust, Multi-Agent Core, Embedded Laya System 1, Harness, API & Shared Contract.
  - **Kỳ:** Tauri v2 Desktop Native (Windows UIA, System Tray, Overlay Window, Clipboard/`Alt+Q` Snip, File Watcher, Local SQLite).
  - **Chương:** Frontend UI (Desktop Monitor/Overlay/Toast, Dashboard lịch sử, Feedback, Settings) và Web Demo trực tuyến cho Ban giám khảo.
- **Quy trình bắt buộc:** Spec-Driven Development nghiêm ngặt 4 cổng (`SPECIFY → [STOP] → PLAN → [STOP] → TASKS → [STOP] → IMPLEMENT`), mọi thay đổi sau V1 đều tạo Delta Spec (`spec/SPEC-<change>.md`) trước khi lập plan và viết code.

## Quyết định kiến trúc đã chốt

1. **Cấu trúc repository:** Monorepo chung cho cả 3 thành viên (`vergil`), tách riêng workspace Rust backend và Tauri desktop để build/CI độc lập không xung đột.
2. **Backend stack:** Rust (`axum 0.8`, `tokio`, `sqlx 0.8`), PostgreSQL 16 (WSL Docker Compose & Supabase).
3. **System 1 Pre-Filter:** Nhúng trực tiếp `laya-rs2` (`candle`) chạy `convaiinnovations/laya-multilingual` (322M) 100% local trong `backend-server` để lọc trang thường trước khi kích hoạt 4 AI Agents nặng; có tùy chọn `REMOTE_HTTP` (`/v1/systemone`).
4. **LLM & Agent Backend (`agent-harness`):** Đa backend qua trait `LlmProvider` (`OpenAiCompatibleProvider` BYOK hot-swap + `CliHarnessProvider` allowlisted `claude`/`codex`/`antigravity`), không dùng fallback giả hay regex giả AI.
5. **Frontend stack:** React 19 + TypeScript 5.8 + Vite 6 + Tailwind CSS 4 + `lucide-react`, Light Theme chuẩn native desktop.
6. **Hệ điều hành đích (Desktop):** Windows 10/11 (Windows UIA, Brave/Chrome/Edge/Cốc Cốc/Firefox, Zalo PC/WhatsApp).

## Bản đồ Module (Approved)

| Module id | Responsibility | Owner | User Stories (MVP / Deferred) | Depends on |
|---|---|---|---|---|
| `shared-contract` | Khung monorepo, Rust types & TypeScript/Zod schemas chung (`ScanRequest`, `ScanReport`, `TriageRequest`/`Response`, `ProviderSettings`, `BrowserActivityEvent`, `Feedback`, `ThreatEntry`), REST & Tauri IPC contract | Khang | Nền tảng cho `US-02`, `US-03`, `US-05`, `US-21` | — |
| `agent-harness` | Trait `LlmProvider` (OpenAI-compatible BYOK + CLI harnesses `claude`/`codex`/`antigravity`), `LocalLayaRuntime` nhúng `laya-rs2`/`candle`, `ThreatLookup`, bộ điều phối song song `< 4s`, strict JSON, retry, rate-limit, circuit breaker, guardrail, rule + AI fusion | Khang | MVP: `US-20`, `US-21` / Sau MVP: `US-23` | `shared-contract` |
| `scam-detectors` | 2-stage `TriageEngine` + 4 agents chuyên biệt (Domain/Lookalike/RDAP/TLS/Cloaking, Content & Chat Web/Zalo/WhatsApp/PDF, Form/Visual/OTP/Bill giả, Explainer tiếng Việt + 1–2 câu hỏi kiểm chứng) và Rust HTTP server (`axum`) | Khang | MVP: `US-10`, `US-11`, `US-12`, `US-16`, `US-17`, `US-18`, `US-19` / Sau MVP: `US-09` | `shared-contract`, `agent-harness` |
| `feedback-intel` | Lưu lịch sử quét, phản hồi đúng/sai atomic `Idempotency-Key`, lưu bền vững `channel_thresholds` (`±10`), chống poisoning quorum cộng đồng (`ThreatLookup` + `GET /api/v1/threats`) trên PostgreSQL 16 | Khang | `US-07`, `US-08`, `US-22`, API sync cho `US-24` | `shared-contract`, `agent-harness` |
| `self-learning` | Vòng lặp tự học vòng kín kiểu Hermes Agent (`Solve → Distill → Reuse`): bộ nhớ 3 tầng (`MEMORY.md`/`USER.md` frozen snapshot, `SKILL.md` progressive disclosure, episodic FTS/BM25), `SkillSecurityGuard` chống prompt injection, `STAGED_APPROVAL`/`AUTO_APPLY_SAFE` + Rollback, 3 triggers (Feedback, Nudge, Teach), UI tab "Tự học" | Khang / Nhóm | `US-22`, `US-23` (mở rộng tự học) | `shared-contract`, `agent-harness` |
| `desktop-watcher` | Nhân Rust trong Tauri v2: Active Browser Watcher (Windows UIA + Z-order + `sysinfo` Remote-Access), System Tray bật/tắt nhanh, Always-on-top Overlay, Clipboard + `Alt+Q` chụp vùng chat, canh thư mục `Downloads`/`Zalo Received Files` + PDF parser, SQLite cache | Kỳ | MVP: `US-01`, `US-04`, `US-06`, `US-13`, `US-28`, `US-29` / Sau MVP: `US-24`, `US-25`, `US-26`, `US-30` | `shared-contract` |
| `ui-web-demo` | Giao diện light-theme dùng chung cho Tauri Desktop (`MonitorView`, `HistoryView`, `ProviderSettingsView`, Overlay/Toast) và Web Demo trực tuyến | Chương | MVP: `US-02`, `US-03`, `US-05`, `US-07`, `US-15` / Sau MVP: `US-08`, `US-14`, `US-27` | `shared-contract` |

## Thứ tự xây dựng (Build Order)

```text
shared-contract
  ├── agent-harness ──→ scam-detectors ──→ feedback-intel   [Hoàn tất — Khang]
  │                 └──→ self-learning                      [Hoàn tất — Nhóm / Khang]
  ├── desktop-watcher                                       [Hoàn tất — Kỳ]
  └── ui-web-demo                                           [Hoàn tất — Chương / Nhóm]
```

## Chỉ mục Module Specs

- [SPEC-shared-contract.md](./SPEC-shared-contract.md) — Status: `implemented`
- [SPEC-agent-harness.md](./SPEC-agent-harness.md) — Status: `implemented`
- [SPEC-scam-detectors.md](./SPEC-scam-detectors.md) — Status: `implemented`
- [SPEC-feedback-intel.md](./SPEC-feedback-intel.md) — Status: `implemented`
- [SPEC-desktop-watcher.md](./SPEC-desktop-watcher.md) — Status: `implemented` *(Active Browser UIA, System Tray, Overlay/Toast, File/PDF Guard không nghẽn luồng, hàng đợi cảnh báo `VecDeque`, chuyển tệp vào Thùng rác có xác nhận 2 bước, Clipboard + `Alt+Q` Snip + QR decode cục bộ, Local SQLite cache + sync đa trang + `get_monthly_stats`, Remote-Access Guard liên tục, autostart `--minimized`)*
- [SPEC-ui-web-demo.md](./SPEC-ui-web-demo.md) — Status: `implemented` *(Web Demo quét thủ công URL/Chat/Ảnh, HistoryView lọc kênh/rủi ro + phân trang + `MonthlyStats`, OverlayView phản hồi đúng/nhầm + badge hàng đợi + xác nhận Thùng rác, ToastView lý do/câu hỏi kiểm chứng, ProviderSettingsView, SnipView, Vitest `AlertViews.test.tsx`)*

## Chỉ mục Delta Specs

- [SPEC-laya-local-triage.md](./SPEC-laya-local-triage.md) — Status: `implemented` *(folded into `SPEC-agent-harness.md` & `SPEC-scam-detectors.md`)*
- [SPEC-active-browser-monitor.md](./SPEC-active-browser-monitor.md) — Status: `implemented` *(folded into `SPEC-scam-detectors.md`, `SPEC-feedback-intel.md`, `SPEC-desktop-watcher.md`)*
- [SPEC-one-click-cli-connect.md](./SPEC-one-click-cli-connect.md) — Status: `implemented` *(folded into `SPEC-agent-harness.md` & `SPEC-ui-web-demo.md`)*
- [SPEC-safe-html-fetch.md](./SPEC-safe-html-fetch.md) — Status: `implemented` *(Safe Public HTML Fetcher for `ContentAgent` & `FormVisualAgent`)*
- [SPEC-self-learning.md](./SPEC-self-learning.md) — Status: `implemented` *(Hermes-inspired closed self-learning loop: 3-layer memory, progressive skills, SkillSecurityGuard, approval workflow, LearningView UI)*
