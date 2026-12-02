use crate::error::LearningError;
use crate::markdown_format::{parse_skill_markdown, render_skill_markdown, SkillRecord};
use crate::models::{
    EpisodeRecord, LocalFeedbackReceipt, MemoryRecord, ProposalRecord, RevisionRecord,
};
use chrono::Utc;
use shared_contract::{validate_skill_slug, LearningSettings, LearningTimelineEvent, MemoryKind};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const MAX_LOCAL_EPISODES: usize = 2000;
const MAX_LOCAL_TIMELINE: usize = 500;
const MAX_LOCAL_FEEDBACK: usize = 5000;

/// Atomic local file store structured like Hermes (`MEMORY.md`, `USER.md`, `skills/<slug>/SKILL.md`)
/// alongside JSON/JSONL records for proposals, revisions, episodes, settings, and timeline.
pub struct FileLearningStore {
    root_dir: PathBuf,
}

impl FileLearningStore {
    #[must_use]
    pub fn new(root_dir: PathBuf) -> Self {
        Self { root_dir }
    }

    #[must_use]
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn ensure_layout(&self) -> Result<(), LearningError> {
        for sub in ["", "memory", "skills", "proposals", "revisions"] {
            let dir = if sub.is_empty() {
                self.root_dir.clone()
            } else {
                self.root_dir.join(sub)
            };
            fs::create_dir_all(&dir).map_err(|e| {
                LearningError::Storage(format!("failed creating '{}': {e}", dir.display()))
            })?;
        }
        Ok(())
    }

    pub fn load_settings(&self, default_settings: &LearningSettings) -> LearningSettings {
        let path = self.root_dir.join("config.json");
        let Ok(raw) = fs::read_to_string(&path) else {
            return default_settings.clone();
        };
        serde_json::from_str(&raw).unwrap_or_else(|_| default_settings.clone())
    }

    pub fn save_settings(&self, settings: &LearningSettings) -> Result<(), LearningError> {
        self.ensure_layout()?;
        let path = self.root_dir.join("config.json");
        let json = serde_json::to_string_pretty(settings)
            .map_err(|e| LearningError::Storage(e.to_string()))?;
        atomic_write(&path, json.as_bytes())
    }

    pub fn load_memories(&self) -> Result<HashMap<MemoryKind, MemoryRecord>, LearningError> {
        let mut out = HashMap::new();
        for kind in [MemoryKind::GlobalMemory, MemoryKind::UserProfile] {
            let md_path = self.memory_md_path(kind);
            if !md_path.exists() {
                continue;
            }
            let content_md = fs::read_to_string(&md_path).map_err(|e| {
                LearningError::Storage(format!("failed reading {}: {e}", md_path.display()))
            })?;
            let meta_path = self.memory_meta_path(kind);
            let (version, updated_at) = fs::read_to_string(&meta_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<MemoryMeta>(&raw).ok())
                .map_or((1, Utc::now()), |m| (m.version.max(1), m.updated_at));
            out.insert(
                kind,
                MemoryRecord {
                    kind,
                    content_md,
                    version,
                    updated_at,
                },
            );
        }
        Ok(out)
    }

    pub fn save_memory(&self, memory: &MemoryRecord) -> Result<(), LearningError> {
        self.ensure_layout()?;
        atomic_write(
            &self.memory_md_path(memory.kind),
            memory.content_md.as_bytes(),
        )?;
        let meta = MemoryMeta {
            version: memory.version,
            updated_at: memory.updated_at,
        };
        let meta_json = serde_json::to_string_pretty(&meta)
            .map_err(|e| LearningError::Storage(e.to_string()))?;
        atomic_write(&self.memory_meta_path(memory.kind), meta_json.as_bytes())
    }

