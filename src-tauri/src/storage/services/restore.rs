use rusqlite::Connection;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

fn cancelled_restores_set() -> &'static Mutex<HashSet<String>> {
    static CANCELLED_RESTORES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    CANCELLED_RESTORES.get_or_init(|| Mutex::new(HashSet::new()))
}

use crate::storage::database::init_connection;
use crate::storage::errors::BackupError;
use crate::storage::models::{
    BackupCompatibilityStatus, BackupManifest, BackupProgressEvent, BackupProgressStage,
    BackupRestoreRequest, BackupRestoreResult, BackupType, PostRestoreValidationReport,
    RecoveryCheckpoint, RestoreActivationMarker, RestoreActivationPhase, RestorePreviewResult,
    StagedMigrationResult, StagedRestoreSummary, PRIMARY_BACKUP_EXTENSION,
};
use crate::storage::paths::StoragePaths;
use crate::storage::services::attachment_capture::AttachmentCaptureManager;
use crate::storage::services::backup_destination::BackupDestinationManager;
use crate::storage::services::backup_scheduler::BackupSchedulerService;
use crate::storage::services::backup_validation::BackupValidationService;
use crate::storage::services::links::LinkParser;
use crate::storage::services::manifest::{ManifestManager, CURRENT_APP_SCHEMA_VERSION};
use crate::storage::services::search::SearchService;
use crate::storage::services::snapshot::{compute_file_sha256, SnapshotManager};

/// Service responsible for orchestrating safe restore operations, pre-restore previews,
/// staging verification, checkpoints, and controlled activation (Phase 11, Tasks 15-19).
pub struct RestoreService;

impl RestoreService {
    /// Maximum number of pre-restore recovery checkpoints retained automatically.
    pub const MAX_RETAINED_CHECKPOINTS: usize = 5;

    /// Maximum allowed entries in candidate archive during staged extraction (decompression bomb protection, Task 17).
    pub const MAX_RESTORE_ENTRY_COUNT: usize = 10_000;

    /// Maximum total decompressed size across all entries (5 GiB limit, Task 17).
    pub const MAX_RESTORE_DECOMPRESSED_BYTES: u64 = 5 * 1024 * 1024 * 1024;

    /// Maximum allowed decompressed size for a single entry file (2 GiB limit, Task 17).
    pub const MAX_RESTORE_SINGLE_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

    /// Requests cancellation of an in-flight restore operation by registering its operation_id (Phase 11, Task 21).
    pub fn request_cancellation(operation_id: &str) -> bool {
        if let Ok(mut set) = cancelled_restores_set().lock() {
            set.insert(operation_id.to_string());
            true
        } else {
            false
        }
    }

    /// Checks whether a restore operation has received a cancellation request (Phase 11, Task 21).
    pub fn is_cancellation_requested(operation_id: Option<&str>) -> bool {
        if let Some(id) = operation_id {
            if let Ok(set) = cancelled_restores_set().lock() {
                return set.contains(id);
            }
        }
        false
    }

    /// Clears any registered cancellation marker for a restore operation once finalized (Phase 11, Task 21).
    pub fn clear_cancellation(operation_id: Option<&str>) {
        if let Some(id) = operation_id {
            if let Ok(mut set) = cancelled_restores_set().lock() {
                set.remove(id);
            }
        }
    }

    /// Generates a comprehensive, non-destructive restore preview for a candidate backup archive (Task 15).
    ///
    /// Safety Invariants:
    /// 1. Revalidates the backup archive immediately using `BackupValidationService`.
    /// 2. Does not touch or modify the active live database or active attachments directory.
    /// 3. Extracts accurate counts of active notes, trash, notebooks, tags, and attachments.
    /// 4. Determines compatibility status (`Compatible`, `RequiresMigration`, `IncompatibleVersion`, `Corrupted`).
    /// 5. Collects all validation warnings and errors for transparent user disclosure.
    /// 6. Sets `can_restore = false` if validation fails or schema/format is incompatible.
    pub fn preview_restore(
        archive_path: &Path,
        paths: &StoragePaths,
    ) -> Result<RestorePreviewResult, BackupError> {
        if !archive_path.exists() {
            return Err(BackupError::DestinationUnavailable(format!(
                "Backup archive not found at '{}'",
                archive_path.display()
            )));
        }

        if !archive_path.is_file() {
            return Err(BackupError::DestinationUnavailable(format!(
                "Path '{}' is not a file.",
                archive_path.display()
            )));
        }

        let live_db_str = paths.database_file.to_string_lossy().to_string();
        let archive_str = archive_path.to_string_lossy().to_string();
        if archive_str == live_db_str || archive_str.starts_with(&format!("{live_db_str}-")) {
            return Err(BackupError::DestinationUnavailable(
                "Cannot preview restore targeting active live database or journals.".to_string(),
            ));
        }

        // 1. Revalidate candidate backup archive
        let val_res = BackupValidationService::validate_backup(archive_path, paths)?;

        let file_name = archive_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "backup.pnbackup".to_string());
        let file_size = fs::metadata(archive_path).map(|m| m.len()).unwrap_or(0);

        // 2. Extract metadata from manifest or fallback
        let (
            note_count,
            trash_count,
            notebook_count,
            tag_count,
            attachment_count,
            attachment_total_bytes,
            includes_settings,
            created_at,
            backup_type,
            format_version,
            schema_version,
            is_encrypted,
            encryption_algorithm,
        ) = if let Some(ref m) = val_res.manifest {
            (
                m.database.note_count,
                m.database.trash_count,
                m.database.notebook_count,
                m.database.tag_count,
                m.attachments_summary.total_files,
                m.attachments_summary.total_bytes,
                m.scope.includes_settings,
                m.created_at.clone(),
                m.backup_type,
                m.format_version,
                m.database.schema_version,
                m.is_encrypted,
                m.encryption_algorithm.clone(),
            )
        } else {
            let fallback_mtime = fs::metadata(archive_path)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(chrono::DateTime::<chrono::Utc>::from)
                .unwrap_or_else(chrono::Utc::now)
                .to_rfc3339();

            (
                0,
                0,
                0,
                0,
                0,
                0,
                false,
                fallback_mtime,
                BackupType::Manual,
                0,
                0,
                false,
                None,
            )
        };

        // 3. Assemble disclosure warnings and issues
        let mut warnings = Vec::new();
        for issue in &val_res.issues {
            warnings.push(issue.message.clone());
        }

        // 4. Calculate can_restore status
        let can_restore = val_res.is_valid
            && val_res.compatibility != BackupCompatibilityStatus::IncompatibleVersion
            && val_res.compatibility != BackupCompatibilityStatus::Corrupted;

