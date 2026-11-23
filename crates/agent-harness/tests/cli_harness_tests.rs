use agent_harness::{CliHarnessKind, CliHarnessProvider, HarnessError, LlmProvider, LlmRequest};
use std::time::Duration;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn cli_harness_rejects_non_allowlisted_or_shell_binaries() {
    for bad in [
        "sh",
        "bash",
        "/bin/sh",
        "cmd.exe",
        "powershell",
        "claude;rm -rf /",
    ] {
        let res = CliHarnessProvider::new(CliHarnessKind::Claude, bad);
        assert!(
            matches!(res, Err(HarnessError::DisallowedCliBinary(_))),
            "expected DisallowedCliBinary for {bad}"
        );
    }

    assert!(CliHarnessProvider::new(CliHarnessKind::Claude, "claude").is_ok());
    assert!(CliHarnessProvider::new(CliHarnessKind::Codex, "/usr/local/bin/codex").is_ok());
    assert!(CliHarnessProvider::new(CliHarnessKind::Antigravity, "antigravity.exe").is_ok());
}

#[cfg(unix)]
#[tokio::test]
async fn cli_harness_executes_allowlisted_subprocess_and_enforces_timeout() -> TestResult {
    let ok_provider = CliHarnessProvider::with_custom_allowlist(
        "cli_test_ok",
        "printf",
        vec![
            "%s".to_owned(),
            "{\"score\": 82, \"summaryVi\": \"CLI JSON OK\"}".to_owned(),
        ],
        &["printf"],
    )?;

    let req = LlmRequest::text_json("system", "user", Duration::from_secs(2));
    let out = ok_provider.complete_json(&req).await?;
    assert_eq!(out.value["score"], 82);

    let slow_provider = CliHarnessProvider::with_custom_allowlist(
        "cli_test_slow",
        "sleep",
        vec!["5".to_owned()],
        &["sleep"],
    )?;
    let fast_req = LlmRequest::text_json("system", "user", Duration::from_millis(120));
    let res = slow_provider.complete_json(&fast_req).await;
    assert!(matches!(res, Err(HarnessError::Timeout(_))));
    Ok(())
}
