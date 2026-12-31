use rusqlite::{params, Connection};
use std::io::Write;
use std::path::{Path, PathBuf};

use super::{ImportExportService, MAX_BATCH_FILE_COUNT};
use crate::storage::crypto::SecretBytes;
use crate::storage::errors::StorageError;
use crate::storage::models::{
    ExportBatchRequest, ExportFileResult, ExportFormat, ExportItemStatus, ExportNoteMetadataItem,
    ExportProgress, ExportScope, ExportSelectionPreview, ExportSingleNoteRequest, ExportSummary,
    InterchangeDocument, InterchangeInternalLink, InterchangeNote,
};
use crate::storage::repositories::{
    AttachmentRepository, NoteRepository, NotebookRepository, SearchRepository, TagRepository,
};
use crate::storage::services::links::LinkParser;

#[derive(Debug, Clone)]
pub(crate) struct LightweightExportTarget {
    pub id: String,
    pub fallback_title: String,
    pub notebook_id: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct LightweightExportTargets {
    pub targets: Vec<LightweightExportTarget>,
    pub skipped_trashed_count: usize,
    pub skipped_missing_count: usize,
}

impl ImportExportService {
    /// Lightweight export target resolver that queries only `id`, `title`, `notebook_id`,
    /// and `is_deleted` — zero content decryption, zero per-note tag lookups, and zero
    /// per-note notebook hierarchy path queries.
    /// When encryption is enabled, `fallback_title` uses the note ID so raw ciphertext
    /// never leaks into progress/error metadata before the note is decrypted once.
    pub(crate) fn resolve_export_targets_lightweight(
        conn: &Connection,
        scope: &ExportScope,
    ) -> Result<LightweightExportTargets, StorageError> {
        let is_encrypted = SearchRepository::is_encryption_enabled(conn);
        let pick_fallback = |id: &str, raw_title: String| {
            if is_encrypted {
                id.to_string()
            } else {
                raw_title
            }
        };

        match scope {
            ExportScope::SingleNote { note_id } => {
                let row: Option<(String, String, Option<String>, i64)> = conn
                    .query_row(
                        "SELECT id, title, notebook_id, is_deleted FROM notes WHERE id = ?1",
                        params![note_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .ok();
                match row {
                    None => Ok(LightweightExportTargets {
                        targets: Vec::new(),
                        skipped_trashed_count: 0,
                        skipped_missing_count: 1,
                    }),
                    Some((_, _, _, is_deleted)) if is_deleted != 0 => Ok(LightweightExportTargets {
                        targets: Vec::new(),
                        skipped_trashed_count: 1,
                        skipped_missing_count: 0,
                    }),
                    Some((id, title, notebook_id, _)) => Ok(LightweightExportTargets {
                        targets: vec![LightweightExportTarget {
                            fallback_title: pick_fallback(&id, title),
                            id,
                            notebook_id,
                        }],
                        skipped_trashed_count: 0,
                        skipped_missing_count: 0,
                    }),
                }
            }
            ExportScope::SelectedNotes { note_ids } => {
                let mut seen_ids = std::collections::HashSet::new();
                let mut targets = Vec::new();
                let mut skipped_trashed_count = 0;
                let mut skipped_missing_count = 0;
                let mut stmt = conn.prepare(
                    "SELECT id, title, notebook_id, is_deleted FROM notes WHERE id = ?1",
                )?;
                for note_id in note_ids {
                    if !seen_ids.insert(note_id.clone()) {
                        continue;
                    }
                    let mut rows = stmt.query(params![note_id])?;
                    if let Some(row) = rows.next()? {
                        let id: String = row.get(0)?;
                        let title: String = row.get(1)?;
                        let notebook_id: Option<String> = row.get(2)?;
                        let is_deleted: i64 = row.get(3)?;
                        if is_deleted != 0 {
                            skipped_trashed_count += 1;
                        } else {
                            targets.push(LightweightExportTarget {
                                fallback_title: pick_fallback(&id, title),
                                id,
                                notebook_id,
                            });
                        }
                    } else {
                        skipped_missing_count += 1;
                    }
                }
                Ok(LightweightExportTargets {
                    targets,
                    skipped_trashed_count,
                    skipped_missing_count,
                })
            }
            ExportScope::Notebook {
                notebook_id,
                include_nested,
            } => {
                let _target_nb =
                    NotebookRepository::get_by_id(conn, notebook_id)?.ok_or_else(|| {
                        StorageError::NotFound(format!(
                            "Notebook with id '{notebook_id}' not found"
                        ))
                    })?;

                let target_notebook_ids = if *include_nested {
                    Self::get_descendant_notebook_ids(conn, notebook_id)?
                } else {
                    vec![notebook_id.clone()]
                };

                let mut targets = Vec::new();
                let mut skipped_trashed_count = 0;
                let mut active_stmt = conn.prepare(
                    "SELECT id, title, notebook_id FROM notes WHERE notebook_id = ?1 AND is_deleted = 0 ORDER BY modified_at DESC",
                )?;

                for nb_id in &target_notebook_ids {
                    let trashed_in_nb: usize = conn
                        .query_row(
                            "SELECT COUNT(1) FROM notes WHERE notebook_id = ?1 AND is_deleted = 1",
                            params![nb_id],
                            |r| r.get::<_, i64>(0).map(|c| c as usize),
                        )
                        .unwrap_or(0);
                    skipped_trashed_count += trashed_in_nb;

                    let rows = active_stmt.query_map(params![nb_id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<String>>(2)?,
                        ))
                    })?;
                    for row in rows {
                        let (id, title, nb) = row?;
                        targets.push(LightweightExportTarget {
                            fallback_title: pick_fallback(&id, title),
                            id,
                            notebook_id: nb,
                        });
                    }
                }

                Ok(LightweightExportTargets {
                    targets,
                    skipped_trashed_count,
                    skipped_missing_count: 0,
                })
            }
            ExportScope::AllNotes => {
                let skipped_trashed_count: usize = conn
                    .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 1", [], |r| {
                        r.get::<_, i64>(0).map(|c| c as usize)
                    })
                    .unwrap_or(0);

                let mut stmt = conn.prepare(
                    "SELECT id, title, notebook_id FROM notes WHERE is_deleted = 0 ORDER BY modified_at DESC",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                })?;
                let mut targets = Vec::new();
                for row in rows {
                    let (id, title, nb) = row?;
                    targets.push(LightweightExportTarget {
                        fallback_title: pick_fallback(&id, title),
                        id,
                        notebook_id: nb,
                    });
                }

