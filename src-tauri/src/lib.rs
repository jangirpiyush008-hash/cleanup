// Library entry — Tauri 2 convention is to expose a `run()` function that
// the platform-specific `main.rs` calls.

pub mod commands;
pub mod discovery;
pub mod install_location;
pub mod models;
pub mod platform;
pub mod progress;
pub mod safety;
pub mod scanners;

use commands::{DiscoveryState, SessionState};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        // v3.0.2: in-app updates. The updater polls the endpoint in
        // tauri.conf.json, verifies the signature against the embedded
        // public key, and relaunches via tauri_plugin_process::restart.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(SessionState::default())
        .manage(DiscoveryState::default())
        .setup(|app| {
            // Phase 12: MacBot progress lives in the app's own data folder
            // (e.g. ~/Library/Application Support/dev.stackpicks.maccleanup).
            use tauri::Manager;
            let state = match app.path().app_data_dir() {
                Ok(dir) => progress::ProgressState::open(&dir.join("progress.sqlite")),
                Err(_) => progress::ProgressState::disabled(),
            };
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::volume_stats,
            commands::scan,
            commands::cancel_scan,
            commands::cancel_task,
            commands::is_app_running,
            commands::cleanup,
            commands::cleanup_preflight,
            commands::open_trash,
            commands::app_meta,
            commands::permission_report,
            commands::permission_open_settings,
            commands::app_inventory,
            commands::whatsapp_report,
            commands::messaging_report,
            commands::browser_data_report,
            commands::media_report,
            commands::duplicate_report,
            commands::near_duplicate_report,
            commands::storage_explorer,
            commands::large_file_presets,
            commands::progress_status,
            commands::progress_record,
            commands::progress_reset,
            commands::activity_list,
            commands::activity_clear,
            // v3.1
            commands::storage_intelligence,
            commands::pause_task,
            commands::resume_task,
            commands::task_paused,
            commands::volumes_report,
            commands::list_folder,
            commands::companion_show,
            commands::companion_hide,
            commands::install_location,
            commands::move_to_applications,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Mac Cleanup");
}
