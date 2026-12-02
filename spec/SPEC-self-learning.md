# Spec: self-learning — Hermes-Inspired Closed Self-Learning Loop

> **Owner:** Khang / Team Vergil · **Module id:** `self-learning` · **Depends on:** `shared-contract`, `agent-harness`
> **Status:** `implemented`

## Objective

Xây dựng vòng lặp tự học vòng kín (`Solve → Distill → Reuse`) cho Vergil lấy cảm hứng từ kiến trúc **Hermes Agent**, kết hợp chặt chẽ với yêu cầu thời gian thực (`< 4s` SLA) và bảo vệ chống đầu độc bộ nhớ (Anti-Poisoning / Persistent Prompt Injection):

1. **Bộ nhớ 3 tầng (3-Layer Memory):**
   - **Semantic Memory (`MEMORY.md` & `USER.md`) dạng Frozen Snapshot:** Lưu tri thức chống lừa đảo tổng quát (`<= 2,400` ký tự) và hồ sơ ngữ cảnh cá nhân (`<= 1,400` ký tự). Nạp vào `Arc<FrozenLearningSnapshot>` trong RAM để live scan đọc với độ trễ `0ms` disk/DB I/O và giữ ổn định prompt prefix.
   - **Procedural Memory (`skills/<slug>/SKILL.md`) với Progressive Disclosure:** Chuẩn YAML frontmatter + Markdown body (`<= 3,000` ký tự). Bộ khớp tất định `SkillMatcher` (`< 2ms`) chỉ chọn tối đa 3 kỹ năng liên quan nhất (`<= 1,800` ký tự) để tiêm vào `ContentAgent`, `FormVisualAgent`, và `LlmExplainerAgent`.
   - **Episodic Memory (`EpisodeStore`):** Lưu tóm tắt đã che PII (`redact_sensitive_text`) của các lượt quét + phản hồi để tìm kiếm hồi tưởng (`tsvector` PostgreSQL / BM25 cục bộ) và tránh học vẹt từ 1 mẫu đơn lẻ.
2. **3 Nguồn kích hoạt (Triggers):**
   - Phản hồi `TRUE_POSITIVE` / `FALSE_POSITIVE` kèm `note` tùy chọn từ `POST /api/v1/feedback`.
   - Background review định kỳ (**Periodic Nudge**) sau mỗi `N` ca đáng chú ý (`HIGH`/`CRITICAL` hoặc độ lệch điểm giữa specialist agents `>= 35`).
   - Chủ động dạy trực tiếp (**Dạy Vergil / `/learn`**) qua `POST /api/v1/learning/teach` và rà soát thủ công `POST /api/v1/learning/review`.
3. **Bảo mật & Phê duyệt (`SkillSecurityGuard` & `write_approval`):**
   - Mọi đề xuất (`CREATE_SKILL`, `PATCH_SKILL`, `DEPRECATE_SKILL`, `UPSERT_MEMORY`, `PRUNE_MEMORY`) đều đi qua `SkillSecurityGuard` để chặn indirect prompt injection, ký tự ẩn Unicode RLO/zero-width, exfiltration, lộ PII, và vi phạm bất biến an toàn (`RiskFusionPolicy` luôn bất khả xâm phạm).
   - Hỗ trợ 3 chế độ phê duyệt: `STAGED_APPROVAL` (mặc định), `AUTO_APPLY_SAFE` (chỉ tự áp dụng `LOW`-impact đã pass `SkillSecurityGuard`; `HIGH`-impact như `FALSE_POSITIVE` suppression / `USER_PROFILE` / deprecate luôn dừng chờ duyệt), và `STRICT_APPROVAL`.
   - Mọi lần áp dụng/chỉnh sửa tạo `LearningRevision` bất biến phục vụ **Rollback 1-click**.

## Storage Architecture (Hybrid Files + PostgreSQL)

- **Thư mục cục bộ:** `VERGIL_LEARNING_DIR` → `%LOCALAPPDATA%\vergil\learning\` (Windows) / `$XDG_DATA_HOME/vergil/learning/` (Unix):
  - `config.json`, `memory/MEMORY.md`, `memory/USER.md`, `skills/<slug>/SKILL.md`, `proposals/<id>.json`, `revisions/<id>.json`, `timeline.jsonl`, `episodes.jsonl`.
- **PostgreSQL (`migrations/0003_self_learning.sql`):**
  - `learning_skills`, `learning_memories`, `learning_episodes` (với `search_tsv TSVECTOR` + `GIN`), `learning_proposals`, `learning_revisions`, `learning_timeline_events`.
  - Khi không cấu hình `DATABASE_URL`, tự vận hành sạch ở chế độ `LOCAL_FILES_ONLY`.

## REST API Contract (`/api/v1/learning/*`)

- `GET /api/v1/learning/overview`
- `PUT /api/v1/learning/settings` *(admin-gated)*
- `GET /api/v1/learning/skills`, `GET /api/v1/learning/skills/{slug}`
- `PUT /api/v1/learning/skills/{slug}`, `DELETE /api/v1/learning/skills/{slug}` *(admin-gated)*
- `GET /api/v1/learning/memory`, `PUT /api/v1/learning/memory/{kind}` *(admin-gated)*
- `GET /api/v1/learning/proposals`
- `POST /api/v1/learning/proposals/{id}/approve`, `POST /api/v1/learning/proposals/{id}/reject` *(admin-gated)*
- `POST /api/v1/learning/revisions/{id}/rollback` *(admin-gated)*
- `POST /api/v1/learning/teach`, `POST /api/v1/learning/review` *(admin-gated)*
- `GET /api/v1/learning/timeline`
- `GET /api/v1/learning/episodes/search`

## Performance & Security Invariants

1. Live scan path chỉ gọi `LearningContextProvider::resolve_for_scan()` đồng bộ trên RAM (`< 2ms`), không gọi LLM tự học, disk I/O, hay DB query trong đường dẫn `< 4s` SLA.
2. Tri thức tự học tiêm vào `<learned_knowledge>` ở cuối `system_prompt` kèm chỉ thị phục tùng quy tắc an toàn cốt lõi; không bao giờ ghi đè `RiskFusionPolicy` hard rules.
3. Dữ liệu từ `FALSE_POSITIVE` đơn lẻ bị ép `scope = PERSONAL` và `impact_level = HIGH`.
4. Cấm `unsafe`, `unwrap`, `expect`, `panic!`, `dbg!`; mọi ghi file dùng atomic `.tmp` + `rename` sau `validate_skill_slug`.
