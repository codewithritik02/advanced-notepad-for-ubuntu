mod export;
mod import;
mod scan;

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crate::storage::models::{ImportFormat, InterchangeDocument};

#[cfg(test)]
use crate::storage::errors::{ImportExportError, StorageError};
#[cfg(test)]
use crate::storage::models::{
    CreateAttachmentDto, CreateNoteDto, CreateNotebookDto, DuplicateMatch, DuplicatePolicy,
    ExportBatchRequest, ExportFormat, ExportItemStatus, ExportScope, ExportSingleNoteRequest,
    ImportCandidateOverride, ImportItemStatus, ImportOptions, ImportRequest, InterchangeNote,
    ValidationStatus,
};
#[cfg(test)]
use crate::storage::repositories::{
    AttachmentRepository, NoteRepository, NotebookRepository, TagRepository,
};
#[cfg(test)]
use rusqlite::params;
#[cfg(test)]
use std::path::Path;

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

}

#[cfg(test)]
#[path = "import_export_tests.rs"]
mod tests;
