use feedback_intel::IntelStore;
use shared_contract::{
    FeedbackRequest, FeedbackVerdict, RecommendedAction, RiskLevel, ScanChannel, ScanHistoryQuery,
    ScanReport, ThreatListKind, ThreatSyncQuery, VerifyQuestion, SCHEMA_VERSION,
};
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
#[ignore = "requires live PostgreSQL via TEST_DATABASE_URL or DATABASE_URL"]
async fn postgres_roundtrip_scans_feedback_quorum_and_threats() -> TestResult {
    let db_url = std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))?;

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&db_url)
        .await?;

    let migration_01 = include_str!("../../../migrations/0001_init_core.sql");
    let migration_02 = include_str!("../../../migrations/0002_adaptive_thresholds.sql");
    sqlx::raw_sql(migration_01).execute(&pool).await?;
    sqlx::raw_sql(migration_02).execute(&pool).await?;

    let store = IntelStore::new(Some(pool.clone()));
    let unique_host = format!("pg-test-{}.xyz", Uuid::new_v4().simple());
    let scan_ids: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
    let client_ids: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();

    for (idx, &scan_id) in scan_ids.iter().enumerate() {
        let report = ScanReport {
            schema_version: SCHEMA_VERSION.to_owned(),
            scan_id,
            created_at: chrono::Utc::now(),
            channel: ScanChannel::WebUrl,
            target_preview: format!("https://{unique_host}/login/{idx}"),
            risk_level: RiskLevel::High,
            risk_score: 78,
            recommended_action: RecommendedAction::OverlayBlock,
            headline_vi: "Cảnh báo kiểm thử PostgreSQL".to_owned(),
            explanation_vi: "Kiểm thử tích hợp lưu trữ PostgreSQL thật.".to_owned(),
            reasons_vi: vec!["Chỉ báo kiểm thử".to_owned()],
            verify_questions: vec![VerifyQuestion {
                question_vi: "Đây có phải tên miền chính thức không?".to_owned(),
                safe_answer_hint_vi: "Kiểm tra lại tên miền.".to_owned(),
            }],
            shareable_summary_vi: format!("[Vergil] Kiểm thử {unique_host}"),
            agent_findings: Vec::new(),
            total_latency_ms: 42,
        };
        store.save_scan(&report, Some(client_ids[idx])).await?;
    }

    let fetched = store
        .get_scan(scan_ids[0])
        .await?
        .ok_or("saved scan should be found")?;
    assert_eq!(fetched.scan_id, scan_ids[0]);

    let page = store
        .list_scans(
            &ScanHistoryQuery {
                channel: Some(ScanChannel::WebUrl),
                risk_level: Some(RiskLevel::High),
                client_id: Some(client_ids[0]),
                page: Some(1),
                page_size: Some(10),
            },
            1,
            10,
        )
        .await?;
    assert!(page.data.iter().any(|r| r.scan_id == scan_ids[0]));

    for idx in 0..3 {
        let fb = FeedbackRequest {
            scan_id: scan_ids[idx],
            verdict: FeedbackVerdict::TruePositive,
            note: Some("pg-integration".to_owned()),
            client_id: Some(client_ids[idx]),
        };
        let idem_key = format!("pg-idem-{unique_host}-{idx}");
        let first = store.submit_feedback(&fb, &idem_key).await?;
        assert!(!first.replayed);

        let replay = store.submit_feedback(&fb, &idem_key).await?;
        assert!(replay.replayed);
    }

    let threats = store
        .list_threats(
            &ThreatSyncQuery {
                list_kind: Some(ThreatListKind::Blacklist),
                updated_after: None,
                page: Some(1),
                page_size: Some(100),
            },
            1,
            100,
        )
        .await?;
    assert!(
        threats
            .data
            .iter()
            .any(|t| t.indicator_value == unique_host && t.list_kind == ThreatListKind::Blacklist),
        "3 distinct clients & 3 distinct scans should promote {unique_host} to blacklist"
    );

    // Cleanup test fixtures so live DB stays clean.
    let _ = sqlx::query("DELETE FROM threats WHERE indicator_value = $1")
        .bind(&unique_host)
        .execute(&pool)
        .await;
    for scan_id in &scan_ids {
        let _ = sqlx::query("DELETE FROM scans WHERE scan_id = $1")
            .bind(scan_id)
            .execute(&pool)
            .await;
    }

    Ok(())
}