    pub fn load_skills(&self) -> Result<Vec<SkillRecord>, LearningError> {
        let skills_dir = self.root_dir.join("skills");
        if !skills_dir.exists() {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&skills_dir)
            .map_err(|e| LearningError::Storage(format!("failed listing skills: {e}")))?;

        let mut skills = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(dir_name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !validate_skill_slug(dir_name) {
                continue;
            }
            let skill_file = path.join("SKILL.md");
            if !skill_file.exists() {
                continue;
            }
            match fs::read_to_string(&skill_file) {
                Ok(raw) => match parse_skill_markdown(&raw) {
                    Ok(mut rec) => {
                        rec.skill_id = dir_name.to_owned();
                        skills.push(rec);
                    }
                    Err(err) => {
                        tracing::warn!(
                            event = "learning_skill_parse_failed",
                            path = %skill_file.display(),
                            error = %err,
                            "skipping invalid SKILL.md"
                        );
                    }
                },
                Err(err) => {
                    tracing::warn!(
                        event = "learning_skill_read_failed",
                        path = %skill_file.display(),
                        error = %err,
                        "failed reading SKILL.md"
                    );
                }
            }
        }
        skills.sort_by(|a, b| a.skill_id.cmp(&b.skill_id));
        Ok(skills)
    }

    pub fn save_skill(&self, skill: &SkillRecord) -> Result<(), LearningError> {
        if !validate_skill_slug(&skill.skill_id) {
            return Err(LearningError::Storage(format!(
                "refusing to write skill with invalid slug '{}'",
                skill.skill_id
            )));
        }
        self.ensure_layout()?;
        let dir = self.root_dir.join("skills").join(&skill.skill_id);
        fs::create_dir_all(&dir)
            .map_err(|e| LearningError::Storage(format!("failed creating skill dir: {e}")))?;
        let rendered = render_skill_markdown(skill);
        atomic_write(&dir.join("SKILL.md"), rendered.as_bytes())
    }

    pub fn delete_skill(&self, skill_id: &str) -> Result<bool, LearningError> {
        if !validate_skill_slug(skill_id) {
            return Err(LearningError::Storage(format!(
                "invalid skill slug '{skill_id}'"
            )));
        }
        let dir = self.root_dir.join("skills").join(skill_id);
        if !dir.exists() {
            return Ok(false);
        }
        fs::remove_dir_all(&dir)
            .map_err(|e| LearningError::Storage(format!("failed removing skill dir: {e}")))?;
        Ok(true)
    }

