use serde::{Deserialize, Serialize};

/// Strongly typed lifecycle state of a note (Phase 8, Task 2)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteLifecycle {
    Active,
    Trashed,
}

impl NoteLifecycle {
    pub fn is_active(&self) -> bool {
        matches!(self, NoteLifecycle::Active)
    }

    pub fn is_trashed(&self) -> bool {
        matches!(self, NoteLifecycle::Trashed)
    }
}

/// Persistent Note model
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub content: String,
    pub format: String,
    pub notebook_id: Option<String>,
    pub created_at: String,
    pub modified_at: String,
    pub is_favorite: bool,
    pub is_pinned: bool,
    pub is_deleted: bool,
    pub deleted_at: Option<String>,
    #[serde(default)]
    pub is_hidden: bool,
}

impl Note {
    /// Returns the authoritative NoteLifecycle state derived from is_deleted
    pub fn lifecycle(&self) -> NoteLifecycle {
        if self.is_deleted {
            NoteLifecycle::Trashed
        } else {
            NoteLifecycle::Active
        }
    }
}

/// DTO for creating a new note
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateNoteDto {
    pub title: Option<String>,
    pub description: Option<String>,
    pub content: Option<String>,
    pub format: Option<String>,
    pub notebook_id: Option<String>,
    pub is_favorite: Option<bool>,
    pub is_pinned: Option<bool>,
}

/// DTO for updating an existing note
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateNoteDto {
    pub title: Option<String>,
    pub description: Option<String>,
    pub content: Option<String>,
    pub format: Option<String>,
    pub notebook_id: Option<String>,
    pub is_favorite: Option<bool>,
    pub is_pinned: Option<bool>,
    pub is_deleted: Option<bool>,
    pub is_hidden: Option<bool>,
}

/// Lightweight aggregate note counts DTO (Phase 13, Task 9)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteCountsDto {
    pub total: usize,
    pub favorites: usize,
    pub unfiled: usize,
    pub trash: usize,
    pub by_notebook: std::collections::HashMap<String, usize>,
}

/// Query options for bounded, paginated note listing (Phase 13, Task 9)
#[derive(Debug, Clone, Default)]
pub struct ListNotesQueryOptions<'a> {
    pub include_deleted: bool,
    pub notebook_id: Option<&'a str>,
    pub unfiled_only: bool,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub content_limit: Option<usize>,
    pub include_hidden: bool,
}

/// Sort order for compact Explorer tree note listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeSortOrder {
    #[default]
    Modified,
    Title,
}

/// Lightweight note row for the VS Code–style Explorer tree.
/// Intentionally excludes `content`, `preview`, and `description` so listing
/// folders never reads or AES-GCM decrypts large bodies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeNoteItem {
    pub id: String,
    pub title: String,
    pub format: String,
    pub notebook_id: Option<String>,
    pub is_favorite: bool,
    pub is_pinned: bool,
    pub is_hidden: bool,
    pub is_deleted: bool,
    pub modified_at: String,
    pub deleted_at: Option<String>,
    pub attachment_count: usize,
}

/// Filter and pagination options for `NoteRepository::list_tree_items_with_key`.
#[derive(Debug, Clone, Default)]
pub struct TreeNotesQueryOptions<'a> {
    pub notebook_id: Option<&'a str>,
    pub unfiled_only: bool,
    pub favorites_only: bool,
    pub tag_id: Option<&'a str>,
    pub trashed_only: bool,
    pub include_hidden: bool,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub sort: TreeSortOrder,
}

/// Persistent Notebook model
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notebook {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub created_at: String,
    pub modified_at: String,
}

/// DTO for creating a notebook
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateNotebookDto {
    pub name: String,
    pub parent_id: Option<String>,
}

/// DTO for updating a notebook (rename)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateNotebookDto {
    pub name: String,
}

/// Persistent Tag model
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub created_at: String,
}

/// DTO for creating a tag
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTagDto {
    pub name: String,
}

/// DTO for updating a tag (rename)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateTagDto {
    pub name: String,
}

/// Many-to-many link between Note and Tag
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteTag {
    pub note_id: String,
    pub tag_id: String,
}

