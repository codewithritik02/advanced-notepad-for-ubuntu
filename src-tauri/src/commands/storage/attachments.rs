use super::get_active_dek;
use crate::storage::{
    attachment_storage::AttachmentStorage,
    crypto::CryptoSession,
    errors::AttachmentError,
    models::{AttachmentConsistencyReport, AttachmentMetadataDto},
    repositories::AttachmentRepository,
    services::AttachmentService,
    Database, StoragePaths,
};
use tauri::State;
use tauri_plugin_opener::OpenerExt;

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
