use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::{
    ImportExportService, ValidatedFileContent, MAX_BATCH_AGGREGATE_SIZE, MAX_BATCH_FILE_COUNT,
    MAX_INDIVIDUAL_FILE_SIZE, MAX_NOTEBOOK_NESTING_DEPTH,
};
use crate::storage::crypto::SecretBytes;
use crate::storage::errors::{ImportExportError, StorageError};
use crate::storage::models::{
    CreateNotebookDto, DuplicateMatch, DuplicatePolicy, ImportCandidate, ImportFormat,
    ImportPreview, InterchangeDocument, ValidationStatus,
};
use crate::storage::repositories::{NoteRepository, NotebookRepository, SearchRepository};

fn hash_content(content: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hasher.finalize().into()
}

/// In-memory O(1) duplicate index built once from decrypted active notes when encryption is enabled.
/// Avoids O(N * M) full-table decryption during batch scan and execute import operations.
#[derive(Debug, Default)]
pub(super) struct DuplicateLookupIndex {
    /// (title, sha256(content)) -> (id, title)
    exact: HashMap<(String, [u8; 32]), (String, String)>,
    /// sha256(content) -> (id, title) for non-whitespace content
    content: HashMap<[u8; 32], (String, String)>,
    /// title -> (id, title)
    titles: HashMap<String, (String, String)>,
}

impl DuplicateLookupIndex {
    /// Populates the index in a single pass over all active encrypted notes.
    pub(super) fn build_from_db(conn: &Connection, dek: &SecretBytes) -> Result<Self, StorageError> {
        let mut index = Self::default();
        let active_notes = NoteRepository::list_active_with_key(conn, Some(dek))?;
        for n in active_notes {
            index.record_inserted(n.id, n.title, &n.content);
        }
        Ok(index)
    }

    /// Checks a candidate note against indexed active notes with exact precedence:
    /// `ExactMatch` -> `ContentMatch` (non-whitespace only) -> `TitleCollisionOnly` -> `None`.
    pub(super) fn check(&self, title: &str, content: &str) -> DuplicateMatch {
        let digest = hash_content(content);
        if let Some((existing_id, existing_title)) = self.exact.get(&(title.to_string(), digest)) {
            return DuplicateMatch::ExactMatch {
                existing_id: existing_id.clone(),
                existing_title: existing_title.clone(),
            };
        }
        if !content.trim().is_empty() {
            if let Some((existing_id, existing_title)) = self.content.get(&digest) {
                return DuplicateMatch::ContentMatch {
                    existing_id: existing_id.clone(),
                    existing_title: existing_title.clone(),
                };
            }
        }
        if let Some((existing_id, existing_title)) = self.titles.get(title) {
            return DuplicateMatch::TitleCollisionOnly {
                existing_id: existing_id.clone(),
                existing_title: existing_title.clone(),
            };
        }
        DuplicateMatch::None
    }

    /// Records a note loaded from DB or freshly committed during the same import batch.
    /// Keeps the first-seen entry per key for deterministic duplicate reporting.
    pub(super) fn record_inserted(&mut self, id: String, title: String, content: &str) {
        let digest = hash_content(content);
        let entry = (id, title.clone());
        self.exact
            .entry((title.clone(), digest))
            .or_insert_with(|| entry.clone());
        if !content.trim().is_empty() {
            self.content.entry(digest).or_insert_with(|| entry.clone());
        }
        self.titles.entry(title).or_insert(entry);
    }
}

impl ImportExportService {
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

    /// Checks for duplicate notes using a prebuilt encrypted lookup index when provided,
    /// avoiding repeated full-table decryption across batch candidates.
    pub(super) fn check_duplicate_with_index(
        conn: &Connection,
        title: &str,
        content: &str,
        dek: Option<&SecretBytes>,
        dup_index: Option<&DuplicateLookupIndex>,
    ) -> Result<DuplicateMatch, StorageError> {
        if let Some(index) = dup_index {
            return Ok(index.check(title, content));
        }
        Self::check_duplicate_with_key(conn, title, content, dek)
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
            let index = DuplicateLookupIndex::build_from_db(conn, key)?;
            return Ok(index.check(title, content));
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
        let is_encrypted = SearchRepository::is_encryption_enabled(conn);
        if is_encrypted && dek.is_none() {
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
        let mut dup_index: Option<DuplicateLookupIndex> = None;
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
                    if is_encrypted && dup_index.is_none() {
                        if let Some(key) = dek {
                            dup_index = Some(DuplicateLookupIndex::build_from_db(conn, key)?);
                        }
                    }
                    Self::check_duplicate_with_index(
                        conn,
                        &proposed_title,
                        &doc.notes[0].content,
                        dek,
                        dup_index.as_ref(),
                    )?
                } else {
                    warnings.push(format!(
                        "Structured package containing {} note(s).",
                        doc.notes.len()
                    ));
                    DuplicateMatch::None
                }
            } else {
                if is_encrypted && dup_index.is_none() {
                    if let Some(key) = dek {
                        dup_index = Some(DuplicateLookupIndex::build_from_db(conn, key)?);
                    }
                }
                Self::check_duplicate_with_index(
                    conn,
                    &proposed_title,
                    &validated.text,
                    dek,
                    dup_index.as_ref(),
                )?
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
}
