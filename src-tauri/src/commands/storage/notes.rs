use super::get_active_dek;
use crate::storage::{
    attachment_storage::AttachmentStorage,
    crypto::{CryptoSession, EncryptedSearchCache},
    models::{
        CreateNoteDto, EmptyTrashResult, Note, PermanentDeleteResult, TrashedNoteItem,
        UpdateNoteDto,
    },
    repositories::NoteRepository,
    services::TrashService,
    Database, StoragePaths,
};
use tauri::State;

#[tauri::command]
pub fn filter_visible_note_ids(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    ids: Vec<String>,
    include_hidden: Option<bool>,
) -> Result<Vec<String>, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        NoteRepository::filter_visible_ids(conn, &ids, include_hidden.unwrap_or(false))
            .map_err(|e| e.to_string())
    })?
}

#[tauri::command]
pub fn get_note_counts(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    include_hidden: Option<bool>,
) -> Result<crate::storage::models::NoteCountsDto, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        NoteRepository::get_note_counts_with_options(conn, include_hidden.unwrap_or(false))
            .map_err(|e| e.to_string())
    })?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri exposes these as a stable flat IPC contract.
pub fn list_notes(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    include_deleted: Option<bool>,
    notebook_id: Option<String>,
    unfiled_only: Option<bool>,
    limit: Option<usize>,
    offset: Option<usize>,
    content_limit: Option<usize>,
    include_hidden: Option<bool>,
) -> Result<Vec<Note>, String> {
    let page_size = crate::storage::limits::sanitize_pagination_bounds(limit);
    let preview_size = crate::storage::limits::sanitize_preview_limit(content_limit);
    let dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        NoteRepository::list_filtered_options(
            conn,
            &crate::storage::models::ListNotesQueryOptions {
                include_deleted: include_deleted.unwrap_or(false),
                notebook_id: notebook_id.as_deref(),
                unfiled_only: unfiled_only.unwrap_or(false),
                limit: Some(page_size),
                offset: Some(offset.unwrap_or(0)),
                content_limit: Some(preview_size),
                include_hidden: include_hidden.unwrap_or(false),
            },
            dek.as_ref(),
        )
        .map_err(|e| e.to_string())
    })?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri exposes these as a stable flat IPC contract.
pub fn list_tree_note_items(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    notebook_id: Option<String>,
    unfiled_only: Option<bool>,
    favorites_only: Option<bool>,
    tag_id: Option<String>,
    trashed_only: Option<bool>,
    include_hidden: Option<bool>,
    limit: Option<usize>,
    offset: Option<usize>,
    sort: Option<crate::storage::models::TreeSortOrder>,
) -> Result<Vec<crate::storage::models::TreeNoteItem>, String> {
    let page_size = crate::storage::limits::sanitize_pagination_bounds(limit);
    let dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        NoteRepository::list_tree_items_with_key(
            conn,
            &crate::storage::models::TreeNotesQueryOptions {
                notebook_id: notebook_id.as_deref(),
                unfiled_only: unfiled_only.unwrap_or(false),
                favorites_only: favorites_only.unwrap_or(false),
                tag_id: tag_id.as_deref(),
                trashed_only: trashed_only.unwrap_or(false),
                include_hidden: include_hidden.unwrap_or(false),
                limit: Some(page_size),
                offset: Some(offset.unwrap_or(0)),
                sort: sort.unwrap_or_default(),
            },
            dek.as_ref(),
        )
        .map_err(|e| e.to_string())
    })?
}

#[tauri::command]
pub fn get_note(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    id: String,
) -> Result<Option<Note>, String> {
    let dek = get_active_dek(&session)?;
    if crate::open_files::is_external_id(&id) {
        return db.with_reader(|conn| crate::open_files::load_external_note(conn, &id))?;
    }
    db.with_reader(|conn| {
        NoteRepository::get_by_id_with_key(conn, &id, dek.as_ref()).map_err(|e| e.to_string())
    })?
}

