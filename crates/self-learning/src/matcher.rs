use crate::markdown_format::SkillRecord;
use crate::models::{EpisodeRecord, MemoryRecord};
use agent_harness::{
    EpisodicPrecedentHint, LearnedPromptContext, LearningContextProvider, MatchedSkillPrompt,
};
use shared_contract::{MemoryKind, ScanChannel, ScanInput, ScanRequest, SkillOrigin, SkillStatus};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};
use url::Url;

const MAX_MATCHED_SKILLS: usize = 3;
const MAX_COMBINED_SKILL_CHARS: usize = 1_800;
const MAX_GLOBAL_MEMORY_EXCERPT_CHARS: usize = 1_200;
const MAX_USER_PROFILE_EXCERPT_CHARS: usize = 800;
const MAX_PRECEDENT_SUMMARY_CHARS: usize = 360;
const MIN_SKILL_MATCH_SCORE: f64 = 2.4;

#[derive(Debug, Clone, Default)]
pub struct FrozenLearningSnapshot {
    pub enabled: bool,
    pub inject_episodic_precedent: bool,
    pub global_memory_md: String,
    pub user_profile_md: String,
    pub active_skills: Vec<SkillRecord>,
    pub verified_episodes: Vec<EpisodeRecord>,
}

pub type SkillHitRecorder = Arc<dyn Fn(&[String]) + Send + Sync>;

/// Synchronous, zero-I/O, in-RAM skill & memory matcher (`< 2ms` SLA).
pub struct SkillMatcher {
    snapshot: RwLock<Arc<FrozenLearningSnapshot>>,
    hit_recorder: Option<SkillHitRecorder>,
}

impl SkillMatcher {
    #[must_use]
    pub fn new(initial: FrozenLearningSnapshot) -> Self {
        Self {
            snapshot: RwLock::new(Arc::new(initial)),
            hit_recorder: None,
        }
    }

    #[must_use]
    pub fn with_hit_recorder(mut self, recorder: SkillHitRecorder) -> Self {
        self.hit_recorder = Some(recorder);
        self
    }

    pub fn swap_snapshot(&self, next: FrozenLearningSnapshot) {
        let next_arc = Arc::new(next);
        match self.snapshot.write() {
            Ok(mut guard) => *guard = next_arc,
            Err(poisoned) => *poisoned.into_inner() = next_arc,
        }
    }

    #[must_use]
    pub fn current_snapshot(&self) -> Arc<FrozenLearningSnapshot> {
        match self.snapshot.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    #[must_use]
    pub fn build_snapshot_from(
        enabled: bool,
        inject_episodic_precedent: bool,
        memories: &HashMap<MemoryKind, MemoryRecord>,
        skills: &[SkillRecord],
        episodes: &[EpisodeRecord],
    ) -> FrozenLearningSnapshot {
        let global_memory_md = memories
            .get(&MemoryKind::GlobalMemory)
            .map(|m| m.content_md.clone())
            .unwrap_or_default();
        let user_profile_md = memories
            .get(&MemoryKind::UserProfile)
            .map(|m| m.content_md.clone())
            .unwrap_or_default();
        let active_skills: Vec<SkillRecord> = skills
            .iter()
            .filter(|s| s.status == SkillStatus::Active)
            .cloned()
            .collect();
        let verified_episodes: Vec<EpisodeRecord> = episodes
            .iter()
            .filter(|e| e.feedback_verdict.is_some())
            .take(500)
            .cloned()
            .collect();

        FrozenLearningSnapshot {
            enabled,
            inject_episodic_precedent,
            global_memory_md,
            user_profile_md,
            active_skills,
            verified_episodes,
        }
    }
}

impl LearningContextProvider for SkillMatcher {
    fn resolve_for_scan(
        &self,
        request: &ScanRequest,
        sanitized_preview: &str,
    ) -> LearnedPromptContext {
        let snap = self.current_snapshot();
        if !snap.enabled {
            return LearnedPromptContext::default();
        }

        let scan_surface = build_scan_surface(request, sanitized_preview);
        let folded_text = fold_vi(&scan_surface.combined_text);
        let tokens: HashSet<String> = tokenize_folded(&folded_text).into_iter().collect();

        let mut scored: Vec<(&SkillRecord, f64)> = snap
            .active_skills
            .iter()
            .filter_map(|skill| {
                let score =
                    score_skill(skill, request.channel, &scan_surface, &folded_text, &tokens);
                (score >= MIN_SKILL_MATCH_SCORE).then_some((skill, score))
            })
            .collect();

        scored.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.skill_id.cmp(&b.0.skill_id))
        });

        let mut matched_skills = Vec::new();
        let mut used_chars = 0usize;
        for (skill, score) in scored {
            if matched_skills.len() >= MAX_MATCHED_SKILLS {
                break;
            }
            let body_chars = skill.body_md.chars().count();
            if used_chars + body_chars > MAX_COMBINED_SKILL_CHARS && !matched_skills.is_empty() {
                continue;
            }
            used_chars += body_chars;
            matched_skills.push(MatchedSkillPrompt {
                skill_id: skill.skill_id.clone(),
                name: skill.name.clone(),
                version: skill.version,
                target_agents: skill.target_agents.clone(),
                instructions_md: truncate_chars(&skill.body_md, MAX_COMBINED_SKILL_CHARS),
                match_score: score,
            });
        }

        let global_memory_excerpt = {
            let trimmed = snap.global_memory_md.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(truncate_chars(trimmed, MAX_GLOBAL_MEMORY_EXCERPT_CHARS))
            }
        };

        let user_profile_excerpt = {
            let trimmed = snap.user_profile_md.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(truncate_chars(trimmed, MAX_USER_PROFILE_EXCERPT_CHARS))
            }
        };

        let episodic_precedents = if snap.inject_episodic_precedent {
            find_best_precedent(
                &snap.verified_episodes,
                request.channel,
                &scan_surface,
                &tokens,
            )
            .into_iter()
            .collect()
        } else {
            Vec::new()
        };

        LearnedPromptContext {
            global_memory_excerpt,
            user_profile_excerpt,
            matched_skills,
            episodic_precedents,
        }
    }

    fn record_skill_hits(&self, skill_ids: &[String]) {
        if skill_ids.is_empty() {
            return;
        }
        if let Some(recorder) = &self.hit_recorder {
            recorder(skill_ids);
        }
    }
}