/// File attachment metadata model (Phase 7, Task 2)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub note_id: String,
    pub file_name: String,
    pub relative_path: String,
    pub mime_type: Option<String>,
    pub file_size: i64,
    pub created_at: String,
    pub modified_at: String,
}

impl Attachment {
    /// Validates essential attachment invariants.
    pub fn is_valid(&self) -> bool {
        !self.id.trim().is_empty()
            && !self.note_id.trim().is_empty()
            && !self.file_name.trim().is_empty()
            && !self.relative_path.trim().is_empty()
            && self.file_size >= 0
    }
}

/// DTO for requesting an attachment to be added to a note
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddAttachmentDto {
    pub note_id: String,
    pub source_path: String,
}

/// DTO for inserting an attachment record into the database
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAttachmentDto {
    pub note_id: String,
    pub file_name: String,
    pub relative_path: String,
    pub mime_type: Option<String>,
    pub file_size: i64,
}

/// Public frontend-safe attachment metadata DTO
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentMetadataDto {
    pub id: String,
    pub note_id: String,
    pub file_name: String,
    pub mime_type: Option<String>,
    pub file_size: i64,
    pub created_at: String,
    pub modified_at: String,
}

impl From<Attachment> for AttachmentMetadataDto {
    fn from(att: Attachment) -> Self {
        Self {
            id: att.id,
            note_id: att.note_id,
            file_name: att.file_name,
            mime_type: att.mime_type,
            file_size: att.file_size,
            created_at: att.created_at,
            modified_at: att.modified_at,
        }
    }
}

/// Detailed issue when a database attachment points to a missing file on disk (Phase 7, Task 21)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingManagedFileIssue {
    pub attachment_id: String,
    pub note_id: String,
    pub file_name: String,
    pub relative_path: String,
}

/// Detailed issue when recorded attachment size does not match byte size on disk (Phase 7, Task 21)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeMismatchIssue {
    pub attachment_id: String,
    pub note_id: String,
    pub file_name: String,
    pub relative_path: String,
    pub recorded_size: i64,
    pub actual_size: u64,
}

/// Comprehensive report produced by storage consistency and orphan checks (Phase 7, Task 21)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentConsistencyReport {
    pub missing_managed_files: Vec<MissingManagedFileIssue>,
    pub unreferenced_managed_files: Vec<String>,
    pub abandoned_temp_files: Vec<String>,
    pub size_mismatches: Vec<SizeMismatchIssue>,
    pub total_attachments_checked: usize,
    pub total_disk_files_checked: usize,
    pub is_consistent: bool,
}

/// Application setting key-value pair
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub key: String,
    pub value: String,
}

/// Canonical note metadata representation (Task 29)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteMetadata {
    pub note_id: String,
    pub created_at: String,
    pub modified_at: String,
    pub format: String,
    pub notebook_id: Option<String>,
    pub notebook_path: Option<String>,
    pub is_favorite: bool,
    pub is_pinned: bool,
    pub tags: Vec<Tag>,
    pub word_count: usize,
    pub character_count: usize,
    pub byte_size: usize,
    #[serde(default)]
    pub is_hidden: bool,
}

impl NoteMetadata {
    pub fn from_note_and_tags(note: &Note, tags: Vec<Tag>) -> Self {
        let content = &note.content;
        let word_count = content.split_whitespace().count();
        let character_count = content.chars().count();
        let byte_size = content.len();

        Self {
            note_id: note.id.clone(),
            created_at: note.created_at.clone(),
            modified_at: note.modified_at.clone(),
            format: note.format.clone(),
            notebook_id: note.notebook_id.clone(),
            notebook_path: None,
            is_favorite: note.is_favorite,
            is_pinned: note.is_pinned,
            tags,
            word_count,
            character_count,
            byte_size,
            is_hidden: note.is_hidden,
        }
    }

    /// Returns the user-facing format display name (Task 32: "Plain Text" vs "Markdown").
    pub fn format_display(&self) -> &'static str {
        format_display_name(&self.format)
    }
}

/// Helper returning user-facing display name for note format code (Task 32).
pub fn format_display_name(format: &str) -> &'static str {
    match format.to_ascii_lowercase().as_str() {
        "md" => "Markdown",
        _ => "Plain Text",
    }
}

