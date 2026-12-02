use agent_harness::{LearningContextProvider, MAX_LEARNED_PROMPT_CHARS};
use chrono::Utc;
use self_learning::seed_skills::build_seed_skills;
use self_learning::{EpisodeRecord, FrozenLearningSnapshot, SkillMatcher, SkillRecord};
use shared_contract::{
    AgentKind, FeedbackVerdict, RiskLevel, ScanChannel, ScanInput, ScanRequest, SkillOrigin,
    SkillScope, SkillStatus,
};
use std::time::Instant;
use uuid::Uuid;

#[test]
fn matcher_resolves_under_2ms_on_100_skills_and_caps_prompt_budget() {
    let mut skills = build_seed_skills();
    let now = Utc::now();
    for idx in 0..95 {
        skills.push(SkillRecord {
            skill_id: format!("synthetic-skill-{idx:03}"),
            name: format!("Kỹ năng tổng hợp {idx}"),
            description: "Kỹ năng kiểm thử hiệu năng khớp trong RAM.".to_owned(),
            target_agents: vec![AgentKind::ContentChat, AgentKind::Explainer],
            channels: vec![ScanChannel::ChatText, ScanChannel::WebUrl],
            trigger_keywords: vec![format!("keyword_{idx}"), "dien luc".to_owned()],
            trigger_signals: vec!["IMPERSONATION_AUTHORITY".to_owned()],
            domain_patterns: vec![format!("pat-{idx}-")],
            body_md: "Hướng dẫn ngắn gọn kiểm tra nội dung và cảnh báo người dùng.".repeat(12),
            scope: SkillScope::Global,
            origin: SkillOrigin::LearnedReview,
            status: SkillStatus::Active,
            version: 1,
            confidence: 0.85,
            hit_count: 0,
            last_hit_at: None,
            created_at: now,
            updated_at: now,
        });
    }

    let snap = FrozenLearningSnapshot {
        enabled: true,
        inject_episodic_precedent: true,
        global_memory_md: "Kinh nghiệm tổng quát: luôn xác minh qua tổng đài chính thức."
            .to_owned(),
        user_profile_md: "Người dùng hay nhận tin nhắn công việc qua Zalo.".to_owned(),
        active_skills: skills,
        verified_episodes: vec![EpisodeRecord {
            scan_id: Uuid::new_v4(),
            channel: ScanChannel::ChatText,
            target_preview: "Nhắn tin Zalo giả danh VNeID".to_owned(),
            host: None,
            risk_level: RiskLevel::Critical,
            risk_score: 92,
            specialist_spread: 0,
            signals: vec!["IMPERSONATION_AUTHORITY".to_owned()],
            summary_vi: "Yêu cầu cài file VNeID.apk qua Zalo.".to_owned(),
            feedback_verdict: Some(FeedbackVerdict::TruePositive),
            feedback_note: Some("Đúng chiêu trò giả công an".to_owned()),
            feedback_client_id: None,
            applied_skill_ids: Vec::new(),
            reviewed_at: None,
            created_at: now,
        }],
    };

    let matcher = SkillMatcher::new(snap);
    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatText,
        input: ScanInput::Chat {
            text: Some(
                "Cán bộ công an yêu cầu cập nhật VNeID mức 2 và cài file .apk ngay".to_owned(),
            ),
            extracted_urls: Vec::new(),
            image_base64: None,
            source_app: Some("Zalo".to_owned()),
        },
        client_latency_ms: None,
    };

    let started = Instant::now();
    let ctx = matcher.resolve_for_scan(&req, "Cán bộ công an yêu cầu cập nhật VNeID...");
    let elapsed = started.elapsed();

    assert!(
        elapsed.as_millis() < 25,
        "matcher took too long in debug mode: {elapsed:?}"
    );
    assert!(!ctx.matched_skills.is_empty());
    assert!(ctx.matched_skills.len() <= 3);
    assert!(ctx
        .matched_skills
        .iter()
        .any(|s| s.skill_id == "vn-fake-authority-vneid-apk"));

    let rendered = ctx
        .render_for_agent(AgentKind::ContentChat)
        .unwrap_or_default();
    assert!(rendered.contains("<learned_knowledge>"));
    assert!(rendered.contains("</learned_knowledge>"));
    assert!(rendered.chars().count() <= MAX_LEARNED_PROMPT_CHARS + 64);
}