        Ok(RestorePreviewResult {
            file_path: archive_path.to_string_lossy().to_string(),
            file_name,
            file_size,
            created_at,
            backup_type,
            format_version,
            schema_version,
            note_count,
            notebook_count,
            tag_count,
            trash_count,
            attachment_count,
            attachment_total_bytes,
            includes_settings,
            compatibility: val_res.compatibility,
            warnings,
            can_restore,
            is_encrypted,
            encryption_algorithm,
        })
    }

    /// Creates a pre-restore recovery checkpoint capturing the currently working live database
    /// and attachments before any destructive restoration changes begin (Phase 11, Task 16).
    ///
    /// Safety Guarantees & Invariants:
    /// 1. Transactionally consistent snapshot of SQLite database using SQLite Online Backup API.
    /// 2. Complete cross-validated capture of live attachment files.
    /// 3. Authoritative manifest with `backup_type == BackupType::Checkpoint`.
    /// 4. Atomic archive creation (`.tmp.<uuid>` commit via atomic rename).
    /// 5. Immediate post-write read-back verification against manifest and SQLite integrity check.
    /// 6. Stored in durable `<userData>/backups/checkpoints/` directory (never in /tmp).
    /// 7. Collision-free naming prevents overwriting existing valid checkpoints.
    /// 8. If creation or verification fails, aborts immediately without touching active live data.
    /// 9. Prunes excess checkpoints according to retention policy (keeping newest 5).
    pub fn create_recovery_checkpoint(
        conn: &Connection,
        paths: &StoragePaths,
    ) -> Result<RecoveryCheckpoint, BackupError> {
        // 1. Acquire execution lock (with retry wait for concurrent operations to clear)
        let mut acquired = None;
        for _ in 0..100 {
            if let Ok(guard) = BackupSchedulerService::try_acquire_backup_lock() {
                acquired = Some(guard);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let _lock_guard = match acquired {
            Some(g) => g,
            None => {
                return Err(BackupError::ConcurrentOperation(
                    "Another backup or restore operation is currently in progress.".to_string(),
                ));
            }
        };

        Self::create_recovery_checkpoint_internal(conn, paths)
    }

    /// Internal checkpoint creation implementation without acquiring BackupScheduler lock (Phase 11, Tasks 16 & 19).
    pub fn create_recovery_checkpoint_internal(
        conn: &Connection,
        paths: &StoragePaths,
    ) -> Result<RecoveryCheckpoint, BackupError> {
        // 2. Ensure persistent checkpoints directory exists
        let checkpoints_dir = paths.checkpoints_dir();
        fs::create_dir_all(&checkpoints_dir).map_err(BackupError::Io)?;

        let now = chrono::Utc::now();
        let checkpoint_uuid = Uuid::new_v4();
        let default_filename = format!(
            "personal-notepad-checkpoint-{}.{}",
            now.format("%Y%m%d-%H%M%S"),
            PRIMARY_BACKUP_EXTENSION
        );

        let candidate_path = checkpoints_dir.join(&default_filename);
        let target_checkpoint_path = if candidate_path.exists() {
            BackupDestinationManager::find_collision_free_path(&checkpoints_dir, &candidate_path)?
        } else {
            candidate_path
        };

        // 3. Staging and temporary paths
        let temp_archive_path = checkpoints_dir.join(format!(
            "{}.tmp.{}",
            target_checkpoint_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "checkpoint.pnbackup".to_string()),
            checkpoint_uuid
        ));

        let temp_staging_dir = paths
            .backups_dir
            .join(format!(".chk_staging_{}", checkpoint_uuid));
        fs::create_dir_all(&temp_staging_dir).map_err(BackupError::Io)?;
        let temp_db_snapshot_path = temp_staging_dir.join("database.sqlite");

        let cleanup_temp = || {
            if temp_archive_path.exists() {
                let _ = fs::remove_file(&temp_archive_path);
            }
            if temp_staging_dir.exists() {
                let _ = fs::remove_dir_all(&temp_staging_dir);
            }
        };

        // 4. Consistent SQLite snapshot
        let db_info = match SnapshotManager::create_snapshot(conn, &temp_db_snapshot_path) {
            Ok(info) => info,
            Err(e) => {
                cleanup_temp();
                return Err(e);
            }
        };

        // 5. Capture attachments
        let (captured_attachments, attachments_summary) =
            match AttachmentCaptureManager::capture_attachments(conn, paths) {
                Ok(res) => res,
                Err(e) => {
                    cleanup_temp();
                    return Err(e);
                }
            };

        let (is_encrypted, encryption_algorithm) = ManifestManager::detect_encryption_from_db(conn);

        // 6. Generate authoritative manifest
        let manifest = ManifestManager::build_manifest(
            BackupType::Checkpoint,
            db_info,
            &captured_attachments,
            attachments_summary,
            is_encrypted,
            encryption_algorithm,
        );

        // 7. Write ZIP archive
        let write_archive = || -> Result<(), BackupError> {
            let archive_file = File::create(&temp_archive_path).map_err(BackupError::Io)?;
            let mut zip = ZipWriter::new(BufWriter::new(archive_file));
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

            // manifest.json
            zip.start_file("manifest.json", options).map_err(|e| {
                BackupError::ArchiveWriteFailed(format!("Failed to start manifest: {e}"))
            })?;
            let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| {
                BackupError::ArchiveWriteFailed(format!("Failed to serialize manifest: {e}"))
            })?;
            zip.write_all(&manifest_bytes).map_err(BackupError::Io)?;

            // database.sqlite
            zip.start_file("database.sqlite", options).map_err(|e| {
                BackupError::ArchiveWriteFailed(format!("Failed to start database: {e}"))
            })?;
            let mut db_file =
                BufReader::new(File::open(&temp_db_snapshot_path).map_err(BackupError::Io)?);
            let mut buffer = [0u8; 65536];
            loop {
                let n = db_file.read(&mut buffer).map_err(BackupError::Io)?;
                if n == 0 {
                    break;
                }
                zip.write_all(&buffer[..n]).map_err(BackupError::Io)?;
            }

            // attachments
            for captured in &captured_attachments {
                zip.start_file(&captured.archive_entry_path, options)
                    .map_err(|e| {
                        BackupError::ArchiveWriteFailed(format!(
                            "Failed to add attachment entry: {e}"
                        ))
                    })?;
                let mut att_file =
                    BufReader::new(File::open(&captured.source_path).map_err(BackupError::Io)?);
                loop {
                    let n = att_file.read(&mut buffer).map_err(BackupError::Io)?;
                    if n == 0 {
                        break;
                    }
                    zip.write_all(&buffer[..n]).map_err(BackupError::Io)?;
                }
            }

            zip.finish().map_err(|e| {
                BackupError::ArchiveWriteFailed(format!("Failed to finalize checkpoint zip: {e}"))
            })?;
            Ok(())
        };

        if let Err(e) = write_archive() {
            cleanup_temp();
            return Err(e);
        }

        // 8. Immediate read-back verification
        let val_res = match ManifestManager::validate_archive(&temp_archive_path) {
            Ok(v) => v,
            Err(e) => {
                cleanup_temp();
                return Err(e);
            }
        };

        if !val_res.is_valid {
            cleanup_temp();
            let issues_summary = val_res
                .issues
                .into_iter()
                .map(|i| i.message)
                .collect::<Vec<_>>()
                .join("; ");
            return Err(BackupError::ValidationFailed(format!(
                "Recovery checkpoint failed post-write verification: {issues_summary}"
            )));
        }

        // 9. Atomic commit
        if target_checkpoint_path.exists() {
            let _ = fs::remove_file(&target_checkpoint_path);
        }
        if let Err(e) = fs::rename(&temp_archive_path, &target_checkpoint_path) {
            cleanup_temp();
            return Err(BackupError::Io(e));
        }

        // Cleanup temporary snapshot staging directory
        let _ = fs::remove_dir_all(&temp_staging_dir);

        // 10. Checkpoint retention policy: prune excess older checkpoints
        let _ = Self::prune_excess_checkpoints(&checkpoints_dir, Self::MAX_RETAINED_CHECKPOINTS);

        let file_size = fs::metadata(&target_checkpoint_path)
            .map(|m| m.len())
            .unwrap_or(0);
        let final_filename = target_checkpoint_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or(default_filename);
        let checkpoint_id = format!("checkpoint-{}", final_filename);

        Ok(RecoveryCheckpoint {
            checkpoint_id,
            file_path: target_checkpoint_path.to_string_lossy().to_string(),
            file_name: final_filename,
            file_size,
            created_at: manifest.created_at,
            note_count: manifest.database.note_count,
            trash_count: manifest.database.trash_count,
            notebook_count: manifest.database.notebook_count,
            tag_count: manifest.database.tag_count,
            attachment_count: manifest.attachments_summary.total_files,
            attachment_total_bytes: manifest.attachments_summary.total_bytes,
            schema_version: manifest.database.schema_version,
            is_verified: true,
            is_encrypted: manifest.is_encrypted,
        })
    }

    /// Discovers and lists all pre-restore recovery checkpoints in descending chronological order (Task 16).
    pub fn list_recovery_checkpoints(
        paths: &StoragePaths,
    ) -> Result<Vec<RecoveryCheckpoint>, BackupError> {
        let checkpoints_dir = paths.checkpoints_dir();
        if !checkpoints_dir.exists() || !checkpoints_dir.is_dir() {
            return Ok(Vec::new());
        }

        let mut list = Vec::new();
        let entries = match fs::read_dir(&checkpoints_dir) {
            Ok(e) => e,
            Err(e) => return Err(BackupError::Io(e)),
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if ext != PRIMARY_BACKUP_EXTENSION && ext != "zip" {
                continue;
            }
            let file_name = match path.file_name() {
                Some(n) => n.to_string_lossy().to_string(),
                None => continue,
            };
            if file_name.contains(".tmp.") {
                continue;
            }

            let file_size = entry.metadata().map(|m| m.len()).unwrap_or(0);

            if let Ok(manifest) = ManifestManager::read_manifest_quick(&path) {
                if manifest.backup_type == BackupType::Checkpoint {
                    list.push(RecoveryCheckpoint {
                        checkpoint_id: format!("checkpoint-{}", file_name),
                        file_path: path.to_string_lossy().to_string(),
                        file_name,
                        file_size,
                        created_at: manifest.created_at,
                        note_count: manifest.database.note_count,
                        trash_count: manifest.database.trash_count,
                        notebook_count: manifest.database.notebook_count,
                        tag_count: manifest.database.tag_count,
                        attachment_count: manifest.attachments_summary.total_files,
                        attachment_total_bytes: manifest.attachments_summary.total_bytes,
                        schema_version: manifest.database.schema_version,
                        is_verified: true,
                        is_encrypted: manifest.is_encrypted,
                    });
                }
            }
        }

        list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(list)
    }

    /// Retrieves the most recently created recovery checkpoint, if one exists (Task 16).
    pub fn get_latest_recovery_checkpoint(
        paths: &StoragePaths,
    ) -> Result<Option<RecoveryCheckpoint>, BackupError> {
        let list = Self::list_recovery_checkpoints(paths)?;
        Ok(list.into_iter().next())
    }

    /// Prunes excess older checkpoints exceeding `max_keep` bound (Task 16 retention policy).
    pub fn prune_excess_checkpoints(
        checkpoints_dir: &Path,
        max_keep: usize,
    ) -> Result<Vec<PathBuf>, BackupError> {
        if !checkpoints_dir.exists() || !checkpoints_dir.is_dir() {
            return Ok(Vec::new());
        }

        let mut checkpoints = Vec::new();
        let entries = match fs::read_dir(checkpoints_dir) {
            Ok(e) => e,
            Err(e) => return Err(BackupError::Io(e)),
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if ext != PRIMARY_BACKUP_EXTENSION && ext != "zip" {
                continue;
            }
            let file_name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if file_name.contains(".tmp.") {
                continue;
            }

            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::SystemTime::now());

            let created_at = ManifestManager::read_manifest_quick(&path)
                .ok()
                .and_then(|m| chrono::DateTime::parse_from_rfc3339(&m.created_at).ok())
                .map(|dt| dt.with_timezone(&chrono::Utc))
                .unwrap_or_else(|| chrono::DateTime::<chrono::Utc>::from(mtime));

            checkpoints.push((path, created_at));
        }

        checkpoints.sort_by_key(|checkpoint| std::cmp::Reverse(checkpoint.1));

        let mut deleted = Vec::new();
        if checkpoints.len() > max_keep {
            for (old_path, _) in checkpoints.into_iter().skip(max_keep) {
                if fs::remove_file(&old_path).is_ok() {
                    deleted.push(old_path);
                }
            }
        }

        Ok(deleted)
    }

    /// Independently validates a recovery checkpoint archive (Task 16).
    pub fn validate_recovery_checkpoint(
        checkpoint_path: &Path,
        paths: &StoragePaths,
    ) -> Result<crate::storage::models::BackupValidationResult, BackupError> {
        BackupValidationService::validate_backup(checkpoint_path, paths)
    }

    /// Strictly sanitizes an archive entry relative path against Zip-Slip, path traversal,
    /// absolute paths, and operating system hazards (Phase 11, Task 17).
    pub fn sanitize_archive_entry_path(entry_name: &str) -> Result<PathBuf, BackupError> {
        let trimmed = entry_name.trim();
        if trimmed.is_empty() {
            return Err(BackupError::ArchiveReadFailed(
                "Archive contains empty or whitespace-only entry name".to_string(),
            ));
        }
        if trimmed.contains('\0') {
            return Err(BackupError::ArchiveReadFailed(
                "Archive entry name contains forbidden null byte".to_string(),
            ));
        }

        let normalized = trimmed.replace('\\', "/");
        if normalized.starts_with('/') {
            return Err(BackupError::ArchiveReadFailed(format!(
                "Zip-Slip defense: absolute path rejected ('{entry_name}')"
            )));
        }

        // Reject Windows drive prefix (e.g. C:)
        if normalized.len() >= 2 && normalized.chars().nth(1) == Some(':') {
            return Err(BackupError::ArchiveReadFailed(format!(
                "Zip-Slip defense: drive prefix rejected ('{entry_name}')"
            )));
        }

        let path = Path::new(&normalized);
        for comp in path.components() {
            match comp {
                std::path::Component::ParentDir => {
                    return Err(BackupError::ArchiveReadFailed(format!(
                        "Zip-Slip defense: parent directory traversal '..' rejected ('{entry_name}')"
                    )));
                }
                std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                    return Err(BackupError::ArchiveReadFailed(format!(
                        "Zip-Slip defense: root/prefix component rejected ('{entry_name}')"
                    )));
                }
                std::path::Component::CurDir => {}
                std::path::Component::Normal(segment) => {
                    let seg_str = segment.to_string_lossy();
                    if seg_str.ends_with('.') || seg_str.ends_with(' ') {
                        return Err(BackupError::ArchiveReadFailed(format!(
                            "Unsafe trailing dot or space in entry name component ('{seg_str}')"
                        )));
                    }
                }
            }
        }

        Ok(PathBuf::from(normalized))
    }

    /// Extracts a candidate backup archive into an isolated, unique staging directory outside live data,
    /// enforcing Zip-Slip defenses, entry count quotas, decompression byte limits, duplicate rejection,
    /// symlink prohibition, and independent staged verification (Phase 11, Task 17).
    pub fn stage_restore_archive(
        archive_path: &Path,
        paths: &StoragePaths,
    ) -> Result<StagedRestoreSummary, BackupError> {
        if !archive_path.exists() {
            return Err(BackupError::DestinationUnavailable(format!(
                "Backup archive not found at '{}'",
                archive_path.display()
            )));
        }

        if !archive_path.is_file() {
            return Err(BackupError::DestinationUnavailable(format!(
                "Path '{}' is not a file.",
                archive_path.display()
            )));
        }

        let live_db_str = paths.database_file.to_string_lossy().to_string();
        let archive_str = archive_path.to_string_lossy().to_string();
        if archive_str == live_db_str || archive_str.starts_with(&format!("{live_db_str}-")) {
            return Err(BackupError::DestinationUnavailable(
                "Cannot stage restore from active live database or journals.".to_string(),
            ));
        }

        paths
            .ensure_directories()
            .map_err(|e| BackupError::Io(std::io::Error::other(e.to_string())))?;

        let staging_id = Uuid::new_v4().to_string();
        let staging_dir = paths
            .backups_dir
            .join(format!(".restore_staging_{}", staging_id));
        fs::create_dir_all(&staging_dir).map_err(BackupError::Io)?;

        // Safe extraction with fail-fast cleanup
        let extract_result = (|| -> Result<(u64, usize), BackupError> {
            let file = File::open(archive_path).map_err(BackupError::Io)?;
            let mut archive = ZipArchive::new(file).map_err(|e| {
                BackupError::ArchiveReadFailed(format!("Failed to open zip archive: {e}"))
            })?;

            if archive.len() > Self::MAX_RESTORE_ENTRY_COUNT {
                return Err(BackupError::ArchiveReadFailed(format!(
                    "Archive entry count ({}) exceeds safety quota limit ({})",
                    archive.len(),
                    Self::MAX_RESTORE_ENTRY_COUNT
                )));
            }

            let mut extracted_names = HashSet::new();
            let mut total_decompressed: u64 = 0;
            let mut total_files: usize = 0;

            for i in 0..archive.len() {
                let mut entry = archive.by_index(i).map_err(|e| {
                    BackupError::ArchiveReadFailed(format!(
                        "Failed to access archive entry index {i}: {e}"
                    ))
                })?;

                // Prohibit symbolic links
                let unix_mode = entry.unix_mode().unwrap_or(0);
                if (unix_mode & 0o170000) == 0o120000 {
                    return Err(BackupError::ArchiveReadFailed(format!(
                        "Prohibited symbolic link entry in backup archive: '{}'",
                        entry.name()
                    )));
                }

                let clean_rel = Self::sanitize_archive_entry_path(entry.name())?;

                // Prevent duplicate archive entries
                if !extracted_names.insert(clean_rel.clone()) {
                    return Err(BackupError::ArchiveReadFailed(format!(
                        "Duplicate archive entry detected: '{}'",
                        clean_rel.display()
                    )));
                }

                let dest_path = staging_dir.join(&clean_rel);
                if !dest_path.starts_with(&staging_dir) {
                    return Err(BackupError::ArchiveReadFailed(format!(
                        "Path escaping staging directory: '{}'",
                        clean_rel.display()
                    )));
                }

                if entry.is_dir() || clean_rel.to_string_lossy().ends_with('/') {
                    fs::create_dir_all(&dest_path).map_err(BackupError::Io)?;
                } else {
                    if let Some(parent) = dest_path.parent() {
                        fs::create_dir_all(parent).map_err(BackupError::Io)?;
                    }

                    let mut out_file =
                        BufWriter::new(File::create(&dest_path).map_err(BackupError::Io)?);
                    let mut buffer = [0u8; 65536];
                    let mut file_decompressed: u64 = 0;

                    loop {
                        let n = entry.read(&mut buffer).map_err(BackupError::Io)?;
                        if n == 0 {
                            break;
                        }
                        file_decompressed += n as u64;
                        total_decompressed += n as u64;

                        if file_decompressed > Self::MAX_RESTORE_SINGLE_FILE_BYTES {
                            return Err(BackupError::ArchiveReadFailed(format!(
                                "Single file decompressed size exceeded quota limit of {} bytes ('{}')",
                                Self::MAX_RESTORE_SINGLE_FILE_BYTES,
                                clean_rel.display()
                            )));
                        }

                        if total_decompressed > Self::MAX_RESTORE_DECOMPRESSED_BYTES {
                            return Err(BackupError::ArchiveReadFailed(format!(
                                "Total archive decompressed size exceeded quota limit of {} bytes",
                                Self::MAX_RESTORE_DECOMPRESSED_BYTES
                            )));
                        }

                        out_file.write_all(&buffer[..n]).map_err(BackupError::Io)?;
                    }

                    out_file.flush().map_err(BackupError::Io)?;
                    total_files += 1;
                }
            }

            Ok((total_decompressed, total_files))
        })();

        let (total_decompressed_bytes, total_extracted_files) = match extract_result {
            Ok(res) => res,
            Err(e) => {
                let _ = fs::remove_dir_all(&staging_dir);
                return Err(e);
            }
        };

        // Independent verification of extracted staged data
        match Self::validate_staged_data(
            &staging_dir,
            &staging_id,
            total_decompressed_bytes,
            total_extracted_files,
        ) {
            Ok(summary) => Ok(summary),
            Err(e) => {
                let _ = fs::remove_dir_all(&staging_dir);
                Err(e)
            }
        }
    }

    /// Independently validates staged SQLite database and attachment inventory against manifest (Task 17).
    pub fn validate_staged_data(
        staging_dir: &Path,
        staging_id: &str,
        total_extracted_bytes: u64,
        total_extracted_files: usize,
    ) -> Result<StagedRestoreSummary, BackupError> {
        let staged_db_path = staging_dir.join("database.sqlite");
        if !staged_db_path.exists() || !staged_db_path.is_file() {
            return Err(BackupError::ValidationFailed(
                "Staged archive does not contain 'database.sqlite'".to_string(),
            ));
        }

        // 1. Inspect database in read-only mode
        let conn = rusqlite::Connection::open_with_flags(
            &staged_db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(BackupError::Database)?;
        conn.pragma_update(None, "query_only", "ON")
            .map_err(BackupError::Database)?;

        // PRAGMA integrity_check
        let integrity_res: String = conn
            .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
            .map_err(BackupError::Database)?;
        if integrity_res != "ok" {
            return Err(BackupError::ValidationFailed(format!(
                "Staged database integrity check failed: {integrity_res}"
            )));
        }

        // PRAGMA foreign_key_check
        {
            let mut fk_stmt = conn
                .prepare("PRAGMA foreign_key_check;")
                .map_err(BackupError::Database)?;
            let mut fk_rows = fk_stmt.query([]).map_err(BackupError::Database)?;
            if fk_rows.next().map_err(BackupError::Database)?.is_some() {
                return Err(BackupError::ValidationFailed(
                    "Staged database violates foreign key integrity constraints".to_string(),
                ));
            }
        }

        // Verify core required tables
        let required_tables = [
            "notes",
            "notebooks",
            "tags",
            "note_tags",
            "attachments",
            "_migrations",
        ];
        for table in required_tables {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(1) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .map_err(BackupError::Database)?;
            if count == 0 {
                return Err(BackupError::ValidationFailed(format!(
                    "Staged database is missing required table: '{table}'"
                )));
            }
        }

        let initial_schema_version: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM _migrations",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);

        let note_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 0", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;
        let trash_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 1", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;
        let notebook_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notebooks", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize;
        let tag_count: usize = conn
            .query_row("SELECT COUNT(1) FROM tags", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize;
        let attachment_count: usize = conn
            .query_row("SELECT COUNT(1) FROM attachments", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;

        drop(conn);

        // 2. Validate manifest and attachment inventory if manifest is present
        let manifest_path = staging_dir.join("manifest.json");
        let manifest_present = manifest_path.exists();

        if manifest_present {
            let manifest_bytes = fs::read(&manifest_path).map_err(BackupError::Io)?;
            let manifest: BackupManifest =
                serde_json::from_slice(&manifest_bytes).map_err(|e| {
                    BackupError::ManifestInvalid(format!(
                        "Failed to parse staged manifest.json: {e}"
                    ))
                })?;

            let (db_sha256, _) = compute_file_sha256(&staged_db_path)?;
            if db_sha256 != manifest.database.sha256 {
                return Err(BackupError::ChecksumMismatch {
                    entry: "database.sqlite".to_string(),
                    expected: manifest.database.sha256,
                    actual: db_sha256,
                });
            }

            for item in &manifest.attachments {
                let clean_rel = item.relative_path.trim().replace('\\', "/");
                let staged_rel = if clean_rel.starts_with("attachments/") {
                    clean_rel
                } else {
                    format!("attachments/{clean_rel}")
                };
                let att_path = staging_dir.join(&staged_rel);
                if !att_path.exists() {
                    return Err(BackupError::RequiredAttachmentMissing(
                        item.file_name.clone(),
                    ));
                }

                let (att_sha256, att_size) = compute_file_sha256(&att_path)?;
                if att_size != item.file_size || att_sha256 != item.sha256 {
                    return Err(BackupError::ChecksumMismatch {
                        entry: staged_rel,
                        expected: item.sha256.clone(),
                        actual: att_sha256,
                    });
                }
            }
        }

        Ok(StagedRestoreSummary {
            staging_id: staging_id.to_string(),
            staging_dir: staging_dir.to_string_lossy().to_string(),
            database_path: staged_db_path.to_string_lossy().to_string(),
            manifest_present,
            total_extracted_files,
            total_extracted_bytes,
            note_count,
            notebook_count,
            tag_count,
            trash_count,
            attachment_count,
            initial_schema_version,
            is_valid: true,
        })
    }

    /// Safely cleans up an isolated restore staging directory with strict boundary checks (Task 17).
    pub fn cleanup_staged_restore(
        staging_dir: &Path,
        paths: &StoragePaths,
    ) -> Result<bool, BackupError> {
        let dir_name = staging_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !dir_name.starts_with(".restore_staging_") {
            return Err(BackupError::InvalidRequest(
                "Refusing to remove directory that is not a designated restore staging folder"
                    .to_string(),
            ));
        }

        if !staging_dir.exists() {
            return Ok(false);
        }

        if !staging_dir.is_dir() {
            return Err(BackupError::InvalidRequest(
                "Staging path is not a directory".to_string(),
            ));
        }

        if !staging_dir.starts_with(&paths.backups_dir) && !staging_dir.starts_with(&paths.root) {
            return Err(BackupError::InvalidRequest(
                "Staging directory path is outside application boundaries".to_string(),
            ));
        }

        if staging_dir == paths.root
            || staging_dir == paths.backups_dir
            || staging_dir == paths.attachments_dir
            || staging_dir == paths.checkpoints_dir()
            || staging_dir == paths.config_dir
        {
            return Err(BackupError::InvalidRequest(
                "Attempted deletion of primary application directory blocked".to_string(),
            ));
        }

        fs::remove_dir_all(staging_dir).map_err(BackupError::Io)?;
        Ok(true)
    }

    /// Removes any abandoned or orphaned restore staging directories found in the backups root (Task 17).
    pub fn cleanup_stale_staging_directories(paths: &StoragePaths) -> Result<usize, BackupError> {
        if !paths.backups_dir.exists() || !paths.backups_dir.is_dir() {
            return Ok(0);
        }

        let mut cleaned_count = 0;
        let entries = match fs::read_dir(&paths.backups_dir) {
            Ok(e) => e,
            Err(e) => return Err(BackupError::Io(e)),
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name.starts_with(".restore_staging_") && fs::remove_dir_all(&path).is_ok() {
                    cleaned_count += 1;
                }
            }
        }

        Ok(cleaned_count)
    }

    /// Applies schema migrations directly to the staged database before activation (Phase 11, Task 18).
    ///
    /// Safety Guarantees & Invariants:
    /// 1. Runs migrations strictly on the staged database, NEVER the active live database.
    /// 2. Older supported backups (v1, v2, v3) are upgraded transactionally to CURRENT_APP_SCHEMA_VERSION (v4).
    /// 3. Backups with newer unsupported schemas (v > 4) are rejected immediately.
    /// 4. If migration fails, staging data is cleaned up and current live data remains 100% untouched.
    /// 5. Validates schema integrity, foreign keys, and content retention post-migration.
    pub fn migrate_staged_database(
        staging_dir: &Path,
        paths: &StoragePaths,
    ) -> Result<StagedMigrationResult, BackupError> {
        if !staging_dir.exists() || !staging_dir.is_dir() {
            return Err(BackupError::RestoreFailed(format!(
                "Staging directory not found: '{}'",
                staging_dir.display()
            )));
        }

        let dir_name = staging_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !dir_name.starts_with(".restore_staging_") {
            return Err(BackupError::InvalidRequest(
                "Target is not a valid restore staging folder".to_string(),
            ));
        }

        let staged_db_path = staging_dir.join("database.sqlite");
        if !staged_db_path.exists() {
            return Err(BackupError::RestoreFailed(
                "Staged database file 'database.sqlite' does not exist.".to_string(),
            ));
        }

        let live_db_str = paths.database_file.to_string_lossy().to_string();
        let staged_db_str = staged_db_path.to_string_lossy().to_string();
        if staged_db_str == live_db_str {
            return Err(BackupError::RestoreFailed(
                "Safety guard: attempted to run staging migration on live database file."
                    .to_string(),
            ));
        }

        let mut conn = Connection::open(&staged_db_path).map_err(BackupError::Database)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(BackupError::Database)?;

        let previous_schema_version: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM _migrations",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);

        if previous_schema_version > CURRENT_APP_SCHEMA_VERSION {
            drop(conn);
            let _ = fs::remove_dir_all(staging_dir);
            return Err(BackupError::IncompatibleSchema {
                backup_schema: previous_schema_version,
                current_schema: CURRENT_APP_SCHEMA_VERSION,
            });
        }

        if previous_schema_version < 1 {
            drop(conn);
            let _ = fs::remove_dir_all(staging_dir);
            return Err(BackupError::UnsupportedVersion {
                version: 0,
                max_supported: CURRENT_APP_SCHEMA_VERSION as u32,
            });
        }

        if previous_schema_version == CURRENT_APP_SCHEMA_VERSION {
            // Already at latest schema version
            let note_count: usize = conn
                .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 0", [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap_or(0) as usize;
            let trash_count: usize = conn
                .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 1", [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap_or(0) as usize;
            let notebook_count: usize = conn
                .query_row("SELECT COUNT(1) FROM notebooks", [], |r| r.get::<_, i64>(0))
                .unwrap_or(0) as usize;
            let tag_count: usize = conn
                .query_row("SELECT COUNT(1) FROM tags", [], |r| r.get::<_, i64>(0))
                .unwrap_or(0) as usize;
            let attachment_count: usize = conn
                .query_row("SELECT COUNT(1) FROM attachments", [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap_or(0) as usize;

            let staging_id = dir_name.trim_start_matches(".restore_staging_").to_string();

            return Ok(StagedMigrationResult {
                staging_id,
                staging_dir: staging_dir.to_string_lossy().to_string(),
                previous_schema_version,
                migrated_schema_version: previous_schema_version,
                migrations_applied: 0,
                note_count,
                trash_count,
                notebook_count,
                tag_count,
                attachment_count,
                is_verified: true,
            });
        }

        // Apply migrations to staged database
        if let Err(e) = crate::storage::migrations::run_migrations(&mut conn) {
            drop(conn);
            let _ = fs::remove_dir_all(staging_dir);
            return Err(BackupError::RestoreFailed(format!(
                "Failed to run schema migrations on staged database from v{previous_schema_version} to v{CURRENT_APP_SCHEMA_VERSION}: {e}"
            )));
        }

        let migrated_schema_version: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM _migrations",
                [],
                |r| r.get(0),
            )
            .map_err(BackupError::Database)?;

        if migrated_schema_version != CURRENT_APP_SCHEMA_VERSION {
            drop(conn);
            let _ = fs::remove_dir_all(staging_dir);
            return Err(BackupError::PostRestoreValidationFailed(format!(
                "Schema migration completed but version is {migrated_schema_version}, expected {CURRENT_APP_SCHEMA_VERSION}"
            )));
        }

        // Verify post-migration integrity
        let integrity: String = conn
            .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
            .map_err(BackupError::Database)?;
        if integrity != "ok" {
            drop(conn);
            let _ = fs::remove_dir_all(staging_dir);
            return Err(BackupError::PostRestoreValidationFailed(format!(
                "Migrated staged database failed integrity check: {integrity}"
            )));
        }

        {
            let mut fk_stmt = conn
                .prepare("PRAGMA foreign_key_check;")
                .map_err(BackupError::Database)?;
            let mut fk_rows = fk_stmt.query([]).map_err(BackupError::Database)?;
            if fk_rows.next().map_err(BackupError::Database)?.is_some() {
                drop(fk_rows);
                drop(fk_stmt);
                drop(conn);
                let _ = fs::remove_dir_all(staging_dir);
                return Err(BackupError::PostRestoreValidationFailed(
                    "Migrated staged database violates foreign key constraints".to_string(),
                ));
            }
        }

        let note_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 0", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;
        let trash_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 1", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;
        let notebook_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notebooks", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize;
        let tag_count: usize = conn
            .query_row("SELECT COUNT(1) FROM tags", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize;
        let attachment_count: usize = conn
            .query_row("SELECT COUNT(1) FROM attachments", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;

        let migrations_applied = (migrated_schema_version - previous_schema_version) as usize;
        let staging_id = dir_name.trim_start_matches(".restore_staging_").to_string();

        Ok(StagedMigrationResult {
            staging_id,
            staging_dir: staging_dir.to_string_lossy().to_string(),
            previous_schema_version,
            migrated_schema_version,
            migrations_applied,
            note_count,
            trash_count,
            notebook_count,
            tag_count,
            attachment_count,
            is_verified: true,
        })
    }

    /// Persists recovery marker payload tracking activation state across potential crashes (Task 19).
    pub fn write_activation_marker(
        marker: &RestoreActivationMarker,
        paths: &StoragePaths,
    ) -> Result<(), BackupError> {
        let marker_path = paths.restore_marker_file();
        let json_bytes = serde_json::to_vec_pretty(marker).map_err(|e| {
            BackupError::RestoreFailed(format!("Failed to serialize restore marker: {e}"))
        })?;
        fs::write(&marker_path, json_bytes).map_err(BackupError::Io)?;
        Ok(())
    }

    /// Reads and deserializes active recovery marker, if present on disk (Task 19).
    pub fn read_activation_marker(
        paths: &StoragePaths,
    ) -> Result<Option<RestoreActivationMarker>, BackupError> {
        let marker_path = paths.restore_marker_file();
        if !marker_path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&marker_path).map_err(BackupError::Io)?;
        let marker = serde_json::from_slice(&bytes).map_err(|e| {
            BackupError::RestoreFailed(format!("Failed to parse restore marker: {e}"))
        })?;
        Ok(Some(marker))
    }

    /// Deletes recovery marker once restore activation or rollback has safely completed (Task 19).
    pub fn remove_activation_marker(paths: &StoragePaths) -> Result<bool, BackupError> {
        let marker_path = paths.restore_marker_file();
        if marker_path.exists() {
            fs::remove_file(&marker_path).map_err(BackupError::Io)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Roll back to the pre-restore state or recovery checkpoint if activation or post-verification fails (Task 19).
    #[allow(clippy::too_many_arguments)] // Explicit paths document every rollback artifact.
    pub fn perform_rollback(
        conn: &mut Connection,
        paths: &StoragePaths,
        live_db_backup: &Path,
        live_wal_backup: &Path,
        live_shm_backup: &Path,
        live_att_backup: &Path,
        checkpoint_path: &str,
        marker: &mut RestoreActivationMarker,
    ) -> Result<(), BackupError> {
        marker.phase = RestoreActivationPhase::RollbackInProgress;
        let _ = Self::write_activation_marker(marker, paths);

        // 1. Ensure file connection is closed before swapping files back
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        *conn = Connection::open_in_memory().map_err(BackupError::Database)?;

        // 2. Remove any swapped database and attachment files
        if paths.database_file.exists() {
            let _ = fs::remove_file(&paths.database_file);
        }
        let wal_live = paths.root.join("database.sqlite-wal");
        if wal_live.exists() {
            let _ = fs::remove_file(wal_live);
        }
        let shm_live = paths.root.join("database.sqlite-shm");
        if shm_live.exists() {
            let _ = fs::remove_file(shm_live);
        }
        if paths.attachments_dir.exists() {
            let _ = fs::remove_dir_all(&paths.attachments_dir);
        }

        // 3. Restore from pre-restore backups if available
        if live_db_backup.exists() {
            fs::rename(live_db_backup, &paths.database_file).map_err(BackupError::Io)?;
            if live_wal_backup.exists() {
                let _ = fs::rename(live_wal_backup, paths.root.join("database.sqlite-wal"));
            }
            if live_shm_backup.exists() {
                let _ = fs::rename(live_shm_backup, paths.root.join("database.sqlite-shm"));
            }
            if live_att_backup.exists() {
                fs::rename(live_att_backup, &paths.attachments_dir).map_err(BackupError::Io)?;
            } else {
                let _ = fs::create_dir_all(&paths.attachments_dir);
            }
        } else {
            // Fallback: restore from recovery checkpoint archive
            let chk_path = Path::new(checkpoint_path);
            if chk_path.exists() {
                let staged = Self::stage_restore_archive(chk_path, paths)?;
                let staged_dir = PathBuf::from(&staged.staging_dir);
                let staged_db = staged_dir.join("database.sqlite");
                if staged_db.exists() {
                    fs::rename(&staged_db, &paths.database_file).map_err(BackupError::Io)?;
                }
                let staged_att = staged_dir.join("attachments");
                if staged_att.exists() {
                    fs::rename(&staged_att, &paths.attachments_dir).map_err(BackupError::Io)?;
                } else {
                    let _ = fs::create_dir_all(&paths.attachments_dir);
                }
                let _ = Self::cleanup_staged_restore(&staged_dir, paths);
            } else {
                return Err(BackupError::RollbackFailed(
                    "Neither pre-restore backup files nor recovery checkpoint archive could be found for rollback.".to_string(),
                ));
            }
        }

        // 4. Reopen connection to restored pre-restore database
        match init_connection(&paths.database_file) {
            Ok(new_conn) => *conn = new_conn,
            Err(e) => {
                return Err(BackupError::RollbackFailed(format!(
                    "Failed to reconnect to restored database during rollback: {e}"
                )));
            }
        }

        // 5. Clean up staging directory and marker
        marker.phase = RestoreActivationPhase::RolledBack;
        let _ = Self::write_activation_marker(marker, paths);
        let _ = Self::cleanup_staged_restore(&PathBuf::from(&marker.staging_dir), paths);
        let _ = Self::remove_activation_marker(paths);

        Ok(())
    }

    /// Verifies post-activation database integrity, schema version, tables, attachments,
    /// internal link structures, settings, and rebuilds search indexes (Phase 11, Tasks 19 & 20).
    pub fn verify_and_reinitialize_activated_state(
        conn: &Connection,
        paths: &StoragePaths,
    ) -> Result<PostRestoreValidationReport, BackupError> {
        // 1. PRAGMA integrity_check
        let integrity: String = conn
            .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
            .map_err(BackupError::Database)?;
        if integrity != "ok" {
            return Err(BackupError::PostRestoreValidationFailed(format!(
                "Restored database failed integrity check: {integrity}"
            )));
        }

        // 2. PRAGMA foreign_key_check
        {
            let mut fk_stmt = conn
                .prepare("PRAGMA foreign_key_check;")
                .map_err(BackupError::Database)?;
            let mut fk_rows = fk_stmt.query([]).map_err(BackupError::Database)?;
            if fk_rows.next().map_err(BackupError::Database)?.is_some() {
                return Err(BackupError::PostRestoreValidationFailed(
                    "Restored database violates foreign key constraints".to_string(),
                ));
            }
        }

        // 3. Required tables
        let required_tables = [
            "notes",
            "notebooks",
            "tags",
            "note_tags",
            "attachments",
            "settings",
            "_migrations",
        ];
        for table in required_tables {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(1) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .map_err(BackupError::Database)?;
            if count == 0 {
                return Err(BackupError::PostRestoreValidationFailed(format!(
                    "Restored database is missing required table: '{table}'"
                )));
            }
        }

        // 4. Schema version
        let schema_ver: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM _migrations",
                [],
                |r| r.get(0),
            )
            .map_err(BackupError::Database)?;
        if schema_ver != CURRENT_APP_SCHEMA_VERSION {
            return Err(BackupError::PostRestoreValidationFailed(format!(
                "Restored database schema version {schema_ver} does not match application version {CURRENT_APP_SCHEMA_VERSION}"
            )));
        }

        // 5. Query counts & verify records can be read
        let note_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 0", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;
        let trash_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 1", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;
        let notebook_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notebooks", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize;
        let tag_count: usize = conn
            .query_row("SELECT COUNT(1) FROM tags", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize;
        let attachment_count: usize = conn
            .query_row("SELECT COUNT(1) FROM attachments", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;

        // Verify notes and trash records can be read
        {
            let mut note_stmt = conn.prepare(
                "SELECT id, title, content, format, notebook_id, is_favorite, is_pinned, is_deleted FROM notes"
            ).map_err(BackupError::Database)?;
            let mut note_rows = note_stmt.query([]).map_err(BackupError::Database)?;
            while let Some(row) = note_rows.next().map_err(BackupError::Database)? {
                let _id: String = row.get(0).map_err(BackupError::Database)?;
            }
        }

        // 6. Ensure attachments directory exists and cross-check attachment files
        if !paths.attachments_dir.exists() {
            fs::create_dir_all(&paths.attachments_dir).map_err(BackupError::Io)?;
        }

        {
            let mut att_stmt = conn
                .prepare("SELECT note_id, file_name, relative_path FROM attachments")
                .map_err(BackupError::Database)?;
            let att_rows = att_stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(BackupError::Database)?;
            for item in att_rows {
                let (note_id, file_name, relative_path) = item.map_err(BackupError::Database)?;
                let clean_rel = relative_path.trim().replace('\\', "/");
                let att_path = if clean_rel.starts_with("attachments/") {
                    paths.root.join(&clean_rel)
                } else if clean_rel.starts_with(&format!("{note_id}/"))
                    || paths.attachments_dir.join(&clean_rel).exists()
                {
                    paths.attachments_dir.join(&clean_rel)
                } else {
                    paths.attachments_dir.join(&note_id).join(&clean_rel)
                };
                if !att_path.exists() {
                    return Err(BackupError::PostRestoreValidationFailed(format!(
                        "Restored attachment file is missing on disk: '{file_name}' ('{relative_path}') for note '{note_id}'"
                    )));
                }
            }
        }

        // 7. Verify internal-link source content remains intact
        {
            let mut link_stmt = conn
                .prepare("SELECT id, content FROM notes WHERE content LIKE '%notepad://note/%'")
                .map_err(BackupError::Database)?;
            let mut link_rows = link_stmt.query([]).map_err(BackupError::Database)?;
            while let Some(row) = link_rows.next().map_err(BackupError::Database)? {
                let note_id: String = row.get(0).map_err(BackupError::Database)?;
                let content: Option<String> = row.get(1).map_err(BackupError::Database)?;
                if let Some(text) = content {
                    let parsed_links = LinkParser::parse_internal_links(&text);
                    for link in parsed_links {
                        if link.target_id.trim().is_empty() {
                            return Err(BackupError::PostRestoreValidationFailed(format!(
                                "Restored note '{note_id}' has malformed internal link target"
                            )));
                        }
                    }
                }
            }
        }

        // 8. Verify application settings table can be read
        {
            let mut settings_stmt = conn
                .prepare("SELECT key, value FROM settings")
                .map_err(BackupError::Database)?;
            let mut settings_rows = settings_stmt.query([]).map_err(BackupError::Database)?;
            while let Some(_row) = settings_rows.next().map_err(BackupError::Database)? {
                // Settings rows read cleanly
            }
        }

        // 9. Rebuild FTS5 search index and verify queryability
        SearchService::rebuild_index(conn).map_err(|e| {
            BackupError::PostRestoreValidationFailed(format!("Failed to rebuild search index: {e}"))
        })?;

        let is_encrypted =
            crate::storage::repositories::SearchRepository::is_encryption_enabled(conn);
        if !is_encrypted {
            let fts_check: Result<i64, _> =
                conn.query_row("SELECT COUNT(1) FROM notes_fts", [], |r| r.get(0));
            if let Err(e) = fts_check {
                return Err(BackupError::PostRestoreValidationFailed(format!(
                    "FTS5 full-text index query check failed after rebuild: {e}"
                )));
            }
        }

        Ok(PostRestoreValidationReport {
            is_valid: true,
            integrity_check_passed: true,
            foreign_key_check_passed: true,
            schema_version: schema_ver,
            note_count,
            notebook_count,
            tag_count,
            trash_count,
            attachment_count,
            attachments_verified_on_disk: true,
            fts_rebuilt_and_queryable: true,
            internal_links_verified: true,
            settings_verified: true,
        })
    }

    /// Safely replaces active application data with verified backup contents, automatically rolling back
    /// to the pre-restore state if activation or post-restore verification fails (Phase 11, Task 19).
    pub fn execute_restore<F>(
        conn: &mut Connection,
        paths: &StoragePaths,
        request: BackupRestoreRequest,
        mut progress_cb: Option<F>,
    ) -> Result<BackupRestoreResult, BackupError>
    where
        F: FnMut(BackupProgressEvent),
    {
        let op_id = request
            .operation_id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        // Check if pre-emptive cancellation was already requested
        if Self::is_cancellation_requested(Some(&op_id)) {
            Self::clear_cancellation(Some(&op_id));
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::Cancelled,
                    message: "Restore operation was cancelled before execution started. Live data remains untouched.".to_string(),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(BackupError::Cancelled);
        }

        // Progress: Starting
        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::Starting,
                message: "Initiating controlled restore...".to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(5.0),
                cancellable: true,
                operation_id: Some(op_id.clone()),
            });
        }

        // 1. Validate inputs and candidate path
        let candidate_path = Path::new(request.file_path.trim());
        if !candidate_path.exists() || !candidate_path.is_file() {
            return Err(BackupError::DestinationUnavailable(format!(
                "Candidate backup archive '{}' not found or is not a file.",
                candidate_path.display()
            )));
        }

        let live_db_str = paths.database_file.to_string_lossy().to_string();
        let candidate_str = candidate_path.to_string_lossy().to_string();
        if candidate_str == live_db_str || candidate_str.starts_with(&format!("{live_db_str}-")) {
            return Err(BackupError::DestinationUnavailable(
                "Cannot restore directly targeting active live database or journals.".to_string(),
            ));
        }

        // Acquire exclusive restore lock
        let mut acquired = None;
        for _ in 0..100 {
            if let Ok(guard) = BackupSchedulerService::try_acquire_restore_lock() {
                acquired = Some(guard);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let _restore_lock_guard = match acquired {
            Some(g) => g,
            None => {
                return Err(BackupError::ConcurrentOperation(
                    "Another backup or restore operation is currently in progress.".to_string(),
                ));
            }
        };

        // Recover previous interrupted restore if present
        let _ = Self::recover_if_interrupted(paths);

        // Progress: ValidatingBackup
        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::ValidatingBackup,
                message: "Validating backup archive structure and integrity...".to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(10.0),
                cancellable: true,
                operation_id: Some(op_id.clone()),
            });
        }

        // Cancellation checkpoint 1: before validation
        if Self::is_cancellation_requested(Some(&op_id)) {
            Self::clear_cancellation(Some(&op_id));
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::Cancelled,
                    message: "Restore operation was cancelled before validation. Live data remains untouched.".to_string(),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(BackupError::Cancelled);
        }

        // Validate candidate archive
        let val_res = BackupValidationService::validate_backup(candidate_path, paths)?;
        if !val_res.is_valid {
            let issues_summary = val_res
                .issues
                .iter()
                .map(|i| i.message.clone())
                .collect::<Vec<_>>()
                .join("; ");
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::FailedWithRecoveryAvailable,
                    message: format!("Backup validation failed: {issues_summary}. Live data remains active and untouched."),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(BackupError::ValidationFailed(format!(
                "Candidate backup archive failed validation: {issues_summary}"
            )));
        }
        if val_res.compatibility == BackupCompatibilityStatus::IncompatibleVersion
            || val_res.compatibility == BackupCompatibilityStatus::Corrupted
        {
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::FailedWithRecoveryAvailable,
                    message: format!("Candidate backup archive is incompatible or corrupted: {:?}. Live data remains active and untouched.", val_res.compatibility),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(BackupError::ValidationFailed(format!(
                "Candidate backup archive is incompatible or corrupted: {:?}",
                val_res.compatibility
            )));
        }

        // 2. Extract candidate archive to isolated staging (Task 17)
        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::PreparingStagingData,
                message: "Extracting backup to isolated staging directory...".to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(20.0),
                cancellable: true,
                operation_id: Some(op_id.clone()),
            });
            cb(BackupProgressEvent {
                stage: BackupProgressStage::ExtractingStaging,
                message: "Extracting backup to isolated staging directory...".to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(20.0),
                cancellable: true,
                operation_id: Some(op_id.clone()),
            });
        }
        let staged_summary = Self::stage_restore_archive(candidate_path, paths)?;
        let staging_dir = PathBuf::from(&staged_summary.staging_dir);

        // Cancellation checkpoint 2: after staging extraction
        if Self::is_cancellation_requested(Some(&op_id)) {
            let _ = Self::cleanup_staged_restore(&staging_dir, paths);
            Self::clear_cancellation(Some(&op_id));
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::Cancelled,
                    message: "Restore operation was cancelled during staging. Staging files purged; live data remains active and untouched.".to_string(),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(BackupError::Cancelled);
        }

        // 3. Staged database schema compatibility & migrations (Task 18)
        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::CheckingDatabaseIntegrity,
                message: "Checking database integrity and migrating schema if required..."
                    .to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(40.0),
                cancellable: true,
                operation_id: Some(op_id.clone()),
            });
            cb(BackupProgressEvent {
                stage: BackupProgressStage::ValidatingStagedData,
                message: "Checking schema compatibility and migrating staged database..."
                    .to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(40.0),
                cancellable: true,
                operation_id: Some(op_id.clone()),
            });
        }
        if let Err(e) = Self::migrate_staged_database(&staging_dir, paths) {
            let _ = Self::cleanup_staged_restore(&staging_dir, paths);
            Self::clear_cancellation(Some(&op_id));
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::FailedWithRecoveryAvailable,
                    message: format!("Staged database migration failed: {e}. Live data remains active and untouched."),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(e);
        }

        // Cancellation checkpoint 3: after database migration
        if Self::is_cancellation_requested(Some(&op_id)) {
            let _ = Self::cleanup_staged_restore(&staging_dir, paths);
            Self::clear_cancellation(Some(&op_id));
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::Cancelled,
                    message: "Restore operation was cancelled after database verification. Staging files purged; live data remains active and untouched.".to_string(),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(BackupError::Cancelled);
        }

        // 4. Checking attachments
        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::CheckingAttachments,
                message: "Verifying staged attachments integrity...".to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(50.0),
                cancellable: true,
                operation_id: Some(op_id.clone()),
            });
        }
        let staged_attachments_dir = staging_dir.join("attachments");
        if staged_attachments_dir.exists() && !staged_attachments_dir.is_dir() {
            let _ = Self::cleanup_staged_restore(&staging_dir, paths);
            Self::clear_cancellation(Some(&op_id));
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::FailedWithRecoveryAvailable,
                    message: "Staged attachments entry is invalid. Live data remains active and untouched.".to_string(),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(BackupError::ValidationFailed(
                "Staged attachments entry is not a directory".to_string(),
            ));
        }

        // Cancellation checkpoint 4: after attachments check
        if Self::is_cancellation_requested(Some(&op_id)) {
            let _ = Self::cleanup_staged_restore(&staging_dir, paths);
            Self::clear_cancellation(Some(&op_id));
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::Cancelled,
                    message: "Restore operation was cancelled during attachment checking. Staging files purged; live data remains active and untouched.".to_string(),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(BackupError::Cancelled);
        }

        // 5. Create pre-restore recovery checkpoint of current working data (Task 16)
        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::CreatingCheckpoint,
                message: "Creating pre-restore recovery checkpoint...".to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(60.0),
                cancellable: true,
                operation_id: Some(op_id.clone()),
            });
        }
        let checkpoint = match Self::create_recovery_checkpoint_internal(conn, paths) {
            Ok(chk) => chk,
            Err(e) => {
                let _ = Self::cleanup_staged_restore(&staging_dir, paths);
                Self::clear_cancellation(Some(&op_id));
                if let Some(ref mut cb) = progress_cb {
                    cb(BackupProgressEvent {
                        stage: BackupProgressStage::FailedWithRecoveryAvailable,
                        message: format!("Failed to create pre-restore recovery checkpoint: {e}. Live data remains active and untouched."),
                        current_item: None,
                        total_items: None,
                        percentage: None,
                        cancellable: false,
                        operation_id: Some(op_id.clone()),
                    });
                }
                return Err(BackupError::RestoreCheckpointFailed(format!(
                    "Failed to create pre-restore recovery checkpoint: {e}"
                )));
            }
        };
        let checkpoint_path = checkpoint.file_path.clone();

        // Cancellation checkpoint 5: AFTER checkpoint creation, strictly BEFORE activation begins
        // Checkpoint is preserved, staging is cleaned up, live data is untouched!
        if Self::is_cancellation_requested(Some(&op_id)) {
            let _ = Self::cleanup_staged_restore(&staging_dir, paths);
            Self::clear_cancellation(Some(&op_id));
            if let Some(ref mut cb) = progress_cb {
                cb(BackupProgressEvent {
                    stage: BackupProgressStage::Cancelled,
                    message: "Restore operation was cancelled before activation. Live data remains untouched. Pre-restore checkpoint was safely preserved.".to_string(),
                    current_item: None,
                    total_items: None,
                    percentage: None,
                    cancellable: false,
                    operation_id: Some(op_id.clone()),
                });
            }
            return Err(BackupError::Cancelled);
        }

        // 6. Point of No Casual Cancellation: Prepare activation marker and swap paths
        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::PreparingActivation,
                message: "Preparing activation (cancellation locked to protect data integrity)..."
                    .to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(70.0),
                cancellable: false,
                operation_id: Some(op_id.clone()),
            });
        }

        let live_db_backup = paths.root.join(format!(".db_pre_restore_{op_id}.sqlite"));
        let live_wal_backup = paths
            .root
            .join(format!(".db_pre_restore_{op_id}.sqlite-wal"));
        let live_shm_backup = paths
            .root
            .join(format!(".db_pre_restore_{op_id}.sqlite-shm"));
        let live_att_backup = paths.root.join(format!(".att_pre_restore_{op_id}"));

        let mut marker = RestoreActivationMarker {
            operation_id: op_id.clone(),
            started_at: chrono::Utc::now().to_rfc3339(),
            candidate_archive_path: candidate_path.to_string_lossy().to_string(),
            staging_dir: staging_dir.to_string_lossy().to_string(),
            checkpoint_path: checkpoint_path.clone(),
            live_db_backup_path: live_db_backup.to_string_lossy().to_string(),
            live_attachments_backup_path: live_att_backup.to_string_lossy().to_string(),
            phase: RestoreActivationPhase::CheckpointCreated,
        };
        Self::write_activation_marker(&marker, paths)?;

        // Flush SQLite WAL and release file locks
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        *conn = Connection::open_in_memory().map_err(BackupError::Database)?;

        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::ActivatingRestoredData,
                message: "Activating restored database and attachments...".to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(75.0),
                cancellable: false,
                operation_id: Some(op_id.clone()),
            });
        }

        // 7. File Swap with guarded error handling
        let swap_err = (|| -> Result<(), BackupError> {
            if paths.database_file.exists() {
                fs::rename(&paths.database_file, &live_db_backup).map_err(BackupError::Io)?;
            }
            let live_wal = paths.root.join("database.sqlite-wal");
            if live_wal.exists() {
                let _ = fs::rename(live_wal, &live_wal_backup);
            }
            let live_shm = paths.root.join("database.sqlite-shm");
            if live_shm.exists() {
                let _ = fs::rename(live_shm, &live_shm_backup);
            }

            if paths.attachments_dir.exists() {
                fs::rename(&paths.attachments_dir, &live_att_backup).map_err(BackupError::Io)?;
            }

            let staged_db = staging_dir.join("database.sqlite");
            if !staged_db.exists() {
                return Err(BackupError::RestoreFailed(
                    "Staged database file missing before swap".to_string(),
                ));
            }
            fs::rename(&staged_db, &paths.database_file).map_err(BackupError::Io)?;

            let staged_att = staging_dir.join("attachments");
            if staged_att.exists() {
                fs::rename(&staged_att, &paths.attachments_dir).map_err(BackupError::Io)?;
            } else {
                fs::create_dir_all(&paths.attachments_dir).map_err(BackupError::Io)?;
            }

            Ok(())
        })();

        if let Err(e) = swap_err {
            let rollback_res = Self::perform_rollback(
                conn,
                paths,
                &live_db_backup,
                &live_wal_backup,
                &live_shm_backup,
                &live_att_backup,
                &checkpoint_path,
                &mut marker,
            );
            Self::clear_cancellation(Some(&op_id));
            if rollback_res.is_ok() {
                if let Some(ref mut cb) = progress_cb {
                    cb(BackupProgressEvent {
                        stage: BackupProgressStage::FailedWithRecoveryAvailable,
                        message: format!("Restore activation swap failed: {e}. Active state was cleanly rolled back to previous data; pre-restore checkpoint is preserved."),
                        current_item: None,
                        total_items: None,
                        percentage: None,
                        cancellable: false,
                        operation_id: Some(op_id.clone()),
                    });
                }
                return Err(BackupError::RestoreFailed(format!(
                    "Swap failed: {e}. Active state was cleanly rolled back."
                )));
            } else {
                if let Some(ref mut cb) = progress_cb {
                    cb(BackupProgressEvent {
                        stage: BackupProgressStage::FailedAndRecoveryRequired,
                        message: format!("Restore activation swap failed: {e}, and automatic rollback encountered an issue. Manual recovery from checkpoint '{checkpoint_path}' is required."),
                        current_item: None,
                        total_items: None,
                        percentage: None,
                        cancellable: false,
                        operation_id: Some(op_id.clone()),
                    });
                }
                return Err(BackupError::RollbackFailed(format!(
                    "Swap failed: {e}. Rollback also failed."
                )));
            }
        }

        marker.phase = RestoreActivationPhase::FilesSwapped;
        let _ = Self::write_activation_marker(&marker, paths);

        // 8. Reopen database connection
        match init_connection(&paths.database_file) {
            Ok(new_conn) => *conn = new_conn,
            Err(e) => {
                let rollback_res = Self::perform_rollback(
                    conn,
                    paths,
                    &live_db_backup,
                    &live_wal_backup,
                    &live_shm_backup,
                    &live_att_backup,
                    &checkpoint_path,
                    &mut marker,
                );
                Self::clear_cancellation(Some(&op_id));
                if rollback_res.is_ok() {
                    if let Some(ref mut cb) = progress_cb {
                        cb(BackupProgressEvent {
                            stage: BackupProgressStage::FailedWithRecoveryAvailable,
                            message: format!("Failed to reopen restored database: {e}. Active state was cleanly rolled back to previous data; pre-restore checkpoint is preserved."),
                            current_item: None,
                            total_items: None,
                            percentage: None,
                            cancellable: false,
                            operation_id: Some(op_id.clone()),
                        });
                    }
                    return Err(BackupError::PostRestoreValidationFailed(format!(
                        "Failed to reopen restored database: {e}. Active state was cleanly rolled back."
                    )));
                } else {
                    if let Some(ref mut cb) = progress_cb {
                        cb(BackupProgressEvent {
                            stage: BackupProgressStage::FailedAndRecoveryRequired,
                            message: format!("Failed to reopen restored database: {e}, and automatic rollback encountered an issue. Manual recovery from checkpoint '{checkpoint_path}' is required."),
                            current_item: None,
                            total_items: None,
                            percentage: None,
                            cancellable: false,
                            operation_id: Some(op_id.clone()),
                        });
                    }
                    return Err(BackupError::RollbackFailed(format!(
                        "Failed to reopen restored database: {e}. Rollback also failed."
                    )));
                }
            }
        }

        // 9. Post-activation verification & index rebuilding
        marker.phase = RestoreActivationPhase::PostVerificationStarted;
        let _ = Self::write_activation_marker(&marker, paths);

        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::VerifyingRestoredState,
                message: "Verifying restored state and reinitializing search indexes..."
                    .to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(85.0),
                cancellable: false,
                operation_id: Some(op_id.clone()),
            });
            cb(BackupProgressEvent {
                stage: BackupProgressStage::RebuildingSearchIndex,
                message: "Verifying restored data and rebuilding search indexes...".to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(85.0),
                cancellable: false,
                operation_id: Some(op_id.clone()),
            });
        }

        let val_report = match Self::verify_and_reinitialize_activated_state(conn, paths) {
            Ok(report) => report,
            Err(e) => {
                let rollback_res = Self::perform_rollback(
                    conn,
                    paths,
                    &live_db_backup,
                    &live_wal_backup,
                    &live_shm_backup,
                    &live_att_backup,
                    &checkpoint_path,
                    &mut marker,
                );
                Self::clear_cancellation(Some(&op_id));
                if rollback_res.is_ok() {
                    if let Some(ref mut cb) = progress_cb {
                        cb(BackupProgressEvent {
                            stage: BackupProgressStage::FailedWithRecoveryAvailable,
                            message: format!("Post-restore verification failed: {e}. Active state was cleanly rolled back to previous data; pre-restore checkpoint is preserved."),
                            current_item: None,
                            total_items: None,
                            percentage: None,
                            cancellable: false,
                            operation_id: Some(op_id.clone()),
                        });
                    }
                    return Err(BackupError::PostRestoreValidationFailed(format!(
                        "Post-restore verification failed: {e}. Active state was cleanly rolled back."
                    )));
                } else {
                    if let Some(ref mut cb) = progress_cb {
                        cb(BackupProgressEvent {
                            stage: BackupProgressStage::FailedAndRecoveryRequired,
                            message: format!("Post-restore verification failed: {e}, and automatic rollback encountered an issue. Manual recovery from checkpoint '{checkpoint_path}' is required."),
                            current_item: None,
                            total_items: None,
                            percentage: None,
                            cancellable: false,
                            operation_id: Some(op_id.clone()),
                        });
                    }
                    return Err(BackupError::RollbackFailed(format!(
                        "Post-restore verification failed: {e}. Rollback also failed."
                    )));
                }
            }
        };

        // 10. Commit success!
        if live_db_backup.exists() {
            let _ = fs::remove_file(&live_db_backup);
        }
        if live_wal_backup.exists() {
            let _ = fs::remove_file(&live_wal_backup);
        }
        if live_shm_backup.exists() {
            let _ = fs::remove_file(&live_shm_backup);
        }
        if live_att_backup.exists() {
            let _ = fs::remove_dir_all(&live_att_backup);
        }

        let _ = Self::cleanup_staged_restore(&staging_dir, paths);
        marker.phase = RestoreActivationPhase::Completed;
        let _ = Self::remove_activation_marker(paths);
        Self::clear_cancellation(Some(&op_id));

        if let Some(ref mut cb) = progress_cb {
            cb(BackupProgressEvent {
                stage: BackupProgressStage::Completed,
                message: "Restore completed and verified successfully.".to_string(),
                current_item: None,
                total_items: None,
                percentage: Some(100.0),
                cancellable: false,
                operation_id: Some(op_id.clone()),
            });
        }

        Ok(BackupRestoreResult {
            success: true,
            restored_at: chrono::Utc::now().to_rfc3339(),
            note_count: val_report.note_count,
            notebook_count: val_report.notebook_count,
            tag_count: val_report.tag_count,
            trash_count: val_report.trash_count,
            attachment_count: val_report.attachment_count,
            checkpoint_path,
            warning_message: None,
            validation_report: Some(val_report),
        })
    }

    /// Checks for and resolves an interrupted restore operation after an unexpected application crash (Phase 11, Task 19).
    pub fn recover_if_interrupted(paths: &StoragePaths) -> Result<Option<String>, BackupError> {
        let marker_path = paths.restore_marker_file();
        if !marker_path.exists() {
            return Ok(None);
        }

        let marker_bytes = fs::read(&marker_path).map_err(BackupError::Io)?;
        let marker: RestoreActivationMarker = match serde_json::from_slice(&marker_bytes) {
            Ok(m) => m,
            Err(_) => {
                let _ = fs::remove_file(&marker_path);
                return Ok(None);
            }
        };

        match marker.phase {
            RestoreActivationPhase::Completed | RestoreActivationPhase::RolledBack => {
                let _ = fs::remove_file(&marker_path);
                let _ = Self::cleanup_staged_restore(&PathBuf::from(&marker.staging_dir), paths);
                Ok(None)
            }
            RestoreActivationPhase::Initiated | RestoreActivationPhase::CheckpointCreated => {
                let _ = Self::cleanup_staged_restore(&PathBuf::from(&marker.staging_dir), paths);
                let _ = fs::remove_file(&marker_path);
                Ok(Some(
                    "Cleaned up interrupted restore initiated prior to file modification."
                        .to_string(),
                ))
            }
            RestoreActivationPhase::FilesSwapped
            | RestoreActivationPhase::PostVerificationStarted
            | RestoreActivationPhase::RollbackInProgress => {
                let live_db_backup = PathBuf::from(&marker.live_db_backup_path);
                let live_att_backup = PathBuf::from(&marker.live_attachments_backup_path);

                if live_db_backup.exists() {
                    if paths.database_file.exists() {
                        let _ = fs::remove_file(&paths.database_file);
                    }
                    let wal = paths.root.join("database.sqlite-wal");
                    if wal.exists() {
                        let _ = fs::remove_file(wal);
                    }
                    let shm = paths.root.join("database.sqlite-shm");
                    if shm.exists() {
                        let _ = fs::remove_file(shm);
                    }
                    if paths.attachments_dir.exists() {
                        let _ = fs::remove_dir_all(&paths.attachments_dir);
                    }

                    fs::rename(&live_db_backup, &paths.database_file).map_err(BackupError::Io)?;
                    let wal_backup = PathBuf::from(format!("{}-wal", marker.live_db_backup_path));
                    if wal_backup.exists() {
                        let _ = fs::rename(wal_backup, paths.root.join("database.sqlite-wal"));
                    }
                    let shm_backup = PathBuf::from(format!("{}-shm", marker.live_db_backup_path));
                    if shm_backup.exists() {
                        let _ = fs::rename(shm_backup, paths.root.join("database.sqlite-shm"));
                    }
                    if live_att_backup.exists() {
                        let _ = fs::rename(&live_att_backup, &paths.attachments_dir);
                    } else {
                        let _ = fs::create_dir_all(&paths.attachments_dir);
                    }

                    let _ =
                        Self::cleanup_staged_restore(&PathBuf::from(&marker.staging_dir), paths);
                    let _ = fs::remove_file(&marker_path);
                    Ok(Some("Recovered application state from pre-restore backup files after interrupted restore.".to_string()))
                } else {
                    let chk_path = PathBuf::from(&marker.checkpoint_path);
                    if chk_path.exists() {
                        let staged = Self::stage_restore_archive(&chk_path, paths)?;
                        let staged_dir = PathBuf::from(&staged.staging_dir);
                        if paths.database_file.exists() {
                            let _ = fs::remove_file(&paths.database_file);
                        }
                        if paths.attachments_dir.exists() {
                            let _ = fs::remove_dir_all(&paths.attachments_dir);
                        }
                        let staged_db = staged_dir.join("database.sqlite");
                        if staged_db.exists() {
                            fs::rename(&staged_db, &paths.database_file)
                                .map_err(BackupError::Io)?;
                        }
                        let staged_att = staged_dir.join("attachments");
                        if staged_att.exists() {
                            fs::rename(&staged_att, &paths.attachments_dir)
                                .map_err(BackupError::Io)?;
                        } else {
                            let _ = fs::create_dir_all(&paths.attachments_dir);
                        }
                        let _ = Self::cleanup_staged_restore(&staged_dir, paths);
                        let _ = Self::cleanup_staged_restore(
                            &PathBuf::from(&marker.staging_dir),
                            paths,
                        );
                        let _ = Self::remove_activation_marker(paths);
                        Ok(Some("Recovered application state from recovery checkpoint archive after interrupted restore.".to_string()))
                    } else {
                        let _ = fs::remove_file(&marker_path);
                        Err(BackupError::RollbackFailed(
                            "Crash recovery failed: Neither pre-restore backup files nor recovery checkpoint archive could be found.".to_string(),
                        ))
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