/// Canonical Search Result model (Phase 6, Task 4, 12, 13)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub note_id: String,
    pub title: String,
    pub snippet: Option<String>,
    pub modified_at: String,
    pub notebook_id: Option<String>,
    pub favorite: bool,
}

/// Search index diagnostic and health status (Phase 13, Task 10)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchIndexDiagnostic {
    pub is_encrypted: bool,
    pub fts_table_exists: bool,
    pub triggers_intact: bool,
    pub integrity_check_passed: bool,
    pub active_notes_count: usize,
    pub fts_entries_count: usize,
    pub is_consistent: bool,
}

/// Lightweight item representation for trashed notes listing (Phase 8, Task 10)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashedNoteItem {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub notebook_id: Option<String>,
    pub notebook_name: Option<String>,
    pub created_at: String,
    pub modified_at: String,
    pub deleted_at: Option<String>,
    pub is_favorite: bool,
    pub is_hidden: bool,
    pub attachment_count: usize,
}

/// Typed report of a single permanent deletion operation (Phase 8, Task 7)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermanentDeleteResult {
    pub note_id: String,
    pub success: bool,
    pub attachment_cleanup_failed: bool,
    pub error_message: Option<String>,
}

/// Typed summary of an empty-trash batch operation (Phase 8, Task 8)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyTrashResult {
    pub deleted_count: usize,
    pub failed_count: usize,
    pub attachment_cleanup_failures: Vec<String>,
    pub errors: Vec<String>,
}

/// Strongly typed lifecycle status of an internal link target (Phase 9, Task 3)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkTargetLifecycle {
    Active,
    Trashed,
    Missing,
}

impl LinkTargetLifecycle {
    pub fn is_active(&self) -> bool {
        matches!(self, LinkTargetLifecycle::Active)
    }

    pub fn is_trashed(&self) -> bool {
        matches!(self, LinkTargetLifecycle::Trashed)
    }

    pub fn is_missing(&self) -> bool {
        matches!(self, LinkTargetLifecycle::Missing)
    }
}

/// Representation of a parsed internal link token in note content
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedInternalLink {
    pub target_id: String,
    pub label: String,
    pub raw: String,
    pub start_index: usize,
    pub end_index: usize,
}

/// Resolved target metadata for following or inspecting an internal link
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedLinkTarget {
    pub target_id: String,
    pub title: Option<String>,
    pub lifecycle: LinkTargetLifecycle,
    pub notebook_id: Option<String>,
    pub notebook_name: Option<String>,
}

/// Lightweight item for searching/picking notes to link to
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkableNoteItem {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub notebook_id: Option<String>,
    pub notebook_name: Option<String>,
    pub modified_at: String,
}

/// Backlink item indicating a source note that contains a link to the target note
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacklinkItem {
    pub source_note_id: String,
    pub source_note_title: String,
    pub source_notebook_id: Option<String>,
    pub source_notebook_name: Option<String>,
    pub label_snippet: Option<String>,
    pub modified_at: String,
}

/// Supported formats for importing notes
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportFormat {
    Txt,
    Md,
    Json,
}

/// Supported formats for exporting notes
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Txt,
    Md,
    Json,
    /// One ZIP archive: a folder per note with its attachments in `assets/`
    Zip,
}

/// Duplicate resolution policy during import
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DuplicatePolicy {
    #[default]
    ImportAsNew,
    SkipExact,
    Ask,
}

/// Detailed classification of duplicate check results against active database notes
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DuplicateMatch {
    ExactMatch {
        existing_id: String,
        existing_title: String,
    },
    ContentMatch {
        existing_id: String,
        existing_title: String,
    },
    TitleCollisionOnly {
        existing_id: String,
        existing_title: String,
    },
    None,
}

/// Validation status of an import candidate file
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ValidationStatus {
    Valid,
    Warning,
    Invalid,
}

/// A scanned candidate file ready for user inspection in preview
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCandidate {
    pub id: String,
    pub file_path: String,
    pub file_name: String,
    pub file_size: u64,
    pub detected_format: ImportFormat,
    pub proposed_title: String,
    pub validation_status: ValidationStatus,
    pub warnings: Vec<String>,
    pub error_message: Option<String>,
    pub is_duplicate: bool,
    pub duplicate_note_id: Option<String>,
    pub duplicate_note_title: Option<String>,
    pub selected: bool,
}