#[tauri::command]
pub fn create_note(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    dto: CreateNoteDto,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note =
        NoteRepository::create_with_key(&conn, dto, dek.as_ref()).map_err(|e| e.to_string())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn duplicate_note(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let mut conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note =
        NoteRepository::duplicate_with_key(&mut conn, &id, dek.as_ref()).map_err(|e| e.to_string())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn update_note(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
    dto: UpdateNoteDto,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    if crate::open_files::is_external_id(&id) {
        return match dto.content {
            Some(content) => crate::open_files::save_external_note(&conn, &id, &content),
            None => crate::open_files::load_external_note(&conn, &id)?
                .ok_or_else(|| "This document is no longer open.".to_string()),
        };
    }
    let note =
        NoteRepository::update_with_key(&conn, &id, dto, dek.as_ref()).map_err(|e| e.to_string())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn delete_note(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
    soft: Option<bool>,
) -> Result<bool, String> {
    // This legacy endpoint is intentionally soft-delete-only. Permanent deletion must
    // go through `permanently_delete_note`, which validates that the note is already in
    // Trash and reports attachment-cleanup failures with a typed result.
    if soft == Some(false) {
        return Err(
            "Permanent deletion is only available for notes in Trash. Move the note to Trash first."
                .to_string(),
        );
    }

    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    TrashService::soft_delete_with_key(&conn, &id, dek.as_ref())
        .map(|_| {
            search_cache.remove_note(&id);
            true
        })
        .map_err(|e| e.user_friendly_message())
}

#[tauri::command]
pub fn soft_delete_note(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note = TrashService::soft_delete_with_key(&conn, &id, dek.as_ref())
        .map_err(|e| e.user_friendly_message())?;
    search_cache.remove_note(&id);
    Ok(note)
}

#[tauri::command]
pub fn restore_note(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note = TrashService::restore_with_key(&conn, &id, dek.as_ref())
        .map_err(|e| e.user_friendly_message())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn permanently_delete_note(
    db: State<'_, Database>,
    paths: State<'_, StoragePaths>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
) -> Result<PermanentDeleteResult, String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let storage = AttachmentStorage::new((*paths).clone());
    let res = TrashService::permanently_delete_note(&conn, &storage, &id)
        .map_err(|e| e.user_friendly_message())?;
    search_cache.remove_note(&id);
    Ok(res)
}

#[tauri::command]
pub fn empty_trash(
    db: State<'_, Database>,
    paths: State<'_, StoragePaths>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
) -> Result<EmptyTrashResult, String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let storage = AttachmentStorage::new((*paths).clone());
    let res = TrashService::empty_trash(&conn, &storage).map_err(|e| e.user_friendly_message())?;
    search_cache.clear();
    Ok(res)
}

#[tauri::command]
pub fn list_trashed_notes(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    limit: Option<usize>,
    offset: Option<usize>,
    include_hidden: Option<bool>,
) -> Result<Vec<TrashedNoteItem>, String> {
    let page_size = crate::storage::limits::sanitize_pagination_bounds(limit);
    let dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        NoteRepository::list_trashed_items_page_with_options_and_key(
            conn,
            Some(page_size),
            Some(offset.unwrap_or(0)),
            include_hidden.unwrap_or(false),
            dek.as_ref(),
        )
        .map_err(|e| e.user_friendly_message())
    })?
}

#[tauri::command]
pub fn move_note_to_notebook(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
    notebook_id: Option<String>,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note =
        NoteRepository::move_to_notebook_with_key(&conn, &id, notebook_id.as_deref(), dek.as_ref())
            .map_err(|e| e.user_friendly_message())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn set_note_favorite(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
    is_favorite: bool,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note = NoteRepository::set_favorite_with_key(&conn, &id, is_favorite, dek.as_ref())
        .map_err(|e| e.user_friendly_message())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn toggle_note_favorite(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note = NoteRepository::toggle_favorite_with_key(&conn, &id, dek.as_ref())
        .map_err(|e| e.user_friendly_message())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn set_note_pinned(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
    is_pinned: bool,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note = NoteRepository::set_pinned_with_key(&conn, &id, is_pinned, dek.as_ref())
        .map_err(|e| e.user_friendly_message())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn toggle_note_pinned(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note = NoteRepository::toggle_pinned_with_key(&conn, &id, dek.as_ref())
        .map_err(|e| e.user_friendly_message())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn set_note_hidden(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
    is_hidden: bool,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note = NoteRepository::set_hidden_with_key(&conn, &id, is_hidden, dek.as_ref())
        .map_err(|e| e.user_friendly_message())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn toggle_note_hidden(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
    id: String,
) -> Result<Note, String> {
    let dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let note = NoteRepository::toggle_hidden_with_key(&conn, &id, dek.as_ref())
        .map_err(|e| e.user_friendly_message())?;
    if dek.is_some() {
        search_cache.upsert_note(&note);
    }
    Ok(note)
}

#[tauri::command]
pub fn list_favorite_notes(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    content_limit: Option<usize>,
    limit: Option<usize>,
    offset: Option<usize>,
    include_hidden: Option<bool>,
) -> Result<Vec<Note>, String> {
    let page_size = crate::storage::limits::sanitize_pagination_bounds(limit);
    let preview_size = crate::storage::limits::sanitize_preview_limit(content_limit);
    let dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        NoteRepository::list_favorites_page_with_options_and_hidden(
            conn,
            Some(page_size),
            Some(offset.unwrap_or(0)),
            Some(preview_size),
            include_hidden.unwrap_or(false),
            dek.as_ref(),
        )
        .map_err(|e| e.to_string())
    })?
}
