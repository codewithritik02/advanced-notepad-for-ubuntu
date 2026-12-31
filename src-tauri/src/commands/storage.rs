use crate::storage::{
    attachment_storage::AttachmentStorage,
    crypto::{CryptoSession, EncryptedSearchCache, SecretBytes},
    errors::{AttachmentError, CryptoError, StorageError},
    models::{
        AttachmentConsistencyReport, AttachmentMetadataDto, BacklinkItem, CreateNoteDto,
        CreateNotebookDto, EmptyTrashResult, Note, Notebook, PermanentDeleteResult,
        ResolvedLinkTarget, SearchIndexDiagnostic, SearchResult, Tag, TrashedNoteItem,
        UpdateNoteDto, UpdateNotebookDto, UpdateTagDto,
    },
    repositories::{
        AttachmentRepository, NoteRepository, NotebookRepository, SettingsRepository, TagRepository,
    },
    services::{AttachmentService, InternalLinkService, SearchService, TrashService},
    Database, StoragePaths,
};
use serde::Serialize;
use tauri::State;
use tauri_plugin_opener::OpenerExt;

fn get_active_dek(session: &CryptoSession) -> Result<Option<SecretBytes>, String> {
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

#[tauri::command]
pub fn list_tags(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
) -> Result<Vec<Tag>, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| TagRepository::list(conn).map_err(|e| e.to_string()))?
}

#[tauri::command]
pub fn get_tag(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    id: String,
) -> Result<Option<Tag>, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| TagRepository::get_by_id(conn, &id).map_err(|e| e.to_string()))?
}

#[tauri::command]
pub fn create_tag(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    name: String,
) -> Result<Tag, String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    TagRepository::create(&conn, &name).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_tag(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    id: String,
    dto: UpdateTagDto,
) -> Result<Tag, String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    TagRepository::update(&conn, &id, dto).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_tag(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    id: String,
) -> Result<bool, String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    TagRepository::delete(&conn, &id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_note_tag(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    note_id: String,
    tag_id: String,
) -> Result<(), String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    TagRepository::add_tag_to_note(&conn, &note_id, &tag_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_note_tag(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    note_id: String,
    tag_id: String,
) -> Result<(), String> {
    let _dek = get_active_dek(&session)?;
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    TagRepository::remove_tag_from_note(&conn, &note_id, &tag_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_note_tags(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    note_id: String,
) -> Result<Vec<Tag>, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        TagRepository::get_tags_for_note(conn, &note_id).map_err(|e| e.to_string())
    })?
}

#[tauri::command]
pub fn set_note_tags(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    note_id: String,
    tag_ids: Vec<String>,
) -> Result<Vec<Tag>, String> {
    let _dek = get_active_dek(&session)?;
    let mut conn = db.conn.lock().map_err(|e| e.to_string())?;
    TagRepository::set_tags_for_note(&mut conn, &note_id, &tag_ids).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_notes_for_tag(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    tag_id: String,
    content_limit: Option<usize>,
    limit: Option<usize>,
    offset: Option<usize>,
    include_hidden: Option<bool>,
) -> Result<Vec<Note>, String> {
    let page_size = crate::storage::limits::sanitize_pagination_bounds(limit);
    let preview_size = crate::storage::limits::sanitize_preview_limit(content_limit);
    let dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        NoteRepository::list_by_tag_page_with_options_and_hidden(
            conn,
            &tag_id,
            Some(page_size),
            Some(offset.unwrap_or(0)),
            Some(preview_size),
            include_hidden.unwrap_or(false),
            dek.as_ref(),
        )
        .map_err(|e| e.to_string())
    })?
}

#[tauri::command]
pub fn get_tag_note_counts(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    include_hidden: Option<bool>,
) -> Result<std::collections::HashMap<String, usize>, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        TagRepository::get_tag_note_counts_with_options(conn, include_hidden.unwrap_or(false))
            .map_err(|e| e.to_string())
    })?
}

