use chrono::Utc;
use self_learning::{EpisodeRecord, HybridLearningStore, LearningConfig};
use shared_contract::{FeedbackVerdict, MemoryKind, RiskLevel, ScanChannel};
use sqlx::postgres::PgPoolOptions;
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("vergil-pg-learning-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
#[ignore = "requires live PostgreSQL via TEST_DATABASE_URL or DATABASE_URL"]
async fn postgres_migration_0003_roundtrips_skills_memories_and_fts_episodes() -> TestResult {
    let db_url = std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))?;
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&db_url)
        .await?;

    let migration_03 = include_str!("../../../migrations/0003_self_learning.sql");
    sqlx::raw_sql(migration_03).execute(&pool).await?;

    let temp = TempDir::new()?;
    let cfg = LearningConfig {
        learning_dir: temp.0.clone(),
        ..LearningConfig::default()
    };
    let store = HybridLearningStore::new(cfg, Some(pool));
    store.hydrate().await?;

    assert!(store.list_skills().len() >= 5);

    let unique_token = format!("evntest{}", Uuid::new_v4().simple());
    let ep = EpisodeRecord {
        scan_id: Uuid::new_v4(),
        channel: ScanChannel::ChatText,
        target_preview: format!("Nhắn tin Zalo giả danh {unique_token}"),
        host: None,
        risk_level: RiskLevel::High,
        risk_score: 84,
        specialist_spread: 0,
        signals: vec!["IMPERSONATION_AUTHORITY".to_owned()],
        summary_vi: format!("Cảnh báo giả danh điện lực {unique_token}."),
        feedback_verdict: Some(FeedbackVerdict::TruePositive),
        feedback_note: Some("Xác nhận đúng thủ đoạn mới".to_owned()),
        feedback_client_id: None,
        applied_skill_ids: Vec::new(),
        reviewed_at: None,
        created_at: Utc::now(),
    };
    store.upsert_episode(ep.clone()).await?;

    let hits = store.search_episodes(&unique_token, 10).await?;
    assert!(hits.iter().any(|h| h.scan_id == ep.scan_id));

    let (_view, rev) = store
        .save_memory_with_revision(
            MemoryKind::UserProfile,
            format!("# Hồ sơ người dùng\n- Kiểm thử PG {unique_token}"),
            None,
            "Kiểm thử lưu PG",
        )
        .await?;
    let rb = store.rollback_revision(rev.revision_id).await?;
    assert_eq!(rb.target_key, "USER_PROFILE");

    Ok(())
}
