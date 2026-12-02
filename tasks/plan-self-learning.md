# Implementation Plan: Hệ thống Tự học Vòng kín (Self-Learning Loop)

Source spec: [spec/SPEC-self-learning.md](../spec/SPEC-self-learning.md)

## Overview

Triển khai phân hệ tự học vòng kín kiểu Hermes Agent (`Solve → Distill → Reuse`) cho Vergil theo 6 Phase dọc:
- Phase 0: SDD Spec & Task checklists.
- Phase 1: Shared contracts (`shared-contract`, `packages/contracts`), migration `0003_self_learning.sql`, `agent-harness` hooks (`LearningContextProvider`).
- Phase 2: Crate `crates/self-learning` (File/PG/Hybrid stores, 5 seed skills VN, `FrozenLearningSnapshot`, `SkillMatcher < 2ms`, `SkillSecurityGuard`).
- Phase 3: `LearningDistiller` & background `LearningWorker` (3 triggers: Feedback, Periodic Nudge, Manual Teach).
- Phase 4: Multi-Agent `<learned_knowledge>` injection (`scam-detectors`) & `/api/v1/learning/*` (`backend-server`).
- Phase 5: UI tab **Tự học** (`LearningView`), badge kỹ năng đã áp dụng, ô ghi chú phản hồi, và Vitest suite.
- Phase 6: Kiểm chứng toàn diện (`fmt`, `clippy -D warnings`, `cargo test`, `tauri clippy/test`, `lint`, `typecheck`, `test:coverage`, `build:web`).

## Phase Checklist

- [x] Phase 0: Tạo `spec/SPEC-self-learning.md`, `tasks/plan-self-learning.md`, `tasks/todo-self-learning.md`, cập nhật `spec/capability-map.md`
- [x] Phase 1: `shared-contract::learning`, `ScanReport.applied_skills`, `migrations/0003_self_learning.sql`, `packages/contracts`, `fixtures/contracts`, `agent-harness::learning`
- [x] Phase 2: `crates/self-learning` stores, 5 Vietnamese seed skills, `FrozenLearningSnapshot`, `SkillMatcher`, `SkillSecurityGuard`
- [x] Phase 3: `LearningDistiller`, `LearningWorker` (Feedback + Nudge + Manual Teach), `SelfLearningEngine` facade
- [x] Phase 4: Tích hợp `scam-detectors` (`ContentAgent`, `FormVisualAgent`, `LlmExplainerAgent`) và `backend-server` (`/api/v1/learning/*` + hooks + metrics)
- [x] Phase 5: UI tab `Tự học` (`LearningView.tsx`), badge kỹ năng trong `AgentFindingsPanel`, ghi chú phản hồi trong `ScanResultCard`/`OverlayView`, `LearningView.test.tsx`
- [ ] Phase 6: Gates code/unit/integration/TS/Tauri đã pass *(còn `postgres_learning_tests` chờ PostgreSQL local đúng mật khẩu/DATABASE_URL và test `triage_endpoint_filters_benign_sites_and_integrates_laya_system_one` của `server_integration.rs` đã lỗi sẵn trước đó với `github.com`)*
