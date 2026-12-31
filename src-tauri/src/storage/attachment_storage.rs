use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::storage::errors::AttachmentError;
use crate::storage::paths::StoragePaths;

/// RAII guard to guarantee temporary staging file cleanup on any failure path
struct TempFileGuard<'a> {
    path: &'a Path,
    active: bool,
}

impl<'a> TempFileGuard<'a> {
    fn new(path: &'a Path) -> Self {
        Self { path, active: true }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl<'a> Drop for TempFileGuard<'a> {
    fn drop(&mut self) {
        if self.active && self.path.exists() {
            let _ = fs::remove_file(self.path);
        }
    }
}

/// Default maximum allowed file size for attachments: 100 MiB
pub const DEFAULT_MAX_ATTACHMENT_SIZE_BYTES: u64 =
    crate::storage::limits::MAX_ATTACHMENT_SIZE_BYTES;

/// Result of storing a source file in managed attachment storage
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAttachmentFile {
    /// Safe relative path inside `attachments_dir` (e.g. `<note_id>/<stored_name>`)
    pub relative_path: String,
    /// Collision-resistant stored filename (e.g. `<uuid>.<ext>`)
    pub stored_name: String,
    /// Sanitized user-facing original filename (e.g. `report.pdf`)
    pub original_name: String,
    /// Verified stored file size in bytes
    pub file_size: u64,
    /// Safely inferred MIME type
    pub mime_type: Option<String>,
}

/// Result of inspecting and validating a source file prior to storage (Phase 7, Task 6)
#[derive(Debug)]
pub struct ValidatedSourceFile {
    pub file: File,
    pub original_name: String,
    pub file_size: u64,
    pub mime_type: Option<String>,
}

/// Dedicated abstraction for managing attachment files in the application's data directory.
#[derive(Debug, Clone)]
pub struct AttachmentStorage {
    paths: StoragePaths,
    max_file_size: u64,
}

impl AttachmentStorage {
    /// Constructs a new `AttachmentStorage` with the default 100 MiB limit.
    pub fn new(paths: StoragePaths) -> Self {
        Self {
            paths,
            max_file_size: DEFAULT_MAX_ATTACHMENT_SIZE_BYTES,
        }
    }

    /// Constructs an `AttachmentStorage` with a custom maximum file size.
    pub fn with_max_size(paths: StoragePaths, max_file_size: u64) -> Self {
        Self {
            paths,
            max_file_size,
        }
    }

    /// Returns the configured maximum attachment size in bytes.
    pub fn max_file_size(&self) -> u64 {
        self.max_file_size
    }

    /// Returns a reference to the storage paths.
    pub fn paths(&self) -> &StoragePaths {
        &self.paths
    }

    /// Returns the temporary directory used for decrypted attachments.
    pub fn decrypted_attachments_dir(&self) -> PathBuf {
        self.paths.decrypted_attachments_dir()
    }

    /// Resolves the absolute directory for a specific note's attachments (`attachments/<note_id>/`).
    /// Strictly rejects path traversal or invalid note identifiers.
    pub fn get_note_dir(&self, note_id: &str) -> Result<PathBuf, AttachmentError> {
        let trimmed = note_id.trim();
        if trimmed.is_empty()
            || trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.contains("..")
        {
            return Err(AttachmentError::InvalidRequest(format!(
                "Invalid note identifier for attachment storage: '{note_id}'"
            )));
        }

        self.paths
            .get_note_attachments_dir(trimmed)
            .map_err(|e| match e {
                crate::storage::errors::StorageError::Io(io_err) => match io_err.kind() {
                    io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(
                        "Permission denied accessing attachments directory".to_string(),
                    ),
                    _ if io_err.raw_os_error() == Some(28) => {
                        AttachmentError::InsufficientDiskSpace
                    }
                    _ => AttachmentError::Io(io_err),
                },
                other => AttachmentError::FileOperationFailed(other.to_string()),
            })
    }

    /// Generates a collision-resistant, unpredictable storage filename (UUID-based).
    /// If an extension is present in `original_filename`, it is strictly sanitized to alphanumeric characters.
    pub fn generate_stored_name(original_filename: &str) -> String {
        let unique_id = Uuid::new_v4().to_string();
        if let Some(ext) = sanitize_extension(original_filename) {
            format!("{unique_id}.{ext}")
        } else {
            unique_id
        }
    }

    /// Resolves and validates a safe absolute path for a stored attachment within `attachments_dir`.
    /// Strictly prevents path traversal attacks (`../`).
    pub fn resolve_safe_path(&self, relative_path: &str) -> Result<PathBuf, AttachmentError> {
        let trimmed = relative_path.trim();
        if trimmed.is_empty() {
            return Err(AttachmentError::InvalidRequest(
                "Attachment relative path cannot be empty".to_string(),
            ));
        }

        let full_path =
            StoragePaths::sanitize_subpath(&self.paths.attachments_dir, Path::new(trimmed))
                .map_err(|e| AttachmentError::InvalidRequest(e.to_string()))?;

        // Containment check: prevent symlink escapes if the target exists
        if full_path.exists() {
            if let Ok(canon_root) = self.paths.attachments_dir.canonicalize() {
                if let Ok(canon_full) = full_path.canonicalize() {
                    if !canon_full.starts_with(&canon_root) {
                        return Err(AttachmentError::InvalidRequest(
                            "Attachment path resolves outside attachments directory".to_string(),
                        ));
                    }
                }
            }
        }

        Ok(full_path)
    }

    /// Verifies whether a managed attachment file exists on disk.
    pub fn file_exists(&self, relative_path: &str) -> bool {
        match self.resolve_safe_path(relative_path) {
            Ok(path) => path.is_file(),
            Err(_) => false,
        }
    }

    /// Reads metadata of a managed attachment file.
    pub fn get_metadata(&self, relative_path: &str) -> Result<fs::Metadata, AttachmentError> {
        let full_path = self.resolve_safe_path(relative_path)?;
        if !full_path.is_file() {
            return Err(AttachmentError::ManagedFileMissing(
                relative_path.to_string(),
            ));
        }

        fs::metadata(&full_path).map_err(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => {
                AttachmentError::PermissionDenied(relative_path.to_string())
            }
            io::ErrorKind::NotFound => {
                AttachmentError::ManagedFileMissing(relative_path.to_string())
            }
            _ => AttachmentError::Io(e),
        })
    }

    /// Copies a source file into managed attachment storage safely using a temporary file strategy:
    /// 1. Inspects and validates source file (existence, regular file, size limit, readability).
    /// 2. Uses already-opened file handle to avoid TOCTOU races.
    /// 3. Generates collision-resistant unique storage filename.
    /// 4. Copies or encrypts bytes to a temporary staging file (`<stored_name>.tmp.<uuid>`).
    /// 5. Verifies byte size and integrity.
    /// 6. Atomically renames the temporary file to its final destination.
    /// 7. Automatically cleans up temporary files on any failure.
    pub fn store_file(
        &self,
        note_id: &str,
        source_path: &Path,
    ) -> Result<StoredAttachmentFile, AttachmentError> {
        self.store_file_with_key(note_id, source_path, None)
    }

    pub fn store_file_with_key(
        &self,
        note_id: &str,
        source_path: &Path,
        dek: Option<&crate::storage::crypto::SecretBytes>,
    ) -> Result<StoredAttachmentFile, AttachmentError> {
        let mut validated = self.validate_source_file(source_path)?;

        let note_dir = self.get_note_dir(note_id)?;
        let stored_name = Self::generate_stored_name(&validated.original_name);
        let final_path = note_dir.join(&stored_name);

        let relative_path = format!("{}/{}", note_id.trim(), stored_name);

        let temp_filename = format!("{stored_name}.tmp.{}", Uuid::new_v4());
        let temp_path = note_dir.join(temp_filename);
        let mut temp_guard = TempFileGuard::new(&temp_path);

        if let Some(key) = dek {
            let aad = format!("attachments:{}:{stored_name}", note_id.trim());
            crate::storage::crypto::encrypt_file_to_file(
                source_path,
                &temp_path,
                key,
                aad.as_bytes(),
            )
            .map_err(|e| match e {
                crate::storage::errors::CryptoError::EncryptionFailed(ref msg)
                    if msg.contains("Insufficient disk space") =>
                {
                    AttachmentError::InsufficientDiskSpace
                }
                other => AttachmentError::FileOperationFailed(format!(
                    "Failed to encrypt attachment file: {other}"
                )),
            })?;

            // Verify stored encrypted file size on disk matches expected envelope
            let meta = fs::metadata(&temp_path).map_err(|e| match e.kind() {
                io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(
                    "Permission denied inspecting staged encrypted attachment".to_string(),
                ),
                _ => AttachmentError::FileOperationFailed(format!(
                    "Failed to inspect staged encrypted attachment: {e}"
                )),
            })?;

            let expected_size =
                crate::storage::crypto::expected_v2_encrypted_file_size(validated.file_size);
            if meta.len() != expected_size {
                return Err(AttachmentError::FileOperationFailed(format!(
                    "Encrypted file size mismatch: expected {expected_size} bytes, found {} bytes",
                    meta.len()
                )));
            }
        } else {
            let mut tmp_file = File::create(&temp_path).map_err(|e| match e.kind() {
                io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(
                    "Permission denied creating managed temporary file".to_string(),
                ),
                _ if e.raw_os_error() == Some(28) => AttachmentError::InsufficientDiskSpace,
                _ => AttachmentError::FileOperationFailed(format!(
                    "Failed to create temporary file: {e}"
                )),
            })?;

            let mut buffer = [0u8; 64 * 1024]; // 64 KiB chunk buffer
            let mut bytes_copied: u64 = 0;
            let mut src_hasher = Sha256::new();

            loop {
                let read_bytes = validated.file.read(&mut buffer).map_err(|e| {
                    AttachmentError::FileOperationFailed(format!("Error reading source file: {e}"))
                })?;

                if read_bytes == 0 {
                    break;
                }

                bytes_copied += read_bytes as u64;
                if bytes_copied > self.max_file_size {
                    return Err(AttachmentError::FileTooLarge {
                        size_bytes: bytes_copied,
                        max_bytes: self.max_file_size,
                    });
                }

                src_hasher.update(&buffer[..read_bytes]);

                tmp_file.write_all(&buffer[..read_bytes]).map_err(|e| {
                    if e.raw_os_error() == Some(28) {
                        AttachmentError::InsufficientDiskSpace
                    } else {
                        AttachmentError::FileOperationFailed(format!(
                            "Error writing to temporary attachment file: {e}"
                        ))
                    }
                })?;
            }

            tmp_file.flush().map_err(|e| {
                if e.raw_os_error() == Some(28) {
                    AttachmentError::InsufficientDiskSpace
                } else {
                    AttachmentError::FileOperationFailed(format!(
                        "Error flushing attachment file: {e}"
                    ))
                }
            })?;
            drop(tmp_file);

            if bytes_copied != validated.file_size {
                return Err(AttachmentError::FileOperationFailed(format!(
                    "File size mismatch after copy: expected {} bytes, wrote {bytes_copied} bytes",
                    validated.file_size
                )));
            }

            // Stream and compute SHA-256 hash of the written staging file on disk to verify data integrity
            let mut verify_file = File::open(&temp_path).map_err(|e| match e.kind() {
                io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(
                    "Permission denied reading staged temporary file for hash verification"
                        .to_string(),
                ),
                _ => AttachmentError::FileOperationFailed(format!(
                    "Failed to open staged file for verification: {e}"
                )),
            })?;

            let mut dst_hasher = Sha256::new();
            let mut vbuffer = [0u8; 64 * 1024];
            let mut verify_bytes: u64 = 0;
            loop {
                let n = verify_file.read(&mut vbuffer).map_err(|e| {
                    AttachmentError::FileOperationFailed(format!(
                        "Error verifying staged attachment copy: {e}"
                    ))
                })?;
                if n == 0 {
                    break;
                }
                verify_bytes += n as u64;
                dst_hasher.update(&vbuffer[..n]);
            }
            drop(verify_file);

            if verify_bytes != validated.file_size {
                return Err(AttachmentError::FileOperationFailed(format!(
                    "Staged file size mismatch on disk: expected {} bytes, verified {verify_bytes} bytes",
                    validated.file_size
                )));
            }

            if src_hasher.finalize() != dst_hasher.finalize() {
                return Err(AttachmentError::FileOperationFailed(
                    "Attachment content integrity verification failed: SHA-256 digest mismatch"
                        .to_string(),
                ));
            }
        }

        fs::rename(&temp_path, &final_path).map_err(|e| {
            AttachmentError::FileOperationFailed(format!("Failed to finalize attachment file: {e}"))
        })?;

        temp_guard.disarm();

        Ok(StoredAttachmentFile {
            relative_path,
            stored_name,
            original_name: validated.original_name,
            file_size: validated.file_size,
            mime_type: validated.mime_type,
        })
    }

    /// Inspects and validates a source file before storing (Phase 7, Task 6):
    /// - Avoids TOCTOU validation-then-use race by opening the handle directly.
    /// - Checks existence, regular file, readability.
    /// - Verifies size limit without overflow.
    /// - Sanitizes user-facing original filename for metadata representation.
    /// - Detects MIME type via magic bytes + sanitized extension fallback.
    pub fn validate_source_file(
        &self,
        source_path: &Path,
    ) -> Result<ValidatedSourceFile, AttachmentError> {
        if !source_path.exists() {
            return Err(AttachmentError::SourceUnavailable(
                "Source file does not exist".to_string(),
            ));
        }

        let mut file = File::open(source_path).map_err(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(
                "Permission denied while reading source file".to_string(),
            ),
            io::ErrorKind::NotFound => {
                AttachmentError::SourceUnavailable("Source file does not exist".to_string())
            }
            _ => AttachmentError::SourceUnavailable(e.to_string()),
        })?;

        let meta = file.metadata().map_err(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(
                "Permission denied while inspecting source file metadata".to_string(),
            ),
            _ => AttachmentError::SourceUnavailable(e.to_string()),
        })?;

