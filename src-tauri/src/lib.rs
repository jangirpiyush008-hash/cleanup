// Library entry — Tauri 2 convention is to expose a `run()` function that
// the platform-specific `main.rs` calls.

pub mod app_manager;
pub mod assistant;
pub mod automation;
pub mod background;
pub mod commands;
pub mod commands_v4;
pub mod developer;
pub mod discovery;
pub mod engine;
pub mod history;
pub mod install_location;
pub mod maintenance;
pub mod models;
pub mod performance;
pub mod platform;
pub mod progress;
pub mod safety;
pub mod scanners;
pub mod security;

use commands::{DiscoveryState, SessionState};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Started by launchd for the scheduled checks: no window, no Dock icon.
    if std::env::args().nth(1).as_deref() == Some(background::FLAG) {
        return background::run();
    }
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
            app.manage(match app.path().app_data_dir() {
                Ok(dir) => history::HistoryState::open(&dir.join("operations.sqlite")),
                Err(e) => history::HistoryState::disabled(&e.to_string()),
            });
            app.manage(performance::Sampler::default());
            app.manage(commands_v4::Cache::default());
            automation::start(app.handle().clone());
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
            // v4
            commands_v4::history_sessions,
            commands_v4::history_items,
            commands_v4::history_restore,
            commands_v4::history_totals,
            commands_v4::history_clear,
            commands_v4::storage_growth,
            commands_v4::settings_get,
            commands_v4::settings_set,
            commands_v4::app_list,
            commands_v4::app_details,
            commands_v4::uninstall_plan,
            commands_v4::homebrew_outdated,
            commands_v4::duplicate_review,
            commands_v4::image_preview,
            commands_v4::developer_usage,
            commands_v4::developer_artifacts,
            commands_v4::developer_services,
            commands_v4::performance_sample,
            commands_v4::maintenance_catalog,
            commands_v4::maintenance_run,
            commands_v4::automation_status,
            commands_v4::automation_set,
            commands_v4::automation_seen,
            commands_v4::assistant_ask,
            // v4.1
            commands_v4::similar_review,
            commands_v4::security_report,
            commands_v4::security_open_settings,
            commands_v4::drive_health,
            commands_v4::background_set,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Mac Cleanup");
}