#[tauri::command]
pub fn get_all_notes_tags(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    include_hidden: Option<bool>,
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        TagRepository::get_all_notes_tag_names_with_options(conn, include_hidden.unwrap_or(false))
            .map_err(|e| e.to_string())
    })?
}

#[tauri::command]
pub fn get_tags_for_notes(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    note_ids: Vec<String>,
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        TagRepository::get_tags_for_notes(conn, &note_ids).map_err(|e| e.to_string())
    })?
}

#[tauri::command]
pub fn get_note_metadata(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    note_id: String,
) -> Result<Option<crate::storage::models::NoteMetadata>, String> {
    let dek = get_active_dek(&session)?;
    db.with_reader(|conn| {
        NoteRepository::get_metadata_with_key(conn, &note_id, dek.as_ref())
            .map_err(|e| e.to_string())
    })?
}

#[tauri::command]
pub fn get_note_notebook_path(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    note_id: String,
) -> Result<String, String> {
    let _dek = get_active_dek(&session)?;
    db.with_reader(|conn| NoteRepository::get_notebook_path(conn, &note_id).map_err(|e| e.to_string()))?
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

/// Adds a file as an attachment to a note (Phase 7, Task 8; Phase 12, Task 10).
/// Validates input, stages/encrypts outside DB locks, and returns a sanitized AttachmentMetadataDto.
#[tauri::command]
pub async fn add_attachment(
    app: tauri::AppHandle,
    note_id: String,
    source_path: String,
) -> Result<AttachmentMetadataDto, String> {
    let trimmed_note_id = note_id.trim().to_string();
    if trimmed_note_id.is_empty() {
        return Err("Note ID cannot be empty.".to_string());
    }
    let trimmed_source = source_path.trim().to_string();
    if trimmed_source.is_empty() {
        return Err("Source file path cannot be empty.".to_string());
    }

    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let db = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let session = app.state::<CryptoSession>();
        let dek = get_active_dek(&session)?;

        // 1. Validate note eligibility briefly under the reader connection.
        db.with_reader(|conn| {
            AttachmentRepository::verify_note_eligible(conn, &trimmed_note_id)
                .map_err(|e| e.user_friendly_message())
        })??;

        // 2. Copy/encrypt file to managed storage without holding any database lock.
        let storage = AttachmentStorage::new((*paths).clone());
        let src = std::path::Path::new(&trimmed_source);
        let stored = storage
            .store_file_with_key(&trimmed_note_id, src, dek.as_ref())
            .map_err(|e| e.user_friendly_message())?;

        // 3. Re-verify eligibility and insert metadata under a short write lock.
        let create_dto = crate::storage::models::CreateAttachmentDto {
            note_id: trimmed_note_id.clone(),
            file_name: stored.original_name,
            relative_path: stored.relative_path.clone(),
            mime_type: stored.mime_type,
            file_size: stored.file_size as i64,
        };

        let insert_res = (|| -> Result<crate::storage::models::Attachment, AttachmentError> {
            let conn = db.conn.lock().map_err(|_| {
                AttachmentError::FileOperationFailed(
                    "Database connection is unavailable.".to_string(),
                )
            })?;
            AttachmentRepository::verify_note_eligible(&conn, &trimmed_note_id)?;
            Ok(AttachmentRepository::create_with_key(
                &conn,
                create_dto,
                dek.as_ref(),
            )?)
        })();

        match insert_res {
            Ok(attachment) => Ok(AttachmentMetadataDto::from(attachment)),
            Err(err) => {
                let _ = storage.remove_file(&stored.relative_path);
                Err(err.user_friendly_message())
            }
        }
    })
    .await
    .map_err(|e| format!("Add attachment task failed: {e}"))?
}