        if !meta.is_file() {
            return Err(AttachmentError::SourceUnavailable(
                "Selected source is not a regular file".to_string(),
            ));
        }

        let file_size = meta.len();
        if file_size > self.max_file_size {
            return Err(AttachmentError::FileTooLarge {
                size_bytes: file_size,
                max_bytes: self.max_file_size,
            });
        }

        let raw_filename = source_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "attachment".to_string());

        let original_name = sanitize_original_filename(&raw_filename);

        // Read magic bytes header (up to 32 bytes) for content inspection
        let mut magic_header = [0u8; 32];
        let bytes_read = file.read(&mut magic_header).unwrap_or(0);
        let mime_type = detect_mime_type_with_magic(&original_name, &magic_header[..bytes_read]);

        // Rewind file cursor to start so subsequent reads stream from the beginning
        use std::io::Seek;
        file.rewind().map_err(|e| {
            AttachmentError::FileOperationFailed(format!(
                "Failed to rewind source file cursor: {e}"
            ))
        })?;

        Ok(ValidatedSourceFile {
            file,
            original_name,
            file_size,
            mime_type,
        })
    }

    /// Safely removes a managed attachment file from disk.
    /// Strictly ensures the file is within `attachments_dir` before deleting.
    /// Returns successfully if the file was already missing or was safely removed.
    pub fn remove_file(&self, relative_path: &str) -> Result<(), AttachmentError> {
        let full_path = self.resolve_safe_path(relative_path)?;

        if full_path.exists() {
            fs::remove_file(&full_path).map_err(|e| match e.kind() {
                io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(
                    "Permission denied removing attachment file".to_string(),
                ),
                _ => AttachmentError::FileOperationFailed(format!(
                    "Failed to remove attachment file: {e}"
                )),
            })?;
        }

        // Optional cleanup: if the parent note folder is empty, attempt to remove it
        if let Some(parent) = full_path.parent() {
            if parent != self.paths.attachments_dir {
                if let Ok(mut entries) = fs::read_dir(parent) {
                    if entries.next().is_none() {
                        let _ = fs::remove_dir(parent);
                    }
                }
            }
        }

        Ok(())
    }

    /// Safely removes an entire note attachment directory from managed storage (Phase 7, Task 20).
    /// Used during permanent note deletion to ensure no untracked files are left behind.
    pub fn remove_note_directory(&self, note_id: &str) -> Result<(), AttachmentError> {
        let trimmed = note_id.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
            return Err(AttachmentError::InvalidRequest(
                "Invalid note ID for attachment directory".to_string(),
            ));
        }

        let note_dir = self.paths.attachments_dir.join(trimmed);
        if note_dir.exists() && note_dir.is_dir() {
            let canonical = note_dir.canonicalize().map_err(|e| match e.kind() {
                io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(format!(
                    "Permission denied inspecting note directory: {e}"
                )),
                _ => AttachmentError::FileOperationFailed(format!(
                    "Failed to inspect note directory: {e}"
                )),
            })?;
            let canonical_root = self
                .paths
                .attachments_dir
                .canonicalize()
                .map_err(|e| match e.kind() {
                    io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(format!(
                        "Permission denied inspecting attachments root: {e}"
                    )),
                    _ => AttachmentError::FileOperationFailed(format!(
                        "Failed to inspect attachments root: {e}"
                    )),
                })?;
            if canonical.starts_with(&canonical_root) && canonical != canonical_root {
                fs::remove_dir_all(&canonical).map_err(|e| match e.kind() {
                    io::ErrorKind::PermissionDenied => AttachmentError::PermissionDenied(format!(
                        "Permission denied removing note attachment directory: {e}"
                    )),
                    _ => AttachmentError::FileOperationFailed(format!(
                        "Failed to remove note attachment directory: {e}"
                    )),
                })?;
            }
        }

        Ok(())
    }

    /// Safely scans all files inside the managed `attachments_dir` (Phase 7, Task 21).
    /// Safety guarantees:
    /// - Strictly bound to `self.paths.attachments_dir`
    /// - Ignores/skips symbolic links
    /// - Safely identifies temporary staging files (`.tmp.`)
    pub fn scan_managed_files(&self) -> Result<Vec<ManagedFileInfo>, AttachmentError> {
        let root = &self.paths.attachments_dir;
        if !root.exists() {
            return Ok(Vec::new());
        }

        let canonical_root = match root.canonicalize() {
            Ok(c) => c,
            Err(_) => return Ok(Vec::new()),
        };
        let mut results = Vec::new();

        let note_dirs = match fs::read_dir(&canonical_root) {
            Ok(dirs) => dirs,
            Err(e) => return Err(AttachmentError::Io(e)),
        };

        for dir_entry in note_dirs.flatten() {
            let file_type = match dir_entry.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };

            // Safety rule: skip symlinks
            if file_type.is_symlink() {
                continue;
            }

            if file_type.is_dir() {
                let note_dir_path = dir_entry.path();
                // Ensure containment
                if let Ok(canon_note_dir) = note_dir_path.canonicalize() {
                    if !canon_note_dir.starts_with(&canonical_root) {
                        continue;
                    }
                    if let Ok(files) = fs::read_dir(&canon_note_dir) {
                        for file_entry in files.flatten() {
                            let ft = match file_entry.file_type() {
                                Ok(ft) => ft,
                                Err(_) => continue,
                            };
                            if ft.is_symlink() || !ft.is_file() {
                                continue;
                            }

                            let file_name = file_entry.file_name().to_string_lossy().to_string();
                            let meta = match file_entry.metadata() {
                                Ok(m) => m,
                                Err(_) => continue,
                            };

                            let note_folder_name =
                                dir_entry.file_name().to_string_lossy().to_string();
                            let relative_path = format!("{}/{}", note_folder_name, file_name);
                            let is_temp_file = file_name.contains(".tmp.");

                            results.push(ManagedFileInfo {
                                relative_path,
                                file_name,
                                file_size: meta.len(),
                                is_temp_file,
                                modified_system_time: meta.modified().ok(),
                            });
                        }
                    }
                }
            }
        }

        results.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        Ok(results)
    }

    /// Checks if a file on disk starts with the authenticated encryption envelope without relying on file extensions.
    pub fn is_encrypted_file(path: &Path) -> bool {
        if let Ok(meta) = fs::metadata(path) {
            if meta.len() >= crate::storage::crypto::ENVELOPE_V2_HEADER_LEN as u64 {
                if let Ok(mut f) = File::open(path) {
                    let mut header = [0u8; 8];
                    if f.read_exact(&mut header).is_ok() {
                        if crate::storage::crypto::is_v2_encrypted_file_header(&header) {
                            return true;
                        }
                        return header[0] == crate::storage::crypto::ENVELOPE_VERSION_V1
                            && meta.len() >= crate::storage::crypto::MIN_ENVELOPE_LEN as u64;
                    }
                }
            }
        }
        false
    }

    /// Cleans up any temporary decrypted attachment files viewed during active unlocked sessions.
    pub fn cleanup_decrypted_attachments(&self) -> Result<usize, AttachmentError> {
        let dir = self.paths.decrypted_attachments_dir();
        if !dir.exists() {
            return Ok(0);
        }
        let mut count = 0;
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        let _ = fs::remove_file(entry.path());
                        count += 1;
                    }
                }
            }
        }
        Ok(count)
    }

    /// Cleans up abandoned temporary staging files left behind by interrupted operations (Phase 7, Task 21).
    /// Safety rules:
    /// - Only cleans files matching `.tmp.` in attachments directory
    /// - Also cleans up abandoned decrypted files in the temporary directory
    /// - Only removes files older than `older_than_seconds` to never touch active in-flight copies
    pub fn cleanup_abandoned_temp_files(
        &self,
        older_than_seconds: u64,
    ) -> Result<usize, AttachmentError> {
        let scanned = self.scan_managed_files()?;
        let now = std::time::SystemTime::now();
        let mut cleaned_count = 0;

        for file in scanned {
            if file.is_temp_file {
                let is_abandoned = match file.modified_system_time {
                    Some(mtime) => match now.duration_since(mtime) {
                        Ok(dur) => dur.as_secs() >= older_than_seconds,
                        Err(_) => true,
                    },
                    None => true,
                };

                if is_abandoned {
                    let _ = self.remove_file(&file.relative_path);
                    cleaned_count += 1;
                }
            }
        }

        let decrypted_dir = self.paths.decrypted_attachments_dir();
        if decrypted_dir.exists() {
            if let Ok(entries) = fs::read_dir(&decrypted_dir) {
                for entry in entries.flatten() {
                    if let Ok(meta) = entry.metadata() {
                        if meta.is_file() {
                            let is_abandoned = match meta.modified() {
                                Ok(mtime) => match now.duration_since(mtime) {
                                    Ok(dur) => dur.as_secs() >= older_than_seconds,
                                    Err(_) => true,
                                },
                                Err(_) => true,
                            };
                            if is_abandoned {
                                let _ = fs::remove_file(entry.path());
                                cleaned_count += 1;
                            }
                        }
                    }
                }
            }
        }

        Ok(cleaned_count)
    }
}

