use super::get_active_dek;
use crate::storage::{
    crypto::CryptoSession,
    models::{Note, Tag, UpdateTagDto},
    repositories::{NoteRepository, TagRepository},
    Database,
};
use tauri::State;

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
