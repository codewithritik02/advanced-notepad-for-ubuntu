use super::get_active_dek;
use crate::storage::{
    crypto::{CryptoSession, EncryptedSearchCache},
    models::{BacklinkItem, ResolvedLinkTarget},
    services::InternalLinkService,
    Database,
};
use tauri::State;

/// Resolves an internal link target by its stable note ID (Phase 9, Task 9; Phase 12, Task 12).
#[tauri::command]
pub fn resolve_link_target(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    target_id: String,
    include_hidden: Option<bool>,
) -> Result<ResolvedLinkTarget, String> {
    let dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        InternalLinkService::resolve_link_target_with_options_and_key(
            conn,
            &target_id,
            include_hidden.unwrap_or(false),
            dek.as_ref(),
        )
        .map_err(|e| e.user_friendly_message())
    })?
}

/// Discovers incoming links / backlinks pointing to the target note ID (Phase 9, Task 14; Phase 12, Task 12).
#[tauri::command]
pub async fn get_backlinks(
    app: tauri::AppHandle,
    target_note_id: String,
    include_hidden: Option<bool>,
) -> Result<Vec<BacklinkItem>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let db = app.state::<Database>();
        let session = app.state::<CryptoSession>();
        let search_cache = app.state::<EncryptedSearchCache>();
        let dek = get_active_dek(&session)?;
        let include_hidden = include_hidden.unwrap_or(false);
        if let Some(ref key) = dek {
            return db.with_reader(|conn| {
                search_cache
                    .get_backlinks(conn, key, &target_note_id, include_hidden)
                    .map_err(|e| e.user_friendly_message())
            })?;
        }
        db.with_reader(|conn| {
            InternalLinkService::get_backlinks_with_options_and_key(
                conn,
                &target_note_id,
                include_hidden,
                None,
            )
            .map_err(|e| e.user_friendly_message())
        })?
    })
    .await
    .map_err(|e| format!("Backlinks task failed: {e}"))?
}