/// Comprehensive blocklist of executable and script extensions that pose execution hazards
pub const BLOCKED_EXECUTABLE_EXTENSIONS: &[&str] = &[
    "exe",
    "bat",
    "cmd",
    "com",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "ps1",
    "psm1",
    "psd1",
    "ps1xml",
    "ps2",
    "ps2xml",
    "psc1",
    "psc2",
    "msc",
    "msi",
    "msp",
    "mst",
    "scr",
    "pif",
    "application",
    "gadget",
    "cpl",
    "inf",
    "reg",
    "hta",
    "sh",
    "bash",
    "zsh",
    "csh",
    "ksh",
    "run",
    "command",
    "desktop",
    "app",
    "action",
    "workflow",
    "pkg",
    "jar",
];

/// Checks whether a given filename has a blocked executable extension.
pub fn is_executable_extension(filename: &str) -> bool {
    let lower = filename.trim().to_ascii_lowercase();
    if let Some(dot_idx) = lower.rfind('.') {
        let ext = &lower[dot_idx + 1..];
        BLOCKED_EXECUTABLE_EXTENSIONS.contains(&ext)
    } else {
        false
    }
}

impl AttachmentStorage {
    /// Convenience helper to check if a filename is an executable extension.
    pub fn is_executable_extension(filename: &str) -> bool {
        is_executable_extension(filename)
    }
}

