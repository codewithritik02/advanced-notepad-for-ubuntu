pub mod commands;
pub mod open_files;
pub mod storage;

use storage::Database;
use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Files passed by the desktop ("Open with", double click, or `personal-notepad file.md`)
    let working_dir = std::env::current_dir().unwrap_or_default();
    let launch_paths = open_files::parse_launch_paths(std::env::args(), &working_dir);

    // Already running? Hand the files to that window and quit instead of failing on the data lock.
    #[cfg(unix)]
    if let Some(data_dir) = open_files::default_data_dir() {
        if open_files::forward_launch(&data_dir, &launch_paths) {
            return;
        }
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let platform_app_data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
            let app_data_dir = storage::paths::resolve_app_data_root(platform_app_data_dir)
                .map_err(|e| e.to_string())?;
            let storage_paths = storage::StoragePaths::from_root(app_data_dir);
            let initialized = storage::initialize_application_storage(storage_paths)
                .map_err(|error| error.to_string())?;

            let data_root = initialized.paths.root.clone();
            app.manage(initialized.paths);
            app.manage(initialized.crypto_session);
            app.manage(storage::crypto::EncryptedSearchCache::new());
            // Files opened last time stay only if they were pinned
            if let Ok(conn) = initialized.database.conn.lock() {
                open_files::prune_unpinned_external(&conn);
            }
            app.manage(initialized.database);
            app.manage(initialized.instance_lock);
            app.manage(open_files::PendingOpenFiles::new(launch_paths.clone()));

            // Later launches deliver their files here; bring the window forward and tell it.
            #[cfg(unix)]
            {
                let handle = app.handle().clone();
                if let Err(error) = open_files::ipc::start_listener(&data_root, move |paths| {
                    if !paths.is_empty() {
                        if let Some(queue) = handle.try_state::<open_files::PendingOpenFiles>() {
                            queue.push_all(paths);
                        }
                    }
                    if let Some(window) = handle.get_webview_window("main") {
                        let _ = window.unminimize();
                        let _ = window.show();
                        let _ = window.set_focus();
                        // Some desktops ignore a plain focus request from a background process;
                        // a short always-on-top pulse brings the window in front
                        let _ = window.set_always_on_top(true);
                        let _ = window.set_always_on_top(false);
                    }
                    let _ = handle.emit(open_files::OPEN_FILES_QUEUED_EVENT, ());
                }) {
                    eprintln!("[Open Files] Could not start the file listener: {error}");
                } else {
                    open_files::remember_socket_for_cleanup(open_files::socket_path(&data_root));
                }
            }
            #[cfg(not(unix))]
            let _ = data_root;
            Ok(())
        })
        .on_window_event(|window, event| {
            // CloseRequested may be cancelled by the frontend while it saves the latest edit.
            // Checkpoint only after destruction, and never block the native event loop on a busy
            // database mutex; SQLite's WAL is recoverable if background work still owns it.
            if let tauri::WindowEvent::Destroyed = event {
                open_files::remove_socket_file();
                // Plaintext copies of decrypted attachments must not outlive the session
                if let Some(paths) = window.try_state::<storage::StoragePaths>() {
                    let _ = storage::attachment_storage::AttachmentStorage::new((*paths).clone())
                        .cleanup_decrypted_attachments();
                }
                if let Some(db) = window.try_state::<Database>() {
                    match storage::try_checkpoint_database_for_shutdown(&db) {
                        Ok(true) => {}
                        Ok(false) => {
                            eprintln!(
                                "[Shutdown] Database busy; deferred WAL recovery to next launch"
                            )
                        }
                        Err(error) => eprintln!("[Shutdown Error] {error}"),
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_storage_info,
            commands::filter_visible_note_ids,
            commands::get_note_counts,
            commands::list_notes,
            commands::list_tree_note_items,
            commands::get_note,
            commands::create_note,
            commands::duplicate_note,
            commands::update_note,
            commands::delete_note,
            commands::soft_delete_note,
            commands::restore_note,
            commands::permanently_delete_note,
            commands::empty_trash,
            commands::list_trashed_notes,
            commands::move_note_to_notebook,
            commands::set_note_favorite,
            commands::toggle_note_favorite,
            commands::set_note_pinned,
            commands::toggle_note_pinned,
            commands::set_note_hidden,
            commands::toggle_note_hidden,
            commands::list_favorite_notes,
            commands::list_notebooks,
            commands::get_notebook,
            commands::create_notebook,
            commands::update_notebook,
            commands::move_notebook,
            commands::delete_notebook,
            commands::list_tags,
            commands::get_tag,
            commands::create_tag,
            commands::update_tag,
            commands::delete_tag,
            commands::add_note_tag,
            commands::remove_note_tag,
            commands::get_note_tags,
            commands::set_note_tags,
            commands::get_notes_for_tag,
            commands::get_tag_note_counts,
            commands::get_all_notes_tags,
            commands::get_tags_for_notes,
            commands::get_note_metadata,
            commands::get_note_notebook_path,
            commands::get_setting,
            commands::set_setting,
            commands::search_notes,
            commands::diagnose_search_index,
            commands::rebuild_search_index,
            commands::add_attachment,
            commands::list_attachments,
            commands::remove_attachment,
            commands::open_attachment,
            commands::get_attachment_count,
            commands::read_attachment_image,
            commands::process_pending_open_files,
            commands::list_external_documents,
            commands::open_external_file,
            commands::set_external_pinned,
            commands::close_external_document,
            commands::check_attachment_consistency,
            commands::cleanup_abandoned_temp_files,
            commands::retry_note_attachment_cleanup,
            commands::cleanup_unreferenced_attachment_files,
            commands::resolve_link_target,
            commands::get_backlinks,
            commands::scan_import_files,
            commands::execute_import,
            commands::cancel_import_export_operation,
            commands::export_single_note,
            commands::preview_export_selection,
            commands::export_notes_batch,
            commands::create_backup,
            commands::get_backup_settings,
            commands::update_backup_settings,
            commands::check_and_run_automatic_backup,
            commands::get_backup_scheduler_state,
            commands::list_backups,
            commands::delete_managed_backup,
            commands::validate_backup,
            commands::preview_restore,
            commands::create_recovery_checkpoint,
            commands::list_recovery_checkpoints,
            commands::get_latest_recovery_checkpoint,
            commands::stage_restore_archive,
            commands::migrate_staged_database,
            commands::cleanup_staged_restore,
            commands::execute_restore,
            commands::cancel_restore_operation,
            commands::check_and_recover_interrupted_restore,
            commands::validate_post_restore_state,
            commands::get_backup_health_status,
            commands::get_encryption_status,
            commands::setup_encryption,
            commands::unlock_application,
            commands::lock_application,
            commands::change_encryption_password,
            commands::rollback_interrupted_migration,
            commands::resume_interrupted_migration,
            commands::disable_encryption,
            commands::get_security_diagnostics,
            commands::flush_and_checkpoint_db,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
