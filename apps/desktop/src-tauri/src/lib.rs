pub mod commands;

use commands::{
    get_monthly_stats, get_protection_status, list_local_history, resolve_alert,
    set_protection_enabled, set_protection_mode, submit_feedback, trigger_manual_scan,
    DesktopRuntimeState,
};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .manage(DesktopRuntimeState::default())
        .invoke_handler(tauri::generate_handler![
            get_protection_status,
            set_protection_enabled,
            set_protection_mode,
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