/// Information about a file residing inside managed attachment storage (Phase 7, Task 21)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedFileInfo {
    pub relative_path: String,
    pub file_name: String,
    pub file_size: u64,
    pub is_temp_file: bool,
    pub modified_system_time: Option<std::time::SystemTime>,
}

/// Sanitizes a file extension, allowing only 1–10 lowercase ASCII alphanumeric characters.
pub fn sanitize_extension(filename: &str) -> Option<String> {
    let path = Path::new(filename);
    let ext_str = path.extension()?.to_str()?;

    if ext_str.is_empty() || ext_str.len() > 10 || ext_str.contains(char::is_whitespace) {
        return None;
    }

    let lower = ext_str.to_ascii_lowercase();
    if lower.chars().all(|c| c.is_ascii_alphanumeric()) {
        Some(lower)
    } else {
        None
    }
}

/// Infers common MIME types based on sanitized file extension.
pub fn detect_mime_type(filename: &str) -> Option<String> {
    let ext = sanitize_extension(filename)?;

    let mime = match ext.as_str() {
        // Documents
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "xml" => "application/xml",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        // Images
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        // Audio & Video
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        // Archives
        "zip" => "application/zip",
        "tar" => "application/x-tar",
        "gz" => "application/gzip",
        "7z" => "application/x-7z-compressed",
        _ => "application/octet-stream",
    };

    Some(mime.to_string())
}