/// Lists all attachments for a specific note (Phase 7, Task 8; Phase 12, Task 10).
/// Returns deterministic, frontend-safe AttachmentMetadataDto items with decrypted filenames without leaking internal storage paths.
#[tauri::command]
pub fn list_attachments(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    note_id: String,
) -> Result<Vec<AttachmentMetadataDto>, String> {
    let trimmed_note_id = note_id.trim();
    if trimmed_note_id.is_empty() {
        return Err("Note ID cannot be empty.".to_string());
    }

    let dek = get_active_dek(&session)?;

    let attachments = db.with_reader(|conn| {
        AttachmentService::list_attachments_with_key(conn, trimmed_note_id, dek.as_ref())
            .map_err(|e| e.user_friendly_message())
    })??;

    Ok(attachments
        .into_iter()
        .map(AttachmentMetadataDto::from)
        .collect())
}

/// Removes an attachment from a note and cleans up its managed file safely (Phase 7, Task 8; Phase 12, Task 10).
#[tauri::command]
pub fn remove_attachment(
    db: State<'_, Database>,
    paths: State<'_, StoragePaths>,
    session: State<'_, CryptoSession>,
    id: String,
) -> Result<bool, String> {
    let trimmed_id = id.trim();
    if trimmed_id.is_empty() {
        return Err("Attachment ID cannot be empty.".to_string());
    }

    let _dek = get_active_dek(&session)?;

    let conn = db
        .conn
        .lock()
        .map_err(|_| "Database connection is unavailable.".to_string())?;
    let storage = AttachmentStorage::new((*paths).clone());

    AttachmentService::remove_attachment(&conn, &storage, trimmed_id)
        .map_err(|e| e.user_friendly_message())?;

    Ok(true)
}

/// Opens an attachment using the operating system's default viewer via the approved Tauri opener (Phase 7, Task 8; Phase 12, Task 10).
/// Resolves and validates the safe managed path (decrypting on-the-fly to a temporary file outside DB locks if encrypted).
#[tauri::command]
pub async fn open_attachment(
    app: tauri::AppHandle,
    id: String,
) -> Result<(), String> {
    let trimmed_id = id.trim().to_string();
    if trimmed_id.is_empty() {
        return Err("Attachment ID cannot be empty.".to_string());
    }

    let safe_path = tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let db = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let session = app.state::<CryptoSession>();
        let dek = get_active_dek(&session)?;

        let attachment = db.with_reader(|conn| {
            AttachmentService::get_attachment_with_key(conn, &trimmed_id, dek.as_ref())
                .map_err(|e| e.user_friendly_message())
        })??;

        let storage = AttachmentStorage::new((*paths).clone());
        let path = AttachmentService::prepare_attachment_for_open(
            &attachment,
            &storage,
            dek.as_ref(),
        )
        .map_err(|e| e.user_friendly_message())?;

        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(|e| AttachmentError::OpenFailed(e.to_string()).user_friendly_message())?;

        Ok::<(), String>(())
    })
    .await
    .map_err(|e| format!("Open attachment task failed: {e}"))?;

    safe_path
}

/// Largest image the in-app preview will load into memory.
const MAX_IMAGE_PREVIEW_BYTES: u64 = 25 * 1024 * 1024;

/// Returns the raw bytes of an image attachment so the note preview can display it inline.
/// Encrypted attachments are decrypted in memory only outside DB locks. Non-image files are refused.
#[tauri::command]
pub async fn read_attachment_image(
    app: tauri::AppHandle,
    id: String,
) -> Result<tauri::ipc::Response, String> {
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let db = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let session = app.state::<CryptoSession>();
        let dek = get_active_dek(&session)?;

        let attachment = db.with_reader(|conn| {
            AttachmentService::get_attachment_with_key(conn, &id, dek.as_ref())
                .map_err(|e| e.user_friendly_message())
        })??;

        let storage = AttachmentStorage::new((*paths).clone());
        AttachmentService::read_image_attachment_bytes_from_record(
            &attachment,
            &storage,
            dek.as_ref(),
            MAX_IMAGE_PREVIEW_BYTES,
        )
        .map_err(|e| e.user_friendly_message())
    })
    .await
    .map_err(|e| format!("Read image attachment task failed: {e}"))??;

    Ok(tauri::ipc::Response::new(bytes))
}

