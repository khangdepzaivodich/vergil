use agent_harness::LearningContextProvider;
use self_learning::{HybridLearningStore, LearningConfig};
use shared_contract::{MemoryKind, ScanChannel, ScanInput, ScanRequest, SkillStatus};
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct TempLearningDir(PathBuf);

impl TempLearningDir {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("vergil-learning-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for TempLearningDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn hydrates_seeds_persists_markdown_and_rolls_back_revisions() -> TestResult {
    let temp = TempLearningDir::new()?;
    let cfg = LearningConfig {
        learning_dir: temp.0.clone(),
        ..LearningConfig::default()
    };
    let store = HybridLearningStore::new(cfg, None);
    store.hydrate().await?;

    let skills = store.list_skills();
    assert_eq!(skills.len(), 5);
    assert!(temp
        .0
        .join("skills")
        .join("vn-fake-authority-vneid-apk")
        .join("SKILL.md")
        .exists());
    assert!(temp.0.join("memory").join("MEMORY.md").exists());
    assert!(temp.0.join("memory").join("USER.md").exists());

    // Edit MEMORY.md and rollback to v1
    let before_mem = store
        .get_memory_record(MemoryKind::GlobalMemory)
        .ok_or("missing global memory")?;
    let (_updated_view, rev) = store
        .save_memory_with_revision(
            MemoryKind::GlobalMemory,
            "# Updated memory\n- New scam pattern".to_owned(),
            None,
            "Cập nhật bộ nhớ test",
        )
        .await?;

    let after_edit = store
        .get_memory_record(MemoryKind::GlobalMemory)
        .ok_or("missing updated memory")?;
    assert!(after_edit.content_md.contains("New scam pattern"));
    assert_eq!(after_edit.version, 2);

    let rollback = store.rollback_revision(rev.revision_id).await?;
    assert_eq!(rollback.restored_version, 3);
    let restored = store
        .get_memory_record(MemoryKind::GlobalMemory)
        .ok_or("missing restored memory")?;
    assert_eq!(restored.content_md, before_mem.content_md);

    // Disable a skill and verify frozen snapshot excludes it from live matching
    let mut seed = store
        .get_skill_record("vn-fake-authority-vneid-apk")
        .ok_or("seed missing")?;
    seed.status = SkillStatus::Disabled;
    store
        .save_skill_with_revision(seed, None, "Tạm tắt kỹ năng")
        .await?;

    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatText,
        input: ScanInput::Chat {
            text: Some("Yêu cầu cập nhật VNeID mức 2 và cài file .apk".to_owned()),
            extracted_urls: Vec::new(),
            image_base64: None,
            source_app: None,
        },
        client_latency_ms: None,
    };
    let resolved = store.matcher().resolve_for_scan(&req, "VNeID");
    assert!(!resolved
        .matched_skills
        .iter()
        .any(|s| s.skill_id == "vn-fake-authority-vneid-apk"));

    Ok(())
}
