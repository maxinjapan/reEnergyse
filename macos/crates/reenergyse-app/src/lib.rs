//! Tauri binary entry point. Holds AppState and exposes commands. No
//! business logic — every command delegates to the reenergyse-* crates.

use tauri::Manager;

mod commands;
mod config;
mod export;
mod keychain;
mod logging;
mod render_export;
mod state;
mod util;

pub use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    logging::init();
    tracing::info!("reenergyse starting; log dir = {:?}", logging::log_dir());

    // Audit fix M6: tauri-plugin-shell was registered but never used
    // from Rust; the renderer's `plugin:shell|open` IPC was a free
    // surface for opening arbitrary http/tel/mailto URLs. The opener
    // plugin handles the legitimate "open the document I just
    // exported" path on its own.
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        // Native OS drag-source so the renderer can drag a rendered
        // notebook PDF (or a stored PDF/EPUB blob) out of the window
        // to Finder / the Desktop / Mail. The plugin exposes a
        // `plugin:drag|start_drag` IPC command — invoked from
        // `@crabnebula/tauri-plugin-drag` in `ui/src/drag.ts`. The
        // Rust side does not touch this plugin directly; it just
        // needs to be registered so the JS half can call it.
        .plugin(tauri_plugin_drag::init())
        .manage(AppState::new())
        .setup(|app| {
            commands::spawn_reachability_watcher(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::ping,
            commands::get_recent_logs,
            commands::default_library_path,
            commands::open_library,
            commands::auto_open_library,
            commands::switch_library,
            commands::pick_library_directory,
            commands::pick_export_directory,
            commands::list_recent_libraries,
            commands::library_summary,
            commands::list_documents,
            commands::list_folders,
            commands::list_archived,
            commands::move_document,
            commands::rename_document,
            commands::rename_folder,
            commands::create_folder,
            commands::delete_folder,
            commands::revert_unpushed_changes,
            commands::reorder_folder,
            commands::archive_document,
            commands::unarchive_document,
            commands::purge_archived_document,
            commands::open_document,
            commands::prepare_export_pdf,
            commands::document_thumbnail,
            commands::get_history,
            commands::set_version_note,
            commands::export_version,
            export::export_as_pdfs,
            export::export_selected_as_pdfs,
            commands::verify_library,
            commands::import_file,
            commands::import_dropped_file,
            commands::garbage_collect,
            commands::device_state,
            commands::save_device_password,
            commands::forget_device_password,
            commands::forget_device_host_key,
            commands::set_device_settings,
            commands::connect_device,
            commands::disconnect_device,
            commands::purge_device_trash,
            commands::pull_plan,
            commands::pull_execute,
            commands::push_plan,
            commands::push_execute,
            commands::sync_two_way,
            commands::restore_version,
            commands::open_support_url,
            commands::app_version,
            commands::cancel_sync,
            commands::reveal_log_dir,
        ])
        .build(tauri::generate_context!())
        .expect("error while building reenergyse")
        .run(|app, event| {
            // Signal background tasks (reachability watcher, progress
            // forwarders) that the app is going away so they can exit
            // their loops cleanly instead of being torn down with the
            // runtime.
            if let tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit = event {
                let state = app.state::<AppState>();
                state
                    .shutdown_requested
                    .store(true, std::sync::atomic::Ordering::Release);
            }
        });
}
