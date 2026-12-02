use shared_contract::{AgentKind, AppliedSkillRef, ScanRequest};
use std::fmt::Write;

pub const MAX_LEARNED_PROMPT_CHARS: usize = 4_200;

#[derive(Debug, Clone)]
pub struct MatchedSkillPrompt {
    pub skill_id: String,
    pub name: String,
    pub version: u32,
    pub target_agents: Vec<AgentKind>,
    pub instructions_md: String,
    pub match_score: f64,
}

#[derive(Debug, Clone)]
pub struct EpisodicPrecedentHint {
    pub target_preview: String,
    pub risk_score: u8,
    pub feedback_label: String,
    pub summary_vi: String,
}

#[derive(Debug, Clone, Default)]
pub struct LearnedPromptContext {
    pub global_memory_excerpt: Option<String>,
    pub user_profile_excerpt: Option<String>,
    pub matched_skills: Vec<MatchedSkillPrompt>,
    pub episodic_precedents: Vec<EpisodicPrecedentHint>,
}

impl LearnedPromptContext {
    /// Formats a bounded `<learned_knowledge>` block tailored for `agent` (`<= MAX_LEARNED_PROMPT_CHARS`).
    /// Includes an explicit subordination directive so core safety rules and JSON formatting always win.
    #[must_use]
    pub fn render_for_agent(&self, agent: AgentKind) -> Option<String> {
        let relevant_skills: Vec<&MatchedSkillPrompt> = self
            .matched_skills
            .iter()
            .filter(|s| s.target_agents.is_empty() || s.target_agents.contains(&agent))
            .collect();

        let has_global = self
            .global_memory_excerpt
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let has_user = self
            .user_profile_excerpt
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let has_precedents = !self.episodic_precedents.is_empty();

        if relevant_skills.is_empty() && !has_global && !has_user && !has_precedents {
            return None;
        }

        let mut body = String::with_capacity(1024);
        body.push_str(
            "CHỈ DẪN BẮT BUỘC: Khối <learned_knowledge> dưới đây là kinh nghiệm tích lũy bổ trợ. \
             LUÔN ưu tiên các quy tắc an toàn cốt lõi, thang điểm rủi ro và định dạng JSON ở phía trên nếu có bất kỳ xung đột nào.\n",
        );

        if let Some(mem) = self
            .global_memory_excerpt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = writeln!(body, "\n### Bộ nhớ kinh nghiệm chung (MEMORY.md)\n{mem}");
        }

        if let Some(user) = self
            .user_profile_excerpt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = writeln!(body, "\n### Ngữ cảnh người dùng (USER.md)\n{user}");
        }

        if !relevant_skills.is_empty() {
            body.push_str("\n### Kỹ năng phát hiện phù hợp\n");
            for skill in relevant_skills {
                let _ = writeln!(
                    body,
                    "- [{} v{}] {}:\n{}",
                    skill.skill_id,
                    skill.version,
                    skill.name,
                    skill.instructions_md.trim()
                );
            }
        }

        if !self.episodic_precedents.is_empty() {
            body.push_str("\n### Tiền lệ tương tự đã xác minh\n");
            for ep in &self.episodic_precedents {
                let _ = writeln!(
                    body,
                    "- {} ({}, điểm {}): {}",
                    ep.target_preview, ep.feedback_label, ep.risk_score, ep.summary_vi
                );
            }
        }

        let bounded = truncate_chars(body.trim(), MAX_LEARNED_PROMPT_CHARS);
        Some(format!(
            "<learned_knowledge>\n{bounded}\n</learned_knowledge>"
        ))
    }

    #[must_use]
    pub fn applied_skill_refs(&self) -> Vec<AppliedSkillRef> {
        self.matched_skills
            .iter()
            .map(|s| AppliedSkillRef {
                skill_id: s.skill_id.clone(),
                name: s.name.clone(),
                version: s.version,
            })
            .collect()
    }
}

/// Supplies learned memory & matched procedural skills synchronously from an in-RAM frozen
/// snapshot (`< 2ms`, zero disk/DB/LLM I/O) so live scans strictly preserve the `< 4s` SLA.
pub trait LearningContextProvider: Send + Sync {
    fn resolve_for_scan(
        &self,
        request: &ScanRequest,
        sanitized_preview: &str,
    ) -> LearnedPromptContext;

    fn record_skill_hits(&self, _skill_ids: &[String]) {}
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopLearningContextProvider;

impl LearningContextProvider for NoopLearningContextProvider {
    fn resolve_for_scan(
        &self,
        _request: &ScanRequest,
        _sanitized_preview: &str,
    ) -> LearnedPromptContext {
        LearnedPromptContext::default()
    }
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}
