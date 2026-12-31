use rusqlite::{params, Connection};
use std::path::Path;

use super::scan::DuplicateLookupIndex;
use super::{ImportExportService, MAX_BATCH_FILE_COUNT};
use crate::storage::crypto::SecretBytes;
use crate::storage::errors::StorageError;
use crate::storage::models::{
    CreateNoteDto, DuplicateMatch, ImportFileResult, ImportFormat, ImportItemStatus,
    ImportProgress, ImportRequest, ImportSummary, Note,
};
use crate::storage::repositories::{
    NoteRepository, NotebookRepository, SearchRepository, TagRepository,
};

impl ImportExportService {
    /// Executes the committing of imported notes within atomic per-file transactions.
    ///
    /// Requirements fulfilled:
    /// - Uses established `NoteRepository` and `TagRepository`.
    /// - Employs per-file transaction boundaries: a failure rolls back that file cleanly
    ///   without corrupting the database or interrupting other files in the batch.
    /// - Strictly preserves original text and Markdown syntax verbatim.
    /// - Enforces chosen `DuplicatePolicy` and never silently overwrites existing notes.
    /// - Validates optional target notebook existence before assignment.
    /// - Generates persistent UUID v4 identifiers.
    /// - Returns a comprehensive `ImportSummary` detailing results for all candidate files.
    pub fn execute_import(
        conn: &mut Connection,
        request: ImportRequest,
    ) -> Result<ImportSummary, StorageError> {
        Self::execute_import_with_progress_and_key(conn, request, None, |_| {})
    }

    /// Executes the committing of imported notes with an active encryption key if protected.
    pub fn execute_import_with_key(
        conn: &mut Connection,
        request: ImportRequest,
        dek: Option<&SecretBytes>,
    ) -> Result<ImportSummary, StorageError> {
        Self::execute_import_with_progress_and_key(conn, request, dek, |_| {})
    }

    /// Executes the committing of imported notes within atomic per-file transactions with progress emission and cancellation checks.
    pub fn execute_import_with_progress<F>(
        conn: &mut Connection,
        request: ImportRequest,
        on_progress: F,
    ) -> Result<ImportSummary, StorageError>
    where
        F: FnMut(&ImportProgress),
    {
        Self::execute_import_with_progress_and_key(conn, request, None, on_progress)
    }

