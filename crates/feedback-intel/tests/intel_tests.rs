use chrono::Utc;
use feedback_intel::{compute_adjusted_thresholds, IntelError, IntelStore};
use shared_contract::{
    FeedbackRequest, FeedbackVerdict, RecommendedAction, RiskLevel, ScanChannel, ScanHistoryQuery,
    ScanReport, ThreatListKind, ThreatSyncQuery, SCHEMA_VERSION,
};
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn sample_report(preview: &str) -> ScanReport {
    ScanReport {
        schema_version: SCHEMA_VERSION.to_owned(),
        scan_id: Uuid::new_v4(),
        created_at: Utc::now(),
        channel: ScanChannel::WebUrl,
        target_preview: preview.to_owned(),
        risk_level: RiskLevel::Critical,
        risk_score: 94,
        recommended_action: RecommendedAction::OverlayBlock,
        headline_vi: "Cảnh báo giả mạo".to_owned(),
        explanation_vi: "Tên miền giả mạo".to_owned(),
        reasons_vi: vec!["Lookalike".to_owned()],
        verify_questions: Vec::new(),
        shareable_summary_vi: "[Vergil] Cảnh báo".to_owned(),
        agent_findings: Vec::new(),
        total_latency_ms: 40,
    }
}

#[test]
fn adaptive_thresholds_clamp_within_safe_bounds() {
    let unchanged = compute_adjusted_thresholds(10, 5);
    assert_eq!(unchanged.medium, 35);
    assert_eq!(unchanged.critical, 85);

    let high_fp = compute_adjusted_thresholds(5, 30);
    assert!(high_fp.medium <= 45);
    assert!(high_fp.critical <= 92);

    let low_fp = compute_adjusted_thresholds(30, 0);
    assert!(low_fp.medium >= 25);
    assert!(low_fp.critical >= 80);
}

#[tokio::test]
async fn feedback_enforces_idempotency_replay_mismatch_and_quorum_promotion() -> TestResult {
    let store = IntelStore::new(None);
    let report = sample_report("https://momo-vn.com/otp");
    store.save_scan(&report, None).await?;

    let history = store
        .list_scans(&ScanHistoryQuery::default(), 1, 20)
        .await?;
    assert_eq!(history.data.len(), 1);

    let client1 = Uuid::new_v4();
    let req1 = FeedbackRequest {
        scan_id: report.scan_id,
        verdict: FeedbackVerdict::TruePositive,
        note: Some("Đúng lừa đảo".to_owned()),
        client_id: Some(client1),
    };
    let first = store.submit_feedback(&req1, "idem-1").await?;
    assert!(!first.replayed);

    let replay = store.submit_feedback(&req1, "idem-1").await?;
    assert!(replay.replayed);
    assert_eq!(replay.response.feedback_id, first.response.feedback_id);

    let mismatch = FeedbackRequest {
        verdict: FeedbackVerdict::FalsePositive,
        ..req1
    };
    assert!(matches!(
        store.submit_feedback(&mismatch, "idem-1").await,
        Err(IntelError::IdempotencyKeyReused)
    ));

    // Quorum of 3 distinct clients promotes momo-vn.com to community blacklist
    for idx in 2..=3 {
        let req = FeedbackRequest {
            scan_id: report.scan_id,
            verdict: FeedbackVerdict::TruePositive,
            note: None,
            client_id: Some(Uuid::new_v4()),
        };
        store.submit_feedback(&req, &format!("idem-{idx}")).await?;
    }

    let threats = store
        .list_threats(
            &ThreatSyncQuery {
                list_kind: Some(ThreatListKind::Blacklist),
                ..ThreatSyncQuery::default()
            },
            1,
            20,
        )
        .await?;
    assert_eq!(threats.data.len(), 1);
    assert_eq!(threats.data[0].indicator_value, "momo-vn.com");

    // Official domains cannot be poisoned into the community blacklist
    let official_report = sample_report("https://momo.vn/login");
    store.save_scan(&official_report, None).await?;
    for idx in 1..=4 {
        let poison = FeedbackRequest {
            scan_id: official_report.scan_id,
            verdict: FeedbackVerdict::TruePositive,
            note: None,
            client_id: Some(Uuid::new_v4()),
        };
        store
            .submit_feedback(&poison, &format!("poison-{idx}"))
            .await?;
    }
    let after_poison = store
        .list_threats(
            &ThreatSyncQuery {
                list_kind: Some(ThreatListKind::Blacklist),
                ..ThreatSyncQuery::default()
            },
            1,
            20,
        )
        .await?;
    assert!(after_poison
        .data
        .iter()
        .all(|t| t.indicator_value != "momo.vn"));

    Ok(())
}
