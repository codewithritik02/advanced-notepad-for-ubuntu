use crate::storage::attachment_storage::AttachmentStorage;
use crate::storage::crypto::SecretBytes;
use crate::storage::errors::{StorageError, TrashError};
use crate::storage::models::{EmptyTrashResult, Note, PermanentDeleteResult};
use crate::storage::repositories::NoteRepository;
use rusqlite::{params, Connection, OptionalExtension};

/// High-level domain service that coordinates note lifecycle operations (Phase 8: Trash & Recovery)
pub struct TrashService;

impl TrashService {
    /// Validates note ID format, ensuring it is non-empty and contains no path separators or traversal characters.
    fn validate_note_id(note_id: &str) -> Result<&str, TrashError> {
        let trimmed_id = note_id.trim();
        if trimmed_id.is_empty() {
            return Err(TrashError::InvalidRequest(
                "Note ID cannot be empty".to_string(),
            ));
        }
        if trimmed_id.contains('/') || trimmed_id.contains('\\') || trimmed_id.contains("..") {
            return Err(TrashError::InvalidRequest(
                "Invalid note ID format".to_string(),
            ));
        }
        Ok(trimmed_id)
    }

    /// Moves an active note into Trash (Phase 8, Task 5: Soft-Delete Service).
    pub fn soft_delete(conn: &Connection, note_id: &str) -> Result<Note, TrashError> {
        let trimmed_id = Self::validate_note_id(note_id)?;

        let existing = match NoteRepository::get_by_id(conn, trimmed_id)? {
            Some(n) => n,
            None => {
                return Err(TrashError::NoteNotFound(format!(
                    "Note with id '{trimmed_id}' not found"
                )))
            }
        };

        if existing.is_deleted {
            return Err(TrashError::InvalidState(format!(
                "Note with id '{trimmed_id}' is already in Trash"
            )));
        }

        let updated = NoteRepository::soft_delete(conn, trimmed_id)?;
        Ok(updated)
    }