    /// Executes the committing of imported notes within atomic per-file transactions with encryption support, progress emission, and cancellation checks.
    pub fn execute_import_with_progress_and_key<F>(
        conn: &mut Connection,
        request: ImportRequest,
        dek: Option<&SecretBytes>,
        mut on_progress: F,
    ) -> Result<ImportSummary, StorageError>
    where
        F: FnMut(&ImportProgress),
    {
        let is_encrypted = SearchRepository::is_encryption_enabled(conn);
        if is_encrypted && dek.is_none() {
            return Err(StorageError::Crypto(
                "Application is locked. Please unlock first.".to_string(),
            ));
        }

        let start_time = std::time::Instant::now();
        let mut dup_index: Option<DuplicateLookupIndex> = None;
        let mut results = Vec::new();
        let mut imported_count = 0;
        let mut skipped_count = 0;
        let mut failed_count = 0;
        let mut cancelled_count = 0;

        let operation_id = request.operation_id.clone();
        let total = request.candidates.len();

        if total > MAX_BATCH_FILE_COUNT {
            Self::clear_operation(operation_id.as_deref());
            return Err(StorageError::Validation(format!(
                "Import batch item count ({total}) exceeds maximum allowed limit of {MAX_BATCH_FILE_COUNT} files."
            )));
        }

        // 1. Validate target notebook existence if provided
        if let Some(ref target_nb_id) = request.options.target_notebook_id {
            if NotebookRepository::get_by_id(conn, target_nb_id)?.is_none() {
                Self::clear_operation(operation_id.as_deref());
                return Err(StorageError::Validation(format!(
                    "Target notebook '{target_nb_id}' does not exist or was deleted."
                )));
            }
        }

        // 2. Process each candidate file
        let mut is_cancelled = false;
        for (idx, candidate) in request.candidates.into_iter().enumerate() {
            let file_name = Path::new(&candidate.file_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown")
                .to_string();

            // Check cancellation before processing next item
            if is_cancelled || Self::is_operation_cancelled(operation_id.as_deref()) {
                is_cancelled = true;
                results.push(ImportFileResult {
                    candidate_id: candidate.id,
                    file_name: file_name.clone(),
                    status: ImportItemStatus::Cancelled,
                    created_note_id: None,
                    message: Some("Import cancelled by user.".to_string()),
                });
                cancelled_count += 1;
                on_progress(&ImportProgress {
                    operation_id: operation_id.clone(),
                    total,
                    current_index: idx + 1,
                    current_file: file_name,
                    imported_count,
                    skipped_count,
                    failed_count,
                    cancelled_count,
                });
                continue;
            }

            // Emit progress on start of candidate processing
            on_progress(&ImportProgress {
                operation_id: operation_id.clone(),
                total,
                current_index: idx + 1,
                current_file: file_name.clone(),
                imported_count,
                skipped_count,
                failed_count,
                cancelled_count,
            });

            // A. Explicit user deselection
            if !candidate.selected {
                results.push(ImportFileResult {
                    candidate_id: candidate.id,
                    file_name: file_name.clone(),
                    status: ImportItemStatus::Skipped,
                    created_note_id: None,
                    message: Some("Deselected by user.".to_string()),
                });
                skipped_count += 1;
                on_progress(&ImportProgress {
                    operation_id: operation_id.clone(),
                    total,
                    current_index: idx + 1,
                    current_file: file_name,
                    imported_count,
                    skipped_count,
                    failed_count,
                    cancelled_count,
                });
                continue;
            }

            // B. Verify file path presence and accessibility
            let path = Path::new(&candidate.file_path);
            if !path.exists() {
                results.push(ImportFileResult {
                    candidate_id: candidate.id,
                    file_name: file_name.clone(),
                    status: ImportItemStatus::Failed,
                    created_note_id: None,
                    message: Some("File does not exist or is no longer accessible.".to_string()),
                });
                failed_count += 1;
                on_progress(&ImportProgress {
                    operation_id: operation_id.clone(),
                    total,
                    current_index: idx + 1,
                    current_file: file_name,
                    imported_count,
                    skipped_count,
                    failed_count,
                    cancelled_count,
                });
                continue;
            }

            // C. Detect format
            let detected_format = match Self::detect_format_from_path(path) {
                Some(f) => f,
                None => {
                    results.push(ImportFileResult {
                        candidate_id: candidate.id,
                        file_name: file_name.clone(),
                        status: ImportItemStatus::Rejected,
                        created_note_id: None,
                        message: Some("Unsupported file format.".to_string()),
                    });
                    failed_count += 1;
                    on_progress(&ImportProgress {
                        operation_id: operation_id.clone(),
                        total,
                        current_index: idx + 1,
                        current_file: file_name,
                        imported_count,
                        skipped_count,
                        failed_count,
                        cancelled_count,
                    });
                    continue;
                }
            };

            // D. Read, decode, and validate file content
            let validated = match Self::read_and_validate_file(path, detected_format) {
                Ok(v) => v,
                Err(e) => {
                    results.push(ImportFileResult {
                        candidate_id: candidate.id,
                        file_name: file_name.clone(),
                        status: ImportItemStatus::Rejected,
                        created_note_id: None,
                        message: Some(e.user_friendly_message()),
                    });
                    failed_count += 1;
                    on_progress(&ImportProgress {
                        operation_id: operation_id.clone(),
                        total,
                        current_index: idx + 1,
                        current_file: file_name,
                        imported_count,
                        skipped_count,
                        failed_count,
                        cancelled_count,
                    });
                    continue;
                }
            };

            // E. Process note creation depending on format
            if let Some(doc) = validated.interchange_doc {
                if is_encrypted && dup_index.is_none() {
                    if let Some(key) = dek {
                        dup_index = Some(DuplicateLookupIndex::build_from_db(conn, key)?);
                    }
                }
                // Structured JSON package: contains 1 or more notes
                struct PackageImportTxOutput {
                    created_ids: Vec<String>,
                    omitted_att_notices: Vec<String>,
                    committed_notes: Vec<(String, String, String)>,
                }
                let tx_result = (|| -> Result<PackageImportTxOutput, StorageError> {
                        let tx = conn.transaction()?;
                        let mut created_ids = Vec::new();
                        let mut omitted_att_notices = Vec::new();
                        let mut pending_inserted: Vec<(String, String, String)> = Vec::new();
                        let mut tx_local_index = DuplicateLookupIndex::default();

                        // Pre-generate unique local UUIDs for all notes in package to enable internal link remapping
                        let id_mapping: std::collections::HashMap<String, String> = doc
                            .notes
                            .iter()
                            .map(|n| (n.export_id.clone(), uuid::Uuid::new_v4().to_string()))
                            .collect();

                        for interchange_note in doc.notes {
                            let note_title = Self::sanitize_title(&interchange_note.title);
                            let note_format = if interchange_note.format.eq_ignore_ascii_case("md")
                                || interchange_note.format.eq_ignore_ascii_case("markdown")
                            {
                                "md".to_string()
                            } else {
                                "txt".to_string()
                            };

                            // Check duplicate under chosen policy against DB/index and earlier notes in this tx
                            let dup_match = if is_encrypted {
                                let base_match = Self::check_duplicate_with_index(
                                    &tx,
                                    &note_title,
                                    &interchange_note.content,
                                    dek,
                                    dup_index.as_ref(),
                                )?;
                                if matches!(base_match, DuplicateMatch::None) {
                                    tx_local_index.check(&note_title, &interchange_note.content)
                                } else {
                                    base_match
                                }
                            } else {
                                Self::check_duplicate_with_key(
                                    &tx,
                                    &note_title,
                                    &interchange_note.content,
                                    dek,
                                )?
                            };
                            let (skip, _) = Self::should_skip_candidate(
                                request.options.duplicate_policy,
                                &dup_match,
                                true,
                            );
                            if skip {
                                continue;
                            }

                            // Determine destination notebook:
                            // 1. If user explicitly specified target_notebook_id in import options, use that.
                            // 2. Otherwise, if interchange note has a notebook_path (e.g. "Work/Projects"), resolve or create hierarchy.
                            // 3. Otherwise, unfiled (None).
                            let resolved_notebook_id =
                                if request.options.target_notebook_id.is_some() {
                                    request.options.target_notebook_id.clone()
                                } else if let Some(ref path_str) = interchange_note.notebook_path {
                                    if !path_str.trim().is_empty() {
                                        Self::resolve_or_create_notebook_path(&tx, path_str).ok()
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                };

                            // Rewrite internal links pointing to notes within this package
                            let mut content = interchange_note.content;
                            for (old_export_id, new_local_id) in &id_mapping {
                                let old_canonical = format!("notepad://note/{old_export_id}");
                                let new_canonical = format!("notepad://note/{new_local_id}");
                                content = content.replace(&old_canonical, &new_canonical);

                                let old_shorthand = format!("note:{old_export_id}");
                                let new_shorthand = format!("note:{new_local_id}");
                                content = content.replace(&old_shorthand, &new_shorthand);
                            }

                            if let Some(omitted_count) = interchange_note.attachments_omitted_count
                            {
                                if omitted_count > 0 {
                                    omitted_att_notices.push(format!(
                                        "Note '{}' originally had {} attachment(s) omitted from JSON package.",
                                        interchange_note.title, omitted_count
                                    ));
                                }
                            }

                            // Tags creation / deduplication
                            let mut tag_ids = Vec::new();
                            for tag_name in &interchange_note.tags {
                                if let Ok(tag) = TagRepository::create(&tx, tag_name) {
                                    tag_ids.push(tag.id);
                                }
                            }

                            let target_note_id = id_mapping
                                .get(&interchange_note.export_id)
                                .cloned()
                                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

                            let now = chrono::Utc::now().to_rfc3339();
                            let created_at = interchange_note
                                .created_at
                                .as_ref()
                                .filter(|ts| chrono::DateTime::parse_from_rfc3339(ts).is_ok())
                                .cloned()
                                .unwrap_or_else(|| now.clone());
                            let modified_at = interchange_note
                                .modified_at
                                .as_ref()
                                .filter(|ts| chrono::DateTime::parse_from_rfc3339(ts).is_ok())
                                .cloned()
                                .unwrap_or_else(|| now.clone());

                            let stored_title = NoteRepository::encrypt_field_if_needed(
                                &note_title,
                                &target_note_id,
                                "title",
                                dek,
                            )?;
                            let stored_content = NoteRepository::encrypt_field_if_needed(
                                &content,
                                &target_note_id,
                                "content",
                                dek,
                            )?;

                            tx.execute(
                                "INSERT INTO notes (
                                    id, title, content, format, notebook_id, created_at, modified_at,
                                    is_favorite, is_pinned, is_deleted, deleted_at
                                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, NULL)",
                                params![
                                    target_note_id,
                                    stored_title,
                                    stored_content,
                                    note_format,
                                    resolved_notebook_id,
                                    created_at,
                                    modified_at,
                                    if interchange_note.is_favorite { 1 } else { 0 },
                                    if interchange_note.is_pinned { 1 } else { 0 },
                                ],
                            )?;

                            for tag_id in &tag_ids {
                                tx.execute(
                                    "INSERT OR IGNORE INTO note_tags (note_id, tag_id) VALUES (?1, ?2)",
                                    params![target_note_id, tag_id],
                                )?;
                            }
                            if is_encrypted {
                                tx_local_index.record_inserted(
                                    target_note_id.clone(),
                                    note_title.clone(),
                                    &content,
                                );
                                pending_inserted.push((
                                    target_note_id.clone(),
                                    note_title,
                                    content,
                                ));
                            }
                            created_ids.push(target_note_id);
                        }

                        tx.commit()?;
                        Ok(PackageImportTxOutput {
                            created_ids,
                            omitted_att_notices,
                            committed_notes: pending_inserted,
                        })
                    })();

                match tx_result {
                    Ok(PackageImportTxOutput {
                        created_ids: ids,
                        omitted_att_notices: notices,
                        committed_notes,
                    }) => {
                        if let Some(ref mut index) = dup_index {
                            for (id, title, content) in committed_notes {
                                index.record_inserted(id, title, &content);
                            }
                        }
                        if ids.is_empty() {
                            results.push(ImportFileResult {
                                candidate_id: candidate.id,
                                file_name: file_name.clone(),
                                status: ImportItemStatus::Skipped,
                                created_note_id: None,
                                message: Some(
                                    "All notes in structured package were skipped as duplicates."
                                        .to_string(),
                                ),
                            });
                            skipped_count += 1;
                        } else {
                            let msg = if notices.is_empty() {
                                None
                            } else {
                                Some(notices.join("; "))
                            };
                            results.push(ImportFileResult {
                                candidate_id: candidate.id,
                                file_name: file_name.clone(),
                                status: ImportItemStatus::Imported,
                                created_note_id: ids.first().cloned(),
                                message: msg,
                            });
                            imported_count += 1;
                        }
                    }
                    Err(e) => {
                        results.push(ImportFileResult {
                            candidate_id: candidate.id,
                            file_name: file_name.clone(),
                            status: ImportItemStatus::Failed,
                            created_note_id: None,
                            message: Some(format!("Database error during package import: {e}")),
                        });
                        failed_count += 1;
                    }
                }
                on_progress(&ImportProgress {
                    operation_id: operation_id.clone(),
                    total,
                    current_index: idx + 1,
                    current_file: file_name,
                    imported_count,
                    skipped_count,
                    failed_count,
                    cancelled_count,
                });
            } else {
                // Single TXT or Markdown note
                let final_title = candidate
                    .custom_title
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| Self::sanitize_title(&s))
                    .unwrap_or_else(|| {
                        path.file_name()
                            .and_then(|n| n.to_str())
                            .map(Self::derive_proposed_title)
                            .unwrap_or_else(|| "Untitled Note".to_string())
                    });

                // Duplicate policy check
                if is_encrypted && dup_index.is_none() {
                    if let Some(key) = dek {
                        dup_index = Some(DuplicateLookupIndex::build_from_db(conn, key)?);
                    }
                }
                let dup_match = Self::check_duplicate_with_index(
                    conn,
                    &final_title,
                    &validated.text,
                    dek,
                    dup_index.as_ref(),
                )?;
                let (skip, skip_reason) =
                    Self::should_skip_candidate(request.options.duplicate_policy, &dup_match, true);
                if skip {
                    results.push(ImportFileResult {
                        candidate_id: candidate.id,
                        file_name: file_name.clone(),
                        status: ImportItemStatus::Skipped,
                        created_note_id: None,
                        message: skip_reason,
                    });
                    skipped_count += 1;
                    on_progress(&ImportProgress {
                        operation_id: operation_id.clone(),
                        total,
                        current_index: idx + 1,
                        current_file: file_name,
                        imported_count,
                        skipped_count,
                        failed_count,
                        cancelled_count,
                    });
                    continue;
                }

                // Execute atomic note creation within its transaction
                let note_format = if detected_format == ImportFormat::Md {
                    "md".to_string()
                } else {
                    "txt".to_string()
                };

                let tx_result = (|| -> Result<Note, StorageError> {
                    let tx = conn.transaction()?;
                    let note = NoteRepository::create_with_key(
                        &tx,
                        CreateNoteDto {
                            title: Some(final_title.clone()),
                            description: None,
                            content: Some(validated.text.clone()),
                            format: Some(note_format),
                            notebook_id: request.options.target_notebook_id.clone(),
                            is_favorite: Some(false),
                            is_pinned: Some(false),
                        },
                        dek,
                    )?;
                    tx.commit()?;
                    Ok(note)
                })();

                match tx_result {
                    Ok(created_note) => {
                        if let Some(ref mut index) = dup_index {
                            index.record_inserted(
                                created_note.id.clone(),
                                final_title,
                                &validated.text,
                            );
                        }
                        results.push(ImportFileResult {
                            candidate_id: candidate.id,
                            file_name: file_name.clone(),
                            status: ImportItemStatus::Imported,
                            created_note_id: Some(created_note.id),
                            message: None,
                        });
                        imported_count += 1;
                    }
                    Err(e) => {
                        results.push(ImportFileResult {
                            candidate_id: candidate.id,
                            file_name: file_name.clone(),
                            status: ImportItemStatus::Failed,
                            created_note_id: None,
                            message: Some(format!("Database insert failed: {e}")),
                        });
                        failed_count += 1;
                    }
                }
                on_progress(&ImportProgress {
                    operation_id: operation_id.clone(),
                    total,
                    current_index: idx + 1,
                    current_file: file_name,
                    imported_count,
                    skipped_count,
                    failed_count,
                    cancelled_count,
                });
            }
        }

        Self::clear_operation(operation_id.as_deref());

        let duration_ms = start_time.elapsed().as_millis() as u64;
        let total_processed = results.len();

        let mut summary = ImportSummary {
            total_processed,
            imported_count,
            skipped_count,
            failed_count,
            cancelled_count,
            outcome: None,
            results,
            duration_ms,
        };
        summary.outcome = Some(summary.calculate_outcome());

        Ok(summary)
    }
}
