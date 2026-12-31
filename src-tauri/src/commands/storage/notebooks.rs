use super::get_active_dek;
use crate::storage::{
    crypto::{CryptoSession, EncryptedSearchCache},
    models::{CreateNotebookDto, Notebook, UpdateNotebookDto},
    repositories::NotebookRepository,
    Database,
};
use tauri::State;

#[tauri::command]
pub fn list_notebooks(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
) -> Result<Vec<Notebook>, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| NotebookRepository::list(conn).map_err(|e| e.to_string()))?
}

#[tauri::command]
pub fn get_notebook(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    id: String,
) -> Result<Option<Notebook>, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        NotebookRepository::get_by_id(conn, &id).map_err(|e| e.user_friendly_message())
    })?
}

#[tauri::command]
pub fn create_notebook(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    dto: CreateNotebookDto,
) -> Result<Notebook, String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    NotebookRepository::create(&conn, dto).map_err(|e| e.user_friendly_message())
}

#[tauri::command]
pub fn update_notebook(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    id: String,
    dto: UpdateNotebookDto,
) -> Result<Notebook, String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    NotebookRepository::update(&conn, &id, dto).map_err(|e| e.user_friendly_message())
}

#[tauri::command]
pub fn move_notebook(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    id: String,
    new_parent_id: Option<String>,
) -> Result<Notebook, String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    NotebookRepository::move_notebook(&conn, &id, new_parent_id.as_deref())
        .map_err(|e| e.user_friendly_message())
}

#[tauri::command]
pub fn delete_notebook(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
) -> Result<bool, String> {
    let _dek = get_active_dek(&session)?;
    let mut conn = db.conn.lock().map_err(|e| e.to_string())?;
    let deleted =
        NotebookRepository::delete(&mut conn, &id).map_err(|e| e.user_friendly_message())?;
    if deleted {
        search_cache.clear();
    }
    Ok(deleted)
}
