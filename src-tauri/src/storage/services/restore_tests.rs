use super::*;
use crate::storage::database::init_connection;
use crate::storage::migrations::run_migrations;
use crate::storage::models::{BackupCreateRequest, CreateNoteDto, CreateNotebookDto};
use crate::storage::repositories::notebooks::NotebookRepository;
use crate::storage::repositories::notes::NoteRepository;
use crate::storage::repositories::tags::TagRepository;
use crate::storage::services::backup::BackupService;
use uuid::Uuid;

#[test]
fn test_task_15_preview_restore_valid_archive() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_prev_valid_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();

    // Populate notes
    let _n1 = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Restore Preview Note 1".to_string()),
            content: Some("First content".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    let _n2 = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Restore Preview Note 2".to_string()),
            content: Some("Second content".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(true),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    // Create backup
    let backup_res = BackupService::create_backup(
        &conn,
        &paths,
        BackupCreateRequest {
            destination_path: None,
            backup_type: Some(BackupType::Manual),
            allow_overwrite: Some(false),
        },
        None::<fn(_)>,
    )
    .unwrap();

    let archive_path = Path::new(&backup_res.file_path);

    // Preview restore
    let preview = RestoreService::preview_restore(archive_path, &paths).unwrap();

    assert!(preview.can_restore, "Valid backup must be restorable");
    assert_eq!(preview.note_count, 2);
    assert_eq!(preview.compatibility, BackupCompatibilityStatus::Compatible);
    assert_eq!(preview.file_name, backup_res.file_name);
    assert!(preview.file_size > 0);
    assert!(
        preview.warnings.is_empty(),
        "Healthy backup should have no warnings"
    );

    // Invariant: live database remains unchanged
    let note_count_live: i64 = conn
        .query_row("SELECT COUNT(1) FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(note_count_live, 2);
}

#[test]
fn test_task_15_preview_restore_corrupted_archive_blocks_restore() {
    let temp_dir =
        std::env::temp_dir().join(format!("pn_test_prev_corrupt_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let corrupt_path = temp_dir.join("corrupt_preview.pnbackup");
    fs::write(&corrupt_path, b"Not valid zip archive").unwrap();

    let preview = RestoreService::preview_restore(&corrupt_path, &paths).unwrap();

    assert!(
        !preview.can_restore,
        "Corrupt backup must NOT be restorable"
    );
    assert_eq!(preview.compatibility, BackupCompatibilityStatus::Corrupted);
    assert!(
        !preview.warnings.is_empty(),
        "Corrupt backup must list errors in warnings"
    );
}

#[test]
fn test_task_15_preview_restore_rejects_active_database() {
    let temp_dir =
        std::env::temp_dir().join(format!("pn_test_prev_activedb_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();

    let err = RestoreService::preview_restore(&paths.database_file, &paths);
    assert!(err.is_err(), "Must reject live database file");
}

#[test]
fn test_task_16_create_recovery_checkpoint_success() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_chk_valid_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();

    // 1. Populate database with notes
    let _n1 = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Checkpoint Note 1".to_string()),
            content: Some("First note content before restore".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    let _n2 = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Checkpoint Note 2".to_string()),
            content: Some("Second note content before restore".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(true),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    // 2. Create pre-restore recovery checkpoint
    let checkpoint = RestoreService::create_recovery_checkpoint(&conn, &paths).unwrap();

    assert!(checkpoint.is_verified, "Checkpoint must be verified");
    assert_eq!(checkpoint.note_count, 2);
    assert_eq!(checkpoint.schema_version, CURRENT_APP_SCHEMA_VERSION);
    assert!(checkpoint.file_size > 0);
    assert!(
        Path::new(&checkpoint.file_path).exists(),
        "Checkpoint file must exist on disk"
    );
    assert!(
        checkpoint.file_path.contains("checkpoints"),
        "Must be stored in checkpoints directory"
    );

    // 3. Independently validate the checkpoint
    let val =
        RestoreService::validate_recovery_checkpoint(Path::new(&checkpoint.file_path), &paths)
            .unwrap();
    assert!(val.is_valid, "Checkpoint must pass independent validation");
    assert_eq!(val.compatibility, BackupCompatibilityStatus::Compatible);

    // 4. Invariant: Live database was not modified or corrupted
    let live_notes: i64 = conn
        .query_row("SELECT COUNT(1) FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        live_notes, 2,
        "Live database must remain completely unchanged"
    );

    // 5. Check listing and latest
    let checkpoints_list = RestoreService::list_recovery_checkpoints(&paths).unwrap();
    assert_eq!(checkpoints_list.len(), 1);
    assert_eq!(checkpoints_list[0].checkpoint_id, checkpoint.checkpoint_id);

    let latest = RestoreService::get_latest_recovery_checkpoint(&paths).unwrap();
    assert!(latest.is_some());
    assert_eq!(latest.unwrap().file_path, checkpoint.file_path);
}

#[test]
fn test_task_16_checkpoint_collision_and_immutability() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_chk_coll_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();

    let _n1 = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Note".to_string()),
            content: Some("Body".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    // Create first checkpoint
    let chk1 = RestoreService::create_recovery_checkpoint(&conn, &paths).unwrap();

    // Create a file with same name to force collision resolution
    let chk2 = RestoreService::create_recovery_checkpoint(&conn, &paths).unwrap();

    assert!(
        Path::new(&chk1.file_path).exists(),
        "First checkpoint must still exist"
    );
    assert!(
        Path::new(&chk2.file_path).exists(),
        "Second checkpoint must exist"
    );

    let list = RestoreService::list_recovery_checkpoints(&paths).unwrap();
    assert_eq!(
        list.len(),
        2,
        "Both checkpoints must exist without overwriting"
    );
}

#[test]
fn test_task_16_checkpoint_retention_pruning() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_chk_prune_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let checkpoints_dir = paths.checkpoints_dir();

    // Create dummy checkpoint files
    for i in 1..=8 {
        let filename = format!("personal-notepad-checkpoint-20261013-10000{}.pnbackup", i);
        let file_path = checkpoints_dir.join(&filename);
        fs::write(&file_path, b"test dummy data").unwrap();
    }

    let deleted = RestoreService::prune_excess_checkpoints(&checkpoints_dir, 5).unwrap();
    assert_eq!(
        deleted.len(),
        3,
        "Must prune 3 oldest checkpoints to retain 5"
    );

    let remaining = fs::read_dir(&checkpoints_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
        .count();
    assert_eq!(remaining, 5, "Exactly 5 checkpoints must remain");
}

#[test]
fn test_task_16_create_recovery_checkpoint_aborts_on_failure_leaves_live_db_untouched() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_chk_fail_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();

    let _n1 = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Valuable Live Note".to_string()),
            content: Some("Must be preserved at all costs".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(true),
            is_pinned: Some(true),
            description: None,
        },
    )
    .unwrap();

    // Remove checkpoints_dir and replace with a regular file to cause checkpoint creation to fail safely
    let _ = fs::remove_dir_all(paths.checkpoints_dir());
    fs::write(
        paths.checkpoints_dir(),
        b"blocking file preventing directory creation",
    )
    .unwrap();

    let res = RestoreService::create_recovery_checkpoint(&conn, &paths);
    assert!(res.is_err(), "Must fail when checkpoint creation fails");

    // Live data must remain 100% intact
    let live_notes: i64 = conn
        .query_row("SELECT COUNT(1) FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(live_notes, 1, "Live database notes must remain unchanged");
}

#[test]
fn test_task_17_sanitize_archive_entry_path_rules() {
    // Valid paths
    assert_eq!(
        RestoreService::sanitize_archive_entry_path("database.sqlite").unwrap(),
        PathBuf::from("database.sqlite")
    );
    assert_eq!(
        RestoreService::sanitize_archive_entry_path("attachments/note-1/image.png").unwrap(),
        PathBuf::from("attachments/note-1/image.png")
    );
    assert_eq!(
        RestoreService::sanitize_archive_entry_path("manifest.json").unwrap(),
        PathBuf::from("manifest.json")
    );

    // Path traversal rejected
    assert!(RestoreService::sanitize_archive_entry_path("../evil.txt").is_err());
    assert!(RestoreService::sanitize_archive_entry_path("dir/../../evil.txt").is_err());
    assert!(RestoreService::sanitize_archive_entry_path("..\\evil.txt").is_err());

    // Absolute paths rejected
    assert!(RestoreService::sanitize_archive_entry_path("/etc/passwd").is_err());
    assert!(RestoreService::sanitize_archive_entry_path("\\Windows\\System32").is_err());
    assert!(RestoreService::sanitize_archive_entry_path("C:\\autoexec.bat").is_err());

    // Null bytes or blank names rejected
    assert!(RestoreService::sanitize_archive_entry_path("").is_err());
    assert!(RestoreService::sanitize_archive_entry_path("   ").is_err());
    assert!(RestoreService::sanitize_archive_entry_path("foo\0bar.txt").is_err());
}

#[test]
fn test_task_17_stage_restore_valid_archive_and_cleanup() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_stg_val_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();

    let _n1 = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Staged Restore Note 1".to_string()),
            content: Some("First staged content".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(true),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    let backup_res = BackupService::create_backup(
        &conn,
        &paths,
        BackupCreateRequest {
            destination_path: None,
            backup_type: Some(BackupType::Manual),
            allow_overwrite: Some(false),
        },
        None::<fn(_)>,
    )
    .unwrap();

    let archive_path = Path::new(&backup_res.file_path);

    // 1. Stage the backup archive
    let staged = RestoreService::stage_restore_archive(archive_path, &paths).unwrap();
    assert!(staged.is_valid);
    assert_eq!(staged.note_count, 1);
    assert!(staged.manifest_present);
    assert!(staged.total_extracted_files >= 2); // database.sqlite + manifest.json
    assert!(staged.total_extracted_bytes > 0);
    assert!(
        Path::new(&staged.staging_dir).exists(),
        "Staging dir must exist"
    );
    assert!(
        Path::new(&staged.database_path).exists(),
        "Staged database must exist"
    );

    // 2. Cleanup staging directory
    let staging_path = Path::new(&staged.staging_dir);
    let cleaned = RestoreService::cleanup_staged_restore(staging_path, &paths).unwrap();
    assert!(cleaned);
    assert!(
        !staging_path.exists(),
        "Staging directory must be removed after cleanup"
    );

    // Invariant: live database is untouched
    let live_notes: i64 = conn
        .query_row("SELECT COUNT(1) FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(live_notes, 1);
}

#[test]
fn test_task_17_duplicate_entry_rejection() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_dup_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let archive_path = temp_dir.join("duplicate_entry.pnbackup");
    let file = File::create(&archive_path).unwrap();
    let mut zip = ZipWriter::new(file);

    let options = SimpleFileOptions::default();
    zip.start_file("note.txt", options).unwrap();
    zip.write_all(b"first file content").unwrap();

    // Add duplicate entry via alternate normalized representation (e.g. ./note.txt)
    zip.start_file("./note.txt", options).unwrap();
    zip.write_all(b"second duplicate content").unwrap();

    zip.finish().unwrap();

    let res = RestoreService::stage_restore_archive(&archive_path, &paths);
    assert!(
        res.is_err(),
        "Must reject archive containing duplicate entries"
    );

    // No staging directory should remain
    let staging_dirs_left = fs::read_dir(&paths.backups_dir)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".restore_staging_")
        })
        .count();
    assert_eq!(
        staging_dirs_left, 0,
        "Failed staging must leave no orphaned directories"
    );
}

#[test]
fn test_task_17_cleanup_staged_restore_guard_rails() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_guards_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    // 1. Live database path cannot be passed
    let res = RestoreService::cleanup_staged_restore(&paths.database_file, &paths);
    assert!(res.is_err());

    // 2. Root directory cannot be passed
    let res = RestoreService::cleanup_staged_restore(&paths.root, &paths);
    assert!(res.is_err());

    // 3. Backups directory cannot be passed
    let res = RestoreService::cleanup_staged_restore(&paths.backups_dir, &paths);
    assert!(res.is_err());

    // 4. Arbitrary folder without .restore_staging_ prefix cannot be passed
    let normal_folder = paths.backups_dir.join("normal_folder");
    fs::create_dir_all(&normal_folder).unwrap();
    let res = RestoreService::cleanup_staged_restore(&normal_folder, &paths);
    assert!(res.is_err());
    assert!(
        normal_folder.exists(),
        "Protected folder must not be deleted"
    );
}

#[test]
fn test_task_18_migrate_staged_database_v1_to_v4() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_mig_v1_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    // 1. Build a v1 legacy SQLite database
    let legacy_db_dir = temp_dir.join("legacy_v1");
    fs::create_dir_all(&legacy_db_dir).unwrap();
    let legacy_db_path = legacy_db_dir.join("database.sqlite");

    let mut v1_conn = init_connection(&legacy_db_path).unwrap();
    // Run only migration 1
    crate::storage::migrations::run_migrations_custom(
        &mut v1_conn,
        &crate::storage::migrations::MIGRATIONS[..1],
    )
    .unwrap();

    // Verify version is 1
    let ver: i32 = v1_conn
        .query_row("SELECT MAX(version) FROM _migrations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ver, 1);

    // Insert legacy note
    let note_id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    v1_conn
        .execute(
            "INSERT INTO notes (id, title, content, format, created_at, modified_at)
         VALUES (?1, 'Legacy v1 Note', 'Content from ancient version 1', 'txt', ?2, ?2)",
            [&note_id, &now],
        )
        .unwrap();
    drop(v1_conn);

    // Package into a zip archive
    let archive_path = temp_dir.join("legacy_v1_backup.pnbackup");
    let file = File::create(&archive_path).unwrap();
    let mut zip = ZipWriter::new(file);

    let options = SimpleFileOptions::default();
    zip.start_file("database.sqlite", options).unwrap();
    let db_bytes = fs::read(&legacy_db_path).unwrap();
    zip.write_all(&db_bytes).unwrap();
    zip.finish().unwrap();

    // Stage the archive
    let staged = RestoreService::stage_restore_archive(&archive_path, &paths).unwrap();
    assert_eq!(
        staged.initial_schema_version, 1,
        "Staged database must start at schema v1"
    );

    let staging_path = PathBuf::from(&staged.staging_dir);

    // 2. Run Task 18 staged migration
    let mig_result = RestoreService::migrate_staged_database(&staging_path, &paths).unwrap();
    assert_eq!(mig_result.previous_schema_version, 1);
    assert_eq!(
        mig_result.migrated_schema_version,
        CURRENT_APP_SCHEMA_VERSION
    );
    assert_eq!(
        mig_result.migrations_applied,
        (CURRENT_APP_SCHEMA_VERSION - 1) as usize
    );
    assert!(mig_result.is_verified);
    assert_eq!(
        mig_result.note_count, 1,
        "Legacy note must survive migration intact"
    );

    // Verify migrated database directly
    let migrated_conn = init_connection(&staging_path.join("database.sqlite")).unwrap();
    let migrated_title: String = migrated_conn
        .query_row("SELECT title FROM notes WHERE id = ?1", [&note_id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(migrated_title, "Legacy v1 Note");
    drop(migrated_conn);

    // Clean up
    let _ = RestoreService::cleanup_staged_restore(&staging_path, &paths);
}

#[test]
fn test_task_18_staged_migration_incompatible_newer_schema_rejected() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_mig_new_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    // Build a simulated future database (v99)
    let future_dir = paths
        .backups_dir
        .join(format!(".restore_staging_{}", Uuid::new_v4()));
    fs::create_dir_all(&future_dir).unwrap();
    let future_db = future_dir.join("database.sqlite");

    let mut conn = init_connection(&future_db).unwrap();
    run_migrations(&mut conn).unwrap();
    conn.execute("INSERT INTO _migrations (version, name, applied_at) VALUES (99, '099_future_spec', '2030-01-01')", []).unwrap();
    drop(conn);

    // Attempt staged migration
    let res = RestoreService::migrate_staged_database(&future_dir, &paths);
    assert!(res.is_err(), "Must reject newer unsupported schema version");

    match res.unwrap_err() {
        BackupError::IncompatibleSchema {
            backup_schema,
            current_schema,
        } => {
            assert_eq!(backup_schema, 99);
            assert_eq!(current_schema, CURRENT_APP_SCHEMA_VERSION);
        }
        other => panic!("Expected IncompatibleSchema error, got: {other:?}"),
    }

    // Staging directory must be cleaned up on rejection
    assert!(
        !future_dir.exists(),
        "Incompatible staging directory must be purged"
    );
}

#[test]
fn test_task_18_staged_migration_already_latest_schema_noop() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_mig_noop_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let latest_staging = paths
        .backups_dir
        .join(format!(".restore_staging_{}", Uuid::new_v4()));
    fs::create_dir_all(&latest_staging).unwrap();
    let latest_db = latest_staging.join("database.sqlite");

    let mut conn = init_connection(&latest_db).unwrap();
    run_migrations(&mut conn).unwrap();
    drop(conn);

    let res = RestoreService::migrate_staged_database(&latest_staging, &paths).unwrap();
    assert_eq!(res.previous_schema_version, CURRENT_APP_SCHEMA_VERSION);
    assert_eq!(res.migrated_schema_version, CURRENT_APP_SCHEMA_VERSION);
    assert_eq!(
        res.migrations_applied, 0,
        "No migrations should be run on already-latest database"
    );
    assert!(res.is_verified);

    let _ = RestoreService::cleanup_staged_restore(&latest_staging, &paths);
}

#[test]
fn test_task_19_execute_restore_happy_path_success() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_rest_happy_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    // 1. Initialize live database with "Active Original Note A"
    let mut live_conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut live_conn).unwrap();
    NoteRepository::create(
        &live_conn,
        CreateNoteDto {
            title: Some("Active Original Note A".to_string()),
            content: Some("Content before restore".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    // 2. Build candidate backup archive in a separate location with "Restored Note B" and "Restored Note C"
    let candidate_root = temp_dir.join("candidate_builder");
    let candidate_paths = StoragePaths::from_root(candidate_root);
    candidate_paths.ensure_directories().unwrap();

    let mut candidate_conn = init_connection(&candidate_paths.database_file).unwrap();
    run_migrations(&mut candidate_conn).unwrap();
    NoteRepository::create(
        &candidate_conn,
        CreateNoteDto {
            title: Some("Restored Note B".to_string()),
            content: Some("Backup content B".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();
    NoteRepository::create(
        &candidate_conn,
        CreateNoteDto {
            title: Some("Restored Note C".to_string()),
            content: Some("Backup content C".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    let candidate_archive = BackupService::create_backup(
        &candidate_conn,
        &candidate_paths,
        BackupCreateRequest {
            destination_path: None,
            backup_type: None,
            allow_overwrite: Some(false),
        },
        None::<fn(BackupProgressEvent)>,
    )
    .unwrap();
    drop(candidate_conn);

    // 3. Execute controlled restore on live_conn
    let restore_res = RestoreService::execute_restore(
        &mut live_conn,
        &paths,
        BackupRestoreRequest {
            file_path: candidate_archive.file_path.clone(),
            operation_id: None,
        },
        None::<fn(BackupProgressEvent)>,
    )
    .unwrap();

    assert!(restore_res.success);
    assert_eq!(
        restore_res.note_count, 2,
        "Restored state must contain 2 notes"
    );
    assert_eq!(restore_res.trash_count, 0);

    // Pre-restore checkpoint must exist on disk
    let chk_path = PathBuf::from(&restore_res.checkpoint_path);
    assert!(
        chk_path.exists(),
        "Pre-restore checkpoint must be preserved on disk"
    );

    // Verify active database contains restored notes and NO longer Note A
    let titles: Vec<String> = live_conn
        .prepare("SELECT title FROM notes ORDER BY title ASC")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(titles, vec!["Restored Note B", "Restored Note C"]);

    // Verify pre-restore checkpoint contains Original Note A
    let chk_val = RestoreService::validate_recovery_checkpoint(&chk_path, &paths).unwrap();
    assert_eq!(
        chk_val.manifest.unwrap().database.note_count,
        1,
        "Checkpoint must have saved original 1 note"
    );

    // Verify marker and staging directories are gone
    assert!(
        !paths.restore_marker_file().exists(),
        "Restore marker file must be deleted on commit"
    );

    let staging_dirs_count = fs::read_dir(&paths.backups_dir)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.path().is_dir()
                && e.file_name()
                    .to_string_lossy()
                    .starts_with(".restore_staging_")
        })
        .count();
    assert_eq!(
        staging_dirs_count, 0,
        "No staging directories should remain after successful restore"
    );
}

#[test]
fn test_task_19_perform_rollback_restores_pre_restore_state() {
    let temp_dir =
        std::env::temp_dir().join(format!("pn_test_rest_rollback_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    // 1. Initialize live database with "Original Preserved Note"
    let mut live_conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut live_conn).unwrap();
    NoteRepository::create(
        &live_conn,
        CreateNoteDto {
            title: Some("Original Preserved Note".to_string()),
            content: Some("Data that must survive rollback".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    // 2. Create pre-restore checkpoint
    let checkpoint = RestoreService::create_recovery_checkpoint(&live_conn, &paths).unwrap();

    // 3. Simulate file swap with a corrupted database
    let op_id = Uuid::new_v4().to_string();
    let live_db_backup = paths.root.join(format!(".db_pre_restore_{op_id}.sqlite"));
    let live_wal_backup = paths
        .root
        .join(format!(".db_pre_restore_{op_id}.sqlite-wal"));
    let live_shm_backup = paths
        .root
        .join(format!(".db_pre_restore_{op_id}.sqlite-shm"));
    let live_att_backup = paths.root.join(format!(".att_pre_restore_{op_id}"));

    // Flush and close file connection before moving files
    let _ = live_conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    live_conn = Connection::open_in_memory().unwrap();

    fs::rename(&paths.database_file, &live_db_backup).unwrap();
    fs::create_dir_all(&live_att_backup).unwrap();

    // Put bad database in place
    fs::write(&paths.database_file, b"corrupted file that causes error").unwrap();

    let mut marker = RestoreActivationMarker {
        operation_id: op_id,
        started_at: chrono::Utc::now().to_rfc3339(),
        candidate_archive_path: "/dummy/candidate.pnbackup".to_string(),
        staging_dir: paths
            .backups_dir
            .join(".restore_staging_dummy")
            .to_string_lossy()
            .to_string(),
        checkpoint_path: checkpoint.file_path.clone(),
        live_db_backup_path: live_db_backup.to_string_lossy().to_string(),
        live_attachments_backup_path: live_att_backup.to_string_lossy().to_string(),
        phase: RestoreActivationPhase::FilesSwapped,
    };
    RestoreService::write_activation_marker(&marker, &paths).unwrap();

    // 4. Trigger perform_rollback
    RestoreService::perform_rollback(
        &mut live_conn,
        &paths,
        &live_db_backup,
        &live_wal_backup,
        &live_shm_backup,
        &live_att_backup,
        &checkpoint.file_path,
        &mut marker,
    )
    .unwrap();

    // 5. Verify rollback restored live database cleanly
    assert!(
        !paths.restore_marker_file().exists(),
        "Marker must be cleared after rollback"
    );
    assert!(
        !live_db_backup.exists(),
        "Pre-restore database swap backup must be moved back"
    );

    let title: String = live_conn
        .query_row("SELECT title FROM notes LIMIT 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        title, "Original Preserved Note",
        "Rollback must restore original live note intact"
    );

    // Pre-restore checkpoint must still exist for manual recovery option
    let checkpoints = RestoreService::list_recovery_checkpoints(&paths).unwrap();
    assert_eq!(
        checkpoints.len(),
        1,
        "Recovery checkpoint created before swap must remain safe and accessible"
    );
}

#[test]
fn test_task_19_crash_recovery_from_marker_during_interrupted_restore() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_rest_crash_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    // 1. Create a simulated live database with Note X
    let mut live_conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut live_conn).unwrap();
    NoteRepository::create(
        &live_conn,
        CreateNoteDto {
            title: Some("Survivor Note X".to_string()),
            content: Some("Content that must survive crash".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();
    drop(live_conn);

    // 2. Simulate crash midway through restore:
    // Rename database to pre_restore swap backup
    let op_id = Uuid::new_v4().to_string();
    let live_db_backup = paths.root.join(format!(".db_pre_restore_{op_id}.sqlite"));
    let live_att_backup = paths.root.join(format!(".att_pre_restore_{op_id}"));
    fs::rename(&paths.database_file, &live_db_backup).unwrap();
    fs::create_dir_all(&live_att_backup).unwrap();

    // Put corrupted/broken file as active database
    fs::write(&paths.database_file, b"corrupted partial database contents").unwrap();

    // Write marker file indicating crash occurred at FilesSwapped phase
    let marker = RestoreActivationMarker {
        operation_id: op_id,
        started_at: chrono::Utc::now().to_rfc3339(),
        candidate_archive_path: "/dummy/candidate.pnbackup".to_string(),
        staging_dir: paths
            .backups_dir
            .join(".restore_staging_dummy")
            .to_string_lossy()
            .to_string(),
        checkpoint_path: "/dummy/chk.pnbackup".to_string(),
        live_db_backup_path: live_db_backup.to_string_lossy().to_string(),
        live_attachments_backup_path: live_att_backup.to_string_lossy().to_string(),
        phase: RestoreActivationPhase::FilesSwapped,
    };
    RestoreService::write_activation_marker(&marker, &paths).unwrap();
    assert!(paths.restore_marker_file().exists());

    // 3. Trigger crash recovery
    let recovery_res = RestoreService::recover_if_interrupted(&paths).unwrap();
    assert!(
        recovery_res.is_some(),
        "Recovery must report successful action"
    );

    // 4. Verify live database is restored and operational
    assert!(
        !paths.restore_marker_file().exists(),
        "Marker must be cleared after crash recovery"
    );
    assert!(
        !live_db_backup.exists(),
        "Temporary pre-restore backup must be moved back"
    );

    let conn = init_connection(&paths.database_file).unwrap();
    let title: String = conn
        .query_row("SELECT title FROM notes LIMIT 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        title, "Survivor Note X",
        "Live data must be fully restored from crash"
    );
}

#[test]
fn test_task_19_execute_restore_aborts_on_invalid_backup_leaving_live_data_untouched() {
    let temp_dir = std::env::temp_dir().join(format!("pn_test_rest_abort_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    // Initialize live database with note
    let mut live_conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut live_conn).unwrap();
    NoteRepository::create(
        &live_conn,
        CreateNoteDto {
            title: Some("Protected Live Note".to_string()),
            content: Some("Live content".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    // 1. Pass nonexistent path
    let err1 = RestoreService::execute_restore(
        &mut live_conn,
        &paths,
        BackupRestoreRequest {
            file_path: temp_dir
                .join("nonexistent.pnbackup")
                .to_string_lossy()
                .to_string(),
            operation_id: None,
        },
        None::<fn(BackupProgressEvent)>,
    );
    assert!(err1.is_err());

    // 2. Pass corrupt file
    let corrupt_path = temp_dir.join("corrupt.pnbackup");
    fs::write(&corrupt_path, b"not a zip archive").unwrap();
    let err2 = RestoreService::execute_restore(
        &mut live_conn,
        &paths,
        BackupRestoreRequest {
            file_path: corrupt_path.to_string_lossy().to_string(),
            operation_id: None,
        },
        None::<fn(BackupProgressEvent)>,
    );
    assert!(err2.is_err());

    // 3. Verify live database is completely intact and healthy
    let title: String = live_conn
        .query_row("SELECT title FROM notes LIMIT 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(title, "Protected Live Note");
    assert!(!paths.restore_marker_file().exists());
}

#[test]
fn test_task_20_verify_and_reinitialize_activated_state_success() {
    let temp_dir =
        std::env::temp_dir().join(format!("pn_test_rest_t20_val_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();

    // Seed notebook, note, internal link, attachment, and setting
    let nb = NotebookRepository::create(
        &conn,
        CreateNotebookDto {
            name: "Science Notes".to_string(),
            parent_id: None,
        },
    )
    .unwrap();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Quantum Teleportation".to_string()),
            content: Some("Reference to [Physics Note](notepad://note/phys-101)".to_string()),
            format: Some("md".to_string()),
            notebook_id: Some(nb.id.clone()),
            is_favorite: Some(true),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    let tag = TagRepository::create(&conn, "physics-tag").unwrap();
    TagRepository::add_tag_to_note(&conn, &note.id, &tag.id).unwrap();

    let att_dir = paths.get_note_attachments_dir(&note.id).unwrap();
    let att_file = format!("{}.pdf", Uuid::new_v4());
    fs::write(att_dir.join(&att_file), b"%PDF-1.4 sample content").unwrap();

    let now_str = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO attachments (id, note_id, file_name, relative_path, mime_type, file_size, created_at, modified_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![
            Uuid::new_v4().to_string(),
            note.id,
            "quantum.pdf",
            format!("{}/{}", note.id, att_file),
            "application/pdf",
            25i64,
            now_str,
            now_str,
        ],
    ).unwrap();

    // Run post-restore validation
    let report =
        RestoreService::verify_and_reinitialize_activated_state(&conn, &paths).unwrap();
    assert!(report.is_valid);
    assert!(report.integrity_check_passed);
    assert!(report.foreign_key_check_passed);
    assert_eq!(report.schema_version, CURRENT_APP_SCHEMA_VERSION);
    assert_eq!(report.note_count, 1);
    assert_eq!(report.notebook_count, 1);
    assert_eq!(report.tag_count, 1);
    assert_eq!(report.attachment_count, 1);
    assert!(report.attachments_verified_on_disk);
    assert!(report.fts_rebuilt_and_queryable);
    assert!(report.internal_links_verified);
    assert!(report.settings_verified);
}

#[test]
fn test_task_20_verify_and_reinitialize_fails_on_missing_attachment_file() {
    let temp_dir =
        std::env::temp_dir().join(format!("pn_test_rest_t20_fail_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Note Missing Attachment".to_string()),
            content: Some("Body".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    // Insert attachment record pointing to file that does NOT exist on disk
    let now_str = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO attachments (id, note_id, file_name, relative_path, mime_type, file_size, created_at, modified_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![
            Uuid::new_v4().to_string(),
            note.id,
            "missing.pdf",
            format!("{}/nonexistent.pdf", note.id),
            "application/pdf",
            100i64,
            now_str,
            now_str,
        ],
    ).unwrap();

    let val_err =
        RestoreService::verify_and_reinitialize_activated_state(&conn, &paths).unwrap_err();
    match val_err {
        BackupError::PostRestoreValidationFailed(msg) => {
            assert!(msg.contains("Restored attachment file is missing on disk"));
        }
        other => panic!("Expected PostRestoreValidationFailed, got {other:?}"),
    }
}

#[test]
fn test_task_20_restored_database_survives_controlled_restart() {
    let live_dir =
        std::env::temp_dir().join(format!("pn_test_rest_t20_restart_live_{}", Uuid::new_v4()));
    let live_paths = StoragePaths::from_root(live_dir.clone());
    live_paths.ensure_directories().unwrap();

    let mut live_conn = init_connection(&live_paths.database_file).unwrap();
    run_migrations(&mut live_conn).unwrap();
    NoteRepository::create(
        &live_conn,
        CreateNoteDto {
            title: Some("Initial Old Note".to_string()),
            content: Some("Old live data".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    // Create candidate backup environment
    let cand_dir =
        std::env::temp_dir().join(format!("pn_test_rest_t20_restart_cand_{}", Uuid::new_v4()));
    let cand_paths = StoragePaths::from_root(cand_dir.clone());
    cand_paths.ensure_directories().unwrap();

    let mut cand_conn = init_connection(&cand_paths.database_file).unwrap();
    run_migrations(&mut cand_conn).unwrap();

    let cand_note = NoteRepository::create(
        &cand_conn,
        CreateNoteDto {
            title: Some("Restored Durable Note".to_string()),
            content: Some(
                "Persists across full application restarts with keyword supernova".to_string(),
            ),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(true),
            is_pinned: Some(false),
            description: None,
        },
    )
    .unwrap();

    let cand_att_dir = cand_paths.get_note_attachments_dir(&cand_note.id).unwrap();
    let cand_att_file = format!("{}.txt", Uuid::new_v4());
    fs::write(
        cand_att_dir.join(&cand_att_file),
        b"supernova durable attachment content",
    )
    .unwrap();

    let cand_now = chrono::Utc::now().to_rfc3339();
    cand_conn.execute(
        "INSERT INTO attachments (id, note_id, file_name, relative_path, mime_type, file_size, created_at, modified_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![
            Uuid::new_v4().to_string(),
            cand_note.id,
            "supernova.txt",
            format!("{}/{}", cand_note.id, cand_att_file),
            "text/plain",
            37i64,
            cand_now,
            cand_now,
        ],
    ).unwrap();

    let candidate_backup = BackupService::create_backup(
        &cand_conn,
        &cand_paths,
        BackupCreateRequest {
            destination_path: None,
            backup_type: None,
            allow_overwrite: Some(false),
        },
        None::<fn(BackupProgressEvent)>,
    )
    .unwrap();
    drop(cand_conn);

    // 1. Execute restore
    let restore_res = RestoreService::execute_restore(
        &mut live_conn,
        &live_paths,
        BackupRestoreRequest {
            file_path: candidate_backup.file_path.clone(),
            operation_id: None,
        },
        None::<fn(BackupProgressEvent)>,
    )
    .unwrap();

    assert!(restore_res.success);
    let report = restore_res
        .validation_report
        .expect("Validation report must be present");
    assert!(report.is_valid);
    assert!(report.attachments_verified_on_disk);
    assert!(report.fts_rebuilt_and_queryable);

    // 2. Close active connection to simulate complete application exit
    drop(live_conn);

    // 3. Simulate application startup lifecycle (setup in lib.rs)
    let recovered = RestoreService::recover_if_interrupted(&live_paths).unwrap();
    assert!(
        recovered.is_none(),
        "Normal shutdown after completed restore must have no marker to recover"
    );

    let mut restarted_conn = init_connection(&live_paths.database_file).unwrap();
    run_migrations(&mut restarted_conn).unwrap();

    // 4. Verify data persistence and search queryability across restart
    let titles: Vec<String> = restarted_conn
        .prepare("SELECT title FROM notes WHERE is_deleted = 0")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(titles, vec!["Restored Durable Note"]);

    let fts_count: i64 = restarted_conn
        .query_row(
            "SELECT COUNT(1) FROM notes_fts WHERE notes_fts MATCH 'supernova*'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        fts_count, 1,
        "FTS5 search index must function immediately after restart"
    );

    let att_disk_path = live_paths
        .attachments_dir
        .join(&cand_note.id)
        .join(&cand_att_file);
    assert!(
        att_disk_path.exists(),
        "Restored attachment file must exist on disk across restarts"
    );
}

#[test]
fn test_task_21_restore_cancellation_during_preparation_purges_staging_and_preserves_live_data()
{
    let temp_dir =
        std::env::temp_dir().join(format!("pn_test_rest_cancel_prep_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    // 1. Create a candidate backup archive
    let cand_temp = std::env::temp_dir().join(format!("pn_cand_{}", Uuid::new_v4()));
    let cand_paths = StoragePaths::from_root(cand_temp.clone());
    cand_paths.ensure_directories().unwrap();
    let mut cand_conn = init_connection(&cand_paths.database_file).unwrap();
    run_migrations(&mut cand_conn).unwrap();
    NoteRepository::create(
        &cand_conn,
        CreateNoteDto {
            title: Some("Candidate Note".to_string()),
            content: Some("Candidate Content".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            ..Default::default()
        },
    )
    .unwrap();
    let cand_backup = BackupService::create_backup(
        &cand_conn,
        &cand_paths,
        BackupCreateRequest {
            destination_path: None,
            backup_type: Some(BackupType::Manual),
            allow_overwrite: Some(false),
        },
        None::<fn(BackupProgressEvent)>,
    )
    .unwrap();

    // 2. Setup live database with current working note
    let mut live_conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut live_conn).unwrap();
    let live_note = NoteRepository::create(
        &live_conn,
        CreateNoteDto {
            title: Some("Live Working Note Must Survive".to_string()),
            content: Some("Live Content".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            ..Default::default()
        },
    )
    .unwrap();

    // 3. Register cancellation for op_id before restore runs
    let op_id = format!("op-cancel-test-{}", Uuid::new_v4());
    RestoreService::request_cancellation(&op_id);

    let mut events: Vec<BackupProgressEvent> = Vec::new();
    let res = RestoreService::execute_restore(
        &mut live_conn,
        &paths,
        BackupRestoreRequest {
            file_path: cand_backup.file_path.clone(),
            operation_id: Some(op_id.clone()),
        },
        Some(|evt| events.push(evt)),
    );

    // 4. Invariants check
    assert!(res.is_err(), "Restore must fail with cancellation error");
    match res.err().unwrap() {
        BackupError::Cancelled => {}
        other => panic!("Expected BackupError::Cancelled, got {:?}", other),
    }

    // Live data must remain 100% intact
    let retrieved = NoteRepository::get_by_id(&live_conn, &live_note.id)
        .unwrap()
        .unwrap();
    assert_eq!(retrieved.title, "Live Working Note Must Survive");

    // Staging folders must be completely cleaned up
    let staging_entries = fs::read_dir(&paths.backups_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".restore_staging_")
        })
        .count();
    assert_eq!(
        staging_entries, 0,
        "All staging directories must be purged on cancellation"
    );

    // Final event must report Cancelled and safe live data status
    let last_evt = events.last().expect("Events must have been emitted");
    assert_eq!(last_evt.stage, BackupProgressStage::Cancelled);
    assert!(!last_evt.cancellable);
}

#[test]
fn test_task_21_cancellation_after_checkpoint_preserves_checkpoint_and_locks_activation() {
    let temp_dir =
        std::env::temp_dir().join(format!("pn_test_rest_cancel_chk_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().unwrap();

    // 1. Create a candidate backup archive
    let cand_temp = std::env::temp_dir().join(format!("pn_cand_chk_{}", Uuid::new_v4()));
    let cand_paths = StoragePaths::from_root(cand_temp.clone());
    cand_paths.ensure_directories().unwrap();
    let mut cand_conn = init_connection(&cand_paths.database_file).unwrap();
    run_migrations(&mut cand_conn).unwrap();
    NoteRepository::create(
        &cand_conn,
        CreateNoteDto {
            title: Some("Candidate Note".to_string()),
            content: Some("Candidate Content".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            ..Default::default()
        },
    )
    .unwrap();
    let cand_backup = BackupService::create_backup(
        &cand_conn,
        &cand_paths,
        BackupCreateRequest {
            destination_path: None,
            backup_type: Some(BackupType::Manual),
            allow_overwrite: Some(false),
        },
        None::<fn(BackupProgressEvent)>,
    )
    .unwrap();

    // 2. Setup live database with current working note
    let mut live_conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut live_conn).unwrap();
    let live_note = NoteRepository::create(
        &live_conn,
        CreateNoteDto {
            title: Some("Live Note Before Checkpoint".to_string()),
            content: Some("Content Before Checkpoint".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            ..Default::default()
        },
    )
    .unwrap();

    let op_id = format!("op-chk-cancel-{}", Uuid::new_v4());
    let op_id_clone = op_id.clone();

    let mut events: Vec<BackupProgressEvent> = Vec::new();
    // Request cancellation when CreatingCheckpoint stage is emitted
    let res = RestoreService::execute_restore(
        &mut live_conn,
        &paths,
        BackupRestoreRequest {
            file_path: cand_backup.file_path.clone(),
            operation_id: Some(op_id.clone()),
        },
        Some(|evt: BackupProgressEvent| {
            if evt.stage == BackupProgressStage::CreatingCheckpoint {
                RestoreService::request_cancellation(&op_id_clone);
            }
            events.push(evt);
        }),
    );

    assert!(res.is_err());
    match res.err().unwrap() {
        BackupError::Cancelled => {}
        other => panic!("Expected BackupError::Cancelled, got {:?}", other),
    }

    // Live data must remain 100% intact
    let retrieved = NoteRepository::get_by_id(&live_conn, &live_note.id)
        .unwrap()
        .unwrap();
    assert_eq!(retrieved.title, "Live Note Before Checkpoint");

    // The pre-restore recovery checkpoint must be safely preserved!
    let checkpoints = RestoreService::list_recovery_checkpoints(&paths).unwrap();
    assert_eq!(
        checkpoints.len(),
        1,
        "Pre-restore checkpoint created before cancellation must be preserved"
    );

    // Checkpoint file must exist on disk and be verified
    assert!(Path::new(&checkpoints[0].file_path).exists());
    assert!(checkpoints[0].is_verified);

    // Events emitted during preparation must have had cancellable: true
    let prep_events: Vec<_> = events
        .iter()
        .filter(|e| {
            e.stage == BackupProgressStage::Starting
                || e.stage == BackupProgressStage::ValidatingBackup
                || e.stage == BackupProgressStage::PreparingStagingData
                || e.stage == BackupProgressStage::CheckingDatabaseIntegrity
                || e.stage == BackupProgressStage::CreatingCheckpoint
        })
        .collect();
    assert!(!prep_events.is_empty());
    for e in prep_events {
        assert!(
            e.cancellable,
            "Preparation stage {:?} must be marked cancellable",
            e.stage
        );
    }

    // Cancellation event must confirm checkpoint preservation in message
    let cancel_event = events
        .iter()
        .find(|e| e.stage == BackupProgressStage::Cancelled)
        .unwrap();
    assert!(cancel_event
        .message
        .contains("checkpoint was safely preserved"));
}
