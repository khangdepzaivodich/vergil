use crate::error::LearningError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use shared_contract::{
    validate_skill_slug, AgentKind, LearningSkillDetail, LearningSkillSummary, ScanChannel,
    SkillOrigin, SkillScope, SkillStatus, MAX_SKILL_BODY_CHARS,
};
use std::fmt::Write;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRecord {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub target_agents: Vec<AgentKind>,
    #[serde(default)]
    pub channels: Vec<ScanChannel>,
    #[serde(default)]
    pub trigger_keywords: Vec<String>,
    #[serde(default)]
    pub trigger_signals: Vec<String>,
    #[serde(default)]
    pub domain_patterns: Vec<String>,
    pub body_md: String,
    pub scope: SkillScope,
    pub origin: SkillOrigin,
    pub status: SkillStatus,
    pub version: u32,
    pub confidence: f64,
    pub hit_count: u64,
    #[serde(default)]
    pub last_hit_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl SkillRecord {
    #[must_use]
    pub fn to_summary(&self) -> LearningSkillSummary {
        LearningSkillSummary {
            skill_id: self.skill_id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            target_agents: self.target_agents.clone(),
            channels: self.channels.clone(),
            trigger_keywords: self.trigger_keywords.clone(),
            trigger_signals: self.trigger_signals.clone(),
            domain_patterns: self.domain_patterns.clone(),
            scope: self.scope,
            origin: self.origin,
            status: self.status,
            version: self.version,
            confidence: self.confidence,
            hit_count: self.hit_count,
            last_hit_at: self.last_hit_at,
            updated_at: self.updated_at,
        }
    }

    #[must_use]
    pub fn to_detail(
        &self,
        revisions: Vec<shared_contract::LearningRevisionView>,
    ) -> LearningSkillDetail {
        LearningSkillDetail {
            summary: self.to_summary(),
            body_md: self.body_md.clone(),
            revisions,
        }
    }
}

/// Serializes a `SkillRecord` into Hermes-compatible `SKILL.md` (YAML frontmatter + Markdown body).
#[must_use]
pub fn render_skill_markdown(skill: &SkillRecord) -> String {
    let mut out = String::with_capacity(512 + skill.body_md.len());
    out.push_str("---\n");
    let _ = writeln!(out, "id: {}", quote_yaml(&skill.skill_id));
    let _ = writeln!(out, "name: {}", quote_yaml(&skill.name));
    let _ = writeln!(out, "description: {}", quote_yaml(&skill.description));
    let _ = writeln!(
        out,
        "target_agents: [{}]",
        skill
            .target_agents
            .iter()
            .map(|a| quote_yaml(agent_to_str(*a)))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        out,
        "channels: [{}]",
        skill
            .channels
            .iter()
            .map(|c| quote_yaml(channel_to_str(*c)))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        out,
        "trigger_keywords: [{}]",
        skill
            .trigger_keywords
            .iter()
            .map(|k| quote_yaml(k))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        out,
        "trigger_signals: [{}]",
        skill
            .trigger_signals
            .iter()
            .map(|s| quote_yaml(s))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        out,
        "domain_patterns: [{}]",
        skill
            .domain_patterns
            .iter()
            .map(|d| quote_yaml(d))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(out, "scope: {}", quote_yaml(scope_to_str(skill.scope)));
    let _ = writeln!(out, "origin: {}", quote_yaml(origin_to_str(skill.origin)));
    let _ = writeln!(out, "status: {}", quote_yaml(status_to_str(skill.status)));
    let _ = writeln!(out, "version: {}", skill.version);
    let _ = writeln!(out, "confidence: {:.3}", skill.confidence.clamp(0.0, 1.0));
    let _ = writeln!(out, "hit_count: {}", skill.hit_count);
    if let Some(last_hit) = skill.last_hit_at {
        let _ = writeln!(out, "last_hit_at: {}", quote_yaml(&last_hit.to_rfc3339()));
    }
    let _ = writeln!(
        out,
        "created_at: {}",
        quote_yaml(&skill.created_at.to_rfc3339())
    );
    let _ = writeln!(
        out,
        "updated_at: {}",
        quote_yaml(&skill.updated_at.to_rfc3339())
    );
    out.push_str("---\n\n");
    out.push_str(skill.body_md.trim());
    out.push('\n');
    out
}

/// Parses a `SKILL.md` file with strict frontmatter validation.
pub fn parse_skill_markdown(raw: &str) -> Result<SkillRecord, LearningError> {
    let normalized = raw.replace("\r\n", "\n");
    let Some(rest) = normalized.strip_prefix("---\n") else {
        return Err(LearningError::Storage(
            "SKILL.md must begin with YAML frontmatter '---'".to_owned(),
        ));
    };
    let Some((frontmatter, body)) = rest.split_once("\n---\n") else {
        return Err(LearningError::Storage(
            "SKILL.md missing closing frontmatter delimiter '---'".to_owned(),
        ));
    };

    let mut skill_id = String::new();
    let mut name = String::new();
    let mut description = String::new();
    let mut target_agents = Vec::new();
    let mut channels = Vec::new();
    let mut trigger_keywords = Vec::new();
    let mut trigger_signals = Vec::new();
    let mut domain_patterns = Vec::new();
    let mut scope = SkillScope::Global;
    let mut origin = SkillOrigin::Seed;
    let mut status = SkillStatus::Active;
    let mut version: u32 = 1;
    let mut confidence: f64 = 0.85;
    let mut hit_count: u64 = 0;
    let mut last_hit_at: Option<DateTime<Utc>> = None;
    let now = Utc::now();
    let mut created_at = now;
    let mut updated_at = now;

    for line in frontmatter.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "id" => skill_id = unquote_yaml(val),
            "name" => name = unquote_yaml(val),
            "description" => description = unquote_yaml(val),
            "target_agents" => {
                target_agents = parse_yaml_array(val)
                    .into_iter()
                    .filter_map(|s| parse_agent_str(&s))
                    .collect();
            }
            "channels" => {
                channels = parse_yaml_array(val)
                    .into_iter()
                    .filter_map(|s| parse_channel_str(&s))
                    .collect();
            }
            "trigger_keywords" => trigger_keywords = parse_yaml_array(val),
            "trigger_signals" => trigger_signals = parse_yaml_array(val),
            "domain_patterns" => domain_patterns = parse_yaml_array(val),
            "scope" => scope = parse_scope_str(&unquote_yaml(val)).unwrap_or(SkillScope::Global),
            "origin" => origin = parse_origin_str(&unquote_yaml(val)).unwrap_or(SkillOrigin::Seed),
            "status" => {
                status = parse_status_str(&unquote_yaml(val)).unwrap_or(SkillStatus::Active)
            }
            "version" => version = val.parse::<u32>().unwrap_or(1).max(1),
            "confidence" => {
                confidence = val.parse::<f64>().unwrap_or(0.85).clamp(0.0, 1.0);
            }
            "hit_count" => hit_count = val.parse::<u64>().unwrap_or(0),
            "last_hit_at" => {
                last_hit_at = DateTime::parse_from_rfc3339(&unquote_yaml(val))
                    .ok()
                    .map(|dt| dt.with_timezone(&Utc));
            }
            "created_at" => {
                if let Ok(dt) = DateTime::parse_from_rfc3339(&unquote_yaml(val)) {
                    created_at = dt.with_timezone(&Utc);
                }
            }
            "updated_at" => {
                if let Ok(dt) = DateTime::parse_from_rfc3339(&unquote_yaml(val)) {
                    updated_at = dt.with_timezone(&Utc);
                }
            }
            _ => {}
        }
    }

    if !validate_skill_slug(&skill_id) {
        return Err(LearningError::Storage(format!(
            "invalid skill id '{skill_id}' in SKILL.md"
        )));
    }
    if name.trim().is_empty() || description.trim().is_empty() {
        return Err(LearningError::Storage(format!(
            "skill '{skill_id}' missing required name or description"
        )));
    }

    let body_trimmed = body.trim();
    if body_trimmed.is_empty() || body_trimmed.chars().count() > MAX_SKILL_BODY_CHARS {
        return Err(LearningError::Storage(format!(
            "skill '{skill_id}' body length invalid"
        )));
    }

    Ok(SkillRecord {
        skill_id,
        name,
        description,
        target_agents,
        channels,
        trigger_keywords,
        trigger_signals,
        domain_patterns,
        body_md: body_trimmed.to_owned(),
        scope,
        origin,
        status,
        version,
        confidence,
        hit_count,
        last_hit_at,
        created_at,
        updated_at,
    })
}