/// Batch preview result returned after scanning candidate files
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub candidates: Vec<ImportCandidate>,
    pub total_files: usize,
    pub valid_files: usize,
    pub invalid_files: usize,
    pub duplicate_files: usize,
    pub total_size_bytes: u64,
}

/// Options configured by the user in the import preview modal
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImportOptions {
    pub target_notebook_id: Option<String>,
    pub duplicate_policy: DuplicatePolicy,
}

/// Per-candidate override submitted in the execution request
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCandidateOverride {
    pub id: String,
    #[serde(default)]
    pub file_path: String,
    pub selected: bool,
    pub custom_title: Option<String>,
}

/// Overall operation outcome category per Phase 10, Task 19 specification
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationOutcome {
    FullSuccess,
    SuccessWithWarnings,
    PartialSuccess,
    Cancelled,
    TotalFailure,
}

/// Progress notification emitted during an import operation
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgress {
    pub operation_id: Option<String>,
    pub total: usize,
    pub current_index: usize,
    pub current_file: String,
    pub imported_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub cancelled_count: usize,
}

/// Progress notification emitted during an export operation
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub operation_id: Option<String>,
    pub total: usize,
    pub current_index: usize,
    pub current_title: String,
    pub exported_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub cancelled_count: usize,
}

/// Full execution request payload for committing an import
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRequest {
    #[serde(default)]
    pub operation_id: Option<String>,
    pub candidates: Vec<ImportCandidateOverride>,
    pub options: ImportOptions,
}

/// Status of an individual imported file
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportItemStatus {
    Imported,
    Skipped,
    Rejected,
    Cancelled,
    Failed,
}

/// Result of importing an individual file
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportFileResult {
    pub candidate_id: String,
    pub file_name: String,
    pub status: ImportItemStatus,
    pub created_note_id: Option<String>,
    pub message: Option<String>,
}

/// Overall execution summary report of an import batch
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub total_processed: usize,
    pub imported_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    #[serde(default)]
    pub cancelled_count: usize,
    #[serde(default)]
    pub outcome: Option<OperationOutcome>,
    pub results: Vec<ImportFileResult>,
    pub duration_ms: u64,
}

impl ImportSummary {
    pub fn calculate_outcome(&self) -> OperationOutcome {
        if self.cancelled_count > 0 {
            OperationOutcome::Cancelled
        } else if self.total_processed > 0 && self.failed_count == self.total_processed {
            OperationOutcome::TotalFailure
        } else if self.failed_count > 0 {
            OperationOutcome::PartialSuccess
        } else if self.skipped_count > 0 || self.results.iter().any(|r| r.message.is_some()) {
            OperationOutcome::SuccessWithWarnings
        } else {
            OperationOutcome::FullSuccess
        }
    }
}

/// Request to export a single note
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSingleNoteRequest {
    pub note_id: String,
    pub format: ExportFormat,
    pub destination_path: String,
    #[serde(default)]
    pub overwrite: bool,
}

/// Scope of notes selected for export (Phase 10, Task 15)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExportScope {
    SingleNote {
        note_id: String,
    },
    SelectedNotes {
        note_ids: Vec<String>,
    },
    Notebook {
        notebook_id: String,
        include_nested: bool,
    },
    Unfiled,
    AllNotes,
}

/// Lightweight metadata item for notes resolved in an export selection preview
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportNoteMetadataItem {
    pub id: String,
    pub title: String,
    pub format: String,
    pub notebook_id: Option<String>,
    pub notebook_path: Option<String>,
    pub is_favorite: bool,
    pub is_pinned: bool,
    pub tag_count: usize,
    pub content_length_bytes: usize,
    pub modified_at: String,
}

/// Preview and validation report of a proposed export selection
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSelectionPreview {
    pub total_requested: usize,
    pub total_included: usize,
    pub skipped_trashed_count: usize,
    pub skipped_missing_count: usize,
    pub notes: Vec<ExportNoteMetadataItem>,
    pub included_notebook_count: usize,
}

