use feedback_intel::{
    compute_adjusted_thresholds, evaluate_feedback_threat_promotion, IntelError, IntelStore,
};
use shared_contract::{
    FeedbackRequest, FeedbackVerdict, ScanHistoryQuery, ThreatListKind, ThreatSyncQuery,
};
use uuid::Uuid;

#[test]
fn feedback_threat_promotion_protects_official_domains_and_maps_verdict() {
    // Protected VN official domain cannot be blacklisted via TRUE_POSITIVE feedback.
    assert_eq!(
        evaluate_feedback_threat_promotion(true, FeedbackVerdict::TruePositive),
        None
    );

    assert_eq!(
        evaluate_feedback_threat_promotion(false, FeedbackVerdict::TruePositive),
        Some(ThreatListKind::Blacklist)
    );
    assert_eq!(
        evaluate_feedback_threat_promotion(false, FeedbackVerdict::FalsePositive),
        Some(ThreatListKind::Whitelist)
    );
    assert_eq!(
        evaluate_feedback_threat_promotion(true, FeedbackVerdict::FalsePositive),
        Some(ThreatListKind::Whitelist)
    );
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
async fn intel_store_returns_explicit_error_when_postgres_not_configured() {
    let store = IntelStore::new(None);
    assert!(matches!(
        store.list_scans(&ScanHistoryQuery::default(), 1, 20).await,
        Err(IntelError::DatabaseNotConfigured)
    ));
    assert!(matches!(
        store.get_scan(Uuid::new_v4()).await,
        Err(IntelError::DatabaseNotConfigured)
    ));
    assert!(matches!(
        store.list_threats(&ThreatSyncQuery::default(), 1, 20).await,
        Err(IntelError::DatabaseNotConfigured)
    ));
    assert!(matches!(
        store
            .submit_feedback(
                &FeedbackRequest {
                    scan_id: Uuid::new_v4(),
                    verdict: FeedbackVerdict::TruePositive,
                    note: None,
                    client_id: None,
                },
                "idem-1",
            )
            .await,
        Err(IntelError::DatabaseNotConfigured)
    ));
}