fn quote_yaml(raw: &str) -> String {
    serde_json::to_string(raw).unwrap_or_else(|_| "\"\"".to_owned())
}

fn unquote_yaml(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        if let Ok(parsed) = serde_json::from_str::<String>(trimmed) {
            return parsed;
        }
    }
    if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        return trimmed[1..trimmed.len() - 1].replace("''", "'");
    }
    trimmed.to_owned()
}

fn parse_yaml_array(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed) {
        return arr
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
    }
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    if inner.trim().is_empty() {
        return Vec::new();
    }
    inner
        .split(',')
        .map(unquote_yaml)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

#[must_use]
pub const fn agent_to_str(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Domain => "DOMAIN",
        AgentKind::ContentChat => "CONTENT_CHAT",
        AgentKind::FormVisual => "FORM_VISUAL",
        AgentKind::Explainer => "EXPLAINER",
    }
}

#[must_use]
pub fn parse_agent_str(s: &str) -> Option<AgentKind> {
    match s.trim().to_ascii_uppercase().as_str() {
        "DOMAIN" => Some(AgentKind::Domain),
        "CONTENT_CHAT" => Some(AgentKind::ContentChat),
        "FORM_VISUAL" => Some(AgentKind::FormVisual),
        "EXPLAINER" => Some(AgentKind::Explainer),
        _ => None,
    }
}

