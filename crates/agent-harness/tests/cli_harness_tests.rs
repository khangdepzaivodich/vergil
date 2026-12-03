use agent_harness::{
    load_persisted_settings, parse_agy_models, pick_default_agy_model, save_persisted_settings,
    secrets_path_for, unwrap_cli_response_text, BudgetProvider, CliHarnessKind, CliHarnessProvider,
    HarnessConfig, HarnessError, ProviderKind, ProviderManager, TimeBudgets,
};
use shared_contract::{
    LayaTriageSettingsUpdate, OpenAiCompatSettingsUpdate, ProviderKindDto,
    UpdateProviderSettingsRequest,
};
use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;
use uuid::Uuid;

#[test]
fn cli_harness_rejects_non_allowlisted_or_shell_binaries() {
    for bad in [
        "sh",
        "bash",
        "/bin/sh",
        "cmd.exe",
        r"C:\Windows\System32\cmd.exe",
        "powershell",
        "claude;rm -rf /",
        "agy|whoami",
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
    assert!(CliHarnessProvider::new(CliHarnessKind::Antigravity, "agy").is_ok());
    assert!(CliHarnessProvider::new(
        CliHarnessKind::Antigravity,
        r"C:\Users\demo\agy\bin\agy.exe"
    )
    .is_ok());
}

#[test]
fn unwrap_cli_response_text_extracts_agy_and_claude_envelopes() {
    let agy_ok = r#"{"conversation_id":"abc","status":"SUCCESS","response":"{\"ok\":true}\n"}"#;
    let unwrapped = unwrap_cli_response_text(CliHarnessKind::Antigravity, agy_ok);
    assert_eq!(unwrapped.ok().as_deref(), Some("{\"ok\":true}\n"));

    let agy_err = r#"{"status":"ERROR","error":"authentication required"}"#;
    let err = unwrap_cli_response_text(CliHarnessKind::Antigravity, agy_err);
    assert!(matches!(err, Err(HarnessError::Provider { .. })));

    let claude_ok = r#"{"type":"result","is_error":false,"result":"{\"score\":90}"}"#;
    let claude_unwrapped = unwrap_cli_response_text(CliHarnessKind::Claude, claude_ok);
    assert_eq!(claude_unwrapped.ok().as_deref(), Some("{\"score\":90}"));

    let claude_err = r#"{"type":"result","is_error":true,"result":"not authenticated"}"#;
    assert!(matches!(
        unwrap_cli_response_text(CliHarnessKind::Claude, claude_err),
        Err(HarnessError::Provider { .. })
    ));
}

#[test]
fn agy_models_parser_extracts_ids_and_picks_fast_default() {
    let sample = "\
Fetching available models...
gemini-4-neon-high\tGemini 4 Neon (High)
gemini-3.8-flash-high\tGemini 3.8 Flash (High)
gemini-3.8-flash-low\tGemini 3.8 Flash (Low)
gemini-3.8-flash-low\tDuplicate
";
    let models = parse_agy_models(sample);
    assert_eq!(
        models,
        vec![
            "gemini-4-neon-high".to_owned(),
            "gemini-3.8-flash-high".to_owned(),
            "gemini-3.8-flash-low".to_owned(),
        ]
    );
    assert_eq!(
        pick_default_agy_model(&models).as_deref(),
        Some("gemini-3.8-flash-low")
    );
}

#[test]
fn provider_settings_persistence_roundtrips_without_leaking_secrets_and_recovers_from_corruption(
) -> Result<(), Box<dyn std::error::Error>> {
    let tmp_path = std::env::temp_dir().join(format!("vergil-settings-{}.json", Uuid::new_v4()));

    let mut cfg = HarnessConfig::default();
    cfg.openai_compat.api_key = "sk-super-secret-must-never-be-saved".to_owned();
    cfg.laya_triage.api_key = "laya-secret-must-never-be-saved".to_owned();
    cfg.default_provider = ProviderKind::OpenAiCompatible;

    let manager = ProviderManager::with_persistence_path(cfg.clone(), Some(tmp_path.clone()))?;
    assert_eq!(manager.time_budgets(), TimeBudgets::default());

    let mut cli_models = BTreeMap::new();
    cli_models.insert(
        ProviderKindDto::CliAntigravity,
        "gemini-3.8-flash-low".to_owned(),
    );
    let _updated = manager.update(&UpdateProviderSettingsRequest {
        default_provider: Some(ProviderKindDto::CliAntigravity),
        agent_overrides: None,
        openai_compat: None,
        laya_triage: None,
        cli_models: Some(cli_models),
    })?;

    // Dynamic BudgetProvider switches to CLI budgets immediately without server restart
    assert_eq!(manager.time_budgets(), TimeBudgets::cli_default());
    assert!(manager.time_budgets().total_pipeline_budget > Duration::from_secs(10));
    assert!(manager.max_pipeline_budget() >= TimeBudgets::cli_default().total_pipeline_budget);

    // Persisted file MUST NOT contain any raw API keys
    let raw_json = fs::read_to_string(&tmp_path)?;
    assert!(!raw_json.contains("sk-super-secret-must-never-be-saved"));
    assert!(!raw_json.contains("laya-secret-must-never-be-saved"));

    // Simulated restart: fresh ProviderManager restores CLI provider & model from disk
    let reloaded = ProviderManager::with_persistence_path(cfg.clone(), Some(tmp_path.clone()))?;
    assert_eq!(reloaded.active_backend_label(), "cli_antigravity");
    let snap = reloaded.snapshot();
    assert_eq!(snap.default_provider, ProviderKindDto::CliAntigravity);
    assert!(snap.cli_harnesses.iter().any(|c| {
        c.provider == ProviderKindDto::CliAntigravity
            && c.selected_model.as_deref() == Some("gemini-3.8-flash-low")
    }));

    // Corrupt JSON recovers gracefully without crashing
    fs::write(&tmp_path, "{corrupt json")?;
    assert!(load_persisted_settings(&tmp_path).is_none());
    let recovered = ProviderManager::with_persistence_path(cfg.clone(), Some(tmp_path.clone()))?;
    assert_eq!(recovered.active_backend_label(), "openai_compatible");
    assert_eq!(recovered.time_budgets(), TimeBudgets::default());

    save_persisted_settings(&tmp_path, &cfg)?;
    let _ = fs::remove_file(&tmp_path);
    let _ = fs::remove_file(secrets_path_for(&tmp_path));
    Ok(())
}

#[cfg(windows)]
#[test]
fn provider_api_keys_roundtrip_encrypted_via_windows_dpapi(
) -> Result<(), Box<dyn std::error::Error>> {
    let tmp_path = std::env::temp_dir().join(format!("vergil-dpapi-{}.json", Uuid::new_v4()));
    let secrets_path = secrets_path_for(&tmp_path);

    let manager =
        ProviderManager::with_persistence_path(HarnessConfig::default(), Some(tmp_path.clone()))?;
    let _updated = manager.update(&UpdateProviderSettingsRequest {
        default_provider: Some(ProviderKindDto::OpenaiCompatible),
        agent_overrides: None,
        openai_compat: Some(OpenAiCompatSettingsUpdate {
            base_url: Some("https://api.openai.com/v1".to_owned()),
            model: Some("gpt-4o-mini".to_owned()),
            vision_model: None,
            api_key: Some("sk-vergil-dpapi-test-secret-12345".to_owned()),
            api_format: None,
        }),
        laya_triage: Some(LayaTriageSettingsUpdate {
            enabled: Some(true),
            mode: None,
            variant: None,
            base_url: Some("https://laya.example.com".to_owned()),
            api_key: Some("laya-dpapi-test-secret-67890".to_owned()),
            model: None,
            threshold: None,
        }),
        cli_models: None,
    })?;

    let settings_raw = fs::read_to_string(&tmp_path)?;
    assert!(!settings_raw.contains("sk-vergil-dpapi-test-secret-12345"));
    assert!(!settings_raw.contains("laya-dpapi-test-secret-67890"));

    assert!(secrets_path.is_file());
    let dpapi_raw = fs::read_to_string(&secrets_path)?;
    assert!(!dpapi_raw.contains("sk-vergil-dpapi-test-secret-12345"));
    assert!(!dpapi_raw.contains("laya-dpapi-test-secret-67890"));

    // Simulate restarting Vergil with an empty config: DPAPI secrets restore both keys automatically.
    let reloaded =
        ProviderManager::with_persistence_path(HarnessConfig::default(), Some(tmp_path.clone()))?;
    let snap = reloaded.snapshot();
    assert!(snap.openai_compat.has_api_key);
    assert!(snap.laya_triage.has_api_key);
    assert_eq!(snap.openai_compat.base_url, "https://api.openai.com/v1");
    assert_eq!(snap.openai_compat.model, "gpt-4o-mini");

    // Corrupt DPAPI file must recover gracefully without crashing.
    fs::write(&secrets_path, "not-valid-dpapi-base64")?;
    let recovered =
        ProviderManager::with_persistence_path(HarnessConfig::default(), Some(tmp_path.clone()))?;
    assert!(!recovered.snapshot().openai_compat.has_api_key);

    // Clearing both keys removes the encrypted companion file from disk.
    let _cleared = manager.update(&UpdateProviderSettingsRequest {
        default_provider: None,
        agent_overrides: None,
        openai_compat: Some(OpenAiCompatSettingsUpdate {
            base_url: None,
            model: None,
            vision_model: None,
            api_key: Some(String::new()),
            api_format: None,
        }),
        laya_triage: Some(LayaTriageSettingsUpdate {
            enabled: None,
            mode: None,
            variant: None,
            base_url: None,
            api_key: Some(String::new()),
            model: None,
            threshold: None,
        }),
        cli_models: None,
    })?;
    assert!(!secrets_path.exists());

    let _ = fs::remove_file(&tmp_path);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn cli_harness_executes_allowlisted_subprocess_and_enforces_timeout(
) -> Result<(), Box<dyn std::error::Error>> {
    use agent_harness::{LlmProvider, LlmRequest};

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