struct ScanSurface {
    hosts: Vec<String>,
    combined_text: String,
}

fn build_scan_surface(request: &ScanRequest, sanitized_preview: &str) -> ScanSurface {
    let mut hosts = Vec::new();
    let mut text = String::with_capacity(512);
    text.push_str(sanitized_preview);
    text.push(' ');

    match &request.input {
        ScanInput::Url {
            url,
            page_title,
            extracted_text,
            ..
        } => {
            if let Some(h) = extract_host(url) {
                hosts.push(h);
            }
            if let Some(t) = page_title {
                text.push_str(t);
                text.push(' ');
            }
            if let Some(body) = extracted_text {
                text.push_str(&truncate_chars(body, 2500));
            }
        }
        ScanInput::Chat {
            text: body,
            extracted_urls,
            source_app,
            ..
        } => {
            if let Some(app) = source_app {
                text.push_str(app);
                text.push(' ');
            }
            if let Some(b) = body {
                text.push_str(&truncate_chars(b, 2500));
                text.push(' ');
            }
            for u in extracted_urls {
                if let Some(h) = extract_host(u) {
                    hosts.push(h);
                }
                text.push_str(u);
                text.push(' ');
            }
        }
        ScanInput::File {
            file_name,
            extracted_urls,
            extracted_pdf_text,
            ..
        } => {
            text.push_str(file_name);
            text.push(' ');
            for u in extracted_urls {
                if let Some(h) = extract_host(u) {
                    hosts.push(h);
                }
                text.push_str(u);
                text.push(' ');
            }
            if let Some(pdf) = extracted_pdf_text {
                text.push_str(&truncate_chars(pdf, 2500));
            }
        }
    }

    ScanSurface {
        hosts,
        combined_text: text,
    }
}