/// Request to export multiple notes or an entire notebook
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportBatchRequest {
    #[serde(default)]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub scope: Option<ExportScope>,
    #[serde(default)]
    pub note_ids: Vec<String>,
    pub format: ExportFormat,
    #[serde(default)]
    pub destination_dir: String,
    pub destination_file: Option<String>,
    #[serde(default)]
    pub include_metadata: bool,
    #[serde(default)]
    pub overwrite: bool,
}

/// Status of an individual exported note
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportItemStatus {
    Exported,
    Skipped,
    Cancelled,
    Failed,
}

/// Result of exporting an individual note
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFileResult {
    pub note_id: String,
    pub note_title: String,
    pub file_path: String,
    pub status: ExportItemStatus,
    pub message: Option<String>,
}

/// Overall execution summary report of an export batch
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSummary {
    pub total_notes: usize,
    pub exported_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    #[serde(default)]
    pub cancelled_count: usize,
    #[serde(default)]
    pub outcome: Option<OperationOutcome>,
    pub results: Vec<ExportFileResult>,
    pub duration_ms: u64,
}

impl ExportSummary {
    pub fn calculate_outcome(&self) -> OperationOutcome {
        if self.cancelled_count > 0 {
            OperationOutcome::Cancelled
        } else if self.total_notes > 0 && self.failed_count == self.total_notes {
            OperationOutcome::TotalFailure
        } else if self.failed_count > 0 {
            OperationOutcome::PartialSuccess
        } else if self.skipped_count > 0 || self.results.iter().any(|r| r.message.is_some()) {
            OperationOutcome::SuccessWithWarnings
        } else {
            OperationOutcome::FullSuccess
        }
    }
}

/// Version 1.0 Portable Interchange Document Schema
fn default_format_identifier() -> String {
    "personal-notepad-interchange".to_string()
}

fn default_interchange_format() -> String {
    "txt".to_string()
}

/// Representation of an internal note link reference inside an interchange note
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterchangeInternalLink {
    pub label: String,
    pub target_export_id: String,
    pub is_package_internal: bool,
}

/// Version 1.0 Portable Interchange Document Schema
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterchangeDocument {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none", default)]
    pub schema: Option<String>,
    pub app: String,
    #[serde(default = "default_format_identifier")]
    pub format: String,
    pub version: String,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub note_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_link_policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_policy: Option<String>,
    pub notes: Vec<InterchangeNote>,
}

/// Individual note representation in the portable interchange document
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterchangeNote {
    pub export_id: String,
    pub title: String,
    pub content: String,
    #[serde(default = "default_interchange_format")]
    pub format: String,
    #[serde(default)]
    pub notebook_path: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub is_favorite: bool,
    #[serde(default)]
    pub is_pinned: bool,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub modified_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments_omitted_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub internal_links: Vec<InterchangeInternalLink>,
}

// =========================================================================
// Phase 11 — Backup & Data Safety Domain Models and DTOs (Task 4)
// =========================================================================

