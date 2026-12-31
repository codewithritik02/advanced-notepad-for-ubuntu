use rusqlite::{params, Connection};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::storage::crypto::SecretBytes;
use crate::storage::errors::{ImportExportError, StorageError};
#[cfg(test)]
use crate::storage::models::{CreateAttachmentDto, ImportCandidateOverride, ImportOptions};
use crate::storage::models::{
    CreateNoteDto, CreateNotebookDto, DuplicateMatch, DuplicatePolicy, ExportBatchRequest,
    ExportFileResult, ExportFormat, ExportItemStatus, ExportNoteMetadataItem, ExportProgress,
    ExportScope, ExportSelectionPreview, ExportSingleNoteRequest, ExportSummary, ImportCandidate,
    ImportFileResult, ImportFormat, ImportItemStatus, ImportPreview, ImportProgress, ImportRequest,
    ImportSummary, InterchangeDocument, InterchangeInternalLink, InterchangeNote, Note,
    ValidationStatus,
};
use crate::storage::repositories::{
    AttachmentRepository, NoteRepository, NotebookRepository, SearchRepository, TagRepository,
};
use crate::storage::services::links::LinkParser;

fn cancelled_set() -> &'static Mutex<HashSet<String>> {
    static CANCELLED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    CANCELLED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Maximum allowed file size for an individual imported file (10 MB per specification)
pub const MAX_INDIVIDUAL_FILE_SIZE: u64 = crate::storage::limits::MAX_IMPORT_FILE_SIZE_BYTES;

/// Maximum aggregate byte size for an entire batch of imports (100 MB per specification)
pub const MAX_BATCH_AGGREGATE_SIZE: u64 = crate::storage::limits::MAX_IMPORT_BATCH_SIZE_BYTES;

/// Maximum number of files processed in a single batch operation
pub const MAX_BATCH_FILE_COUNT: usize = crate::storage::limits::MAX_BATCH_FILE_COUNT;

/// Maximum notebook hierarchy nesting depth supported during structured import
pub const MAX_NOTEBOOK_NESTING_DEPTH: usize = crate::storage::limits::MAX_NOTEBOOK_NESTING_DEPTH;

/// Container for verified, safe-to-import file content
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedFileContent {
    pub text: String,
    pub format: ImportFormat,
    pub is_empty: bool,
    pub interchange_doc: Option<InterchangeDocument>,
}

pub struct ImportExportService;

impl ImportExportService {
    /// Cancels an in-flight operation by registering its operation_id.
    pub fn cancel_operation(operation_id: &str) -> bool {
        if let Ok(mut set) = cancelled_set().lock() {
            set.insert(operation_id.to_string());
            true
        } else {
            false
        }
    }

    /// Checks whether an operation has received a cancellation request.
    pub fn is_operation_cancelled(operation_id: Option<&str>) -> bool {
        if let Some(id) = operation_id {
            if let Ok(set) = cancelled_set().lock() {
                return set.contains(id);
            }
        }
        false
    }

    /// Clears any registered cancellation marker for an operation once finalized.
    pub fn clear_operation(operation_id: Option<&str>) {
        if let Some(id) = operation_id {
            if let Ok(mut set) = cancelled_set().lock() {
                set.remove(id);
            }
        }
    }

    /// Detects the expected note format from a file path based on its extension.
    pub fn detect_format_from_path(path: &Path) -> Option<ImportFormat> {
        let ext = path.extension()?.to_str()?.to_lowercase();
        match ext.as_str() {
            "txt" => Some(ImportFormat::Txt),
            "md" | "markdown" => Some(ImportFormat::Md),
            // JSON is never interpreted as structured data: it is only ever a plain text document
            "json" => Some(ImportFormat::Txt),
            _ => None,
        }
    }

    /// Whether a file found while expanding a folder is offered for import.
    fn is_folder_import_candidate(path: &Path) -> bool {
        Self::detect_format_from_path(path).is_some()
    }

    /// Sanitizes an arbitrary title string by stripping control characters and trimming whitespace,
    /// falling back to "Untitled Note" if the result is empty.
    pub fn sanitize_title(raw_title: &str) -> String {
        let cleaned: String = raw_title.chars().filter(|c| !c.is_control()).collect();

        let final_title = cleaned.trim();
        if final_title.is_empty() || final_title == "." {
            "Untitled Note".to_string()
        } else {
            final_title.to_string()
        }
    }