    pub fn load_proposals(&self) -> Result<Vec<ProposalRecord>, LearningError> {
        let dir = self.root_dir.join("proposals");
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&dir)
            .map_err(|e| LearningError::Storage(format!("failed listing proposals: {e}")))?;
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&path) {
                if let Ok(parsed) = serde_json::from_str::<ProposalRecord>(&raw) {
                    out.push(parsed);
                }
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.created_at));
        Ok(out)
    }

    pub fn save_proposal(&self, proposal: &ProposalRecord) -> Result<(), LearningError> {
        self.ensure_layout()?;
        let path = self
            .root_dir
            .join("proposals")
            .join(format!("{}.json", proposal.proposal_id));
        let json = serde_json::to_string_pretty(proposal)
            .map_err(|e| LearningError::Storage(e.to_string()))?;
        atomic_write(&path, json.as_bytes())
    }

    pub fn load_revisions(&self) -> Result<Vec<RevisionRecord>, LearningError> {
        let dir = self.root_dir.join("revisions");
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&dir)
            .map_err(|e| LearningError::Storage(format!("failed listing revisions: {e}")))?;
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&path) {
                if let Ok(parsed) = serde_json::from_str::<RevisionRecord>(&raw) {
                    out.push(parsed);
                }
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.created_at));
        Ok(out)
    }

    pub fn save_revision(&self, revision: &RevisionRecord) -> Result<(), LearningError> {
        self.ensure_layout()?;
        let path = self
            .root_dir
            .join("revisions")
            .join(format!("{}.json", revision.revision_id));
        let json = serde_json::to_string_pretty(revision)
            .map_err(|e| LearningError::Storage(e.to_string()))?;
        atomic_write(&path, json.as_bytes())
    }

    pub fn load_episodes(&self) -> Result<Vec<EpisodeRecord>, LearningError> {
        let path = self.root_dir.join("episodes.jsonl");
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| LearningError::Storage(format!("failed reading episodes.jsonl: {e}")))?;
        let mut map: HashMap<Uuid, EpisodeRecord> = HashMap::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(ep) = serde_json::from_str::<EpisodeRecord>(trimmed) {
                map.insert(ep.scan_id, ep);
            }
        }
        let mut out: Vec<EpisodeRecord> = map.into_values().collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.created_at));
        out.truncate(MAX_LOCAL_EPISODES);
        Ok(out)
    }

    pub fn save_all_episodes(&self, episodes: &[EpisodeRecord]) -> Result<(), LearningError> {
        self.ensure_layout()?;
        let path = self.root_dir.join("episodes.jsonl");
        let mut buf = String::new();
        for ep in episodes.iter().take(MAX_LOCAL_EPISODES) {
            if let Ok(line) = serde_json::to_string(ep) {
                buf.push_str(&line);
                buf.push('\n');
            }
        }
        atomic_write(&path, buf.as_bytes())
    }

    pub fn load_timeline(&self) -> Result<Vec<LearningTimelineEvent>, LearningError> {
        let path = self.root_dir.join("timeline.jsonl");
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| LearningError::Storage(format!("failed reading timeline.jsonl: {e}")))?;
        let mut out = Vec::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(ev) = serde_json::from_str::<LearningTimelineEvent>(trimmed) {
                out.push(ev);
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.created_at));
        out.truncate(MAX_LOCAL_TIMELINE);
        Ok(out)
    }

    pub fn save_all_timeline(&self, events: &[LearningTimelineEvent]) -> Result<(), LearningError> {
        self.ensure_layout()?;
        let path = self.root_dir.join("timeline.jsonl");
        let mut buf = String::new();
        for ev in events.iter().take(MAX_LOCAL_TIMELINE) {
            if let Ok(line) = serde_json::to_string(ev) {
                buf.push_str(&line);
                buf.push('\n');
            }
        }
        atomic_write(&path, buf.as_bytes())
    }

    pub fn load_feedback(&self) -> Result<HashMap<String, LocalFeedbackReceipt>, LearningError> {
        let path = self.root_dir.join("feedback.jsonl");
        if !path.exists() {
            return Ok(HashMap::new());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| LearningError::Storage(format!("failed reading feedback.jsonl: {e}")))?;
        let mut map = HashMap::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(receipt) = serde_json::from_str::<LocalFeedbackReceipt>(trimmed) {
                map.insert(receipt.idempotency_key.clone(), receipt);
            }
        }
        Ok(map)
    }

    pub fn save_all_feedback(
        &self,
        receipts: &[LocalFeedbackReceipt],
    ) -> Result<(), LearningError> {
        self.ensure_layout()?;
        let mut sorted = receipts.to_vec();
        sorted.sort_by_key(|a| std::cmp::Reverse(a.created_at));
        sorted.truncate(MAX_LOCAL_FEEDBACK);

        let path = self.root_dir.join("feedback.jsonl");
        let mut buf = String::new();
        for receipt in &sorted {
            if let Ok(line) = serde_json::to_string(receipt) {
                buf.push_str(&line);
                buf.push('\n');
            }
        }
        atomic_write(&path, buf.as_bytes())
    }

    fn memory_md_path(&self, kind: MemoryKind) -> PathBuf {
        let file = match kind {
            MemoryKind::GlobalMemory => "MEMORY.md",
            MemoryKind::UserProfile => "USER.md",
        };
        self.root_dir.join("memory").join(file)
    }

    fn memory_meta_path(&self, kind: MemoryKind) -> PathBuf {
        let file = match kind {
            MemoryKind::GlobalMemory => "MEMORY.meta.json",
            MemoryKind::UserProfile => "USER.meta.json",
        };
        self.root_dir.join("memory").join(file)
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryMeta {
    version: u32,
    updated_at: chrono::DateTime<Utc>,
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), LearningError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| LearningError::Storage(format!("failed creating parent dir: {e}")))?;
    }
    let tmp_name = format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("learning"),
        Uuid::new_v4()
    );
    let tmp_path = path
        .parent()
        .map_or_else(|| PathBuf::from(&tmp_name), |p| p.join(&tmp_name));

    let mut file = fs::File::create(&tmp_path)
        .map_err(|e| LearningError::Storage(format!("failed creating tmp file: {e}")))?;
    file.write_all(bytes)
        .map_err(|e| LearningError::Storage(format!("failed writing tmp file: {e}")))?;
    file.sync_all()
        .map_err(|e| LearningError::Storage(format!("failed syncing tmp file: {e}")))?;
    drop(file);

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(LearningError::Storage(format!(
            "failed renaming tmp file to '{}': {err}",
            path.display()
        )));
    }
    Ok(())
}