#[must_use]
pub const fn channel_to_str(channel: ScanChannel) -> &'static str {
    match channel {
        ScanChannel::WebUrl => "WEB_URL",
        ScanChannel::ChatText => "CHAT_TEXT",
        ScanChannel::ChatImage => "CHAT_IMAGE",
        ScanChannel::FileDownload => "FILE_DOWNLOAD",
        ScanChannel::RemoteAccess => "REMOTE_ACCESS",
    }
}

#[must_use]
pub fn parse_channel_str(s: &str) -> Option<ScanChannel> {
    match s.trim().to_ascii_uppercase().as_str() {
        "WEB_URL" => Some(ScanChannel::WebUrl),
        "CHAT_TEXT" => Some(ScanChannel::ChatText),
        "CHAT_IMAGE" => Some(ScanChannel::ChatImage),
        "FILE_DOWNLOAD" => Some(ScanChannel::FileDownload),
        "REMOTE_ACCESS" => Some(ScanChannel::RemoteAccess),
        _ => None,
    }
}

#[must_use]
pub const fn scope_to_str(scope: SkillScope) -> &'static str {
    match scope {
        SkillScope::Global => "GLOBAL",
        SkillScope::Personal => "PERSONAL",
    }
}

#[must_use]
pub fn parse_scope_str(s: &str) -> Option<SkillScope> {
    match s.trim().to_ascii_uppercase().as_str() {
        "GLOBAL" => Some(SkillScope::Global),
        "PERSONAL" => Some(SkillScope::Personal),
        _ => None,
    }
}

#[must_use]
pub const fn origin_to_str(origin: SkillOrigin) -> &'static str {
    match origin {
        SkillOrigin::Seed => "SEED",
        SkillOrigin::LearnedFeedback => "LEARNED_FEEDBACK",
        SkillOrigin::LearnedReview => "LEARNED_REVIEW",
        SkillOrigin::ManualTeach => "MANUAL_TEACH",
    }
}

#[must_use]
pub fn parse_origin_str(s: &str) -> Option<SkillOrigin> {
    match s.trim().to_ascii_uppercase().as_str() {
        "SEED" => Some(SkillOrigin::Seed),
        "LEARNED_FEEDBACK" => Some(SkillOrigin::LearnedFeedback),
        "LEARNED_REVIEW" => Some(SkillOrigin::LearnedReview),
        "MANUAL_TEACH" => Some(SkillOrigin::ManualTeach),
        _ => None,
    }
}

#[must_use]
pub const fn status_to_str(status: SkillStatus) -> &'static str {
    match status {
        SkillStatus::Active => "ACTIVE",
        SkillStatus::Disabled => "DISABLED",
        SkillStatus::Deprecated => "DEPRECATED",
    }
}

#[must_use]
pub fn parse_status_str(s: &str) -> Option<SkillStatus> {
    match s.trim().to_ascii_uppercase().as_str() {
        "ACTIVE" => Some(SkillStatus::Active),
        "DISABLED" => Some(SkillStatus::Disabled),
        "DEPRECATED" => Some(SkillStatus::Deprecated),
        _ => None,
    }
}
