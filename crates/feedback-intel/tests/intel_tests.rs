use feedback_intel::{
    compute_adjusted_thresholds, evaluate_quorum_promotion, IntelError, IntelStore,
};
use shared_contract::{
    FeedbackRequest, FeedbackVerdict, ScanHistoryQuery, ThreatListKind, ThreatSyncQuery,
};
use uuid::Uuid;

#[test]
fn quorum_promotion_blocks_official_domains_single_scan_spam_and_contested_poisoning() {
    // Protected VN official domain cannot be blacklisted via TRUE_POSITIVE quorum.
    assert_eq!(
        evaluate_quorum_promotion(10, 10, 0, true, FeedbackVerdict::TruePositive),
        None
    );

    // Repeating votes on fewer than 3 distinct scans must not promote.
    assert_eq!(
        evaluate_quorum_promotion(5, 2, 0, false, FeedbackVerdict::TruePositive),
        None
    );

    // Contested votes without > 2x super-majority over opposing clients must not promote.
    assert_eq!(
        evaluate_quorum_promotion(4, 4, 2, false, FeedbackVerdict::TruePositive),
        None
    );

    // Clean quorum >= 3 distinct clients, >= 3 distinct scans, > 2x opposing clients promotes.
    assert_eq!(
        evaluate_quorum_promotion(3, 3, 1, false, FeedbackVerdict::TruePositive),
        Some(ThreatListKind::Blacklist)
    );
    assert_eq!(
        evaluate_quorum_promotion(5, 4, 0, false, FeedbackVerdict::FalsePositive),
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