    pub fn soft_delete_with_key(
        conn: &Connection,
        note_id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, TrashError> {
        let trimmed_id = Self::validate_note_id(note_id)?;

        let existing = match NoteRepository::get_by_id_with_key(conn, trimmed_id, dek)? {
            Some(n) => n,
            None => {
                return Err(TrashError::NoteNotFound(format!(
                    "Note with id '{trimmed_id}' not found"
                )))
            }
        };

        if existing.is_deleted {
            return Err(TrashError::InvalidState(format!(
                "Note with id '{trimmed_id}' is already in Trash"
            )));
        }

        let updated = NoteRepository::soft_delete_with_key(conn, trimmed_id, dek)?;
        Ok(updated)
    }

    /// Restores a trashed note back to active state (Phase 8, Task 6: Restore Service).
    pub fn restore(conn: &Connection, note_id: &str) -> Result<Note, TrashError> {
        let trimmed_id = Self::validate_note_id(note_id)?;

        let existing = match NoteRepository::get_by_id(conn, trimmed_id)? {
            Some(n) => n,
            None => {
                return Err(TrashError::NoteNotFound(format!(
                    "Note with id '{trimmed_id}' not found"
                )))
            }
        };

        if !existing.is_deleted {
            return Err(TrashError::InvalidState(format!(
                "Note with id '{trimmed_id}' is not in Trash"
            )));
        }

        let restored = NoteRepository::restore(conn, trimmed_id)?;
        Ok(restored)
    }

    pub fn restore_with_key(
        conn: &Connection,
        note_id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Note, TrashError> {
        let trimmed_id = Self::validate_note_id(note_id)?;

        let existing = match NoteRepository::get_by_id_with_key(conn, trimmed_id, dek)? {
            Some(n) => n,
            None => {
                return Err(TrashError::NoteNotFound(format!(
                    "Note with id '{trimmed_id}' not found"
                )))
            }
        };

        if !existing.is_deleted {
            return Err(TrashError::InvalidState(format!(
                "Note with id '{trimmed_id}' is not in Trash"
            )));
        }

        let restored = NoteRepository::restore_with_key(conn, trimmed_id, dek)?;
        Ok(restored)
    }

    /// Permanently removes a note, its cascade associations, and managed attachment files (Phase 8, Task 7: Safe Permanent Deletion).
    pub fn permanently_delete_note(
        conn: &Connection,
        storage: &AttachmentStorage,
        note_id: &str,
    ) -> Result<PermanentDeleteResult, TrashError> {
        let trimmed_id = Self::validate_note_id(note_id)?;

        let is_deleted: Option<bool> = conn
            .query_row(
                "SELECT is_deleted FROM notes WHERE id = ?1",
                params![trimmed_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(StorageError::Database)?;

        let is_deleted = match is_deleted {
            Some(d) => d,
            None => {
                return Err(TrashError::NoteNotFound(format!(
                    "Note with id '{trimmed_id}' not found"
                )))
            }
        };

        if !is_deleted {
            return Err(TrashError::InvalidState(format!(
                "Note with id '{trimmed_id}' is active. Only trashed notes can be permanently deleted."
            )));
        }

        // 1. Remove note-related records from database FIRST (cascades note_tags, attachments, FTS triggers)
        let deleted = NoteRepository::delete(conn, trimmed_id, false)?;
        if !deleted {
            return Err(TrashError::NoteNotFound(format!(
                "Note with id '{trimmed_id}' was not found during final deletion"
            )));
        }

        // 2. Coordinate associated attachment file cleanup after DB commit
        let (attachment_cleanup_failed, cleanup_err) =
            match storage.remove_note_directory(trimmed_id) {
                Ok(()) => (false, None),
                Err(e) => (true, Some(e.user_friendly_message())),
            };

        Ok(PermanentDeleteResult {
            note_id: trimmed_id.to_string(),
            success: true,
            attachment_cleanup_failed,
            error_message: cleanup_err,
        })
    }

    /// Permanently removes all notes currently in Trash (Phase 8, Task 8: Empty-Trash Service).
    pub fn empty_trash(
        conn: &Connection,
        storage: &AttachmentStorage,
    ) -> Result<EmptyTrashResult, TrashError> {
        let trashed_notes = match NoteRepository::list_trashed(conn) {
            Ok(notes) => notes,
            Err(_) => {
                // If encrypted and locked, query trashed notes IDs safely
                let mut stmt = conn
                    .prepare("SELECT id, title, content, format, notebook_id, created_at, modified_at, is_favorite, is_pinned, is_deleted, deleted_at, is_hidden FROM notes WHERE is_deleted = 1")
                    .map_err(StorageError::Database)?;
                let stub_notes: Vec<Note> = stmt
                    .query_map([], |row| {
                        Ok(Note {
                            id: row.get(0)?,
                            title: String::new(),
                            description: String::new(),
                            content: String::new(),
                            format: row.get(3)?,
                            notebook_id: row.get(4)?,
                            created_at: row.get(5)?,
                            modified_at: row.get(6)?,
                            is_favorite: row.get::<_, i64>(7)? != 0,
                            is_pinned: row.get::<_, i64>(8)? != 0,
                            is_deleted: true,
                            deleted_at: row.get(10)?,
                            is_hidden: row.get::<_, i64>(11).unwrap_or(0) != 0,
                        })
                    })
                    .map_err(StorageError::Database)?
                    .collect::<Result<Vec<Note>, _>>()
                    .map_err(StorageError::Database)?;
                stub_notes
            }
        };

        if trashed_notes.is_empty() {
            return Ok(EmptyTrashResult {
                deleted_count: 0,
                failed_count: 0,
                attachment_cleanup_failures: Vec::new(),
                errors: Vec::new(),
            });
        }

        let mut deleted_count = 0;
        let mut failed_count = 0;
        let mut attachment_cleanup_failures = Vec::new();
        let mut errors = Vec::new();

        for note in trashed_notes {
            match Self::permanently_delete_note(conn, storage, &note.id) {
                Ok(perm_res) => {
                    deleted_count += 1;
                    if perm_res.attachment_cleanup_failed {
                        attachment_cleanup_failures.push(note.id.clone());
                        if let Some(msg) = perm_res.error_message {
                            errors.push(format!(
                                "Note {}: attachment cleanup issue: {}",
                                note.id, msg
                            ));
                        }
                    }
                }
                Err(err) => {
                    failed_count += 1;
                    errors.push(format!(
                        "Failed to delete note {}: {}",
                        note.id,
                        err.user_friendly_message()
                    ));
                }
            }
        }

        Ok(EmptyTrashResult {
            deleted_count,
            failed_count,
            attachment_cleanup_failures,
            errors,
        })
    }
}

#[cfg(test)]
#[path = "trash_tests.rs"]
mod tests;