/// Sanitizes a user-facing original filename for safe storage in metadata (Phase 7, Tasks 6 & 15):
/// - Strips directory traversal or path prefixes across both POSIX (`/`) and Windows (`\`) separators.
/// - Strips dangerous control characters (\0, \r, \n) while preserving all Unicode (Hindi, CJK, accents, emojis, spaces).
/// - Safely bounds unusually long filenames to 255 characters while preserving the extension.
/// - Falls back to "attachment" if the resulting name is blank.
pub fn sanitize_original_filename(raw_name: &str) -> String {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return "attachment".to_string();
    }

    // Strip path prefixes across both POSIX (/) and Windows (\) conventions
    let base_name = trimmed
        .rsplit('/')
        .next()
        .unwrap_or(trimmed)
        .rsplit('\\')
        .next()
        .unwrap_or(trimmed);

    let sanitized: String = base_name.chars().filter(|c| !c.is_control()).collect();

    let final_name = sanitized.trim();
    if final_name.is_empty() {
        return "attachment".to_string();
    }

    // Safely bound unusually long filenames (POSIX/Windows 255 char boundary), preserving extension
    if final_name.chars().count() > 255 {
        if let Some(dot_idx) = final_name.rfind('.') {
            let ext = &final_name[dot_idx..];
            let ext_char_count = ext.chars().count();
            if ext_char_count < 255 {
                let max_stem_chars = 255 - ext_char_count;
                let stem: String = final_name[..dot_idx].chars().take(max_stem_chars).collect();
                return format!("{stem}{ext}");
            }
        }
        final_name.chars().take(255).collect()
    } else {
        final_name.to_string()
    }
}

/// Detects MIME type safely combining magic bytes header inspection and extension inference (Phase 7, Task 6).
pub fn detect_mime_type_with_magic(filename: &str, header: &[u8]) -> Option<String> {
    // 1. Magic byte sniffing
    if header.starts_with(b"%PDF-") {
        return Some("application/pdf".to_string());
    }
    if header.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png".to_string());
    }
    if header.starts_with(b"\xFF\xD8\xFF") {
        return Some("image/jpeg".to_string());
    }
    if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
        return Some("image/gif".to_string());
    }
    if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP" {
        return Some("image/webp".to_string());
    }
    if header.starts_with(b"\x1f\x8b") {
        return Some("application/gzip".to_string());
    }

    // 2. Extension inference fallback
    detect_mime_type(filename)
}

#[cfg(test)]
#[path = "attachment_storage_tests.rs"]
mod tests;
