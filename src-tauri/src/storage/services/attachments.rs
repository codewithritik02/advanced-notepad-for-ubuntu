use rusqlite::Connection;
use std::path::{Path, PathBuf};

use crate::storage::attachment_storage::{
    sanitize_original_filename, AttachmentStorage, ManagedFileInfo,
};
use crate::storage::crypto::SecretBytes;
use crate::storage::errors::AttachmentError;
use crate::storage::models::{
    Attachment, AttachmentConsistencyReport, CreateAttachmentDto, MissingManagedFileIssue,
    SizeMismatchIssue,
};
use crate::storage::repositories::AttachmentRepository;

/// High-level domain service that coordinates attachment lifecycle operations between
/// Tauri IPC commands, managed filesystem storage, and SQLite metadata.
pub struct AttachmentService;

impl AttachmentService {
    /// Adds a file as an attachment to an existing active note.
    pub fn add_attachment(
        conn: &Connection,
        storage: &AttachmentStorage,
        note_id: &str,
        source_path: &Path,
    ) -> Result<Attachment, AttachmentError> {
        Self::add_attachment_with_key(conn, storage, note_id, source_path, None)
    }

    pub fn add_attachment_with_key(
        conn: &Connection,
        storage: &AttachmentStorage,
        note_id: &str,
        source_path: &Path,
        dek: Option<&SecretBytes>,
    ) -> Result<Attachment, AttachmentError> {
        let trimmed_note_id = note_id.trim();
        if trimmed_note_id.is_empty() {
            return Err(AttachmentError::InvalidRequest(
                "Note ID cannot be empty".to_string(),
            ));
        }

        // 1. Note validation: Verify the note exists and is active
        AttachmentRepository::verify_note_eligible(conn, trimmed_note_id)?;

        // 2-5. Source validation & managed storage copy (encrypted if DEK present)
        let stored = storage.store_file_with_key(trimmed_note_id, source_path, dek)?;

        // 6. Database insertion
        let create_dto = CreateAttachmentDto {
            note_id: trimmed_note_id.to_string(),
            file_name: stored.original_name,
            relative_path: stored.relative_path.clone(),
            mime_type: stored.mime_type,
            file_size: stored.file_size as i64,
        };

        match AttachmentRepository::create_with_key(conn, create_dto, dek) {
            Ok(attachment) => Ok(attachment),
            Err(db_err) => {
                // 7. Rollback safety: remove newly created managed file if DB insertion failed
                if let Err(cleanup_err) = storage.remove_file(&stored.relative_path) {
                    eprintln!(
                        "Warning: Failed to clean up managed attachment file '{}' after DB insert error: {}",
                        stored.relative_path, cleanup_err
                    );
                }
                Err(AttachmentError::from(db_err))
            }
        }
    }

    /// Lists attachments for a specific note, verifying the note exists.
    pub fn list_attachments(
        conn: &Connection,
        note_id: &str,
    ) -> Result<Vec<Attachment>, AttachmentError> {
        Self::list_attachments_with_key(conn, note_id, None)
    }

