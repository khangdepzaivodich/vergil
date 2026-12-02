# Tasks: Self-Learning Loop (`self-learning`)

## Phase 0 — SDD Artifacts
- [x] `0.1` Tạo `spec/SPEC-self-learning.md`
- [x] `0.2` Cập nhật `spec/capability-map.md`
- [x] `0.3` Tạo `tasks/plan-self-learning.md` và `tasks/todo-self-learning.md`

## Phase 1 — Shared Contracts, Migration 0003 & Agent-Harness
- [x] `1.1` Tạo `crates/shared-contract/src/learning.rs` với DTOs, enums, hằng số giới hạn và `.validate()` + `validate_skill_slug()`
- [x] `1.2` Thêm `applied_skills: Vec<AppliedSkillRef>` tương thích ngược vào `ScanReport` và cập nhật toàn bộ struct initializers trong workspace + `apps/desktop`
- [x] `1.3` Tạo `migrations/0003_self_learning.sql` (6 bảng + `tsvector` GIN index)
- [x] `1.4` Cập nhật `packages/contracts/src/schemas.ts`, `client.ts`, `index.ts` và thêm golden fixtures trong `fixtures/contracts/`
- [x] `1.5` Tạo `crates/agent-harness/src/learning.rs` (`LearningContextProvider`, `LearnedPromptContext`) và nối vào `AgentContext`, `ExplainerInput`, `Orchestrator`

## Phase 2 — Core `crates/self-learning`
- [x] `2.1` Khởi tạo `crates/self-learning` trong `Cargo.toml` workspace
- [x] `2.2` Implement `config.rs`, `error.rs`, `markdown_format.rs`, `diff.rs`, `seed_skills.rs` (5 VN anti-scam seed skills)
- [x] `2.3` Implement `security_guard.rs` (`SkillSecurityGuard` 4 lớp chống prompt injection, Bidi/RLO, exfiltration, policy invariants)
- [x] `2.4` Implement `file_store.rs`, `pg_store.rs`, `hybrid_store.rs` (atomic writes, BM25 local search, immutable revisions, 1-click rollback)
- [x] `2.5` Implement `matcher.rs` (`FrozenLearningSnapshot` + `SkillMatcher` `< 2ms` progressive disclosure)
- [x] `2.6` Unit tests: `security_guard_tests.rs`, `matcher_tests.rs`, `hybrid_store_tests.rs`

## Phase 3 — Distiller & Background Worker
- [x] `3.1` Implement `distiller.rs` (`LearningDistiller` strict JSON + anti-overfit episode retrieval + `SkillSecurityGuard` + approval gating)
- [x] `3.2` Implement `worker.rs` (`LearningWorker` với bounded queue 128, `Semaphore(1)`, cooldown, hourly cap, nudge counter, graceful shutdown)
- [x] `3.3` Implement `SelfLearningEngine` facade & Prometheus metrics trong `crates/self-learning/src/lib.rs`
- [x] `3.4` Integration tests: `distiller_worker_tests.rs` (mock LLM cho Feedback, Nudge, Manual Teach, `STAGED_APPROVAL` vs `AUTO_APPLY_SAFE`)

## Phase 4 — Multi-Agent Prompt Injection & Backend Server
- [x] `4.1` Tiêm `<learned_knowledge>` vào `ContentAgent`, `FormVisualAgent`, `LlmExplainerAgent` + `build_orchestrator_with_learning`
- [x] `4.2` Nối `SelfLearningEngine` vào `backend-server/src/state.rs` (cô lập thư mục tạm trong tests), `main.rs`, `routes.rs` (16 endpoints + scan/feedback hooks + `DELETE` CORS)
- [x] `4.3` Integration tests trong `crates/backend-server/tests/server_integration.rs` cho end-to-end learning loop (`self_learning_http_loop_teaches_approves_applies_to_scan_and_rolls_back` pass)

## Phase 5 — UI "Tự học" & Feedback UX (`apps/web`)
- [x] `5.1` Thêm tab `"learning"` ("Tự học") vào `Sidebar.tsx` và `App.tsx`
- [x] `5.2` Xây dựng `LearningView.tsx` (Overview + Approval Mode + 4 sub-tabs: Đề xuất Diff, Kỹ năng `SKILL.md`, Bộ nhớ `MEMORY.md`/`USER.md`, Hành trình Timeline + Tìm tiền lệ, Modal "Dạy Vergil")
- [x] `5.3` Nâng cấp `AgentFindingsPanel.tsx` (badge kỹ năng áp dụng) và `ScanResultCard.tsx` / `OverlayView.tsx` (ghi chú phản hồi tùy chọn)
- [x] `5.4` Thêm `apps/web/src/views/LearningView.test.tsx` (pass 2/2 cùng `AlertViews.test.tsx` 8/8 và `ProgressView.test.tsx` 6/6)

## Phase 6 — Verification & SDD Sync
- [x] `6.1` `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p shared-contract -p agent-harness -p self-learning -p scam-detectors -p feedback-intel` + `backend-server` learning integration test *(lưu ý: test có sẵn `triage_endpoint_filters_benign_sites_and_integrates_laya_system_one` của `server_integration` lỗi sẵn tại `github.com`, không liên quan đến `self-learning`)*
- [x] `6.2` Tauri desktop `cargo clippy --all-targets -- -D warnings` & `cargo test` (75 passed, 0 failed)
- [x] `6.3` Frontend `pnpm run lint`, `pnpm run typecheck`, `pnpm run test:coverage` (97.5% stmts), `pnpm --filter @vergil/web test` (16 passed), `pnpm run build:web`
- [ ] `6.4` PostgreSQL integration tests cho `0003_self_learning.sql` *(cổng `127.0.0.1:5432` đang mở nhưng mật khẩu user `vergil` không khớp trên máy hiện tại — chưa chạy live DB integration test)*
- [x] `6.5` Cập nhật trạng thái SDD (`capability-map.md`, `SPEC-self-learning.md`, `plan-self-learning.md`, `todo-self-learning.md`) và tạo `walkthrough.md`
