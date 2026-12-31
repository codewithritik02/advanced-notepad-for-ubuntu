use super::get_active_dek;
use crate::storage::{
    crypto::{CryptoSession, EncryptedSearchCache},
    errors::StorageError,
    models::{SearchIndexDiagnostic, SearchResult},
    services::SearchService,
    Database,
};
use tauri::State;

/// Searches notes by title and content (Phase 6, Task 6; Phase 12, Task 11).
/// Enforces locked rejection when encryption is active, and performs in-memory search over decrypted notes when unlocked.
#[tauri::command]
pub async fn search_notes(
    app: tauri::AppHandle,
    query: String,
    limit: Option<usize>,
    include_hidden: Option<bool>,
) -> Result<Vec<SearchResult>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let db = app.state::<Database>();
        let session = app.state::<CryptoSession>();
        let search_cache = app.state::<EncryptedSearchCache>();
        let dek = get_active_dek(&session)?;
        let include_hidden = include_hidden.unwrap_or(false);
        let search_res = if let Some(ref key) = dek {
            db.with_reader(|conn| search_cache.search(conn, key, &query, limit, include_hidden))?
        } else {
            db.with_reader(|conn| {
                SearchService::search_with_key_and_hidden(conn, &query, limit, None, include_hidden)
            })?
        };
        search_res.map_err(|e| match e {
            StorageError::Validation(msg) => msg,
            StorageError::SearchError(_) | StorageError::Database(_) => {
                "Unable to search notes.".to_string()
            }
            other => other.user_friendly_message(),
        })
    })
    .await
    .map_err(|e| format!("Search task failed: {e}"))?
}

/// Diagnoses search index health, trigger status, and consistency (Phase 13, Task 10).
#[tauri::command]
pub fn diagnose_search_index(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
) -> Result<SearchIndexDiagnostic, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| SearchService::diagnose_index(conn).map_err(|e| e.user_friendly_message()))?
}

/// Safely rebuilds or recovers search index (Phase 13, Task 10).
#[tauri::command]
pub fn rebuild_search_index(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
) -> Result<(), String> {
    let _dek = get_active_dek(&session)?;
    let conn = db
        .conn
        .lock()
        .map_err(|_| "Unable to rebuild search index.".to_string())?;
    SearchService::rebuild_index(&conn).map_err(|e| e.user_friendly_message())
}