/// Returns the number of attachments associated with a note (Phase 7, Task 19).
#[tauri::command]
pub fn get_attachment_count(
    db: State<'_, Database>,
    session: State<'_, CryptoSession>,
    note_id: String,
) -> Result<usize, String> {
    let _dek = get_active_dek(&session)?;
    let trimmed_note_id = note_id.trim();
    if trimmed_note_id.is_empty() {
        return Ok(0);
    }

    db.with_reader(|conn| {
        AttachmentRepository::count_by_note_id(conn, trimmed_note_id)
            .map_err(|_| "Failed to count attachments for note.".to_string())
    })?
}

/// Inspects attachment consistency and detects orphaned or missing files (Phase 7, Task 21).
#[tauri::command]
pub async fn check_attachment_consistency(
    app: tauri::AppHandle,
) -> Result<AttachmentConsistencyReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let db = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let session = app.state::<CryptoSession>();
        let _dek = get_active_dek(&session)?;
        let storage = AttachmentStorage::new((*paths).clone());

        db.with_reader(|conn| {
            AttachmentService::check_consistency(conn, &storage)
                .map_err(|e| e.user_friendly_message())
        })?
    })
    .await
    .map_err(|e| format!("Attachment consistency check task failed: {e}"))?
}

/// Cleans up abandoned temporary staging files left behind by interrupted operations (Phase 7, Task 21).
#[tauri::command]
pub fn cleanup_abandoned_temp_files(
    paths: State<'_, StoragePaths>,
    session: State<'_, CryptoSession>,
    older_than_seconds: Option<u64>,
) -> Result<usize, String> {
    let _dek = get_active_dek(&session)?;
    let storage = AttachmentStorage::new((*paths).clone());
    let age = older_than_seconds.unwrap_or(60);

    AttachmentService::cleanup_abandoned_temp_files(&storage, age)
        .map_err(|e| e.user_friendly_message())
}

/// Retries attachment-directory cleanup after a note was permanently deleted.
#[tauri::command]
pub fn retry_note_attachment_cleanup(
    paths: State<'_, StoragePaths>,
    session: State<'_, CryptoSession>,
    note_id: String,
) -> Result<bool, String> {
    let _dek = get_active_dek(&session)?;
    let storage = AttachmentStorage::new((*paths).clone());
    storage
        .remove_note_directory(&note_id)
        .map(|_| true)
        .map_err(|error| error.user_friendly_message())
}

/// Removes only managed attachment files that have no matching database record.
#[tauri::command]
pub async fn cleanup_unreferenced_attachment_files(
    app: tauri::AppHandle,
) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let db = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let session = app.state::<CryptoSession>();
        let _dek = get_active_dek(&session)?;
        let conn = db
            .conn
            .lock()
            .map_err(|_| "Database connection is unavailable.".to_string())?;
        let storage = AttachmentStorage::new((*paths).clone());
        AttachmentService::cleanup_unreferenced_files(&conn, &storage)
            .map_err(|error| error.user_friendly_message())
    })
    .await
    .map_err(|e| format!("Cleanup attachment files task failed: {e}"))?
}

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

/// Flushes committed SQLite WAL pages to disk and checkpoints the database (Phase 13, Task 19).
#[tauri::command]
pub fn flush_and_checkpoint_db(db: State<'_, Database>) -> Result<(), String> {
    let conn = db
        .conn
        .lock()
        .map_err(|_| "Database connection is unavailable.".to_string())?;

    crate::storage::database::checkpoint_wal(&conn).map_err(|e| e.user_friendly_message())
}