pub const CURRENT_BACKUP_FORMAT_VERSION: u32 = 1;
pub const BACKUP_FORMAT_IDENTIFIER: &str = "personal-notepad-backup";
pub const PRIMARY_BACKUP_EXTENSION: &str = "pnbackup";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupType {
    Manual,
    Automatic,
    Checkpoint,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupDatabaseInfo {
    pub entry_path: String,
    pub file_size: u64,
    pub sha256: String,
    pub schema_version: i32,
    pub note_count: usize,
    pub notebook_count: usize,
    pub tag_count: usize,
    pub trash_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupAttachmentsSummary {
    pub total_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupAttachmentItem {
    pub id: String,
    pub note_id: String,
    pub file_name: String,
    pub relative_path: String,
    pub file_size: u64,
    pub mime_type: Option<String>,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupScopeDeclaration {
    pub includes_settings: bool,
    pub includes_trash: bool,
    pub includes_attachments: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupManifest {
    pub format_identifier: String,
    pub format_version: u32,
    pub app_version: String,
    pub created_at: String,
    pub backup_type: BackupType,
    pub database: BackupDatabaseInfo,
    pub attachments_summary: BackupAttachmentsSummary,
    #[serde(default)]
    pub attachments: Vec<BackupAttachmentItem>,
    pub scope: BackupScopeDeclaration,
    #[serde(default)]
    pub checksums: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub is_encrypted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encryption_algorithm: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupCreateRequest {
    pub destination_path: Option<String>,
    pub backup_type: Option<BackupType>,
    pub allow_overwrite: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupCreateResult {
    pub success: bool,
    pub file_path: String,
    pub file_name: String,
    pub file_size: u64,
    pub created_at: String,
    pub backup_type: BackupType,
    pub verified: bool,
    pub note_count: usize,
    pub attachment_count: usize,
    pub warning_message: Option<String>,
    #[serde(default)]
    pub is_encrypted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupListItem {
    pub file_path: String,
    pub file_name: String,
    pub file_size: u64,
    pub created_at: String,
    pub backup_type: BackupType,
    pub format_version: Option<u32>,
    pub schema_version: Option<i32>,
    pub note_count: Option<usize>,
    pub notebook_count: Option<usize>,
    pub attachment_count: Option<usize>,
    pub is_verified: bool,
    pub is_valid: bool,
    pub issue_summary: Option<String>,
    #[serde(default)]
    pub is_encrypted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupValidationIssueSeverity {
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupValidationIssue {
    pub severity: BackupValidationIssueSeverity,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupCompatibilityStatus {
    Compatible,
    RequiresMigration,
    IncompatibleVersion,
    Corrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BackupValidationResult {
    pub is_valid: bool,
    pub compatibility: BackupCompatibilityStatus,
    pub manifest: Option<BackupManifest>,
    pub issues: Vec<BackupValidationIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RestorePreviewResult {
    pub file_path: String,
    pub file_name: String,
    pub file_size: u64,
    pub created_at: String,
    pub backup_type: BackupType,
    pub format_version: u32,
    pub schema_version: i32,
    pub note_count: usize,
    pub notebook_count: usize,
    pub tag_count: usize,
    pub trash_count: usize,
    pub attachment_count: usize,
    pub attachment_total_bytes: u64,
    pub includes_settings: bool,
    pub compatibility: BackupCompatibilityStatus,
    pub warnings: Vec<String>,
    pub can_restore: bool,
    #[serde(default)]
    pub is_encrypted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encryption_algorithm: Option<String>,
}

/// Authoritative metadata for a pre-restore recovery checkpoint (Phase 11, Task 16).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCheckpoint {
    pub checkpoint_id: String,
    pub file_path: String,
    pub file_name: String,
    pub file_size: u64,
    pub created_at: String,
    pub note_count: usize,
    pub trash_count: usize,
    pub notebook_count: usize,
    pub tag_count: usize,
    pub attachment_count: usize,
    pub attachment_total_bytes: u64,
    pub schema_version: i32,
    pub is_verified: bool,
    #[serde(default)]
    pub is_encrypted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupRestoreRequest {
    pub file_path: String,
    #[serde(default)]
    pub operation_id: Option<String>,
}

/// Detailed post-restore validation report confirming data and schema integrity across all subsystems (Phase 11, Task 20).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PostRestoreValidationReport {
    pub is_valid: bool,
    pub integrity_check_passed: bool,
    pub foreign_key_check_passed: bool,
    pub schema_version: i32,
    pub note_count: usize,
    pub notebook_count: usize,
    pub tag_count: usize,
    pub trash_count: usize,
    pub attachment_count: usize,
    pub attachments_verified_on_disk: bool,
    pub fts_rebuilt_and_queryable: bool,
    pub internal_links_verified: bool,
    pub settings_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupRestoreResult {
    pub success: bool,
    pub restored_at: String,
    pub note_count: usize,
    pub notebook_count: usize,
    pub tag_count: usize,
    pub trash_count: usize,
    pub attachment_count: usize,
    pub checkpoint_path: String,
    pub warning_message: Option<String>,
    #[serde(default)]
    pub validation_report: Option<PostRestoreValidationReport>,
}

/// Authoritative summary of an isolated staged archive extraction (Phase 11, Task 17).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StagedRestoreSummary {
    pub staging_id: String,
    pub staging_dir: String,
    pub database_path: String,
    pub manifest_present: bool,
    pub total_extracted_files: usize,
    pub total_extracted_bytes: u64,
    pub note_count: usize,
    pub notebook_count: usize,
    pub tag_count: usize,
    pub trash_count: usize,
    pub attachment_count: usize,
    pub initial_schema_version: i32,
    pub is_valid: bool,
}

/// Result of running database schema migrations on a staged database before activation (Phase 11, Task 18).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StagedMigrationResult {
    pub staging_id: String,
    pub staging_dir: String,
    pub previous_schema_version: i32,
    pub migrated_schema_version: i32,
    pub migrations_applied: usize,
    pub note_count: usize,
    pub trash_count: usize,
    pub notebook_count: usize,
    pub tag_count: usize,
    pub attachment_count: usize,
    pub is_verified: bool,
}

/// Lifecycle phases of a controlled restore activation operation (Phase 11, Task 19).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RestoreActivationPhase {
    Initiated,
    CheckpointCreated,
    FilesSwapped,
    PostVerificationStarted,
    RollbackInProgress,
    RolledBack,
    Completed,
}

/// Durable marker payload tracking multi-component restore activation state across crashes (Phase 11, Task 19).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RestoreActivationMarker {
    pub operation_id: String,
    pub started_at: String,
    pub candidate_archive_path: String,
    pub staging_dir: String,
    pub checkpoint_path: String,
    pub live_db_backup_path: String,
    pub live_attachments_backup_path: String,
    pub phase: RestoreActivationPhase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupProgressStage {
    Starting,
    SnapshottingDatabase,
    CollectingAttachments,
    GeneratingManifest,
    WritingArchive,
    VerifyingArchive,
    ApplyingRetention,
    ExtractingStaging,
    PreparingStagingData,
    CheckingDatabaseIntegrity,
    CheckingAttachments,
    ValidatingBackup,
    ValidatingStagedData,
    CreatingCheckpoint,
    PreparingActivation,
    ActivatingRestoredData,
    VerifyingRestoredState,
    RebuildingSearchIndex,
    Completed,
    Failed,
    FailedWithRecoveryAvailable,
    FailedAndRecoveryRequired,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BackupProgressEvent {
    pub stage: BackupProgressStage,
    pub message: String,
    pub current_item: Option<usize>,
    pub total_items: Option<usize>,
    pub percentage: Option<f32>,
    #[serde(default)]
    pub cancellable: bool,
    #[serde(default)]
    pub operation_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupSettings {
    pub auto_backup_enabled: bool,
    pub interval_minutes: u32,
    pub backup_destination_dir: Option<String>,
    pub retention_count: u32,
    pub backup_on_startup: bool,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            auto_backup_enabled: true,
            interval_minutes: 1440,
            backup_destination_dir: None,
            retention_count: 5,
            backup_on_startup: true,
        }
    }
}

/// Runtime and persistent scheduler execution state (Phase 11, Task 11 & Task 22)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct BackupSchedulerState {
    #[serde(default)]
    pub last_attempt_at: Option<String>,
    #[serde(default)]
    pub last_successful_at: Option<String>,
    #[serde(default)]
    pub last_error_message: Option<String>,
    #[serde(default)]
    pub last_failure_category: Option<String>,
    #[serde(default)]
    pub last_retention_warning: Option<String>,
    #[serde(default)]
    pub failure_count: u32,
}

/// Overall health level classification of the backup subsystem (Phase 11, Task 22)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupHealthLevel {
    Healthy,
    Warning,
    Critical,
    Disabled,
}

/// Granular, discoverable backup health warning or notification item (Phase 11, Task 22)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupHealthWarning {
    pub code: String,
    pub level: String,
    pub message: String,
    pub detail: Option<String>,
}

/// Authoritative snapshot of backup health and operational readiness (Phase 11, Task 22)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupHealthStatus {
    pub health_level: BackupHealthLevel,
    pub auto_backup_enabled: bool,
    pub destination_available: bool,
    pub destination_path: String,
    pub is_same_disk: bool,
    pub last_attempt_at: Option<String>,
    pub last_successful_at: Option<String>,
    pub last_failure_category: Option<String>,
    pub last_error_message: Option<String>,
    pub last_retention_warning: Option<String>,
    pub failure_count: u32,
    pub managed_backup_count: usize,
    pub has_verified_backup: bool,
    pub latest_backup_name: Option<String>,
    pub latest_backup_verified: bool,
    pub warnings: Vec<BackupHealthWarning>,
}

#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;
