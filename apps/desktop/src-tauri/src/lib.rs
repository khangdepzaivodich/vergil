pub mod browser_watcher;
pub mod commands;

use browser_watcher::spawn_browser_watcher;
use commands::{
    get_active_browser, get_monthly_stats, get_protection_status, get_recent_activity,
    list_local_history, resolve_alert, set_protection_enabled, set_protection_mode,
    submit_feedback, trigger_manual_scan, DesktopRuntimeState,
};
use std::sync::Arc;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let runtime_state = Arc::new(DesktopRuntimeState::default());
    let watcher_state = Arc::clone(&runtime_state);

    let builder = tauri::Builder::default()
        .manage(runtime_state)
        .setup(move |app| {
            spawn_browser_watcher(app.handle().clone(), watcher_state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_protection_status,
            set_protection_enabled,
            set_protection_mode,
            get_active_browser,
            get_recent_activity,
            trigger_manual_scan,
            resolve_alert,
            list_local_history,
            submit_feedback,
            get_monthly_stats,
        ]);

    if let Err(err) = builder.run(tauri::generate_context!()) {
        eprintln!("Failed to start Vergil desktop application: {err}");
    }
}
