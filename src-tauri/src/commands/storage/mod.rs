use crate::storage::{
    crypto::{CryptoSession, SecretBytes},
    errors::CryptoError,
    repositories::SettingsRepository,
    Database, StoragePaths,
};
use serde::Serialize;
use tauri::State;

pub mod attachments;
pub mod links;
pub mod notebooks;
pub mod notes;
pub mod search;
pub mod tags;

pub use attachments::*;
pub use links::*;
pub use notebooks::*;
pub use notes::*;
pub use search::*;
pub use tags::*;

pub(super) fn get_active_dek(session: &CryptoSession) -> Result<Option<SecretBytes>, String> {
    match session.get_active_dek() {
        Ok(dek) => Ok(Some(dek)),
        Err(CryptoError::NotEnabled) => Ok(None),
        Err(CryptoError::AppLocked) => {
            Err("Application is locked. Please unlock first.".to_string())
        }
        Err(e) => Err(e.user_friendly_message()),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageInfo {
    pub data_dir: String,
    pub database_file: String,
    pub is_initialized: bool,
}

#[tauri::command]
pub fn get_storage_info(paths: State<'_, StoragePaths>) -> Result<StorageInfo, String> {
    Ok(StorageInfo {
        data_dir: paths.root.to_string_lossy().to_string(),
        database_file: paths.database_file.to_string_lossy().to_string(),
        is_initialized: paths.database_file.exists(),
    })
}

#[tauri::command]
pub fn get_setting(db: State<'_, Database>, key: String) -> Result<Option<String>, String> {
    SettingsRepository::validate_frontend_key(&key).map_err(|e| e.to_string())?;
    db.with_reader(|conn| SettingsRepository::get(conn, &key).map_err(|e| e.to_string()))?
}

#[tauri::command]
pub fn set_setting(db: State<'_, Database>, key: String, value: String) -> Result<(), String> {
    SettingsRepository::validate_frontend_write(&key, &value).map_err(|e| e.to_string())?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    SettingsRepository::set(&conn, &key, &value).map_err(|e| e.to_string())
}

/// Flushes committed SQLite WAL pages to disk and checkpoints the database (Phase 13, Task 19).
#[tauri::command]
pub fn flush_and_checkpoint_db(db: State<'_, Database>) -> Result<(), String> {
    let conn = db
        .conn
        .lock()
        .map_err(|_| "Database connection is unavailable.".to_string())?;

    crate::storage::database::checkpoint_wal(&conn).map_err(|e| e.user_friendly_message())
}