fn score_skill(
    skill: &SkillRecord,
    channel: ScanChannel,
    surface: &ScanSurface,
    folded_text: &str,
    tokens: &HashSet<String>,
) -> f64 {
    let mut score = 0.0;
    let channel_match = skill.channels.is_empty() || skill.channels.contains(&channel);
    if !channel_match {
        return 0.0;
    }
    if !skill.channels.is_empty() {
        score += 1.0;
    }

    let mut domain_matched = false;
    for pat in &skill.domain_patterns {
        let p = pat.trim().to_ascii_lowercase();
        if p.is_empty() {
            continue;
        }
        if surface.hosts.iter().any(|h| h.contains(&p)) || folded_text.contains(&p) {
            score += 4.0;
            domain_matched = true;
            break;
        }
    }

    let mut keyword_hits = 0usize;
    for kw in &skill.trigger_keywords {
        let kw_folded = fold_vi(kw);
        let trimmed = kw_folded.trim();
        if trimmed.is_empty() {
            continue;
        }
        let matched = if trimmed.contains(' ') || trimmed.starts_with('.') {
            folded_text.contains(trimmed)
        } else {
            tokens.contains(trimmed) || folded_text.contains(trimmed)
        };
        if matched {
            keyword_hits += 1;
        }
    }
    score += (keyword_hits.min(3) as f64) * 1.5;

    if !domain_matched && keyword_hits == 0 {
        return 0.0;
    }

    let origin_bonus = match skill.origin {
        SkillOrigin::ManualTeach => 0.6,
        SkillOrigin::LearnedFeedback => 0.5,
        SkillOrigin::LearnedReview => 0.35,
        SkillOrigin::Seed => 0.2,
    };

    score + skill.confidence.clamp(0.0, 1.0) * 0.5 + origin_bonus
}

fn find_best_precedent(
    verified_episodes: &[EpisodeRecord],
    channel: ScanChannel,
    surface: &ScanSurface,
    tokens: &HashSet<String>,
) -> Option<EpisodicPrecedentHint> {
    if tokens.is_empty() && surface.hosts.is_empty() {
        return None;
    }

    let mut best: Option<(&EpisodeRecord, f64)> = None;
    for ep in verified_episodes {
        if ep.channel != channel {
            continue;
        }
        let mut sim = 0.0;
        if let Some(ep_host) = &ep.host {
            if surface.hosts.iter().any(|h| h == ep_host) {
                sim += 0.85;
            }
        }
        let ep_text = fold_vi(&format!(
            "{} {} {}",
            ep.target_preview,
            ep.summary_vi,
            ep.feedback_note.as_deref().unwrap_or("")
        ));
        let ep_tokens: HashSet<String> = tokenize_folded(&ep_text)
            .into_iter()
            .filter(|t| t.len() >= 3)
            .collect();
        if !ep_tokens.is_empty() && !tokens.is_empty() {
            let intersection = tokens.intersection(&ep_tokens).count();
            let denom = tokens.len().min(ep_tokens.len()).max(1);
            #[allow(clippy::cast_precision_loss)]
            let overlap = intersection as f64 / denom as f64;
            sim += overlap * 0.7;
        }
        if sim >= 0.55 && best.is_none_or(|(_, b)| sim > b) {
            best = Some((ep, sim));
        }
    }

    best.map(|(ep, _)| {
        let label = match ep.feedback_verdict {
            Some(shared_contract::FeedbackVerdict::TruePositive) => "Xác nhận Lừa đảo",
            Some(shared_contract::FeedbackVerdict::FalsePositive) => "Xác nhận Báo nhầm (An toàn)",
            None => "Đã ghi nhận",
        };
        EpisodicPrecedentHint {
            target_preview: ep.target_preview.clone(),
            risk_score: ep.risk_score,
            feedback_label: label.to_owned(),
            summary_vi: truncate_chars(&ep.summary_vi, MAX_PRECEDENT_SUMMARY_CHARS),
        }
    })
}

#[must_use]
pub fn extract_host(raw: &str) -> Option<String> {
    Url::parse(raw)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
}

/// Folds Vietnamese diacritics and lowercases text for fast, accent-insensitive lexical matching.
#[must_use]
pub fn fold_vi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        for lower in ch.to_lowercase() {
            let folded = match lower {
                'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ'
                | 'ắ' | 'ặ' | 'ẳ' | 'ẵ' => 'a',
                'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' => {
                    'e'
                }
                'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => 'i',
                'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ'
                | 'ớ' | 'ợ' | 'ở' | 'ỡ' => 'o',
                'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' => {
                    'u'
                }
                'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
                'đ' => 'd',
                other => other,
            };
            out.push(folded);
        }
    }
    out
}

#[must_use]
pub fn tokenize_folded(folded: &str) -> Vec<String> {
    folded
        .split(|c: char| !c.is_alphanumeric() && c != '.' && c != '-' && c != '_')
        .map(str::trim)
        .filter(|s| s.len() >= 2)
        .map(str::to_owned)
        .collect()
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
