use shared_contract::{
    FeedbackRequest, FeedbackResponse, FeedbackVerdict, PaginatedResult, ScanChannel, ScanInput,
    ScanReport, ScanRequest, TriageRequest, TriageResponse,
};
use std::env;
use std::time::{Duration, Instant};
use uuid::Uuid;
use vergil_desktop_lib::browser_watcher::{capture_active_browser, CapturedBrowserTab};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    let expected_host = args
        .get(1)
        .ok_or("usage: e2e_browser_flow <expected_host> [backend_url]")?
        .to_ascii_lowercase();
    let backend_url = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| "http://127.0.0.1:8080".to_owned());

    let deadline = Instant::now() + Duration::from_secs(15);
    let captured: CapturedBrowserTab = loop {
        if let Some(tab) = capture_active_browser() {
            if tab.host == expected_host || tab.host.ends_with(&format!(".{expected_host}")) {
                break tab;
            }
        }
        if Instant::now() >= deadline {
            let last = capture_active_browser();
            return Err(format!(
                "Timed out waiting for active browser on host '{expected_host}'. Last observed: {last:?}"
            )
            .into());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };

    println!(
        "CAPTURED browser='{}' host='{}' url='{}' title='{}'",
        captured.browser_name, captured.host, captured.url, captured.window_title
    );

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;

    let triage_req = TriageRequest {
        url: captured.url.clone(),
        window_title: Some(captured.window_title.clone()),
        browser_name: Some(captured.browser_name.clone()),
        page_excerpt: None,
    };
    let triage_resp = http
        .post(format!("{backend_url}/api/v1/triage"))
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .json(&triage_req)
        .send()
        .await?;
    let triage_status = triage_resp.status();
    if !triage_status.is_success() {
        let body = triage_resp.text().await.unwrap_or_default();
        return Err(format!("Triage failed HTTP {triage_status}: {body}").into());
    }
    let triage: TriageResponse = triage_resp.json().await?;
    println!(
        "TRIAGE should_scan={} decision={:?} source={:?} latency_ms={} reason='{}'",
        triage.should_scan, triage.decision, triage.source, triage.latency_ms, triage.reason_vi
    );

    if triage.should_scan {
        let client_id = Uuid::new_v4();
        let scan_req = ScanRequest {
            client_id: Some(client_id),
            channel: ScanChannel::WebUrl,
            input: ScanInput::Url {
                url: captured.url.clone(),
                page_title: Some(captured.window_title.clone()),
                html_snippet: None,
                extracted_text: None,
                screenshot_base64: None,
                active_remote_tools: Vec::new(),
            },
            client_latency_ms: Some(triage.latency_ms),
        };
        let scan_resp = http
            .post(format!("{backend_url}/api/v1/scans"))
            .header("X-Entry-Point", "DESKTOP_APP")
            .header("X-Request-Id", Uuid::new_v4().to_string())
            .json(&scan_req)
            .send()
            .await?;
        let scan_status = scan_resp.status();
        if !scan_status.is_success() {
            let body = scan_resp.text().await.unwrap_or_default();
            return Err(format!("Scan failed HTTP {scan_status}: {body}").into());
        }
        let report: ScanReport = scan_resp.json().await?;
        println!(
            "SCAN scan_id={} risk={:?} score={} action={:?} latency_ms={} verify_q={}",
            report.scan_id,
            report.risk_level,
            report.risk_score,
            report.recommended_action,
            report.total_latency_ms,
            report.verify_questions.len()
        );

        let history_resp = http
            .get(format!("{backend_url}/api/v1/scans?page=1&pageSize=10"))
            .header("X-Entry-Point", "DESKTOP_APP")
            .send()
            .await?;
        let history: PaginatedResult<ScanReport> = history_resp.json().await?;
        let persisted = history
            .data
            .iter()
            .any(|item| item.scan_id == report.scan_id);
        if !persisted {
            return Err("ScanReport was not found in PostgreSQL GET /api/v1/scans".into());
        }
        println!(
            "HISTORY_PERSISTED total_items={}",
            history.pagination.total_items
        );

        let fb_req = FeedbackRequest {
            scan_id: report.scan_id,
            verdict: FeedbackVerdict::TruePositive,
            note: Some("E2E verification".to_owned()),
            client_id: Some(client_id),
        };
        let fb_resp = http
            .post(format!("{backend_url}/api/v1/feedback"))
            .header("X-Entry-Point", "DESKTOP_APP")
            .header("Idempotency-Key", format!("e2e:{}", report.scan_id))
            .json(&fb_req)
            .send()
            .await?;
        let fb_status = fb_resp.status();
        if !fb_status.is_success() {
            let body = fb_resp.text().await.unwrap_or_default();
            return Err(format!("Feedback failed HTTP {fb_status}: {body}").into());
        }
        let fb: FeedbackResponse = fb_resp.json().await?;
        println!("FEEDBACK id={} replayed={}", fb.feedback_id, fb.replayed);
    }

    Ok(())
}