                Ok(LightweightExportTargets {
                    targets,
                    skipped_trashed_count,
                    skipped_missing_count: 0,
                })
            }
            ExportScope::Unfiled => {
                let skipped_trashed_count: usize = conn
                    .query_row(
                        "SELECT COUNT(1) FROM notes WHERE is_deleted = 1 AND notebook_id IS NULL",
                        [],
                        |r| r.get::<_, i64>(0).map(|c| c as usize),
                    )
                    .unwrap_or(0);

                let mut stmt = conn.prepare(
                    "SELECT id, title FROM notes WHERE is_deleted = 0 AND notebook_id IS NULL ORDER BY modified_at DESC",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                let mut targets = Vec::new();
                for row in rows {
                    let (id, title) = row?;
                    targets.push(LightweightExportTarget {
                        fallback_title: pick_fallback(&id, title),
                        id,
                        notebook_id: None,
                    });
                }

                Ok(LightweightExportTargets {
                    targets,
                    skipped_trashed_count,
                    skipped_missing_count: 0,
                })
            }
        }
    }

    /// Sanitizes a note title to produce a safe filesystem filename.
    /// Strips illegal filesystem characters and control characters, strips leading dots (preventing hidden files),
    /// strips trailing dots/spaces, defensively prefixes Windows reserved device names, and caps length at 180 chars.
    pub fn sanitize_filename(title: &str) -> String {
        let illegal = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
        let cleaned: String = title
            .chars()
            .filter(|c| !c.is_control() && !illegal.contains(c))
            .collect();
        let trimmed = cleaned
            .trim()
            .trim_start_matches('.')
            .trim_end_matches(['.', ' ']);
        if trimmed.is_empty() {
            "Untitled Note".to_string()
        } else {
            let upper = trimmed.to_uppercase();
            let is_reserved = matches!(
                upper.as_str(),
                "CON"
                    | "PRN"
                    | "AUX"
                    | "NUL"
                    | "COM1"
                    | "COM2"
                    | "COM3"
                    | "COM4"
                    | "COM5"
                    | "COM6"
                    | "COM7"
                    | "COM8"
                    | "COM9"
                    | "LPT1"
                    | "LPT2"
                    | "LPT3"
                    | "LPT4"
                    | "LPT5"
                    | "LPT6"
                    | "LPT7"
                    | "LPT8"
                    | "LPT9"
            );
            let safe_name = if is_reserved {
                format!("_{trimmed}")
            } else {
                trimmed.to_string()
            };

            if safe_name.chars().count() > 180 {
                safe_name.chars().take(180).collect()
            } else {
                safe_name
            }
        }
    }

    /// Validates an export destination path against path traversal, empty paths,
    /// and ensures export destination is distinct from internal managed storage.
    pub fn validate_destination_path(path: &Path) -> Result<(), StorageError> {
        let path_str = path.to_string_lossy();
        if path_str.trim().is_empty() {
            return Err(StorageError::Validation(
                "Destination path cannot be empty".to_string(),
            ));
        }

        // Cross-platform check: handle Windows-style '\' as well as Unix '/'
        let normalized = path_str.replace('\\', "/");
        if normalized.split('/').any(|comp| comp == "..") {
            return Err(StorageError::Validation(
                "Path traversal ('..') is not permitted in export destinations".to_string(),
            ));
        }

        for component in path.components() {
            if let std::path::Component::ParentDir = component {
                return Err(StorageError::Validation(
                    "Path traversal ('..') is not permitted in export destinations".to_string(),
                ));
            }
        }

        if let Some(file_name) = path.file_name().and_then(|f| f.to_str()) {
            if file_name.eq_ignore_ascii_case("database.sqlite")
                || file_name.eq_ignore_ascii_case("database.sqlite-wal")
                || file_name.eq_ignore_ascii_case("database.sqlite-shm")
            {
                return Err(StorageError::Validation(
                    "Destination cannot target application database files".to_string(),
                ));
            }
        }

        Ok(())
    }

    /// Safely writes content to `dest_path` using an atomic write pattern (Phase 10, Task 18):
    /// 1. Verifies that `dest_path` is not a directory.
    /// 2. Ensures parent directory exists and is accessible.
    /// 3. Writes payload to a hidden temporary file in the destination directory (`.tmp_<file_name>_<uuid>.part`).
    /// 4. Flushes and syncs data to disk before committing.
    /// 5. Atomically replaces `dest_path` using `std::fs::rename` (with safe fallback if atomic replace is unavailable).
    /// 6. Utilizes RAII cleanup guard to guarantee temporary files are removed on error, cancellation, or failure.
    /// 7. Never truncates or damages an existing file before replacement data is completely prepared and committed.
    pub fn write_file_atomically(dest_path: &Path, content: &[u8]) -> Result<(), StorageError> {
        if dest_path.is_dir() {
            return Err(StorageError::Validation(format!(
                "Destination path '{}' is a directory, not a file",
                dest_path.display()
            )));
        }

        let parent = dest_path.parent().unwrap_or_else(|| Path::new("."));
        if !parent.as_os_str().is_empty() && !parent.exists() {
            std::fs::create_dir_all(parent)?;
        }

        let file_name = dest_path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or("export");

        let temp_filename = format!(".tmp_{}_{}.part", file_name, uuid::Uuid::new_v4());
        let temp_path = parent.join(temp_filename);

        struct TempCleanup<'a> {
            path: &'a Path,
            committed: bool,
        }

        impl<'a> Drop for TempCleanup<'a> {
            fn drop(&mut self) {
                if !self.committed && self.path.exists() {
                    let _ = std::fs::remove_file(self.path);
                }
            }
        }

        let mut cleanup = TempCleanup {
            path: &temp_path,
            committed: false,
        };

        // Write content to temporary file
        {
            let mut file = std::fs::File::create(&temp_path).map_err(|e| {
                if let Some(28) = e.raw_os_error() {
                    StorageError::Io(std::io::Error::other(
                        "Insufficient disk space to complete export.",
                    ))
                } else {
                    StorageError::Io(e)
                }
            })?;
            file.write_all(content).map_err(|e| {
                if let Some(28) = e.raw_os_error() {
                    StorageError::Io(std::io::Error::other(
                        "Insufficient disk space to complete export.",
                    ))
                } else {
                    StorageError::Io(e)
                }
            })?;
            file.flush().map_err(|e| {
                if let Some(28) = e.raw_os_error() {
                    StorageError::Io(std::io::Error::other(
                        "Insufficient disk space to complete export.",
                    ))
                } else {
                    StorageError::Io(e)
                }
            })?;
            // Replacing an existing file must not change who can read it: keep its permissions
            if let Ok(existing) = std::fs::metadata(dest_path) {
                let _ = file.set_permissions(existing.permissions());
            }
            let _ = file.sync_all(); // best effort fsync to commit data to disk
        }

        let dest_existed = dest_path.exists();

        // Atomically rename temporary file to destination path
        match std::fs::rename(&temp_path, dest_path) {
            Ok(_) => {
                cleanup.committed = true;
                Ok(())
            }
            Err(rename_err) => {
                // If rename failed (e.g. cross-filesystem or OS restriction), attempt safe copy fallback
                match std::fs::copy(&temp_path, dest_path) {
                    Ok(_) => {
                        let _ = std::fs::remove_file(&temp_path);
                        cleanup.committed = true;
                        Ok(())
                    }
                    Err(copy_err) => {
                        // Clean up a partially written *new* destination. A file that already
                        // existed is the user's own data and must never be deleted here.
                        if !dest_existed && dest_path.exists() {
                            let _ = std::fs::remove_file(dest_path);
                        }
                        if let Some(28) = copy_err.raw_os_error() {
                            Err(StorageError::Io(std::io::Error::other(
                                "Insufficient disk space to complete export.",
                            )))
                        } else {
                            Err(StorageError::Io(rename_err))
                        }
                    }
                }
            }
        }
    }

    /// Exports an individual note to a destination file chosen by the user.
    ///
    /// Requirements fulfilled:
    /// - Reads latest persisted note content.
    /// - Preserves intended format (verbatim UTF-8 for txt/md, structured v1.0 for JSON).
    /// - Never mutates source note.
    /// - Creates parent directory if missing.
    /// - Prevents destination collisions unless explicit overwrite is granted.
    /// - Validates destination against path traversal and internal managed files.
    pub fn export_single_note(
        conn: &Connection,
        request: ExportSingleNoteRequest,
    ) -> Result<ExportFileResult, StorageError> {
        Self::export_single_note_with_key(conn, request, None)
    }

    /// Exports an individual note to a destination file chosen by the user, with encryption support.
    pub fn export_single_note_with_key(
        conn: &Connection,
        request: ExportSingleNoteRequest,
        dek: Option<&SecretBytes>,
    ) -> Result<ExportFileResult, StorageError> {
        if SearchRepository::is_encryption_enabled(conn) && dek.is_none() {
            return Err(StorageError::Crypto(
                "Application is locked. Please unlock first.".to_string(),
            ));
        }

        let note =
            NoteRepository::get_by_id_with_key(conn, &request.note_id, dek)?.ok_or_else(|| {
                StorageError::NotFound(format!("Note with id '{}' not found", request.note_id))
            })?;

        let dest_path = Path::new(&request.destination_path);
        Self::validate_destination_path(dest_path)?;

        if dest_path.is_dir() {
            return Err(StorageError::Validation(format!(
                "Destination path '{}' is a directory, not a file",
                request.destination_path
            )));
        }

        if dest_path.exists() && !request.overwrite {
            return Err(StorageError::Conflict(format!(
                "Destination file '{}' already exists and overwrite was not permitted",
                request.destination_path
            )));
        }

        if let Some(parent) = dest_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let content_bytes: Vec<u8> = match request.format {
            ExportFormat::Zip => {
                return Err(StorageError::Validation(
                    "ZIP export is only available through the batch export.".to_string(),
                ));
            }
            ExportFormat::Txt | ExportFormat::Md => {
                // Export note content verbatim as UTF-8
                note.content.as_bytes().to_vec()
            }
            ExportFormat::Json => {
                // Structured Version 1.0 interchange document
                let mut tags: Vec<String> = TagRepository::get_tags_for_note(conn, &note.id)?
                    .into_iter()
                    .map(|t| t.name)
                    .collect();
                tags.sort(); // Deterministic sorting

                let notebook_path = if let Some(ref nb_id) = note.notebook_id {
                    NotebookRepository::get_hierarchy_path(conn, nb_id).ok()
                } else {
                    None
                };

                let att_count = AttachmentRepository::count_by_note_id(conn, &note.id).unwrap_or(0);
                let attachments_omitted_count = if att_count > 0 { Some(att_count) } else { None };

                let mut internal_links = Vec::new();
                let parsed_links = LinkParser::parse_internal_links(&note.content);
                for pl in parsed_links {
                    let is_internal = pl.target_id == note.id;
                    internal_links.push(InterchangeInternalLink {
                        label: pl.label,
                        target_export_id: pl.target_id,
                        is_package_internal: is_internal,
                    });
                }

                let interchange_note = InterchangeNote {
                    export_id: note.id.clone(),
                    title: note.title.clone(),
                    content: note.content.clone(),
                    format: note.format.clone(),
                    notebook_path,
                    tags,
                    is_favorite: note.is_favorite,
                    is_pinned: note.is_pinned,
                    created_at: Some(note.created_at.clone()),
                    modified_at: Some(note.modified_at.clone()),
                    attachments_omitted_count,
                    internal_links,
                };

                let doc = InterchangeDocument {
                    schema: Some("https://personal-notepad.local/schemas/interchange-v1.json".to_string()),
                    app: "personal-notepad".to_string(),
                    format: "personal-notepad-interchange".to_string(),
                    version: "1.0".to_string(),
                    exported_at: chrono::Utc::now().to_rfc3339(),
                    note_count: 1,
                    internal_link_policy: Some(
                        "Package-scoped internal links map export_id to new local IDs upon import; external or unexported note links remain unmapped as broken/missing references."
                            .to_string(),
                    ),
                    attachment_policy: Some(
                        "Note attachments are omitted from portable JSON interchange documents. Attachment metadata counts are tracked but binaries are not bundled."
                            .to_string(),
                    ),
                    notes: vec![interchange_note],
                };

                let json_bytes = serde_json::to_vec_pretty(&doc).map_err(|e| {
                    StorageError::Validation(format!("Failed to serialize note to JSON: {e}"))
                })?;

                // Roundtrip validation before committing to disk
                serde_json::from_slice::<InterchangeDocument>(&json_bytes).map_err(|e| {
                    StorageError::Validation(format!(
                        "Generated interchange JSON failed roundtrip validation: {e}"
                    ))
                })?;

                json_bytes
            }
        };

        Self::write_file_atomically(dest_path, &content_bytes)?;

        Ok(ExportFileResult {
            note_id: note.id,
            note_title: note.title,
            file_path: request.destination_path,
            status: ExportItemStatus::Exported,
            message: None,
        })
    }

    /// Recursively retrieves all descendant notebook IDs (including root_id)
    pub fn get_descendant_notebook_ids(
        conn: &Connection,
        root_id: &str,
    ) -> Result<Vec<String>, StorageError> {
        let all = NotebookRepository::list(conn)?;
        let mut descendants = Vec::new();
        let mut queue = vec![root_id.to_string()];
        descendants.push(root_id.to_string());
        let mut visited = std::collections::HashSet::new();
        visited.insert(root_id.to_string());

        while let Some(current) = queue.pop() {
            for nb in &all {
                if let Some(ref pid) = nb.parent_id {
                    if pid == &current && !visited.contains(&nb.id) {
                        visited.insert(nb.id.clone());
                        descendants.push(nb.id.clone());
                        queue.push(nb.id.clone());
                    }
                }
            }
        }
        Ok(descendants)
    }

    /// Resolves an export selection scope, validating note IDs, filtering out trashed notes,
    /// avoiding loading large full content into memory/preview, and reporting accurate counts.
    pub fn resolve_export_selection(
        conn: &Connection,
        scope: &ExportScope,
    ) -> Result<ExportSelectionPreview, StorageError> {
        Self::resolve_export_selection_with_key(conn, scope, None)
    }

    /// Resolves an export selection scope, validating note IDs, filtering out trashed notes,
    /// avoiding loading large full content into memory/preview, and reporting accurate counts.
    /// Safely decrypts metadata when protected by encryption.
    pub fn resolve_export_selection_with_key(
        conn: &Connection,
        scope: &ExportScope,
        dek: Option<&SecretBytes>,
    ) -> Result<ExportSelectionPreview, StorageError> {
        if SearchRepository::is_encryption_enabled(conn) && dek.is_none() {
            return Err(StorageError::Crypto(
                "Application is locked. Please unlock first.".to_string(),
            ));
        }

        match scope {
            ExportScope::SingleNote { note_id } => {
                let note_opt = NoteRepository::get_by_id_with_key(conn, note_id, dek)?;
                match note_opt {
                    None => Ok(ExportSelectionPreview {
                        total_requested: 1,
                        total_included: 0,
                        skipped_trashed_count: 0,
                        skipped_missing_count: 1,
                        notes: Vec::new(),
                        included_notebook_count: 0,
                    }),
                    Some(note) => {
                        if note.is_deleted {
                            Ok(ExportSelectionPreview {
                                total_requested: 1,
                                total_included: 0,
                                skipped_trashed_count: 1,
                                skipped_missing_count: 0,
                                notes: Vec::new(),
                                included_notebook_count: 0,
                            })
                        } else {
                            let tag_count = TagRepository::get_tags_for_note(conn, &note.id)?.len();
                            let notebook_path = if let Some(ref nb_id) = note.notebook_id {
                                NotebookRepository::get_hierarchy_path(conn, nb_id).ok()
                            } else {
                                None
                            };
                            let item = ExportNoteMetadataItem {
                                id: note.id,
                                title: note.title,
                                format: note.format,
                                notebook_id: note.notebook_id,
                                notebook_path,
                                is_favorite: note.is_favorite,
                                is_pinned: note.is_pinned,
                                tag_count,
                                content_length_bytes: note.content.len(),
                                modified_at: note.modified_at,
                            };
                            let included_notebook_count =
                                if item.notebook_id.is_some() { 1 } else { 0 };
                            Ok(ExportSelectionPreview {
                                total_requested: 1,
                                total_included: 1,
                                skipped_trashed_count: 0,
                                skipped_missing_count: 0,
                                notes: vec![item],
                                included_notebook_count,
                            })
                        }
                    }
                }
            }
            ExportScope::SelectedNotes { note_ids } => {
                let mut seen_ids = std::collections::HashSet::new();
                let mut unique_ids = Vec::new();
                for id in note_ids {
                    if seen_ids.insert(id.clone()) {
                        unique_ids.push(id.clone());
                    }
                }

                let total_requested = unique_ids.len();
                let mut skipped_trashed_count = 0;
                let mut skipped_missing_count = 0;
                let mut notes = Vec::new();
                let mut notebook_set = std::collections::HashSet::new();

                for id in unique_ids {
                    match NoteRepository::get_by_id_with_key(conn, &id, dek)? {
                        None => {
                            skipped_missing_count += 1;
                        }
                        Some(note) => {
                            if note.is_deleted {
                                skipped_trashed_count += 1;
                            } else {
                                if let Some(ref nb_id) = note.notebook_id {
                                    notebook_set.insert(nb_id.clone());
                                }
                                let tag_count =
                                    TagRepository::get_tags_for_note(conn, &note.id)?.len();
                                let notebook_path = if let Some(ref nb_id) = note.notebook_id {
                                    NotebookRepository::get_hierarchy_path(conn, nb_id).ok()
                                } else {
                                    None
                                };
                                notes.push(ExportNoteMetadataItem {
                                    id: note.id,
                                    title: note.title,
                                    format: note.format,
                                    notebook_id: note.notebook_id,
                                    notebook_path,
                                    is_favorite: note.is_favorite,
                                    is_pinned: note.is_pinned,
                                    tag_count,
                                    content_length_bytes: note.content.len(),
                                    modified_at: note.modified_at,
                                });
                            }
                        }
                    }
                }

                Ok(ExportSelectionPreview {
                    total_requested,
                    total_included: notes.len(),
                    skipped_trashed_count,
                    skipped_missing_count,
                    included_notebook_count: notebook_set.len(),
                    notes,
                })
            }
            ExportScope::Notebook {
                notebook_id,
                include_nested,
            } => {
                let _target_nb =
                    NotebookRepository::get_by_id(conn, notebook_id)?.ok_or_else(|| {
                        StorageError::NotFound(format!(
                            "Notebook with id '{notebook_id}' not found"
                        ))
                    })?;

                let target_notebook_ids = if *include_nested {
                    Self::get_descendant_notebook_ids(conn, notebook_id)?
                } else {
                    vec![notebook_id.clone()]
                };

                let mut notes = Vec::new();
                let mut skipped_trashed_count = 0;

                for nb_id in &target_notebook_ids {
                    let active_notes = NoteRepository::list_filtered_with_key(
                        conn,
                        false,
                        Some(nb_id),
                        false,
                        dek,
                    )?;
                    let trashed_in_nb: usize = conn
                        .query_row(
                            "SELECT COUNT(1) FROM notes WHERE notebook_id = ?1 AND is_deleted = 1",
                            params![nb_id],
                            |r| r.get::<_, i64>(0).map(|c| c as usize),
                        )
                        .unwrap_or(0);
                    skipped_trashed_count += trashed_in_nb;

                    for note in active_notes {
                        let tag_count = TagRepository::get_tags_for_note(conn, &note.id)?.len();
                        let notebook_path = if let Some(ref nid) = note.notebook_id {
                            NotebookRepository::get_hierarchy_path(conn, nid).ok()
                        } else {
                            None
                        };
                        notes.push(ExportNoteMetadataItem {
                            id: note.id,
                            title: note.title,
                            format: note.format,
                            notebook_id: note.notebook_id,
                            notebook_path,
                            is_favorite: note.is_favorite,
                            is_pinned: note.is_pinned,
                            tag_count,
                            content_length_bytes: note.content.len(),
                            modified_at: note.modified_at,
                        });
                    }
                }

                let total_included = notes.len();
                let total_requested = total_included + skipped_trashed_count;

                Ok(ExportSelectionPreview {
                    total_requested,
                    total_included,
                    skipped_trashed_count,
                    skipped_missing_count: 0,
                    notes,
                    included_notebook_count: target_notebook_ids.len(),
                })
            }
            ExportScope::AllNotes => {
                let active_notes = NoteRepository::list_active_with_key(conn, dek)?;
                let skipped_trashed_count: usize = conn
                    .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 1", [], |r| {
                        r.get::<_, i64>(0).map(|c| c as usize)
                    })
                    .unwrap_or(0);

                let mut notes = Vec::new();
                let mut notebook_set = std::collections::HashSet::new();

                for note in active_notes {
                    if let Some(ref nid) = note.notebook_id {
                        notebook_set.insert(nid.clone());
                    }
                    let tag_count = TagRepository::get_tags_for_note(conn, &note.id)?.len();
                    let notebook_path = if let Some(ref nid) = note.notebook_id {
                        NotebookRepository::get_hierarchy_path(conn, nid).ok()
                    } else {
                        None
                    };
                    notes.push(ExportNoteMetadataItem {
                        id: note.id,
                        title: note.title,
                        format: note.format,
                        notebook_id: note.notebook_id,
                        notebook_path,
                        is_favorite: note.is_favorite,
                        is_pinned: note.is_pinned,
                        tag_count,
                        content_length_bytes: note.content.len(),
                        modified_at: note.modified_at,
                    });
                }

                let total_included = notes.len();
                let total_requested = total_included + skipped_trashed_count;

                Ok(ExportSelectionPreview {
                    total_requested,
                    total_included,
                    skipped_trashed_count,
                    skipped_missing_count: 0,
                    notes,
                    included_notebook_count: notebook_set.len(),
                })
            }
            ExportScope::Unfiled => {
                let unfiled_notes = NoteRepository::list_filtered_options(
                    conn,
                    &crate::storage::models::ListNotesQueryOptions {
                        include_deleted: false,
                        notebook_id: None,
                        unfiled_only: true,
                        limit: None,
                        offset: None,
                        content_limit: None,
                        include_hidden: true,
                    },
                    dek,
                )?;
                let skipped_trashed_count: usize = conn
                    .query_row(
                        "SELECT COUNT(1) FROM notes WHERE is_deleted = 1 AND notebook_id IS NULL",
                        [],
                        |r| r.get::<_, i64>(0).map(|c| c as usize),
                    )
                    .unwrap_or(0);

                let mut notes = Vec::with_capacity(unfiled_notes.len());
                for note in unfiled_notes {
                    let tag_count = TagRepository::get_tags_for_note(conn, &note.id)?.len();
                    notes.push(ExportNoteMetadataItem {
                        id: note.id,
                        title: note.title,
                        format: note.format,
                        notebook_id: None,
                        notebook_path: None,
                        is_favorite: note.is_favorite,
                        is_pinned: note.is_pinned,
                        tag_count,
                        content_length_bytes: note.content.len(),
                        modified_at: note.modified_at,
                    });
                }

                let total_included = notes.len();
                let total_requested = total_included + skipped_trashed_count;

                Ok(ExportSelectionPreview {
                    total_requested,
                    total_included,
                    skipped_trashed_count,
                    skipped_missing_count: 0,
                    notes,
                    included_notebook_count: 0,
                })
            }
        }
    }

    /// Executes a batch export for multiple notes or notebook selection according to format policies.
    pub fn export_notes_batch(
        conn: &Connection,
        request: ExportBatchRequest,
    ) -> Result<ExportSummary, StorageError> {
        Self::export_notes_batch_with_progress_and_key(conn, request, None, |_| {})
    }

    /// Executes a batch export for multiple notes or notebook selection with active encryption key.
    pub fn export_notes_batch_with_key(
        conn: &Connection,
        request: ExportBatchRequest,
        dek: Option<&SecretBytes>,
    ) -> Result<ExportSummary, StorageError> {
        Self::export_notes_batch_with_progress_and_key(conn, request, dek, |_| {})
    }

    /// Executes a batch export for multiple notes or notebook selection with progress emission and cancellation support.
    pub fn export_notes_batch_with_progress<F>(
        conn: &Connection,
        request: ExportBatchRequest,
        on_progress: F,
    ) -> Result<ExportSummary, StorageError>
    where
        F: FnMut(&ExportProgress),
    {
        Self::export_notes_batch_with_progress_and_key(conn, request, None, on_progress)
    }

    /// Executes a batch export for multiple notes or notebook selection with encryption support, progress emission, and cancellation support.
    pub fn export_notes_batch_with_progress_and_key<F>(
        conn: &Connection,
        request: ExportBatchRequest,
        dek: Option<&SecretBytes>,
        mut on_progress: F,
    ) -> Result<ExportSummary, StorageError>
    where
        F: FnMut(&ExportProgress),
    {
        if SearchRepository::is_encryption_enabled(conn) && dek.is_none() {
            return Err(StorageError::Crypto(
                "Application is locked. Please unlock first.".to_string(),
            ));
        }

        let start_time = std::time::Instant::now();
        let operation_id = request.operation_id.clone();

        // 1. Resolve scope
        let scope = request.scope.unwrap_or(ExportScope::SelectedNotes {
            note_ids: request.note_ids,
        });

        // 2. Resolve preview to obtain eligible note IDs and skip counts
        let preview = Self::resolve_export_selection_with_key(conn, &scope, dek)?;
        let total = preview.notes.len();

        if total > MAX_BATCH_FILE_COUNT {
            Self::clear_operation(operation_id.as_deref());
            return Err(StorageError::Validation(format!(
                "Export batch size ({total}) exceeds maximum allowed limit of {MAX_BATCH_FILE_COUNT} notes."
            )));
        }

        // 3. Process export based on format
        let mut results = Vec::new();
        let mut exported_count = 0;
        let mut failed_count = 0;
        let mut cancelled_count = 0;

        match request.format {
            ExportFormat::Zip => {
                Self::clear_operation(operation_id.as_deref());
                return Err(StorageError::Validation(
                    "ZIP export needs the attachment storage; use the ZIP export entry point."
                        .to_string(),
                ));
            }
            ExportFormat::Json => {
                // Structured JSON: export all notes into a single InterchangeDocument
                let exported_ids: std::collections::HashSet<String> =
                    preview.notes.iter().map(|m| m.id.clone()).collect();

                let mut interchange_notes = Vec::new();
                for meta in &preview.notes {
                    if let Some(note) = NoteRepository::get_by_id_with_key(conn, &meta.id, dek)? {
                        let mut tags: Vec<String> =
                            TagRepository::get_tags_for_note(conn, &note.id)?
                                .into_iter()
                                .map(|t| t.name)
                                .collect();
                        tags.sort(); // Deterministic ordering

                        let att_count =
                            AttachmentRepository::count_by_note_id(conn, &note.id).unwrap_or(0);
                        let attachments_omitted_count =
                            if att_count > 0 { Some(att_count) } else { None };

                        let mut internal_links = Vec::new();
                        let parsed_links = LinkParser::parse_internal_links(&note.content);
                        for pl in parsed_links {
                            let is_internal = exported_ids.contains(&pl.target_id);
                            internal_links.push(InterchangeInternalLink {
                                label: pl.label,
                                target_export_id: pl.target_id,
                                is_package_internal: is_internal,
                            });
                        }

                        interchange_notes.push(InterchangeNote {
                            export_id: note.id.clone(),
                            title: note.title.clone(),
                            content: note.content.clone(),
                            format: note.format.clone(),
                            notebook_path: meta.notebook_path.clone(),
                            tags,
                            is_favorite: note.is_favorite,
                            is_pinned: note.is_pinned,
                            created_at: Some(note.created_at),
                            modified_at: Some(note.modified_at),
                            attachments_omitted_count,
                            internal_links,
                        });
                    }
                }

                let target_file_path = if let Some(ref dest_file) = request.destination_file {
                    PathBuf::from(dest_file)
                } else {
                    let dir = Path::new(&request.destination_dir);
                    if dir.extension().is_some_and(|ext| ext == "json") {
                        dir.to_path_buf()
                    } else {
                        dir.join("export.json")
                    }
                };

                Self::validate_destination_path(&target_file_path)?;

                if target_file_path.is_dir() {
                    return Err(StorageError::Validation(format!(
                        "Destination path '{}' is a directory, not a file",
                        target_file_path.display()
                    )));
                }

                let final_target_path = if target_file_path.exists() && !request.overwrite {
                    if request.destination_file.is_some() {
                        return Err(StorageError::Conflict(format!(
                            "Destination file '{}' already exists and overwrite was not permitted",
                            target_file_path.display()
                        )));
                    } else {
                        let parent = target_file_path.parent().unwrap_or_else(|| Path::new(""));
                        let mut counter = 1;
                        let mut candidate = parent.join(format!("export ({counter}).json"));
                        while candidate.exists() {
                            counter += 1;
                            candidate = parent.join(format!("export ({counter}).json"));
                        }
                        candidate
                    }
                } else {
                    target_file_path
                };

                if let Some(parent) = final_target_path.parent() {
                    if !parent.as_os_str().is_empty() && !parent.exists() {
                        std::fs::create_dir_all(parent)?;
                    }
                }

                let doc = InterchangeDocument {
                    schema: Some("https://personal-notepad.local/schemas/interchange-v1.json".to_string()),
                    app: "personal-notepad".to_string(),
                    format: "personal-notepad-interchange".to_string(),
                    version: "1.0".to_string(),
                    exported_at: chrono::Utc::now().to_rfc3339(),
                    note_count: interchange_notes.len(),
                    internal_link_policy: Some(
                        "Package-scoped internal links map export_id to new local IDs upon import; external or unexported note links remain unmapped as broken/missing references."
                            .to_string(),
                    ),
                    attachment_policy: Some(
                        "Note attachments are omitted from portable JSON interchange documents. Attachment metadata counts are tracked but binaries are not bundled."
                            .to_string(),
                    ),
                    notes: interchange_notes,
                };

                let json_bytes = serde_json::to_vec_pretty(&doc).map_err(|e| {
                    StorageError::Validation(format!(
                        "Failed to serialize notes batch to JSON: {e}"
                    ))
                })?;

                // Roundtrip validation before committing to disk
                serde_json::from_slice::<InterchangeDocument>(&json_bytes).map_err(|e| {
                    StorageError::Validation(format!(
                        "Generated interchange JSON failed roundtrip validation: {e}"
                    ))
                })?;

                if Self::is_operation_cancelled(operation_id.as_deref()) {
                    for (idx, meta) in preview.notes.iter().enumerate() {
                        results.push(ExportFileResult {
                            note_id: meta.id.clone(),
                            note_title: meta.title.clone(),
                            file_path: "".to_string(),
                            status: ExportItemStatus::Cancelled,
                            message: Some("Export cancelled by user.".to_string()),
                        });
                        cancelled_count += 1;
                        on_progress(&ExportProgress {
                            operation_id: operation_id.clone(),
                            total,
                            current_index: idx + 1,
                            current_title: meta.title.clone(),
                            exported_count,
                            skipped_count: preview.skipped_trashed_count
                                + preview.skipped_missing_count,
                            failed_count,
                            cancelled_count,
                        });
                    }
                } else {
                    Self::write_file_atomically(&final_target_path, &json_bytes)?;

                    let target_path_str = final_target_path.to_string_lossy().to_string();
                    for (idx, meta) in preview.notes.iter().enumerate() {
                        results.push(ExportFileResult {
                            note_id: meta.id.clone(),
                            note_title: meta.title.clone(),
                            file_path: target_path_str.clone(),
                            status: ExportItemStatus::Exported,
                            message: None,
                        });
                        exported_count += 1;
                        on_progress(&ExportProgress {
                            operation_id: operation_id.clone(),
                            total,
                            current_index: idx + 1,
                            current_title: meta.title.clone(),
                            exported_count,
                            skipped_count: preview.skipped_trashed_count
                                + preview.skipped_missing_count,
                            failed_count,
                            cancelled_count,
                        });
                    }
                }
            }
            ExportFormat::Txt | ExportFormat::Md => {
                let dest_dir = Path::new(&request.destination_dir);
                Self::validate_destination_path(dest_dir)?;

                if !dest_dir.exists() {
                    std::fs::create_dir_all(dest_dir)?;
                }

                let ext = if request.format == ExportFormat::Md {
                    "md"
                } else {
                    "txt"
                };
                let mut used_filenames = std::collections::HashSet::new();
                let skipped_init = preview.skipped_trashed_count + preview.skipped_missing_count;
                let mut is_cancelled = false;

                for (idx, meta) in preview.notes.iter().enumerate() {
                    if is_cancelled || Self::is_operation_cancelled(operation_id.as_deref()) {
                        is_cancelled = true;
                        results.push(ExportFileResult {
                            note_id: meta.id.clone(),
                            note_title: meta.title.clone(),
                            file_path: "".to_string(),
                            status: ExportItemStatus::Cancelled,
                            message: Some("Export cancelled by user.".to_string()),
                        });
                        cancelled_count += 1;
                        on_progress(&ExportProgress {
                            operation_id: operation_id.clone(),
                            total,
                            current_index: idx + 1,
                            current_title: meta.title.clone(),
                            exported_count,
                            skipped_count: skipped_init,
                            failed_count,
                            cancelled_count,
                        });
                        continue;
                    }

                    on_progress(&ExportProgress {
                        operation_id: operation_id.clone(),
                        total,
                        current_index: idx + 1,
                        current_title: meta.title.clone(),
                        exported_count,
                        skipped_count: skipped_init,
                        failed_count,
                        cancelled_count,
                    });

                    if let Some(note) = NoteRepository::get_by_id_with_key(conn, &meta.id, dek)? {
                        let base_stem = Self::sanitize_filename(&note.title);
                        let mut filename = format!("{base_stem}.{ext}");
                        let mut counter = 1;
                        while used_filenames.contains(&filename)
                            || (!request.overwrite && dest_dir.join(&filename).exists())
                        {
                            filename = format!("{base_stem} ({counter}).{ext}");
                            counter += 1;
                        }
                        used_filenames.insert(filename.clone());

                        let out_path = dest_dir.join(&filename);
                        match Self::write_file_atomically(&out_path, note.content.as_bytes()) {
                            Ok(_) => {
                                exported_count += 1;
                                results.push(ExportFileResult {
                                    note_id: note.id,
                                    note_title: note.title,
                                    file_path: out_path.to_string_lossy().to_string(),
                                    status: ExportItemStatus::Exported,
                                    message: None,
                                });
                            }
                            Err(e) => {
                                failed_count += 1;
                                results.push(ExportFileResult {
                                    note_id: note.id,
                                    note_title: note.title,
                                    file_path: out_path.to_string_lossy().to_string(),
                                    status: ExportItemStatus::Failed,
                                    message: Some(e.to_string()),
                                });
                            }
                        }
                    } else {
                        failed_count += 1;
                        results.push(ExportFileResult {
                            note_id: meta.id.clone(),
                            note_title: meta.title.clone(),
                            file_path: "".to_string(),
                            status: ExportItemStatus::Failed,
                            message: Some("Note could not be retrieved from database.".to_string()),
                        });
                    }

                    on_progress(&ExportProgress {
                        operation_id: operation_id.clone(),
                        total,
                        current_index: idx + 1,
                        current_title: meta.title.clone(),
                        exported_count,
                        skipped_count: skipped_init,
                        failed_count,
                        cancelled_count,
                    });
                }
            }
        }

        Self::clear_operation(operation_id.as_deref());

        let skipped_count = preview.skipped_trashed_count + preview.skipped_missing_count;

        let mut summary = ExportSummary {
            total_notes: preview.total_requested,
            exported_count,
            skipped_count,
            failed_count,
            cancelled_count,
            outcome: None,
            results,
            duration_ms: start_time.elapsed().as_millis() as u64,
        };
        summary.outcome = Some(summary.calculate_outcome());

        Ok(summary)
    }
}