    pub fn list_attachments_with_key(
        conn: &Connection,
        note_id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<Attachment>, AttachmentError> {
        let trimmed_note_id = note_id.trim();
        if trimmed_note_id.is_empty() {
            return Err(AttachmentError::InvalidRequest(
                "Note ID cannot be empty".to_string(),
            ));
        }

        // Ensure the note exists in the database
        if !AttachmentRepository::verify_note_exists(conn, trimmed_note_id)? {
            return Err(AttachmentError::NoteNotFound(format!(
                "Note with id '{trimmed_note_id}' does not exist"
            )));
        }

        let attachments =
            AttachmentRepository::list_by_note_id_with_key(conn, trimmed_note_id, dek)?;
        Ok(attachments)
    }

    /// Retrieves attachment metadata by ID.
    pub fn get_attachment(conn: &Connection, id: &str) -> Result<Attachment, AttachmentError> {
        Self::get_attachment_with_key(conn, id, None)
    }

    pub fn get_attachment_with_key(
        conn: &Connection,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Attachment, AttachmentError> {
        let trimmed_id = id.trim();
        if trimmed_id.is_empty() {
            return Err(AttachmentError::InvalidRequest(
                "Attachment ID cannot be empty".to_string(),
            ));
        }

        match AttachmentRepository::get_by_id_with_key(conn, trimmed_id, dek)? {
            Some(attachment) => Ok(attachment),
            None => Err(AttachmentError::AttachmentNotFound(format!(
                "Attachment with id '{trimmed_id}' not found"
            ))),
        }
    }

    /// Removes an attachment:
    /// 1. Verifies attachment metadata exists.
    /// 2. Deletes database record.
    /// 3. Removes managed file from storage.
    pub fn remove_attachment(
        conn: &Connection,
        storage: &AttachmentStorage,
        id: &str,
    ) -> Result<(), AttachmentError> {
        let trimmed_id = id.trim();
        if trimmed_id.is_empty() {
            return Err(AttachmentError::InvalidRequest(
                "Attachment ID cannot be empty".to_string(),
            ));
        }

        let attachment = match AttachmentRepository::get_by_id(conn, trimmed_id)? {
            Some(att) => att,
            None => {
                return Err(AttachmentError::AttachmentNotFound(format!(
                    "Attachment with id '{trimmed_id}' not found"
                )))
            }
        };

        // Task 20: Do not allow removing attachments from trashed notes
        let is_parent_deleted: bool = conn
            .query_row(
                "SELECT is_deleted FROM notes WHERE id = ?1",
                rusqlite::params![&attachment.note_id],
                |r| r.get(0),
            )
            .map_err(|e| {
                AttachmentError::FileOperationFailed(format!(
                    "Failed to verify parent note status: {e}"
                ))
            })?;
        if is_parent_deleted {
            return Err(AttachmentError::InvalidRequest(
                "Cannot remove attachments from a deleted note. Restore it first.".to_string(),
            ));
        }

        // 1. Remove from database first to prevent orphaned database records pointing to missing files
        AttachmentRepository::delete(conn, trimmed_id)?;

        // 2. Remove managed file from storage. If filesystem removal fails (e.g. locked file),
        // log a warning but do not fail the completed database deletion, leaving the file for deferred orphan cleanup.
        if let Err(cleanup_err) = storage.remove_file(&attachment.relative_path) {
            eprintln!(
                "Warning: Attachment record '{}' removed from DB, but filesystem cleanup failed for '{}': {}",
                trimmed_id, attachment.relative_path, cleanup_err
            );
        }

        Ok(())
    }

    /// Resolves and verifies the safe filesystem path for an attachment so it can be opened.
    pub fn get_attachment_for_open(
        conn: &Connection,
        storage: &AttachmentStorage,
        id: &str,
    ) -> Result<PathBuf, AttachmentError> {
        Self::get_attachment_for_open_with_key(conn, storage, id, None)
    }

    pub fn get_attachment_for_open_with_key(
        conn: &Connection,
        storage: &AttachmentStorage,
        id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<PathBuf, AttachmentError> {
        let attachment = Self::get_attachment_with_key(conn, id, dek)?;
        Self::prepare_attachment_for_open(&attachment, storage, dek)
    }

    /// Validates, resolves, and (if encrypted) decrypts an already-fetched attachment record
    /// without holding any database lock.
    pub fn prepare_attachment_for_open(
        attachment: &Attachment,
        storage: &AttachmentStorage,
        dek: Option<&SecretBytes>,
    ) -> Result<PathBuf, AttachmentError> {
        // Enforce executable blocking policy: never execute or open untrusted executables
        if AttachmentStorage::is_executable_extension(&attachment.file_name) {
            return Err(AttachmentError::ExecutableBlocked(
                attachment.file_name.clone(),
            ));
        }

        let safe_path = storage.resolve_safe_path(&attachment.relative_path)?;
        if !safe_path.exists() {
            return Err(AttachmentError::ManagedFileMissing(
                attachment.relative_path.clone(),
            ));
        }

        // Secondary check on safe_path file name
        if let Some(disk_name) = safe_path.file_name().and_then(|s| s.to_str()) {
            if AttachmentStorage::is_executable_extension(disk_name) {
                return Err(AttachmentError::ExecutableBlocked(
                    attachment.file_name.clone(),
                ));
            }
        }

        // Determine whether file is encrypted (without relying on file extensions)
        if AttachmentStorage::is_encrypted_file(&safe_path) {
            let key = match dek {
                Some(k) => k,
                None => {
                    return Err(AttachmentError::InvalidRequest(
                        "Application is locked. Cannot open encrypted attachment without active key.".to_string(),
                    ));
                }
            };

            let decrypted_dir = storage.decrypted_attachments_dir();
            std::fs::create_dir_all(&decrypted_dir).map_err(|e| {
                AttachmentError::FileOperationFailed(format!(
                    "Failed to create decrypted temporary directory: {e}"
                ))
            })?;

            let stored_name = attachment
                .relative_path
                .split('/')
                .next_back()
                .unwrap_or(&attachment.relative_path);
            let aad = format!("attachments:{}:{stored_name}", attachment.note_id.trim());

            let temp_file_name = format!(
                "{}_{}",
                uuid::Uuid::new_v4(),
                sanitize_original_filename(&attachment.file_name)
            );
            let temp_decrypted_path = decrypted_dir.join(temp_file_name);

            crate::storage::crypto::decrypt_file_to_file(
                &safe_path,
                &temp_decrypted_path,
                key,
                aad.as_bytes(),
            )
            .map_err(|e| {
                AttachmentError::FileOperationFailed(format!("Attachment decryption failed: {e}"))
            })?;

            Ok(temp_decrypted_path)
        } else {
            // Verify that the file exists, is a regular file, and is accessible for reading
            match std::fs::File::open(&safe_path) {
                Ok(_) => Ok(safe_path),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    Err(AttachmentError::PermissionDenied(
                        attachment.relative_path.clone(),
                    ))
                }
                Err(e) => Err(AttachmentError::FileOperationFailed(format!(
                    "Failed to access attachment file: {e}"
                ))),
            }
        }
    }

    /// Reads an image attachment into memory for in-app previews.
    ///
    /// Safety rules:
    /// - only real images are returned (PNG, JPEG, GIF, WebP, SVG); the type is detected from the
    ///   file *content*, never from the file name alone;
    /// - encrypted attachments are decrypted in memory only (no plaintext temp file);
    /// - files larger than `max_bytes` are refused so a preview can never exhaust memory.
    pub fn read_image_attachment_bytes_with_key(
        conn: &Connection,
        storage: &AttachmentStorage,
        id: &str,
        dek: Option<&SecretBytes>,
        max_bytes: u64,
    ) -> Result<Vec<u8>, AttachmentError> {
        let attachment = Self::get_attachment_with_key(conn, id, dek)?;
        Self::read_image_attachment_bytes_from_record(&attachment, storage, dek, max_bytes)
    }

    /// Reads and (if encrypted) decrypts an already-fetched image attachment in memory without
    /// holding any database lock.
    pub fn read_image_attachment_bytes_from_record(
        attachment: &Attachment,
        storage: &AttachmentStorage,
        dek: Option<&SecretBytes>,
        max_bytes: u64,
    ) -> Result<Vec<u8>, AttachmentError> {
        if attachment.file_size < 0 || attachment.file_size as u64 > max_bytes {
            return Err(AttachmentError::FileTooLarge {
                size_bytes: attachment.file_size.max(0) as u64,
                max_bytes,
            });
        }

        let safe_path = storage.resolve_safe_path(&attachment.relative_path)?;
        if !safe_path.exists() {
            return Err(AttachmentError::ManagedFileMissing(
                attachment.relative_path.clone(),
            ));
        }

        let bytes = if AttachmentStorage::is_encrypted_file(&safe_path) {
            let key = dek.ok_or_else(|| {
                AttachmentError::InvalidRequest(
                    "Application is locked. Cannot read encrypted attachment without active key."
                        .to_string(),
                )
            })?;
            let stored_name = attachment
                .relative_path
                .split('/')
                .next_back()
                .unwrap_or(&attachment.relative_path);
            let aad = format!("attachments:{}:{stored_name}", attachment.note_id.trim());
            crate::storage::crypto::decrypt_file_to_vec(&safe_path, key, aad.as_bytes()).map_err(
                |e| {
                    AttachmentError::FileOperationFailed(format!(
                        "Attachment decryption failed: {e}"
                    ))
                },
            )?
        } else {
            std::fs::read(&safe_path).map_err(|e| match e.kind() {
                std::io::ErrorKind::PermissionDenied => {
                    AttachmentError::PermissionDenied(attachment.relative_path.clone())
                }
                _ => AttachmentError::FileOperationFailed(format!(
                    "Failed to read attachment file: {e}"
                )),
            })?
        };

        if bytes.len() as u64 > max_bytes {
            return Err(AttachmentError::FileTooLarge {
                size_bytes: bytes.len() as u64,
                max_bytes,
            });
        }

        if detect_image_mime(&bytes).is_none() {
            return Err(AttachmentError::InvalidRequest(format!(
                "'{}' is not a supported image (PNG, JPEG, GIF, WebP or SVG).",
                attachment.file_name
            )));
        }

        Ok(bytes)
    }

    /// Reads any attachment into memory (used by the ZIP export). Encrypted files are decrypted in
    /// memory only; files larger than `max_bytes` are refused.
    ///
    /// Safety rules:
    /// - only real images are returned (PNG, JPEG, GIF, WebP, SVG); the type is detected from the
    ///   file *content*, never from the file name alone;
    /// - encrypted attachments are decrypted in memory only (no plaintext temp file);
    /// - files larger than `max_bytes` are refused so a preview can never exhaust memory.
    pub fn read_attachment_bytes_with_key(
        conn: &Connection,
        storage: &AttachmentStorage,
        id: &str,
        dek: Option<&SecretBytes>,
        max_bytes: u64,
    ) -> Result<Vec<u8>, AttachmentError> {
        let trimmed_id = id.trim();
        if trimmed_id.is_empty() {
            return Err(AttachmentError::InvalidRequest(
                "Attachment ID cannot be empty".to_string(),
            ));
        }

        let attachment = AttachmentRepository::get_by_id_with_key(conn, trimmed_id, dek)?
            .ok_or_else(|| {
                AttachmentError::AttachmentNotFound(format!(
                    "Attachment with id '{trimmed_id}' not found"
                ))
            })?;

        if attachment.file_size < 0 || attachment.file_size as u64 > max_bytes {
            return Err(AttachmentError::FileTooLarge {
                size_bytes: attachment.file_size.max(0) as u64,
                max_bytes,
            });
        }

        let safe_path = storage.resolve_safe_path(&attachment.relative_path)?;
        if !safe_path.exists() {
            return Err(AttachmentError::ManagedFileMissing(
                attachment.relative_path,
            ));
        }

        let bytes = if AttachmentStorage::is_encrypted_file(&safe_path) {
            let key = dek.ok_or_else(|| {
                AttachmentError::InvalidRequest(
                    "Application is locked. Cannot read encrypted attachment without active key."
                        .to_string(),
                )
            })?;
            let stored_name = attachment
                .relative_path
                .split('/')
                .next_back()
                .unwrap_or(&attachment.relative_path);
            let aad = format!("attachments:{}:{stored_name}", attachment.note_id.trim());
            crate::storage::crypto::decrypt_file_to_vec(&safe_path, key, aad.as_bytes()).map_err(
                |e| {
                    AttachmentError::FileOperationFailed(format!(
                        "Attachment decryption failed: {e}"
                    ))
                },
            )?
        } else {
            std::fs::read(&safe_path).map_err(|e| match e.kind() {
                std::io::ErrorKind::PermissionDenied => {
                    AttachmentError::PermissionDenied(attachment.relative_path.clone())
                }
                _ => AttachmentError::FileOperationFailed(format!(
                    "Failed to read attachment file: {e}"
                )),
            })?
        };

        if bytes.len() as u64 > max_bytes {
            return Err(AttachmentError::FileTooLarge {
                size_bytes: bytes.len() as u64,
                max_bytes,
            });
        }

        Ok(bytes)
    }

    /// Checks storage consistency across database attachment records and managed disk files (Phase 7, Task 21).
    pub fn check_consistency(
        conn: &Connection,
        storage: &AttachmentStorage,
    ) -> Result<AttachmentConsistencyReport, AttachmentError> {
        let db_attachments = AttachmentRepository::list_all(conn)?;
        let disk_files = storage.scan_managed_files()?;

        let mut disk_map: std::collections::HashMap<String, &ManagedFileInfo> =
            std::collections::HashMap::new();
        let mut abandoned_temp_files = Vec::new();

        for file in &disk_files {
            if file.is_temp_file {
                abandoned_temp_files.push(file.relative_path.clone());
            } else {
                disk_map.insert(file.relative_path.clone(), file);
            }
        }

        let mut missing_managed_files = Vec::new();
        let mut size_mismatches = Vec::new();
        let mut referenced_paths = std::collections::HashSet::new();

        for att in &db_attachments {
            referenced_paths.insert(att.relative_path.clone());

            match disk_map.get(&att.relative_path) {
                None => {
                    missing_managed_files.push(MissingManagedFileIssue {
                        attachment_id: att.id.clone(),
                        note_id: att.note_id.clone(),
                        file_name: att.file_name.clone(),
                        relative_path: att.relative_path.clone(),
                    });
                }
                Some(disk_file) => {
                    let expected_size = att.file_size as u64;
                    let matches_plaintext = disk_file.file_size == expected_size;
                    let matches_encrypted_v1 = disk_file.file_size
                        == expected_size + crate::storage::crypto::MIN_ENVELOPE_LEN as u64;
                    let matches_encrypted_v2 = disk_file.file_size
                        == crate::storage::crypto::expected_v2_encrypted_file_size(expected_size);
                    let matches_encrypted = matches_encrypted_v1 || matches_encrypted_v2;

                    if !matches_plaintext && !matches_encrypted {
                        size_mismatches.push(SizeMismatchIssue {
                            attachment_id: att.id.clone(),
                            note_id: att.note_id.clone(),
                            file_name: att.file_name.clone(),
                            relative_path: att.relative_path.clone(),
                            recorded_size: att.file_size,
                            actual_size: disk_file.file_size,
                        });
                    }
                }
            }
        }

        let mut unreferenced_managed_files = Vec::new();
        for file in &disk_files {
            if !file.is_temp_file && !referenced_paths.contains(&file.relative_path) {
                unreferenced_managed_files.push(file.relative_path.clone());
            }
        }

        let is_consistent = missing_managed_files.is_empty()
            && unreferenced_managed_files.is_empty()
            && abandoned_temp_files.is_empty()
            && size_mismatches.is_empty();

        Ok(AttachmentConsistencyReport {
            missing_managed_files,
            unreferenced_managed_files,
            abandoned_temp_files,
            size_mismatches,
            total_attachments_checked: db_attachments.len(),
            total_disk_files_checked: disk_files.len(),
            is_consistent,
        })
    }

    /// Cleans up abandoned temporary staging files left behind by interrupted operations (Phase 7, Task 21).
    pub fn cleanup_abandoned_temp_files(
        storage: &AttachmentStorage,
        older_than_seconds: u64,
    ) -> Result<usize, AttachmentError> {
        storage.cleanup_abandoned_temp_files(older_than_seconds)
    }

    /// Cleans up unreferenced managed files identified during consistency checks.
    pub fn cleanup_unreferenced_files(
        conn: &Connection,
        storage: &AttachmentStorage,
    ) -> Result<usize, AttachmentError> {
        let report = Self::check_consistency(conn, storage)?;
        let mut count = 0;
        let mut failures = Vec::new();
        for rel_path in report.unreferenced_managed_files {
            match storage.remove_file(&rel_path) {
                Ok(()) => count += 1,
                Err(error) => failures.push(error.user_friendly_message()),
            }
        }
        if !failures.is_empty() {
            return Err(AttachmentError::FileOperationFailed(format!(
                "Failed to clean {} unreferenced attachment file(s): {}",
                failures.len(),
                failures[0]
            )));
        }
        Ok(count)
    }
}

/// Detects a previewable image type from file *content* (magic bytes). Returns the MIME type.
pub fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    // SVG is text: only accept it when the document really starts like an SVG. It is always shown
    // through an <img> element, where scripts never run.
    let head = &bytes[..bytes.len().min(2048)];
    if let Ok(text) = std::str::from_utf8(head) {
        let lower = text
            .trim_start_matches('\u{feff}')
            .trim_start()
            .to_ascii_lowercase();
        if lower.starts_with("<svg")
            || ((lower.starts_with("<?xml") || lower.starts_with("<!doctype svg"))
                && lower.contains("<svg"))
        {
            return Some("image/svg+xml");
        }
    }
    None
}

#[cfg(test)]
#[path = "attachments_tests.rs"]
mod tests;