    /// Derives an initial note title from a filename, stripping recognized extensions and trimming whitespace.
    pub fn derive_proposed_title(file_name: &str) -> String {
        let trimmed = file_name.trim();
        if trimmed.is_empty() {
            return "Untitled Note".to_string();
        }

        let path = Path::new(trimmed);
        let stem = match path.file_stem().and_then(|s| s.to_str()) {
            Some(s) => {
                let lower = s.to_lowercase();
                if lower == ".txt"
                    || lower == ".md"
                    || lower == ".markdown"
                    || lower == ".json"
                    || lower == "txt"
                    || lower == "md"
                    || lower == "markdown"
                    || lower == "json"
                {
                    if trimmed.starts_with('.') && path.extension().is_none() {
                        ""
                    } else {
                        s
                    }
                } else {
                    s
                }
            }
            None => trimmed,
        };

        Self::sanitize_title(stem)
    }

    /// Strips UTF-8 Byte Order Mark (0xEF, 0xBB, 0xBF) if present at the start of bytes.
    pub fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
        if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            &bytes[3..]
        } else {
            bytes
        }
    }

    /// Normalizes Windows CRLF line endings to standard Unix LF without altering other whitespace.
    pub fn normalize_line_endings(text: &str) -> String {
        if text.contains("\r\n") {
            text.replace("\r\n", "\n")
        } else {
            text.to_string()
        }
    }

    /// Scans a buffer to detect invalid binary content (e.g. null bytes).
    pub fn is_binary_content(sample_bytes: &[u8]) -> bool {
        sample_bytes.contains(&0)
    }

    /// Resolves an existing notebook by slash-delimited path (e.g. "Work/Projects")
    /// or creates the missing hierarchy levels idempotently (capped at MAX_NOTEBOOK_NESTING_DEPTH (7) levels deep).
    pub fn resolve_or_create_notebook_path(
        conn: &Connection,
        path_str: &str,
    ) -> Result<String, StorageError> {
        let raw_segments: Vec<&str> = path_str
            .split('/')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();

        if raw_segments.is_empty() {
            return Err(StorageError::Validation("Empty notebook path".to_string()));
        }

        let segments = if raw_segments.len() > MAX_NOTEBOOK_NESTING_DEPTH {
            &raw_segments[0..MAX_NOTEBOOK_NESTING_DEPTH]
        } else {
            &raw_segments[..]
        };

        let mut current_parent_id: Option<String> = None;

        for segment in segments {
            let name = Self::sanitize_title(segment);
            let existing_id: Option<String> = if let Some(ref pid) = current_parent_id {
                let mut stmt =
                    conn.prepare("SELECT id FROM notebooks WHERE name = ?1 AND parent_id = ?2")?;
                let mut rows = stmt.query(params![name, pid])?;
                if let Some(row) = rows.next()? {
                    Some(row.get(0)?)
                } else {
                    None
                }
            } else {
                let mut stmt =
                    conn.prepare("SELECT id FROM notebooks WHERE name = ?1 AND parent_id IS NULL")?;
                let mut rows = stmt.query(params![name])?;
                if let Some(row) = rows.next()? {
                    Some(row.get(0)?)
                } else {
                    None
                }
            };

            if let Some(id) = existing_id {
                current_parent_id = Some(id);
            } else {
                let created = NotebookRepository::create(
                    conn,
                    CreateNotebookDto {
                        name,
                        parent_id: current_parent_id,
                    },
                )?;
                current_parent_id = Some(created.id);
            }
        }

        current_parent_id
            .ok_or_else(|| StorageError::Validation("Failed to resolve notebook path".to_string()))
    }

    /// Inspects and expands paths submitted from the file picker.
    /// Safely handles directories (depth 1), single files, and multiple files.
    pub fn expand_and_validate_paths(raw_paths: &[String]) -> Vec<PathBuf> {
        let mut resolved: Vec<PathBuf> = Vec::new();

        for raw in raw_paths {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }

            let path = PathBuf::from(trimmed);
            if !path.exists() {
                // Keep the path so scanner can generate an explicit invalid candidate
                resolved.push(path);
                continue;
            }

            if path.is_dir() {
                // Safely enumerate directory contents without recursive traversal
                if let Ok(entries) = std::fs::read_dir(&path) {
                    for entry in entries.flatten() {
                        let child_path = entry.path();
                        if child_path.is_file() {
                            if let Some(file_name) = child_path.file_name().and_then(|n| n.to_str())
                            {
                                if !file_name.starts_with('.')
                                    && Self::is_folder_import_candidate(&child_path)
                                {
                                    resolved.push(child_path);
                                    if resolved.len() >= MAX_BATCH_FILE_COUNT {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                resolved.push(path);
            }

            if resolved.len() >= MAX_BATCH_FILE_COUNT {
                break;
            }
        }

        resolved
    }

    /// Fully reads and validates a file's content according to format policies, encoding rules, and size limits.
    pub fn read_and_validate_file(
        path: &Path,
        expected_format: ImportFormat,
    ) -> Result<ValidatedFileContent, ImportExportError> {
        if !path.exists() {
            return Err(ImportExportError::CannotReadFile(format!(
                "File '{}' does not exist or was moved.",
                path.display()
            )));
        }

        let metadata = std::fs::metadata(path).map_err(|e| {
            ImportExportError::CannotReadFile(format!(
                "Cannot read metadata for '{}': {e}",
                path.display()
            ))
        })?;

        if !metadata.is_file() {
            return Err(ImportExportError::CannotReadFile(format!(
                "Path '{}' is not a regular file (directories, devices, and special files cannot be imported directly).",
                path.display()
            )));
        }

        let file_size = metadata.len();
        if file_size > MAX_INDIVIDUAL_FILE_SIZE {
            return Err(ImportExportError::FileTooLarge {
                size_bytes: file_size,
                max_bytes: MAX_INDIVIDUAL_FILE_SIZE,
            });
        }

        let mut raw_bytes = Vec::new();
        let mut file = File::open(path).map_err(|e| {
            ImportExportError::CannotReadFile(format!("Cannot open file '{}': {e}", path.display()))
        })?;
        // The size above came from metadata; a file that is still growing (a log) must not be read past the cap.
        (&mut file)
            .take(MAX_INDIVIDUAL_FILE_SIZE + 1)
            .read_to_end(&mut raw_bytes)
            .map_err(|e| {
                ImportExportError::CannotReadFile(format!(
                    "Cannot read bytes from '{}': {e}",
                    path.display()
                ))
            })?;
        if raw_bytes.len() as u64 > MAX_INDIVIDUAL_FILE_SIZE {
            return Err(ImportExportError::FileTooLarge {
                size_bytes: raw_bytes.len() as u64,
                max_bytes: MAX_INDIVIDUAL_FILE_SIZE,
            });
        }

        // Empty file handling
        if raw_bytes.is_empty() {
            return Ok(ValidatedFileContent {
                text: String::new(),
                format: expected_format,
                is_empty: true,
                interchange_doc: None,
            });
        }

        // BOM stripping
        let bytes_without_bom = Self::strip_utf8_bom(&raw_bytes);

        // Binary content rejection
        if Self::is_binary_content(bytes_without_bom) {
            return Err(ImportExportError::Validation(
                "Binary file content detected. Only text files can be imported.".to_string(),
            ));
        }

        // Strict UTF-8 validation
        let utf8_str = std::str::from_utf8(bytes_without_bom).map_err(|_| {
            ImportExportError::InvalidEncoding(
                "File contains invalid UTF-8 encoding and cannot be imported safely.".to_string(),
            )
        })?;

        // Normalize line endings
        let normalized = Self::normalize_line_endings(utf8_str);

        // If JSON interchange, validate schema
        let mut interchange_doc = None;
        if expected_format == ImportFormat::Json {
            let doc: InterchangeDocument = serde_json::from_str(&normalized).map_err(|e| {
                ImportExportError::Validation(format!("Malformed interchange JSON document: {e}"))
            })?;

            if doc.app != "personal-notepad" {
                return Err(ImportExportError::Validation(format!(
                    "Invalid interchange document: expected app 'personal-notepad', found '{}'.",
                    doc.app
                )));
            }

            if doc.version != "1.0" {
                return Err(ImportExportError::Validation(format!(
                    "Unsupported interchange version '{}'. Supported version is '1.0'.",
                    doc.version
                )));
            }

            if doc.notes.len() > MAX_BATCH_FILE_COUNT {
                return Err(ImportExportError::Validation(format!(
                    "Interchange document contains {} notes, exceeding max limit of {} notes.",
                    doc.notes.len(),
                    MAX_BATCH_FILE_COUNT
                )));
            }

            // Validate maximum notebook nesting depth
            for note in &doc.notes {
                if let Some(ref nb_path) = note.notebook_path {
                    let depth = nb_path.split('/').filter(|s| !s.trim().is_empty()).count();
                    if depth > MAX_NOTEBOOK_NESTING_DEPTH {
                        return Err(ImportExportError::Validation(format!(
                            "Interchange note '{}' specifies notebook path '{}' exceeding maximum nesting depth of {} levels.",
                            note.title, nb_path, MAX_NOTEBOOK_NESTING_DEPTH
                        )));
                    }
                }
            }

            interchange_doc = Some(doc);
        }

        Ok(ValidatedFileContent {
            text: normalized,
            format: expected_format,
            is_empty: false,
            interchange_doc,
        })
    }

    /// Checks an incoming note's title and content against existing active notes in SQLite.
    ///
    /// Distinguishes between:
    /// 1. `ExactMatch`: Both title and content match an active note.
    /// 2. `ContentMatch`: Identical content matches an active note under a different title.
    /// 3. `TitleCollisionOnly`: Identical title matches an active note with DIFFERENT content.
    /// 4. `None`: No collision with any active note.
    ///
    /// Invariant: Title equality alone does NOT prove notes are duplicates.
    pub fn check_duplicate(
        conn: &Connection,
        title: &str,
        content: &str,
    ) -> Result<DuplicateMatch, StorageError> {
        Self::check_duplicate_with_key(conn, title, content, None)
    }

    /// Checks for duplicate notes, correctly decrypting active notes when protected by encryption.
    pub fn check_duplicate_with_key(
        conn: &Connection,
        title: &str,
        content: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<DuplicateMatch, StorageError> {
        if SearchRepository::is_encryption_enabled(conn) {
            let Some(key) = dek else {
                return Err(StorageError::Crypto(
                    "Application is locked. Please unlock first.".to_string(),
                ));
            };
            let active_notes = NoteRepository::list_active_with_key(conn, Some(key))?;
            for n in &active_notes {
                if n.title == title && n.content == content {
                    return Ok(DuplicateMatch::ExactMatch {
                        existing_id: n.id.clone(),
                        existing_title: n.title.clone(),
                    });
                }
            }
            if !content.trim().is_empty() {
                for n in &active_notes {
                    if n.content == content {
                        return Ok(DuplicateMatch::ContentMatch {
                            existing_id: n.id.clone(),
                            existing_title: n.title.clone(),
                        });
                    }
                }
            }
            for n in &active_notes {
                if n.title == title {
                    return Ok(DuplicateMatch::TitleCollisionOnly {
                        existing_id: n.id.clone(),
                        existing_title: n.title.clone(),
                    });
                }
            }
            return Ok(DuplicateMatch::None);
        }

        // 1. Check for exact title and exact content match
        let mut exact_stmt = conn.prepare(
            "SELECT id, title FROM notes WHERE title = ?1 AND content = ?2 AND is_deleted = 0 LIMIT 1",
        )?;
        let mut exact_rows = exact_stmt.query(params![title, content])?;
        if let Some(row) = exact_rows.next()? {
            let existing_id: String = row.get(0)?;
            let existing_title: String = row.get(1)?;
            return Ok(DuplicateMatch::ExactMatch {
                existing_id,
                existing_title,
            });
        }

        // 2. Check for exact content match (if content is non-empty)
        if !content.trim().is_empty() {
            let mut content_stmt = conn.prepare(
                "SELECT id, title FROM notes WHERE content = ?1 AND is_deleted = 0 LIMIT 1",
            )?;
            let mut content_rows = content_stmt.query(params![content])?;
            if let Some(row) = content_rows.next()? {
                let existing_id: String = row.get(0)?;
                let existing_title: String = row.get(1)?;
                return Ok(DuplicateMatch::ContentMatch {
                    existing_id,
                    existing_title,
                });
            }
        }

        // 3. Check for title collision only (different content)
        let mut title_stmt = conn
            .prepare("SELECT id, title FROM notes WHERE title = ?1 AND is_deleted = 0 LIMIT 1")?;
        let mut title_rows = title_stmt.query(params![title])?;
        if let Some(row) = title_rows.next()? {
            let existing_id: String = row.get(0)?;
            let existing_title: String = row.get(1)?;
            return Ok(DuplicateMatch::TitleCollisionOnly {
                existing_id,
                existing_title,
            });
        }

        Ok(DuplicateMatch::None)
    }

    /// Evaluates duplicate policy and user selection to determine if an import candidate should be skipped.
    ///
    /// Invariant: Title equality alone does NOT cause a note to be skipped under `SkipExact`.
    /// Invariant: Existing notes are NEVER overwritten.
    pub fn should_skip_candidate(
        policy: DuplicatePolicy,
        dup_match: &DuplicateMatch,
        user_selected: bool,
    ) -> (bool, Option<String>) {
        if !user_selected {
            return (true, Some("Deselected by user.".to_string()));
        }

        match policy {
            DuplicatePolicy::ImportAsNew => (false, None),
            DuplicatePolicy::SkipExact => match dup_match {
                DuplicateMatch::ExactMatch { existing_title, .. } => (
                    true,
                    Some(format!(
                        "Skipped exact duplicate note matching active note '{existing_title}'."
                    )),
                ),
                DuplicateMatch::ContentMatch { existing_title, .. } => (
                    true,
                    Some(format!(
                        "Skipped duplicate content matching active note '{existing_title}'."
                    )),
                ),
                DuplicateMatch::TitleCollisionOnly { .. } => (false, None),
                DuplicateMatch::None => (false, None),
            },
            DuplicatePolicy::Ask => (false, None),
        }
    }

    /// Scans candidate files, evaluates validations, detects format, checks duplicate notes in SQLite,
    /// and constructs a comprehensive preview report for the user.
    pub fn scan_candidates(
        conn: &Connection,
        raw_paths: &[String],
    ) -> Result<ImportPreview, StorageError> {
        Self::scan_candidates_with_key(conn, raw_paths, None)
    }

    /// Scans candidate files, evaluating duplicate notes with active encryption key if protected.
    pub fn scan_candidates_with_key(
        conn: &Connection,
        raw_paths: &[String],
        dek: Option<&SecretBytes>,
    ) -> Result<ImportPreview, StorageError> {
        if SearchRepository::is_encryption_enabled(conn) && dek.is_none() {
            return Err(StorageError::Crypto(
                "Application is locked. Please unlock first.".to_string(),
            ));
        }

        // Safe cancellation handling: an empty selection returns an empty preview without mutating data
        if raw_paths.is_empty() {
            return Ok(ImportPreview {
                candidates: Vec::new(),
                total_files: 0,
                valid_files: 0,
                invalid_files: 0,
                duplicate_files: 0,
                total_size_bytes: 0,
            });
        }

        let paths = Self::expand_and_validate_paths(raw_paths);
        let mut candidates = Vec::new();
        let mut total_size_bytes: u64 = 0;
        let mut valid_count = 0;
        let mut invalid_count = 0;
        let mut duplicate_count = 0;

        for path in paths {
            let id = uuid::Uuid::new_v4().to_string();
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown")
                .to_string();
            let file_path = path.to_string_lossy().to_string();
            let mut proposed_title = Self::derive_proposed_title(&file_name);

            // 1. Check file existence
            if !path.exists() {
                invalid_count += 1;
                candidates.push(ImportCandidate {
                    id,
                    file_path,
                    file_name,
                    file_size: 0,
                    detected_format: ImportFormat::Txt,
                    proposed_title,
                    validation_status: ValidationStatus::Invalid,
                    warnings: Vec::new(),
                    error_message: Some(
                        "File does not exist or is no longer accessible.".to_string(),
                    ),
                    is_duplicate: false,
                    duplicate_note_id: None,
                    duplicate_note_title: None,
                    selected: false,
                });
                continue;
            }

            // 2. Check file metadata and permissions
            let metadata = match std::fs::metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    invalid_count += 1;
                    candidates.push(ImportCandidate {
                        id,
                        file_path,
                        file_name,
                        file_size: 0,
                        detected_format: ImportFormat::Txt,
                        proposed_title,
                        validation_status: ValidationStatus::Invalid,
                        warnings: Vec::new(),
                        error_message: Some(format!("Cannot read file permissions: {e}")),
                        is_duplicate: false,
                        duplicate_note_id: None,
                        duplicate_note_title: None,
                        selected: false,
                    });
                    continue;
                }
            };

            if !metadata.is_file() {
                invalid_count += 1;
                candidates.push(ImportCandidate {
                    id,
                    file_path,
                    file_name,
                    file_size: 0,
                    detected_format: ImportFormat::Txt,
                    proposed_title,
                    validation_status: ValidationStatus::Invalid,
                    warnings: Vec::new(),
                    error_message: Some("Path is not a regular file (directories, FIFOs, and special devices cannot be imported).".to_string()),
                    is_duplicate: false,
                    duplicate_note_id: None,
                    duplicate_note_title: None,
                    selected: false,
                });
                continue;
            }

            let file_size = metadata.len();
            total_size_bytes += file_size;

            // 3. Detect format by extension
            let detected_format = match Self::detect_format_from_path(&path) {
                Some(f) => f,
                None => {
                    invalid_count += 1;
                    candidates.push(ImportCandidate {
                        id,
                        file_path,
                        file_name,
                        file_size,
                        detected_format: ImportFormat::Txt,
                        proposed_title,
                        validation_status: ValidationStatus::Invalid,
                        warnings: Vec::new(),
                        error_message: Some(
                            "Unsupported file extension. Only .txt, .md and .json are supported."
                                .to_string(),
                        ),
                        is_duplicate: false,
                        duplicate_note_id: None,
                        duplicate_note_title: None,
                        selected: false,
                    });
                    continue;
                }
            };

            // 4. Validate file size limits
            if file_size > MAX_INDIVIDUAL_FILE_SIZE {
                invalid_count += 1;
                candidates.push(ImportCandidate {
                    id,
                    file_path,
                    file_name,
                    file_size,
                    detected_format,
                    proposed_title,
                    validation_status: ValidationStatus::Invalid,
                    warnings: Vec::new(),
                    error_message: Some(format!(
                        "File exceeds 10 MB size limit ({:.2} MB).",
                        file_size as f64 / (1024.0 * 1024.0)
                    )),
                    is_duplicate: false,
                    duplicate_note_id: None,
                    duplicate_note_title: None,
                    selected: false,
                });
                continue;
            }

            // 5. Read and validate file content
            let mut warnings = Vec::new();
            let validated = match Self::read_and_validate_file(&path, detected_format) {
                Ok(v) => v,
                Err(e) => {
                    invalid_count += 1;
                    candidates.push(ImportCandidate {
                        id,
                        file_path,
                        file_name,
                        file_size,
                        detected_format,
                        proposed_title,
                        validation_status: ValidationStatus::Invalid,
                        warnings: Vec::new(),
                        error_message: Some(e.to_string()),
                        is_duplicate: false,
                        duplicate_note_id: None,
                        duplicate_note_title: None,
                        selected: false,
                    });
                    continue;
                }
            };

            if validated.is_empty {
                warnings
                    .push("File is empty (0 bytes). An empty note will be created.".to_string());
            }

            // 6. Check for duplicate note in SQLite
            // Distinguish between ExactMatch, ContentMatch, TitleCollisionOnly, and None.
            // Invariant: Title equality alone does not treat two notes as duplicates.
            let dup_match = if let Some(ref doc) = validated.interchange_doc {
                let total_omitted_att: usize = doc
                    .notes
                    .iter()
                    .filter_map(|n| n.attachments_omitted_count)
                    .sum();
                if total_omitted_att > 0 {
                    warnings.push(format!("Source package notes omit {total_omitted_att} attachment(s) not bundled in JSON interchange."));
                }
                let total_ext_links: usize = doc
                    .notes
                    .iter()
                    .map(|n| {
                        n.internal_links
                            .iter()
                            .filter(|l| !l.is_package_internal)
                            .count()
                    })
                    .sum();
                if total_ext_links > 0 {
                    warnings.push(format!(
                        "Package contains {total_ext_links} link(s) to notes outside this export."
                    ));
                }

                if doc.notes.len() == 1 {
                    proposed_title = Self::sanitize_title(&doc.notes[0].title);
                    Self::check_duplicate_with_key(
                        conn,
                        &proposed_title,
                        &doc.notes[0].content,
                        dek,
                    )?
                } else {
                    warnings.push(format!(
                        "Structured package containing {} note(s).",
                        doc.notes.len()
                    ));
                    DuplicateMatch::None
                }
            } else {
                Self::check_duplicate_with_key(conn, &proposed_title, &validated.text, dek)?
            };

            let (is_duplicate, duplicate_note_id, duplicate_note_title) = match dup_match {
                DuplicateMatch::ExactMatch {
                    existing_id,
                    existing_title,
                } => {
                    duplicate_count += 1;
                    warnings.push(format!("Exact duplicate note detected: identical to active note '{existing_title}'."));
                    (true, Some(existing_id), Some(existing_title))
                }
                DuplicateMatch::ContentMatch {
                    existing_id,
                    existing_title,
                } => {
                    duplicate_count += 1;
                    warnings.push(format!("Duplicate content detected: identical to active note '{existing_title}' with different title."));
                    (true, Some(existing_id), Some(existing_title))
                }
                DuplicateMatch::TitleCollisionOnly {
                    existing_id,
                    existing_title,
                } => {
                    // Crucial: Title equality alone is NOT an exact duplicate!
                    warnings.push(format!("Title collision: an existing note '{existing_title}' shares this title with different content. Both notes will be kept safely."));
                    (false, Some(existing_id), Some(existing_title))
                }
                DuplicateMatch::None => (false, None, None),
            };

            valid_count += 1;
            let validation_status = if !warnings.is_empty() {
                ValidationStatus::Warning
            } else {
                ValidationStatus::Valid
            };

            candidates.push(ImportCandidate {
                id,
                file_path,
                file_name,
                file_size,
                detected_format,
                proposed_title,
                validation_status,
                warnings,
                error_message: None,
                is_duplicate,
                duplicate_note_id,
                duplicate_note_title,
                selected: true,
            });
        }

        // Check aggregate batch limit
        if total_size_bytes > MAX_BATCH_AGGREGATE_SIZE {
            // Flag preview with aggregate size warning
            for c in &mut candidates {
                c.warnings.push(format!(
                    "Batch aggregate size ({:.2} MB) exceeds recommended 100 MB limit.",
                    total_size_bytes as f64 / (1024.0 * 1024.0)
                ));
            }
        }

        Ok(ImportPreview {
            total_files: candidates.len(),
            valid_files: valid_count,
            invalid_files: invalid_count,
            duplicate_files: duplicate_count,
            total_size_bytes,
            candidates,
        })
    }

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
        if SearchRepository::is_encryption_enabled(conn) && dek.is_none() {
            return Err(StorageError::Crypto(
                "Application is locked. Please unlock first.".to_string(),
            ));
        }

        let start_time = std::time::Instant::now();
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
                // Structured JSON package: contains 1 or more notes
                let tx_result = (|| -> Result<(Vec<String>, Vec<String>), StorageError> {
                    let tx = conn.transaction()?;
                    let mut created_ids = Vec::new();
                    let mut omitted_att_notices = Vec::new();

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

                        // Check duplicate under chosen policy
                        let dup_match = Self::check_duplicate_with_key(
                            &tx,
                            &note_title,
                            &interchange_note.content,
                            dek,
                        )?;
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
                        let resolved_notebook_id = if request.options.target_notebook_id.is_some() {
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

                        if let Some(omitted_count) = interchange_note.attachments_omitted_count {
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
                        created_ids.push(target_note_id);
                    }

                    tx.commit()?;
                    Ok((created_ids, omitted_att_notices))
                })();

                match tx_result {
                    Ok((ids, notices)) => {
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
                let dup_match =
                    Self::check_duplicate_with_key(conn, &final_title, &validated.text, dek)?;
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
                            content: Some(validated.text),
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

#[cfg(test)]
#[path = "import_export_tests.rs"]
mod tests;
