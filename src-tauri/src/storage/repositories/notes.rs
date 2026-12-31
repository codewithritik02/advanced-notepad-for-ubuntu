use crate::storage::crypto::{decrypt_string, encrypt_string, is_encrypted_string, SecretBytes};
use crate::storage::errors::StorageError;
use crate::storage::models::{
    CreateNoteDto, ListNotesQueryOptions, Note, NoteCountsDto, TrashedNoteItem, TreeNoteItem,
    TreeNotesQueryOptions, TreeSortOrder, UpdateNoteDto,
};
use rusqlite::{params, Connection, Row};

/// Maximum number of Unicode characters stored in the dedicated `notes.preview` column.
pub const STORED_PREVIEW_CHARS: usize = 300;

/// Computes the stored list preview (up to `STORED_PREVIEW_CHARS`) and total character count.
pub fn compute_stored_preview(content: &str) -> (String, i64) {
    let char_count = content.chars().count();
    let preview = match content.char_indices().nth(STORED_PREVIEW_CHARS) {
        Some((byte_idx, _)) => content[..byte_idx].to_string(),
        None => content.to_string(),
    };
    (preview, char_count as i64)
}

/// Truncates a string in place to at most `max_chars` Unicode scalar values in O(max_chars) time.
fn truncate_chars_in_place(value: &mut String, max_chars: usize) {
    if let Some((byte_idx, _)) = value.char_indices().nth(max_chars) {
        value.truncate(byte_idx);
    }
}

pub struct NoteRepository;

impl NoteRepository {
    /// Decrypts a stored database field if it is encrypted with the versioned prefix (Task 9).
    /// If unencrypted, returns the raw plaintext string as-is.
    /// If encrypted and no DEK is supplied (e.g. application locked), returns an explicit error.
    pub fn decrypt_field_if_encrypted(
        raw_val: &str,
        note_id: &str,
        field_name: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<String, StorageError> {
        if !is_encrypted_string(raw_val) {
            return Ok(raw_val.to_string());
        }

        match dek {
            Some(key) => {
                let aad = format!("notes:{}:{}", note_id, field_name);
                let decrypted = decrypt_string(raw_val, key, aad.as_bytes())
                    .map_err(|e| StorageError::Crypto(e.user_friendly_message()))?;
                Ok(decrypted)
            }
            None => Err(StorageError::Crypto(
                "Application is locked. Please unlock to access encrypted notes.".to_string(),
            )),
        }
    }

    /// Encrypts a field value if an active DEK is provided (Task 9).
    /// Binds the note ID and field name as authenticated Associated Data (AAD) to prevent ciphertext splicing.
    pub fn encrypt_field_if_needed(
        val: &str,
        note_id: &str,
        field_name: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<String, StorageError> {
        match dek {
            Some(key) => {
                let aad = format!("notes:{}:{}", note_id, field_name);
                let encrypted = encrypt_string(val, key, aad.as_bytes())
                    .map_err(|e| StorageError::Crypto(e.user_friendly_message()))?;
                Ok(encrypted)
            }
            None => Ok(val.to_string()),
        }
    }

    /// Maps a row selected with `preview` + conditional `fallback_content` so SQLite never loads
    /// multi-MB encrypted `content` blobs when a stored preview exists.
    fn map_preview_row_with_key(
        row: &Row,
        dek: Option<&SecretBytes>,
        max_len: usize,
    ) -> Result<Note, StorageError> {
        let id: String = row.get(0)?;
        let raw_title: String = row.get(1)?;
        let raw_preview: Option<String> = row.get(2)?;
        let format: String = row.get(3)?;
        let notebook_id: Option<String> = row.get(4)?;
        let created_at: String = row.get(5)?;
        let modified_at: String = row.get(6)?;
        let is_fav_int: i32 = row.get(7)?;
        let is_pin_int: i32 = row.get(8)?;
        let is_del_int: i32 = row.get(9)?;
        let deleted_at: Option<String> = row.get(10)?;
        let is_hidden_int: i32 = row.get(11).unwrap_or(0);
        let raw_fallback: Option<String> = row.get(12)?;

        let title = Self::decrypt_field_if_encrypted(&raw_title, &id, "title", dek)?;
        let mut content = if let Some(preview) = raw_preview {
            Self::decrypt_field_if_encrypted(&preview, &id, "preview", dek)?
        } else {
            let fallback = raw_fallback.unwrap_or_default();
            Self::decrypt_field_if_encrypted(&fallback, &id, "content", dek)?
        };
        truncate_chars_in_place(&mut content, max_len);

        Ok(Note {
            id,
            title,
            description: String::new(),
            content,
            format,
            notebook_id,
            created_at,
            modified_at,
            is_favorite: is_fav_int != 0,
            is_pinned: is_pin_int != 0,
            is_deleted: is_del_int != 0,
            deleted_at,
            is_hidden: is_hidden_int != 0,
        })
    }

    fn map_row_with_key(row: &Row, dek: Option<&SecretBytes>) -> Result<Note, StorageError> {
        let id: String = row.get(0)?;
        let raw_title: String = row.get(1)?;
        let raw_content: String = row.get(2)?;
        let format: String = row.get(3)?;
        let notebook_id: Option<String> = row.get(4)?;
        let created_at: String = row.get(5)?;
        let modified_at: String = row.get(6)?;
        let is_fav_int: i32 = row.get(7)?;
        let is_pin_int: i32 = row.get(8)?;
        let is_del_int: i32 = row.get(9)?;
        let deleted_at: Option<String> = row.get(10)?;
        let is_hidden_int: i32 = row.get(11).unwrap_or(0);
        let raw_description: String = row.get::<_, String>(12).unwrap_or_default();

        let title = Self::decrypt_field_if_encrypted(&raw_title, &id, "title", dek)?;
        let content = Self::decrypt_field_if_encrypted(&raw_content, &id, "content", dek)?;
        let description = if raw_description.is_empty() {
            String::new()
        } else {
            Self::decrypt_field_if_encrypted(&raw_description, &id, "description", dek)?
        };

        Ok(Note {
            id,
            title,
            description,
            content,
            format,
            notebook_id,
            created_at,
            modified_at,
            is_favorite: is_fav_int != 0,
            is_pinned: is_pin_int != 0,
            is_deleted: is_del_int != 0,
            deleted_at,
            is_hidden: is_hidden_int != 0,
        })
    }

    pub fn create(conn: &Connection, dto: CreateNoteDto) -> Result<Note, StorageError> {
        Self::create_with_key(conn, dto, None)
    }

    pub fn create_with_key(
        conn: &Connection,
        dto: CreateNoteDto,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();
        let title = dto.title.unwrap_or_else(|| "Untitled Note".to_string());
        let description = dto.description.unwrap_or_default();
        let content = dto.content.unwrap_or_default();
        crate::storage::limits::validate_note_title(Some(&title))?;
        crate::storage::limits::validate_note_description(Some(&description))?;
        crate::storage::limits::validate_note_content(Some(&content))?;
        let format = dto.format.unwrap_or_else(|| "txt".to_string());
        let is_favorite = dto.is_favorite.unwrap_or(false);
        let is_pinned = dto.is_pinned.unwrap_or(false);

        let (plain_preview, content_chars) = compute_stored_preview(&content);
        let stored_title = Self::encrypt_field_if_needed(&title, &id, "title", dek)?;
        let stored_description = if description.is_empty() {
            String::new()
        } else {
            Self::encrypt_field_if_needed(&description, &id, "description", dek)?
        };
        let stored_content = Self::encrypt_field_if_needed(&content, &id, "content", dek)?;
        let stored_preview = Self::encrypt_field_if_needed(&plain_preview, &id, "preview", dek)?;

        conn.execute(
            "INSERT INTO notes (
                id, title, description, content, preview, content_chars, format, notebook_id, created_at, modified_at,
                is_favorite, is_pinned, is_deleted, deleted_at, is_hidden
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, NULL, 0)",
            params![
                id,
                stored_title,
                stored_description,
                stored_content,
                stored_preview,
                content_chars,
                format,
                dto.notebook_id,
                now,
                now,
                if is_favorite { 1 } else { 0 },
                if is_pinned { 1 } else { 0 },
            ],
        )?;

        Ok(Note {
            id,
            title,
            description,
            content,
            format,
            notebook_id: dto.notebook_id,
            created_at: now.clone(),
            modified_at: now,
            is_favorite,
            is_pinned,
            is_deleted: false,
            deleted_at: None,
            is_hidden: false,
        })
    }

    /// Atomically creates a note and its associated tag relationships within a single transaction.
    /// Automatically rolls back if any tag constraint fails.
    pub fn create_with_tags(
        conn: &mut Connection,
        dto: CreateNoteDto,
        tag_ids: &[String],
    ) -> Result<Note, StorageError> {
        Self::create_with_tags_and_key(conn, dto, tag_ids, None)
    }

    pub fn create_with_tags_and_key(
        conn: &mut Connection,
        dto: CreateNoteDto,
        tag_ids: &[String],
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        let tx = conn.transaction()?;

        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();
        let title = dto.title.unwrap_or_else(|| "Untitled Note".to_string());
        let description = dto.description.unwrap_or_default();
        let content = dto.content.unwrap_or_default();
        crate::storage::limits::validate_note_title(Some(&title))?;
        crate::storage::limits::validate_note_description(Some(&description))?;
        crate::storage::limits::validate_note_content(Some(&content))?;
        let format = dto.format.unwrap_or_else(|| "txt".to_string());
        let is_favorite = dto.is_favorite.unwrap_or(false);
        let is_pinned = dto.is_pinned.unwrap_or(false);

        let (plain_preview, content_chars) = compute_stored_preview(&content);
        let stored_title = Self::encrypt_field_if_needed(&title, &id, "title", dek)?;
        let stored_description = if description.is_empty() {
            String::new()
        } else {
            Self::encrypt_field_if_needed(&description, &id, "description", dek)?
        };
        let stored_content = Self::encrypt_field_if_needed(&content, &id, "content", dek)?;
        let stored_preview = Self::encrypt_field_if_needed(&plain_preview, &id, "preview", dek)?;

        tx.execute(
            "INSERT INTO notes (
                id, title, description, content, preview, content_chars, format, notebook_id, created_at, modified_at,
                is_favorite, is_pinned, is_deleted, deleted_at, is_hidden
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, NULL, 0)",
            params![
                id,
                stored_title,
                stored_description,
                stored_content,
                stored_preview,
                content_chars,
                format,
                dto.notebook_id,
                now,
                now,
                if is_favorite { 1 } else { 0 },
                if is_pinned { 1 } else { 0 },
            ],
        )?;

        for tag_id in tag_ids {
            tx.execute(
                "INSERT INTO note_tags (note_id, tag_id) VALUES (?1, ?2)",
                params![id, tag_id],
            )?;
        }

        tx.commit()?;

        Ok(Note {
            id,
            title,
            description,
            content,
            format,
            notebook_id: dto.notebook_id,
            created_at: now.clone(),
            modified_at: now,
            is_favorite,
            is_pinned,
            is_deleted: false,
            deleted_at: None,
            is_hidden: false,
        })
    }

    /// Atomically duplicates an active note (title with " (Copy)", description, content,
    /// format, notebook placement, hidden status, and all tags) in a single transaction.
    pub fn duplicate_with_key(
        conn: &mut Connection,
        source_id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        let source = Self::get_active_by_id_with_key(conn, source_id, dek)?.ok_or_else(|| {
            StorageError::NotFound(format!("Active note with id '{source_id}' not found"))
        })?;

        let suffix = " (Copy)";
        let suffix_chars = suffix.chars().count();
        let max_base_chars = crate::storage::limits::MAX_NOTE_TITLE_CHARS.saturating_sub(suffix_chars);
        let mut base_title = source.title.clone();
        truncate_chars_in_place(&mut base_title, max_base_chars);
        let new_title = format!("{base_title}{suffix}");

        let tag_ids: Vec<String> = {
            let mut stmt = conn.prepare("SELECT tag_id FROM note_tags WHERE note_id = ?1")?;
            let rows = stmt.query_map(params![source_id], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        let tx = conn.transaction()?;
        let new_id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();
        let (plain_preview, content_chars) = compute_stored_preview(&source.content);
        let stored_title = Self::encrypt_field_if_needed(&new_title, &new_id, "title", dek)?;
        let stored_description = if source.description.is_empty() {
            String::new()
        } else {
            Self::encrypt_field_if_needed(&source.description, &new_id, "description", dek)?
        };
        let stored_content = Self::encrypt_field_if_needed(&source.content, &new_id, "content", dek)?;
        let stored_preview = Self::encrypt_field_if_needed(&plain_preview, &new_id, "preview", dek)?;

        tx.execute(
            "INSERT INTO notes (
                id, title, description, content, preview, content_chars, format, notebook_id,
                created_at, modified_at, is_favorite, is_pinned, is_deleted, deleted_at, is_hidden
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, 0, 0, NULL, ?11)",
            params![
                new_id,
                stored_title,
                stored_description,
                stored_content,
                stored_preview,
                content_chars,
                source.format,
                source.notebook_id,
                now,
                now,
                if source.is_hidden { 1 } else { 0 },
            ],
        )?;

        for tag_id in &tag_ids {
            tx.execute(
                "INSERT INTO note_tags (note_id, tag_id) VALUES (?1, ?2)",
                params![new_id, tag_id],
            )?;
        }

        tx.commit()?;

        Ok(Note {
            id: new_id,
            title: new_title,
            description: source.description,
            content: source.content,
            format: source.format,
            notebook_id: source.notebook_id,
            created_at: now.clone(),
            modified_at: now,
            is_favorite: false,
            is_pinned: false,
            is_deleted: false,
            deleted_at: None,
            is_hidden: source.is_hidden,
        })
    }

    pub fn get_by_id(conn: &Connection, id: &str) -> Result<Option<Note>, StorageError> {
        Self::get_by_id_with_key(conn, id, None)
    }

    pub fn get_by_id_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Option<Note>, StorageError> {
        let mut stmt = conn.prepare(
            "SELECT id, title, content, format, notebook_id, created_at, modified_at,
                    is_favorite, is_pinned, is_deleted, deleted_at, is_hidden, description
             FROM notes
             WHERE id = ?1",
        )?;

        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(Self::map_row_with_key(row, dek)?))
        } else {
            Ok(None)
        }
    }

    /// Retrieves a single active (non-deleted) note by ID (Phase 8, Task 4).
    pub fn get_active_by_id(conn: &Connection, id: &str) -> Result<Option<Note>, StorageError> {
        Self::get_active_by_id_with_key(conn, id, None)
    }

    pub fn get_active_by_id_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Option<Note>, StorageError> {
        let mut stmt = conn.prepare(
            "SELECT id, title, content, format, notebook_id, created_at, modified_at,
                    is_favorite, is_pinned, is_deleted, deleted_at, is_hidden, description
             FROM notes
             WHERE id = ?1 AND is_deleted = 0",
        )?;

        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(Self::map_row_with_key(row, dek)?))
        } else {
            Ok(None)
        }
    }

    /// Retrieves a single trashed note by ID (Phase 8, Task 4).
    pub fn get_trashed_by_id(conn: &Connection, id: &str) -> Result<Option<Note>, StorageError> {
        Self::get_trashed_by_id_with_key(conn, id, None)
    }

    pub fn get_trashed_by_id_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Option<Note>, StorageError> {
        let mut stmt = conn.prepare(
            "SELECT id, title, content, format, notebook_id, created_at, modified_at,
                    is_favorite, is_pinned, is_deleted, deleted_at, is_hidden, description
             FROM notes
             WHERE id = ?1 AND is_deleted = 1",
        )?;

        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(Self::map_row_with_key(row, dek)?))
        } else {
            Ok(None)
        }
    }

    /// Lists only active (non-deleted) notes ordered by is_pinned DESC, modified_at DESC (Phase 8, Task 4).
    pub fn list_active(conn: &Connection) -> Result<Vec<Note>, StorageError> {
        Self::list_active_with_key(conn, None)
    }

    pub fn list_active_with_key(
        conn: &Connection,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_filtered_with_key(conn, false, None, false, dek)
    }

    /// Lists only notes currently in Trash, ordered by deleted_at DESC, id ASC (Phase 8, Task 4 & 10).
    pub fn list_trashed(conn: &Connection) -> Result<Vec<Note>, StorageError> {
        Self::list_trashed_with_key(conn, None)
    }

    pub fn list_trashed_with_key(
        conn: &Connection,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        let mut stmt = conn.prepare(
            "SELECT id, title, content, format, notebook_id, created_at, modified_at,
                    is_favorite, is_pinned, is_deleted, deleted_at, is_hidden, description
             FROM notes
             WHERE is_deleted = 1
             ORDER BY deleted_at DESC, id ASC",
        )?;

        let mut rows = stmt.query([])?;
        let mut notes = Vec::new();
        while let Some(row) = rows.next()? {
            notes.push(Self::map_row_with_key(row, dek)?);
        }
        Ok(notes)
    }

    /// Lists lightweight TrashedNoteItem DTOs for the Trash UI (Phase 8, Task 10).
    pub fn list_trashed_items(conn: &Connection) -> Result<Vec<TrashedNoteItem>, StorageError> {
        Self::list_trashed_items_with_key(conn, None)
    }

    pub fn list_trashed_items_with_key(
        conn: &Connection,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<TrashedNoteItem>, StorageError> {
        Self::list_trashed_items_page_with_key(conn, None, None, dek)
    }

    pub fn list_trashed_items_page_with_key(
        conn: &Connection,
        limit: Option<usize>,
        offset: Option<usize>,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<TrashedNoteItem>, StorageError> {
        Self::list_trashed_items_page_with_options_and_key(conn, limit, offset, false, dek)
    }

    pub fn list_trashed_items_page_with_options_and_key(
        conn: &Connection,
        limit: Option<usize>,
        offset: Option<usize>,
        include_hidden: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<TrashedNoteItem>, StorageError> {
        let mut sql = String::from(
            r#"
            SELECT
                n.id,
                n.title,
                n.preview,
                n.notebook_id,
                nb.name AS notebook_name,
                n.created_at,
                n.modified_at,
                n.deleted_at,
                n.is_favorite,
                (SELECT COUNT(*) FROM attachments a WHERE a.note_id = n.id) AS attachment_count,
                n.is_hidden,
                CASE WHEN n.preview IS NULL THEN n.content ELSE NULL END AS fallback_content
            FROM notes n
            LEFT JOIN notebooks nb ON n.notebook_id = nb.id
            WHERE n.is_deleted = 1
        "#,
        );

        if !include_hidden {
            sql.push_str(" AND n.is_hidden = 0");
        }
        sql.push_str(" ORDER BY COALESCE(n.deleted_at, n.modified_at) DESC, n.id ASC");

        if limit.is_some() {
            sql.push_str(" LIMIT ?1 OFFSET ?2");
        }

        let mut stmt = conn.prepare(&sql)?;
        let mut rows = if let Some(limit) = limit {
            stmt.query(params![limit as i64, offset.unwrap_or(0) as i64])?
        } else {
            stmt.query([])?
        };
        let mut items = Vec::new();

        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let raw_title: String = row.get(1)?;
            let raw_preview: Option<String> = row.get(2)?;
            let notebook_id: Option<String> = row.get(3)?;
            let notebook_name: Option<String> = row.get(4)?;
            let created_at: String = row.get(5)?;
            let modified_at: String = row.get(6)?;
            let deleted_at: Option<String> = row.get(7)?;
            let is_fav_int: i32 = row.get(8)?;
            let att_count: i64 = row.get(9)?;
            let is_hidden: i32 = row.get(10)?;
            let raw_fallback: Option<String> = row.get(11)?;

            let title = Self::decrypt_field_if_encrypted(&raw_title, &id, "title", dek)?;
            let mut preview = if let Some(p) = raw_preview {
                Self::decrypt_field_if_encrypted(&p, &id, "preview", dek)?
            } else {
                let fallback = raw_fallback.unwrap_or_default();
                Self::decrypt_field_if_encrypted(&fallback, &id, "content", dek)?
            };
            truncate_chars_in_place(&mut preview, 200);

            items.push(TrashedNoteItem {
                id,
                title,
                preview,
                notebook_id,
                notebook_name,
                created_at,
                modified_at,
                deleted_at,
                is_favorite: is_fav_int != 0,
                is_hidden: is_hidden != 0,
                attachment_count: att_count.max(0) as usize,
            });
        }
        Ok(items)
    }

    /// Counts notes currently in Trash (Phase 8, Task 4 & 11).
    pub fn count_trashed(conn: &Connection) -> Result<usize, StorageError> {
        let mut stmt = conn.prepare("SELECT COUNT(1) FROM notes WHERE is_deleted = 1")?;
        let count: i64 = stmt.query_row([], |r| r.get(0))?;
        Ok(count.max(0) as usize)
    }

    /// Returns the subset of `ids` that correspond to active (non-deleted) notes, respecting
    /// `include_hidden`, without fetching or decrypting note titles or bodies.
    pub fn filter_visible_ids(
        conn: &Connection,
        ids: &[String],
        include_hidden: bool,
    ) -> Result<Vec<String>, StorageError> {
        const CHUNK_SIZE: usize = 500;
        let mut visible = std::collections::HashSet::new();
        if ids.is_empty() {
            return Ok(Vec::new());
        }

        for chunk in ids.chunks(CHUNK_SIZE) {
            let placeholders: Vec<String> = (1..=chunk.len()).map(|i| format!("?{i}")).collect();
            let mut sql = format!(
                "SELECT id FROM notes WHERE is_deleted = 0 AND id IN ({})",
                placeholders.join(", ")
            );
            if !include_hidden {
                sql.push_str(" AND is_hidden = 0");
            }
            let mut stmt = conn.prepare(&sql)?;
            let params: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(rusqlite::params_from_iter(params), |row| {
                row.get::<_, String>(0)
            })?;
            for id in rows {
                visible.insert(id?);
            }
        }

        Ok(ids
            .iter()
            .filter(|id| visible.contains(id.as_str()))
            .cloned()
            .collect())
    }

    /// Counts active (non-deleted) notes (Phase 8, Task 4).
    pub fn count_active(conn: &Connection) -> Result<usize, StorageError> {
        let mut stmt = conn.prepare("SELECT COUNT(1) FROM notes WHERE is_deleted = 0")?;
        let count: i64 = stmt.query_row([], |r| r.get(0))?;
        Ok(count.max(0) as usize)
    }

    /// Returns aggregate note counts without loading or decrypting note records (Phase 13, Task 9)
    pub fn get_note_counts(conn: &Connection) -> Result<NoteCountsDto, StorageError> {
        Self::get_note_counts_with_options(conn, false)
    }

    /// Returns aggregate note counts with optional hidden notes inclusion
    pub fn get_note_counts_with_options(
        conn: &Connection,
        include_hidden: bool,
    ) -> Result<NoteCountsDto, StorageError> {
        let (total, favorites, unfiled): (i64, i64, i64) = if include_hidden {
            conn.query_row(
                "SELECT 
                    COUNT(1),
                    COALESCE(SUM(CASE WHEN is_favorite = 1 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN notebook_id IS NULL THEN 1 ELSE 0 END), 0)
                 FROM notes 
                 WHERE is_deleted = 0",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?
        } else {
            conn.query_row(
                "SELECT 
                    COUNT(1),
                    COALESCE(SUM(CASE WHEN is_favorite = 1 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN notebook_id IS NULL THEN 1 ELSE 0 END), 0)
                 FROM notes 
                 WHERE is_deleted = 0 AND is_hidden = 0",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?
        };

        let nb_sql = if include_hidden {
            "SELECT notebook_id, COUNT(1) 
             FROM notes 
             WHERE is_deleted = 0 AND notebook_id IS NOT NULL 
             GROUP BY notebook_id"
        } else {
            "SELECT notebook_id, COUNT(1) 
             FROM notes 
             WHERE is_deleted = 0 AND is_hidden = 0 AND notebook_id IS NOT NULL 
             GROUP BY notebook_id"
        };
        let mut nb_stmt = conn.prepare(nb_sql)?;
        let mut by_notebook = std::collections::HashMap::new();
        let mut nb_rows = nb_stmt.query([])?;
        while let Some(row) = nb_rows.next()? {
            let nb_id: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            by_notebook.insert(nb_id, count.max(0) as usize);
        }

        let trash_sql = if include_hidden {
            "SELECT COUNT(1) FROM notes WHERE is_deleted = 1"
        } else {
            "SELECT COUNT(1) FROM notes WHERE is_deleted = 1 AND is_hidden = 0"
        };
        let trash: i64 = conn.query_row(trash_sql, [], |r| r.get(0))?;

        Ok(NoteCountsDto {
            total: total.max(0) as usize,
            favorites: favorites.max(0) as usize,
            unfiled: unfiled.max(0) as usize,
            trash: trash.max(0) as usize,
            by_notebook,
        })
    }

    pub fn list(conn: &Connection, include_deleted: bool) -> Result<Vec<Note>, StorageError> {
        Self::list_filtered(conn, include_deleted, None, false)
    }

    pub fn list_by_notebook(
        conn: &Connection,
        notebook_id: &str,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_filtered_with_key(conn, false, Some(notebook_id), false, None)
    }

    pub fn list_unfiled(conn: &Connection) -> Result<Vec<Note>, StorageError> {
        Self::list_filtered_with_key(conn, false, None, true, None)
    }

    pub fn list_filtered(
        conn: &Connection,
        include_deleted: bool,
        notebook_id: Option<&str>,
        unfiled_only: bool,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_filtered_with_key(conn, include_deleted, notebook_id, unfiled_only, None)
    }

    pub fn list_filtered_options(
        conn: &Connection,
        options: &ListNotesQueryOptions,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        let use_preview = options
            .content_limit
            .is_some_and(|max_len| max_len <= STORED_PREVIEW_CHARS);
        let mut sql = if use_preview {
            String::from(
                "SELECT id, title, preview, format, notebook_id, created_at, modified_at,
                        is_favorite, is_pinned, is_deleted, deleted_at, is_hidden,
                        CASE WHEN preview IS NULL THEN content ELSE NULL END
                 FROM notes
                 WHERE 1=1",
            )
        } else {
            String::from(
                "SELECT id, title, content, format, notebook_id, created_at, modified_at,
                        is_favorite, is_pinned, is_deleted, deleted_at, is_hidden, description
                 FROM notes
                 WHERE 1=1",
            )
        };

        let mut params_vec: Vec<rusqlite::types::Value> = Vec::new();

        if !options.include_deleted {
            sql.push_str(" AND is_deleted = 0");
        }

        if !options.include_hidden {
            sql.push_str(" AND is_hidden = 0");
        }

        if options.unfiled_only {
            sql.push_str(" AND notebook_id IS NULL");
        } else if let Some(nb_id) = options.notebook_id {
            sql.push_str(" AND notebook_id = ?");
            params_vec.push(rusqlite::types::Value::Text(nb_id.to_string()));
        }

        sql.push_str(" ORDER BY is_pinned DESC, modified_at DESC, id ASC");

        if let Some(limit) = options.limit {
            sql.push_str(" LIMIT ? OFFSET ?");
            params_vec.push(rusqlite::types::Value::Integer(limit as i64));
            params_vec.push(rusqlite::types::Value::Integer(
                options.offset.unwrap_or(0) as i64
            ));
        }

        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params_vec))?;

        let mut notes = Vec::new();
        while let Some(row) = rows.next()? {
            if use_preview {
                notes.push(Self::map_preview_row_with_key(
                    row,
                    dek,
                    options.content_limit.unwrap_or(STORED_PREVIEW_CHARS),
                )?);
            } else {
                let mut note = Self::map_row_with_key(row, dek)?;
                if let Some(max_len) = options.content_limit {
                    truncate_chars_in_place(&mut note.content, max_len);
                }
                notes.push(note);
            }
        }
        Ok(notes)
    }

    /// Lists lightweight note metadata items for the Explorer tree without ever
    /// selecting or AES-GCM decrypting `content`, `preview`, or `description`.
    /// Attachment counts are loaded in a single batched query only for the returned page.
    pub fn list_tree_items_with_key(
        conn: &Connection,
        options: &TreeNotesQueryOptions,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<TreeNoteItem>, StorageError> {
        let mut sql = String::from(
            "SELECT n.id, n.title, n.format, n.notebook_id, n.is_favorite, n.is_pinned,
                    n.is_hidden, n.is_deleted, n.modified_at, n.deleted_at
             FROM notes n",
        );
        let mut params_vec: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(tag_id) = options.tag_id {
            sql.push_str(" INNER JOIN note_tags nt ON nt.note_id = n.id WHERE nt.tag_id = ?");
            params_vec.push(rusqlite::types::Value::Text(tag_id.to_string()));
            if options.trashed_only {
                sql.push_str(" AND n.is_deleted = 1");
            } else {
                sql.push_str(" AND n.is_deleted = 0");
            }
        } else if options.trashed_only {
            sql.push_str(" WHERE n.is_deleted = 1");
        } else {
            sql.push_str(" WHERE n.is_deleted = 0");
        }

        if !options.include_hidden {
            sql.push_str(" AND n.is_hidden = 0");
        }

        if !options.trashed_only {
            if options.favorites_only {
                sql.push_str(" AND n.is_favorite = 1");
            }
            if options.unfiled_only {
                sql.push_str(" AND n.notebook_id IS NULL");
            } else if let Some(nb_id) = options.notebook_id {
                sql.push_str(" AND n.notebook_id = ?");
                params_vec.push(rusqlite::types::Value::Text(nb_id.to_string()));
            }
        }

        // When titles are encrypted, SQL ORDER BY title would sort ciphertext.
        // In that case only, decrypt short titles in Rust, sort, then paginate.
        let sort_in_rust = options.sort == TreeSortOrder::Title && dek.is_some();

        if !sort_in_rust {
            match (options.trashed_only, options.sort) {
                (true, TreeSortOrder::Modified) => {
                    sql.push_str(" ORDER BY COALESCE(n.deleted_at, n.modified_at) DESC, n.id ASC");
                }
                (true, TreeSortOrder::Title) => {
                    sql.push_str(" ORDER BY LOWER(n.title) ASC, n.id ASC");
                }
                (false, TreeSortOrder::Modified) => {
                    sql.push_str(" ORDER BY n.is_pinned DESC, n.modified_at DESC, n.id ASC");
                }
                (false, TreeSortOrder::Title) => {
                    sql.push_str(" ORDER BY n.is_pinned DESC, LOWER(n.title) ASC, n.id ASC");
                }
            }

            if let Some(limit) = options.limit {
                sql.push_str(" LIMIT ? OFFSET ?");
                params_vec.push(rusqlite::types::Value::Integer(limit as i64));
                params_vec.push(rusqlite::types::Value::Integer(
                    options.offset.unwrap_or(0) as i64,
                ));
            }
        }

        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params_vec))?;
        let mut items = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let raw_title: String = row.get(1)?;
            let title = Self::decrypt_field_if_encrypted(&raw_title, &id, "title", dek)?;
            let format: String = row.get(2)?;
            let notebook_id: Option<String> = row.get(3)?;
            let is_favorite: i64 = row.get(4)?;
            let is_pinned: i64 = row.get(5)?;
            let is_hidden: i64 = row.get(6)?;
            let is_deleted: i64 = row.get(7)?;
            let modified_at: String = row.get(8)?;
            let deleted_at: Option<String> = row.get(9)?;
            items.push(TreeNoteItem {
                id,
                title,
                format,
                notebook_id,
                is_favorite: is_favorite != 0,
                is_pinned: is_pinned != 0,
                is_hidden: is_hidden != 0,
                is_deleted: is_deleted != 0,
                modified_at,
                deleted_at,
                attachment_count: 0,
            });
        }

        if sort_in_rust {
            if options.trashed_only {
                items.sort_by(|a, b| {
                    a.title
                        .to_lowercase()
                        .cmp(&b.title.to_lowercase())
                        .then_with(|| a.id.cmp(&b.id))
                });
            } else {
                items.sort_by(|a, b| {
                    b.is_pinned
                        .cmp(&a.is_pinned)
                        .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                        .then_with(|| a.id.cmp(&b.id))
                });
            }
            if let Some(limit) = options.limit {
                let offset = options.offset.unwrap_or(0);
                if offset >= items.len() {
                    items.clear();
                } else {
                    let end = offset.saturating_add(limit).min(items.len());
                    items = items.split_off(offset);
                    items.truncate(end - offset);
                }
            }
        }

        // Batch-load attachment counts ONLY for the final returned page via idx_attachments_note_id.
        if !items.is_empty() {
            let placeholders = vec!["?"; items.len()].join(",");
            let count_sql = format!(
                "SELECT note_id, COUNT(1) FROM attachments WHERE note_id IN ({placeholders}) GROUP BY note_id"
            );
            let id_params: Vec<rusqlite::types::Value> = items
                .iter()
                .map(|item| rusqlite::types::Value::Text(item.id.clone()))
                .collect();
            let mut count_stmt = conn.prepare(&count_sql)?;
            let mut counts_map = std::collections::HashMap::new();
            let mut count_rows = count_stmt.query(rusqlite::params_from_iter(id_params))?;
            while let Some(r) = count_rows.next()? {
                let note_id: String = r.get(0)?;
                let cnt: i64 = r.get(1)?;
                counts_map.insert(note_id, cnt.max(0) as usize);
            }
            for item in &mut items {
                if let Some(&cnt) = counts_map.get(&item.id) {
                    item.attachment_count = cnt;
                }
            }
        }

        Ok(items)
    }

    pub fn list_filtered_with_key(
        conn: &Connection,
        include_deleted: bool,
        notebook_id: Option<&str>,
        unfiled_only: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_filtered_options(
            conn,
            &ListNotesQueryOptions {
                include_deleted,
                notebook_id,
                unfiled_only,
                limit: None,
                offset: None,
                content_limit: None,
                include_hidden: false,
            },
            dek,
        )
    }

    pub fn update(conn: &Connection, id: &str, dto: UpdateNoteDto) -> Result<Note, StorageError> {
        Self::update_with_key(conn, id, dto, None)
    }

    pub fn update_with_key(
        conn: &Connection,
        id: &str,
        dto: UpdateNoteDto,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        let existing = Self::get_by_id_with_key(conn, id, dek)?
            .ok_or_else(|| StorageError::NotFound(format!("Note with id '{id}' not found")))?;

        if existing.is_deleted && dto.is_deleted != Some(false) {
            return Err(StorageError::Validation(
                "Cannot update a note that is in the trash. Restore it first.".to_string(),
            ));
        }

        let now = chrono::Utc::now().to_rfc3339();
        let title_changed = dto.title.as_deref().is_some_and(|t| t != existing.title);
        let content_changed = dto.content.as_deref().is_some_and(|c| c != existing.content);
        let description_changed = dto
            .description
            .as_deref()
            .is_some_and(|d| d != existing.description);

        let title = dto.title.unwrap_or(existing.title);
        let description = dto.description.unwrap_or(existing.description);
        let content = dto.content.unwrap_or(existing.content);
        if title_changed {
            crate::storage::limits::validate_note_title(Some(&title))?;
        }
        if description_changed {
            crate::storage::limits::validate_note_description(Some(&description))?;
        }
        if content_changed {
            crate::storage::limits::validate_note_content(Some(&content))?;
        }
        let format = dto.format.unwrap_or(existing.format);
        let notebook_id = dto.notebook_id.or(existing.notebook_id);
        let is_favorite = dto.is_favorite.unwrap_or(existing.is_favorite);
        let is_pinned = dto.is_pinned.unwrap_or(existing.is_pinned);
        let is_deleted = dto.is_deleted.unwrap_or(existing.is_deleted);
        let is_hidden = dto.is_hidden.unwrap_or(existing.is_hidden);
        let deleted_at = if is_deleted && !existing.is_deleted {
            Some(now.clone())
        } else if !is_deleted {
            None
        } else {
            existing.deleted_at
        };

        // Fast path: when neither title nor content changed, skip re-encrypting the body/preview
        // and omit `title, content` from the UPDATE so the FTS5 trigger (`notes_fts_au`) does not fire.
        if !title_changed && !content_changed {
            if description_changed {
                let stored_description = if description.is_empty() {
                    String::new()
                } else {
                    Self::encrypt_field_if_needed(&description, id, "description", dek)?
                };
                conn.execute(
                    "UPDATE notes
                     SET description = ?1, format = ?2, notebook_id = ?3,
                         modified_at = ?4, is_favorite = ?5, is_pinned = ?6,
                         is_deleted = ?7, deleted_at = ?8, is_hidden = ?9
                     WHERE id = ?10",
                    params![
                        stored_description,
                        format,
                        notebook_id,
                        now,
                        if is_favorite { 1 } else { 0 },
                        if is_pinned { 1 } else { 0 },
                        if is_deleted { 1 } else { 0 },
                        deleted_at,
                        if is_hidden { 1 } else { 0 },
                        id,
                    ],
                )?;
            } else {
                conn.execute(
                    "UPDATE notes
                     SET format = ?1, notebook_id = ?2,
                         modified_at = ?3, is_favorite = ?4, is_pinned = ?5,
                         is_deleted = ?6, deleted_at = ?7, is_hidden = ?8
                     WHERE id = ?9",
                    params![
                        format,
                        notebook_id,
                        now,
                        if is_favorite { 1 } else { 0 },
                        if is_pinned { 1 } else { 0 },
                        if is_deleted { 1 } else { 0 },
                        deleted_at,
                        if is_hidden { 1 } else { 0 },
                        id,
                    ],
                )?;
            }
        } else {
            let (plain_preview, content_chars) = compute_stored_preview(&content);
            let stored_title = Self::encrypt_field_if_needed(&title, id, "title", dek)?;
            let stored_content = Self::encrypt_field_if_needed(&content, id, "content", dek)?;
            let stored_preview = Self::encrypt_field_if_needed(&plain_preview, id, "preview", dek)?;

            if description_changed {
                let stored_description = if description.is_empty() {
                    String::new()
                } else {
                    Self::encrypt_field_if_needed(&description, id, "description", dek)?
                };
                conn.execute(
                    "UPDATE notes
                     SET title = ?1, description = ?2, content = ?3, preview = ?4, content_chars = ?5, format = ?6, notebook_id = ?7,
                         modified_at = ?8, is_favorite = ?9, is_pinned = ?10,
                         is_deleted = ?11, deleted_at = ?12, is_hidden = ?13
                     WHERE id = ?14",
                    params![
                        stored_title,
                        stored_description,
                        stored_content,
                        stored_preview,
                        content_chars,
                        format,
                        notebook_id,
                        now,
                        if is_favorite { 1 } else { 0 },
                        if is_pinned { 1 } else { 0 },
                        if is_deleted { 1 } else { 0 },
                        deleted_at,
                        if is_hidden { 1 } else { 0 },
                        id,
                    ],
                )?;
            } else {
                conn.execute(
                    "UPDATE notes
                     SET title = ?1, content = ?2, preview = ?3, content_chars = ?4, format = ?5, notebook_id = ?6,
                         modified_at = ?7, is_favorite = ?8, is_pinned = ?9,
                         is_deleted = ?10, deleted_at = ?11, is_hidden = ?12
                     WHERE id = ?13",
                    params![
                        stored_title,
                        stored_content,
                        stored_preview,
                        content_chars,
                        format,
                        notebook_id,
                        now,
                        if is_favorite { 1 } else { 0 },
                        if is_pinned { 1 } else { 0 },
                        if is_deleted { 1 } else { 0 },
                        deleted_at,
                        if is_hidden { 1 } else { 0 },
                        id,
                    ],
                )?;
            }
        }

        Ok(Note {
            id: id.to_string(),
            title,
            description,
            content,
            format,
            notebook_id,
            created_at: existing.created_at,
            modified_at: now,
            is_favorite,
            is_pinned,
            is_deleted,
            deleted_at,
            is_hidden,
        })
    }

    /// Soft deletes an active note, transitioning its lifecycle state to Trashed (Phase 8, Task 5).
    pub fn soft_delete(conn: &Connection, id: &str) -> Result<Note, StorageError> {
        Self::soft_delete_with_key(conn, id, None)
    }

    pub fn soft_delete_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        let existing = Self::get_by_id_with_key(conn, id, dek)?
            .ok_or_else(|| StorageError::NotFound(format!("Note with id '{id}' not found")))?;

        if existing.is_deleted {
            return Err(StorageError::Conflict(format!(
                "Note with id '{id}' is already in Trash"
            )));
        }

        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE notes SET is_deleted = 1, deleted_at = ?1, modified_at = ?1 WHERE id = ?2 AND is_deleted = 0",
            params![now, id],
        )?;

        let mut updated = existing;
        updated.is_deleted = true;
        updated.deleted_at = Some(now.clone());
        updated.modified_at = now;
        Ok(updated)
    }

    pub fn delete(conn: &Connection, id: &str, soft: bool) -> Result<bool, StorageError> {
        if soft {
            let now = chrono::Utc::now().to_rfc3339();
            let rows_affected = conn.execute(
                "UPDATE notes SET is_deleted = 1, deleted_at = ?1, modified_at = ?1 WHERE id = ?2",
                params![now, id],
            )?;
            Ok(rows_affected > 0)
        } else {
            let rows_affected = conn.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
            Ok(rows_affected > 0)
        }
    }

    /// Restores a trashed note back to active state (Phase 8, Task 6).
    pub fn restore(conn: &Connection, id: &str) -> Result<Note, StorageError> {
        Self::restore_with_key(conn, id, None)
    }

    pub fn restore_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        let existing = Self::get_by_id_with_key(conn, id, dek)?
            .ok_or_else(|| StorageError::NotFound(format!("Note with id '{id}' not found")))?;

        if !existing.is_deleted {
            // Already active: safe idempotent operation (Task 38 & Task 6)
            return Ok(existing);
        }

        let now = chrono::Utc::now().to_rfc3339();

        // Defensive check: if original notebook was removed while note was trashed, unfile safely
        let effective_notebook_id = if let Some(ref nb_id) = existing.notebook_id {
            let exists: bool = conn.query_row(
                "SELECT COUNT(1) FROM notebooks WHERE id = ?1",
                params![nb_id],
                |r| r.get::<_, i64>(0),
            )? > 0;
            if exists {
                Some(nb_id.clone())
            } else {
                None
            }
        } else {
            None
        };

        conn.execute(
            "UPDATE notes
             SET is_deleted = 0, deleted_at = NULL, notebook_id = ?1, modified_at = ?2
             WHERE id = ?3 AND is_deleted = 1",
            params![effective_notebook_id, now, id],
        )?;

        let mut restored = existing;
        restored.is_deleted = false;
        restored.deleted_at = None;
        restored.notebook_id = effective_notebook_id;
        restored.modified_at = now;
        Ok(restored)
    }

    pub fn move_to_notebook(
        conn: &Connection,
        id: &str,
        notebook_id: Option<&str>,
    ) -> Result<Note, StorageError> {
        Self::move_to_notebook_with_key(conn, id, notebook_id, None)
    }

    pub fn move_to_notebook_with_key(
        conn: &Connection,
        id: &str,
        notebook_id: Option<&str>,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        let existing = Self::get_by_id_with_key(conn, id, dek)?
            .ok_or_else(|| StorageError::NotFound(format!("Note with id '{id}' not found")))?;

        if let Some(target_nb_id) = notebook_id {
            let nb_exists: bool = conn.query_row(
                "SELECT COUNT(1) FROM notebooks WHERE id = ?1",
                params![target_nb_id],
                |row| row.get::<_, i64>(0),
            )? > 0;

            if !nb_exists {
                return Err(StorageError::Validation(format!(
                    "Notebook with id '{target_nb_id}' does not exist"
                )));
            }
        }

        let now = chrono::Utc::now().to_rfc3339();

        conn.execute(
            "UPDATE notes
             SET notebook_id = ?1, modified_at = ?2
             WHERE id = ?3",
            params![notebook_id, now, id],
        )?;

        let mut updated = existing;
        updated.notebook_id = notebook_id.map(|s| s.to_string());
        updated.modified_at = now;
        Ok(updated)
    }

    /// Updates a single boolean flag column without decrypting, re-encrypting, or rewriting
    /// title/content (and without triggering FTS5 re-indexing).
    fn set_bool_flag_with_key(
        conn: &Connection,
        id: &str,
        column: &'static str,
        value: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        let is_deleted: bool = conn
            .query_row(
                "SELECT is_deleted FROM notes WHERE id = ?1",
                params![id],
                |r| Ok(r.get::<_, i32>(0)? != 0),
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => {
                    StorageError::NotFound(format!("Note with id '{id}' not found"))
                }
                other => StorageError::Database(other),
            })?;

        if is_deleted {
            return Err(StorageError::Validation(
                "Cannot update a note that is in the trash. Restore it first.".to_string(),
            ));
        }

        let now = chrono::Utc::now().to_rfc3339();
        let sql = format!("UPDATE notes SET {column} = ?1, modified_at = ?2 WHERE id = ?3");
        conn.execute(&sql, params![if value { 1 } else { 0 }, now, id])?;

        Self::get_by_id_with_key(conn, id, dek)?
            .ok_or_else(|| StorageError::NotFound(format!("Note with id '{id}' not found")))
    }

    /// Toggles a single boolean flag column without double-decrypting or re-encrypting content.
    fn toggle_bool_flag_with_key(
        conn: &Connection,
        id: &str,
        column: &'static str,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        let query = format!("SELECT {column}, is_deleted FROM notes WHERE id = ?1");
        let (current, is_deleted): (bool, bool) = conn
            .query_row(&query, params![id], |r| {
                Ok((r.get::<_, i32>(0)? != 0, r.get::<_, i32>(1)? != 0))
            })
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => {
                    StorageError::NotFound(format!("Note with id '{id}' not found"))
                }
                other => StorageError::Database(other),
            })?;

        if is_deleted {
            return Err(StorageError::Validation(
                "Cannot update a note that is in the trash. Restore it first.".to_string(),
            ));
        }

        let now = chrono::Utc::now().to_rfc3339();
        let sql = format!("UPDATE notes SET {column} = ?1, modified_at = ?2 WHERE id = ?3");
        conn.execute(&sql, params![if !current { 1 } else { 0 }, now, id])?;

        Self::get_by_id_with_key(conn, id, dek)?
            .ok_or_else(|| StorageError::NotFound(format!("Note with id '{id}' not found")))
    }

    pub fn set_favorite(
        conn: &Connection,
        id: &str,
        is_favorite: bool,
    ) -> Result<Note, StorageError> {
        Self::set_favorite_with_key(conn, id, is_favorite, None)
    }

    pub fn set_favorite_with_key(
        conn: &Connection,
        id: &str,
        is_favorite: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        Self::set_bool_flag_with_key(conn, id, "is_favorite", is_favorite, dek)
    }

    pub fn toggle_favorite(conn: &Connection, id: &str) -> Result<Note, StorageError> {
        Self::toggle_favorite_with_key(conn, id, None)
    }

    pub fn toggle_favorite_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        Self::toggle_bool_flag_with_key(conn, id, "is_favorite", dek)
    }

    pub fn set_pinned(conn: &Connection, id: &str, is_pinned: bool) -> Result<Note, StorageError> {
        Self::set_pinned_with_key(conn, id, is_pinned, None)
    }

    pub fn set_pinned_with_key(
        conn: &Connection,
        id: &str,
        is_pinned: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        Self::set_bool_flag_with_key(conn, id, "is_pinned", is_pinned, dek)
    }

    pub fn toggle_pinned(conn: &Connection, id: &str) -> Result<Note, StorageError> {
        Self::toggle_pinned_with_key(conn, id, None)
    }

    pub fn toggle_pinned_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        Self::toggle_bool_flag_with_key(conn, id, "is_pinned", dek)
    }

    pub fn set_hidden(conn: &Connection, id: &str, is_hidden: bool) -> Result<Note, StorageError> {
        Self::set_hidden_with_key(conn, id, is_hidden, None)
    }

    pub fn set_hidden_with_key(
        conn: &Connection,
        id: &str,
        is_hidden: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        Self::set_bool_flag_with_key(conn, id, "is_hidden", is_hidden, dek)
    }

    pub fn toggle_hidden(conn: &Connection, id: &str) -> Result<Note, StorageError> {
        Self::toggle_hidden_with_key(conn, id, None)
    }

    pub fn toggle_hidden_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, StorageError> {
        Self::toggle_bool_flag_with_key(conn, id, "is_hidden", dek)
    }

    pub fn list_favorites(conn: &Connection) -> Result<Vec<Note>, StorageError> {
        Self::list_favorites_with_key(conn, None)
    }

    pub fn list_favorites_with_key(
        conn: &Connection,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_favorites_with_options(conn, None, dek)
    }

    pub fn list_favorites_with_options(
        conn: &Connection,
        content_limit: Option<usize>,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_favorites_page_with_options_and_hidden(
            conn,
            None,
            None,
            content_limit,
            false,
            dek,
        )
    }

    pub fn list_favorites_page_with_options(
        conn: &Connection,
        limit: Option<usize>,
        offset: Option<usize>,
        content_limit: Option<usize>,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_favorites_page_with_options_and_hidden(
            conn,
            limit,
            offset,
            content_limit,
            false,
            dek,
        )
    }

    pub fn list_favorites_page_with_options_and_hidden(
        conn: &Connection,
        limit: Option<usize>,
        offset: Option<usize>,
        content_limit: Option<usize>,
        include_hidden: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        let use_preview = content_limit.is_some_and(|max_len| max_len <= STORED_PREVIEW_CHARS);
        let mut sql = if use_preview {
            String::from(
                "SELECT id, title, preview, format, notebook_id, created_at, modified_at,
                        is_favorite, is_pinned, is_deleted, deleted_at, is_hidden,
                        CASE WHEN preview IS NULL THEN content ELSE NULL END
                 FROM notes
                 WHERE is_deleted = 0 AND is_favorite = 1",
            )
        } else {
            String::from(
                "SELECT id, title, content, format, notebook_id, created_at, modified_at,
                        is_favorite, is_pinned, is_deleted, deleted_at, is_hidden, description
                 FROM notes
                 WHERE is_deleted = 0 AND is_favorite = 1",
            )
        };
        if !include_hidden {
            sql.push_str(" AND is_hidden = 0");
        }
        sql.push_str(" ORDER BY is_pinned DESC, modified_at DESC, id ASC");
        if limit.is_some() {
            sql.push_str(" LIMIT ?1 OFFSET ?2");
        }
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = if let Some(limit) = limit {
            stmt.query(params![limit as i64, offset.unwrap_or(0) as i64])?
        } else {
            stmt.query([])?
        };
        let mut notes = Vec::new();
        while let Some(row) = rows.next()? {
            if use_preview {
                notes.push(Self::map_preview_row_with_key(
                    row,
                    dek,
                    content_limit.unwrap_or(STORED_PREVIEW_CHARS),
                )?);
            } else {
                let mut note = Self::map_row_with_key(row, dek)?;
                if let Some(max_len) = content_limit {
                    truncate_chars_in_place(&mut note.content, max_len);
                }
                notes.push(note);
            }
        }
        Ok(notes)
    }

    pub fn list_by_tag(conn: &Connection, tag_id: &str) -> Result<Vec<Note>, StorageError> {
        Self::list_by_tag_with_key(conn, tag_id, None)
    }

    pub fn list_by_tag_with_key(
        conn: &Connection,
        tag_id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_by_tag_with_options(conn, tag_id, None, dek)
    }

    pub fn list_by_tag_with_options(
        conn: &Connection,
        tag_id: &str,
        content_limit: Option<usize>,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_by_tag_page_with_options(conn, tag_id, None, None, content_limit, dek)
    }

    pub fn list_by_tag_page_with_options(
        conn: &Connection,
        tag_id: &str,
        limit: Option<usize>,
        offset: Option<usize>,
        content_limit: Option<usize>,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        Self::list_by_tag_page_with_options_and_hidden(
            conn,
            tag_id,
            limit,
            offset,
            content_limit,
            false,
            dek,
        )
    }

    pub fn list_by_tag_page_with_options_and_hidden(
        conn: &Connection,
        tag_id: &str,
        limit: Option<usize>,
        offset: Option<usize>,
        content_limit: Option<usize>,
        include_hidden: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Note>, StorageError> {
        let use_preview = content_limit.is_some_and(|max_len| max_len <= STORED_PREVIEW_CHARS);
        let mut sql = if use_preview {
            String::from(
                "SELECT n.id, n.title, n.preview, n.format, n.notebook_id, n.created_at, n.modified_at,
                        n.is_favorite, n.is_pinned, n.is_deleted, n.deleted_at, n.is_hidden,
                        CASE WHEN n.preview IS NULL THEN n.content ELSE NULL END
                 FROM note_tags nt
                 CROSS JOIN notes n ON n.id = nt.note_id
                 WHERE nt.tag_id = ?1
                   AND n.is_deleted = 0",
            )
        } else {
            String::from(
                "SELECT n.id, n.title, n.content, n.format, n.notebook_id, n.created_at, n.modified_at,
                        n.is_favorite, n.is_pinned, n.is_deleted, n.deleted_at, n.is_hidden, n.description
                 FROM note_tags nt
                 CROSS JOIN notes n ON n.id = nt.note_id
                 WHERE nt.tag_id = ?1
                   AND n.is_deleted = 0",
            )
        };
        if !include_hidden {
            sql.push_str(" AND n.is_hidden = 0");
        }
        sql.push_str(" ORDER BY n.is_pinned DESC, n.modified_at DESC, n.id ASC");
        if limit.is_some() {
            sql.push_str(" LIMIT ?2 OFFSET ?3");
        }

        let mut stmt = conn.prepare(&sql)?;
        let mut rows = if let Some(limit) = limit {
            stmt.query(params![tag_id, limit as i64, offset.unwrap_or(0) as i64])?
        } else {
            stmt.query(params![tag_id])?
        };
        let mut notes = Vec::new();
        while let Some(row) = rows.next()? {
            if use_preview {
                notes.push(Self::map_preview_row_with_key(
                    row,
                    dek,
                    content_limit.unwrap_or(STORED_PREVIEW_CHARS),
                )?);
            } else {
                let mut note = Self::map_row_with_key(row, dek)?;
                if let Some(max_len) = content_limit {
                    truncate_chars_in_place(&mut note.content, max_len);
                }
                notes.push(note);
            }
        }
        Ok(notes)
    }

    pub fn get_metadata(
        conn: &Connection,
        id: &str,
    ) -> Result<Option<crate::storage::models::NoteMetadata>, StorageError> {
        Self::get_metadata_with_key(conn, id, None)
    }

    pub fn get_metadata_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Option<crate::storage::models::NoteMetadata>, StorageError> {
        let note = match Self::get_by_id_with_key(conn, id, dek)? {
            Some(n) => n,
            None => return Ok(None),
        };
        let tags = crate::storage::repositories::tags::TagRepository::get_tags_for_note(conn, id)?;
        let mut metadata = crate::storage::models::NoteMetadata::from_note_and_tags(&note, tags);
        if let Some(ref nb_id) = note.notebook_id {
            let path =
                crate::storage::repositories::notebooks::NotebookRepository::get_hierarchy_path(
                    conn, nb_id,
                )?;
            metadata.notebook_path = Some(path);
        }
        Ok(Some(metadata))
    }

    /// Returns the human-readable notebook path for a note (or "Unfiled" if unassigned).
    pub fn get_notebook_path(conn: &Connection, note_id: &str) -> Result<String, StorageError> {
        let mut stmt = conn.prepare("SELECT notebook_id FROM notes WHERE id = ?1")?;
        let nb_id_opt: Option<String> =
            stmt.query_row(params![note_id], |r| r.get(0))
                .map_err(|e| {
                    if e == rusqlite::Error::QueryReturnedNoRows {
                        StorageError::NotFound(format!("Note with id '{note_id}' not found"))
                    } else {
                        StorageError::Database(e)
                    }
                })?;
        match nb_id_opt {
            Some(ref nb_id) => {
                crate::storage::repositories::notebooks::NotebookRepository::get_hierarchy_path(
                    conn, nb_id,
                )
            }
            None => Ok("Unfiled".to_string()),
        }
    }
}

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
