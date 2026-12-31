use super::*;
use crate::storage::database::init_connection;
use crate::storage::migrations::run_migrations;
use crate::storage::models::CreateNoteDto;
use crate::storage::paths::StoragePaths;
use crate::storage::repositories::NoteRepository;
use std::fs;
use uuid::Uuid;

fn setup_test_env() -> (
    Connection,
    AttachmentStorage,
    PathBuf,
    tempfile_guard::TempDirGuard,
) {
    let unique = Uuid::new_v4();
    let base_dir = std::env::temp_dir().join(format!("pn_test_att_svc_{unique}"));
    let paths = StoragePaths::from_root(base_dir.clone());
    paths.ensure_directories().unwrap();

    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();

    let sources_dir = base_dir.join("sources");
    fs::create_dir_all(&sources_dir).unwrap();

    let storage = AttachmentStorage::new(paths);
    let guard = tempfile_guard::TempDirGuard(base_dir);

    (conn, storage, sources_dir, guard)
}

mod tempfile_guard {
    use std::path::PathBuf;
    pub struct TempDirGuard(pub PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn test_add_attachment_success_lifecycle() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Service Attachment Note".to_string()),
            ..Default::default()
        },
    )
    .expect("Create note");

    // Create a temporary source file
    let src_file = sources_dir.join("sample_report.pdf");
    let sample_bytes = b"%PDF-1.4 sample content for personal notepad";
    fs::write(&src_file, sample_bytes).expect("Write source file");

    // 1. Add attachment
    let attachment = AttachmentService::add_attachment(&conn, &storage, &note.id, &src_file)
        .expect("Add attachment should succeed");

    assert_eq!(attachment.note_id, note.id);
    assert_eq!(attachment.file_name, "sample_report.pdf");
    assert_eq!(attachment.file_size, sample_bytes.len() as i64);
    assert_eq!(attachment.mime_type, Some("application/pdf".to_string()));
    assert!(attachment.is_valid());

    // Verify file exists on disk
    assert!(storage.file_exists(&attachment.relative_path));

    // 2. List attachments
    let list = AttachmentService::list_attachments(&conn, &note.id).expect("List attachments");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, attachment.id);

    // 3. Get attachment by ID
    let fetched =
        AttachmentService::get_attachment(&conn, &attachment.id).expect("Get attachment");
    assert_eq!(fetched.id, attachment.id);
    assert_eq!(fetched.file_name, "sample_report.pdf");

    // 4. Get path for open
    let open_path = AttachmentService::get_attachment_for_open(&conn, &storage, &attachment.id)
        .expect("Get path for open");
    assert!(open_path.exists());
    let content = fs::read(&open_path).expect("Read stored attachment");
    assert_eq!(content, sample_bytes);

    // 5. Remove attachment
    AttachmentService::remove_attachment(&conn, &storage, &attachment.id)
        .expect("Remove attachment");

    // Verify DB record is gone
    let list_after = AttachmentService::list_attachments(&conn, &note.id).unwrap();
    assert_eq!(list_after.len(), 0);

    // Verify file is gone from storage
    assert!(!storage.file_exists(&attachment.relative_path));
}

// Smallest valid 1x1 PNG
const TINY_PNG: [u8; 67] = [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
    0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
    0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
    0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
    0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[test]
fn test_detect_image_mime_uses_content_not_extension() {
    assert_eq!(detect_image_mime(&TINY_PNG), Some("image/png"));
    assert_eq!(
        detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00]),
        Some("image/jpeg")
    );
    assert_eq!(detect_image_mime(b"GIF89a\x01\x00"), Some("image/gif"));
    assert_eq!(
        detect_image_mime(b"RIFF\x00\x00\x00\x00WEBPVP8 "),
        Some("image/webp")
    );
    assert_eq!(
        detect_image_mime(
            b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>"
        ),
        Some("image/svg+xml")
    );
    assert_eq!(
        detect_image_mime(b"<svg width=\"1\"></svg>"),
        Some("image/svg+xml")
    );
    // Not images, even if a caller names them like images.
    assert_eq!(detect_image_mime(b"%PDF-1.4"), None);
    assert_eq!(detect_image_mime(b"MZ\x90\x00 executable"), None);
    assert_eq!(detect_image_mime(b"<html><svg></svg></html>"), None);
    assert_eq!(detect_image_mime(b""), None);
}

#[test]
fn test_read_image_attachment_bytes_plaintext_roundtrip() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();
    let note = NoteRepository::create(&conn, CreateNoteDto::default()).expect("Create note");

    let src_file = sources_dir.join("pic.png");
    fs::write(&src_file, TINY_PNG).unwrap();
    let attachment =
        AttachmentService::add_attachment(&conn, &storage, &note.id, &src_file).unwrap();

    let bytes = AttachmentService::read_image_attachment_bytes_with_key(
        &conn,
        &storage,
        &attachment.id,
        None,
        1024 * 1024,
    )
    .expect("image bytes");
    assert_eq!(bytes, TINY_PNG);
}

#[test]
fn test_read_image_attachment_bytes_rejects_non_images_even_with_image_name() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();
    let note = NoteRepository::create(&conn, CreateNoteDto::default()).expect("Create note");

    // Text pretending to be a PNG
    let src_file = sources_dir.join("fake.png");
    fs::write(&src_file, b"just some text, not an image").unwrap();
    let attachment =
        AttachmentService::add_attachment(&conn, &storage, &note.id, &src_file).unwrap();

    let err = AttachmentService::read_image_attachment_bytes_with_key(
        &conn,
        &storage,
        &attachment.id,
        None,
        1024 * 1024,
    )
    .expect_err("non-image must be refused");
    assert!(matches!(err, AttachmentError::InvalidRequest(_)), "{err:?}");
}

#[test]
fn test_read_image_attachment_bytes_enforces_size_limit_and_unknown_id() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();
    let note = NoteRepository::create(&conn, CreateNoteDto::default()).expect("Create note");

    let src_file = sources_dir.join("pic.png");
    fs::write(&src_file, TINY_PNG).unwrap();
    let attachment =
        AttachmentService::add_attachment(&conn, &storage, &note.id, &src_file).unwrap();

    let too_big = AttachmentService::read_image_attachment_bytes_with_key(
        &conn,
        &storage,
        &attachment.id,
        None,
        10,
    )
    .expect_err("size limit");
    assert!(
        matches!(too_big, AttachmentError::FileTooLarge { .. }),
        "{too_big:?}"
    );

    let missing = AttachmentService::read_image_attachment_bytes_with_key(
        &conn,
        &storage,
        "does-not-exist",
        None,
        1024,
    )
    .expect_err("unknown id");
    assert!(
        matches!(missing, AttachmentError::AttachmentNotFound(_)),
        "{missing:?}"
    );

    let empty = AttachmentService::read_image_attachment_bytes_with_key(
        &conn, &storage, "  ", None, 1024,
    )
    .expect_err("blank id");
    assert!(
        matches!(empty, AttachmentError::InvalidRequest(_)),
        "{empty:?}"
    );
}

#[test]
fn test_read_image_attachment_bytes_encrypted_is_decrypted_in_memory_only() {
    use crate::storage::crypto::generate_dek;

    let (conn, storage, sources_dir, _guard) = setup_test_env();
    let note = NoteRepository::create(&conn, CreateNoteDto::default()).expect("Create note");
    let dek = generate_dek();

    let src_file = sources_dir.join("secret.png");
    fs::write(&src_file, TINY_PNG).unwrap();
    let attachment = AttachmentService::add_attachment_with_key(
        &conn,
        &storage,
        &note.id,
        &src_file,
        Some(&dek),
    )
    .unwrap();

    // On disk the file is encrypted (does not start with the PNG signature).
    let on_disk = fs::read(
        storage
            .resolve_safe_path(&attachment.relative_path)
            .unwrap(),
    )
    .unwrap();
    assert!(!on_disk.starts_with(&[0x89, b'P', b'N', b'G']));

    let decrypted_dir = storage.decrypted_attachments_dir();
    let before = fs::read_dir(&decrypted_dir).map(|d| d.count()).unwrap_or(0);

    let bytes = AttachmentService::read_image_attachment_bytes_with_key(
        &conn,
        &storage,
        &attachment.id,
        Some(&dek),
        1024 * 1024,
    )
    .expect("decrypted image bytes");
    assert_eq!(bytes, TINY_PNG);

    // No plaintext temp file was written for the preview.
    let after = fs::read_dir(&decrypted_dir).map(|d| d.count()).unwrap_or(0);
    assert_eq!(
        before, after,
        "preview must not create plaintext temp files"
    );

    // Without the key the encrypted image can't be read.
    let locked = AttachmentService::read_image_attachment_bytes_with_key(
        &conn,
        &storage,
        &attachment.id,
        None,
        1024 * 1024,
    );
    assert!(locked.is_err());
}

#[test]
fn test_add_attachment_note_validations() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();

    let src_file = sources_dir.join("test.txt");
    fs::write(&src_file, b"content").unwrap();

    // 1. Nonexistent note
    let err = AttachmentService::add_attachment(&conn, &storage, "nonexistent-id", &src_file)
        .unwrap_err();
    match err {
        AttachmentError::NoteNotFound(_) => {}
        other => panic!("Expected NoteNotFound, got: {other:?}"),
    }

    // 2. Soft-deleted note
    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Deleted Note".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    NoteRepository::delete(&conn, &note.id, true).unwrap();

    let err_del =
        AttachmentService::add_attachment(&conn, &storage, &note.id, &src_file).unwrap_err();
    match err_del {
        AttachmentError::InvalidRequest(msg) => {
            assert!(msg.contains("deleted note"));
        }
        other => panic!("Expected InvalidRequest, got: {other:?}"),
    }
}

#[test]
fn test_add_attachment_source_file_missing_does_not_create_db_record() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Active Note".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    let missing_file = sources_dir.join("missing.png");

    let err = AttachmentService::add_attachment(&conn, &storage, &note.id, &missing_file)
        .unwrap_err();

    match err {
        AttachmentError::SourceUnavailable(_) => {}
        other => panic!("Expected SourceUnavailable, got: {other:?}"),
    }

    // DB should have 0 attachments
    let list = AttachmentService::list_attachments(&conn, &note.id).unwrap();
    assert_eq!(list.len(), 0);
}

#[test]
fn test_add_attachment_rollback_on_db_error() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Rollback Note".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    let src_file = sources_dir.join("test_rollback.txt");
    fs::write(&src_file, b"rollback file bytes").unwrap();

    // We simulate a database failure by dropping the `attachments` table
    conn.execute("DROP TABLE attachments", []).unwrap();

    let result = AttachmentService::add_attachment(&conn, &storage, &note.id, &src_file);
    assert!(result.is_err());

    // Crucial verification: Check that NO orphaned file remains in the note directory
    let note_dir = storage.get_note_dir(&note.id).unwrap();
    let entries: Vec<_> = fs::read_dir(&note_dir)
        .map(|rd| rd.filter_map(|e| e.ok()).collect())
        .unwrap_or_default();

    assert_eq!(
        entries.len(),
        0,
        "Expected 0 files in note dir after rollback, but found: {:?}",
        entries.iter().map(|e| e.file_name()).collect::<Vec<_>>()
    );
}

#[test]
fn test_remove_attachment_when_file_already_missing() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Missing File Note".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    let src_file = sources_dir.join("manual_delete.txt");
    fs::write(&src_file, b"content to delete manually").unwrap();

    let att = AttachmentService::add_attachment(&conn, &storage, &note.id, &src_file).unwrap();

    // Manually delete the managed file from disk
    let full_path = storage.resolve_safe_path(&att.relative_path).unwrap();
    fs::remove_file(&full_path).unwrap();

    // Removing attachment should still succeed in cleaning up the database record
    let res = AttachmentService::remove_attachment(&conn, &storage, &att.id);
    assert!(res.is_ok());

    // Verify DB record is deleted
    let list = AttachmentService::list_attachments(&conn, &note.id).unwrap();
    assert_eq!(list.len(), 0);
}

#[test]
fn test_get_attachment_for_open_fails_when_file_missing_on_disk() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Missing Disk Note".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    let src_file = sources_dir.join("will_disappear.txt");
    fs::write(&src_file, b"will disappear").unwrap();

    let att = AttachmentService::add_attachment(&conn, &storage, &note.id, &src_file).unwrap();

    // Remove disk file
    let full_path = storage.resolve_safe_path(&att.relative_path).unwrap();
    fs::remove_file(&full_path).unwrap();

    let res = AttachmentService::get_attachment_for_open(&conn, &storage, &att.id);
    match res {
        Err(AttachmentError::ManagedFileMissing(_)) => {}
        other => panic!("Expected ManagedFileMissing, got: {other:?}"),
    }
}

#[test]
fn test_task_21_service_consistency_checks_and_temp_cleanup() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Consistency Note".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    // 1. Initially empty => consistent
    let initial_report =
        AttachmentService::check_consistency(&conn, &storage).expect("Initial check");
    assert!(initial_report.is_consistent);
    assert_eq!(initial_report.total_attachments_checked, 0);
    assert_eq!(initial_report.total_disk_files_checked, 0);

    // 2. Add a valid attachment
    let src_file = sources_dir.join("valid.txt");
    fs::write(&src_file, b"valid contents").unwrap();
    let att1 = AttachmentService::add_attachment(&conn, &storage, &note.id, &src_file).unwrap();

    let report1 = AttachmentService::check_consistency(&conn, &storage).unwrap();
    assert!(report1.is_consistent);
    assert_eq!(report1.total_attachments_checked, 1);
    assert_eq!(report1.total_disk_files_checked, 1);

    // 3. Add an unreferenced file in note dir
    let note_dir = storage.get_note_dir(&note.id).unwrap();
    let unref_path = note_dir.join("orphan_unref.bin");
    fs::write(&unref_path, b"unreferenced").unwrap();

    let report_unref = AttachmentService::check_consistency(&conn, &storage).unwrap();
    assert!(!report_unref.is_consistent);
    assert_eq!(report_unref.unreferenced_managed_files.len(), 1);
    assert!(report_unref.unreferenced_managed_files[0].contains("orphan_unref.bin"));

    // Clean up orphan file
    fs::remove_file(&unref_path).unwrap();

    // 4. Create an abandoned temp file in note dir
    let temp_path = note_dir.join("in_progress.txt.tmp.12345");
    fs::write(&temp_path, b"staging bytes").unwrap();

    let report_temp = AttachmentService::check_consistency(&conn, &storage).unwrap();
    assert!(!report_temp.is_consistent);
    assert_eq!(report_temp.abandoned_temp_files.len(), 1);
    assert!(report_temp.abandoned_temp_files[0].contains(".tmp.12345"));

    // Cleanup abandoned temp files with 0 age threshold
    let cleaned = AttachmentService::cleanup_abandoned_temp_files(&storage, 0).unwrap();
    assert_eq!(cleaned, 1);
    assert!(!temp_path.exists());

    // 5. Simulate a size mismatch (modify disk file size)
    let disk_att1 = storage.resolve_safe_path(&att1.relative_path).unwrap();
    fs::write(&disk_att1, b"tampered longer contents").unwrap();

    let report_mismatch = AttachmentService::check_consistency(&conn, &storage).unwrap();
    assert!(!report_mismatch.is_consistent);
    assert_eq!(report_mismatch.size_mismatches.len(), 1);
    assert_eq!(report_mismatch.size_mismatches[0].attachment_id, att1.id);
    assert_eq!(
        report_mismatch.size_mismatches[0].recorded_size,
        b"valid contents".len() as i64
    );
    assert_eq!(
        report_mismatch.size_mismatches[0].actual_size,
        b"tampered longer contents".len() as u64
    );

    // 6. Simulate missing disk file
    fs::remove_file(&disk_att1).unwrap();
    let report_missing = AttachmentService::check_consistency(&conn, &storage).unwrap();
    assert!(!report_missing.is_consistent);
    assert_eq!(report_missing.missing_managed_files.len(), 1);
    assert_eq!(
        report_missing.missing_managed_files[0].attachment_id,
        att1.id
    );
}

#[test]
fn test_task_22_service_and_security_tests() {
    let (conn, storage, sources_dir, _guard) = setup_test_env();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Service Security Note".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    // 1. Add valid initial attachment
    let valid_src = sources_dir.join("initial_safe.pdf");
    fs::write(&valid_src, b"%PDF-1.4 initial attachment").unwrap();
    let att1 = AttachmentService::add_attachment(&conn, &storage, &note.id, &valid_src)
        .expect("Add att1");

    // 2. Failed operation on another attachment does not affect or delete att1
    let invalid_src = sources_dir.join("non_existent_fail.txt");
    let failed_res = AttachmentService::add_attachment(&conn, &storage, &note.id, &invalid_src);
    assert!(failed_res.is_err());

    // att1 remains intact both in DB and on disk
    let list_after_fail = AttachmentService::list_attachments(&conn, &note.id).unwrap();
    assert_eq!(list_after_fail.len(), 1);
    assert_eq!(list_after_fail[0].id, att1.id);
    assert!(storage.file_exists(&att1.relative_path));

    // 3. Security: SQL injection strings in note_id and filenames
    let sql_injection_strings = [
        "'; DROP TABLE attachments; --",
        "' OR '1'='1",
        "1 UNION SELECT * FROM notes --",
        "\" OR \"\"=\"",
    ];

    for payload in sql_injection_strings {
        let malicious_src = sources_dir.join(format!("{payload}.txt"));
        fs::write(&malicious_src, b"safe payload").unwrap();

        // Attaching to malicious note_id fails safely with NoteNotFound or InvalidRequest
        let res_malicious_note =
            AttachmentService::add_attachment(&conn, &storage, payload, &malicious_src);
        assert!(res_malicious_note.is_err());

        // Attaching file with SQL injection in filename to valid note is sanitized safely
        let att_sanitized =
            AttachmentService::add_attachment(&conn, &storage, &note.id, &malicious_src)
                .expect("Sanitized attachment should succeed");
        assert!(!att_sanitized.id.is_empty());
        assert!(storage.file_exists(&att_sanitized.relative_path));

        // Clean up sanitized attachment
        AttachmentService::remove_attachment(&conn, &storage, &att_sanitized.id).unwrap();
    }

    // Table must still exist and att1 still intact
    let count_after_sql = AttachmentRepository::count_by_note_id(&conn, &note.id).unwrap();
    assert_eq!(count_after_sql, 1);

    // 4. Security: Path traversal in note_id or relative path rejected
    let traversal_note_ids = ["../etc", "../../root", "/tmp", "sub/folder"];
    for bad_id in traversal_note_ids {
        let res_traversal =
            AttachmentService::add_attachment(&conn, &storage, bad_id, &valid_src);
        assert!(res_traversal.is_err());
    }

    // 5. Open attachment validation
    let open_valid =
        AttachmentService::get_attachment_for_open(&conn, &storage, &att1.id).unwrap();
    assert!(open_valid.exists());

    // Opening nonexistent ID fails with AttachmentNotFound
    let open_missing_id =
        AttachmentService::get_attachment_for_open(&conn, &storage, "nonexistent-id");
    match open_missing_id {
        Err(AttachmentError::AttachmentNotFound(_)) => {}
        other => panic!("Expected AttachmentNotFound, got: {other:?}"),
    }
}

#[test]
fn test_task_10_attachment_encryption_lifecycle_and_security() {
    use crate::storage::crypto::SecretBytes;

    let (conn, storage, sources_dir, _guard) = setup_test_env();

    let note = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Secure Note for Attachments".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    let src_file = sources_dir.join("financial_statement.pdf");
    let plaintext_payload = b"%PDF-1.4 Confidentially encrypted financial payload for Q3 2026!";
    fs::write(&src_file, plaintext_payload).unwrap();

    let dek = SecretBytes::new(vec![0x7A; 32]);

    // 1. Add attachment with DEK
    let attachment = AttachmentService::add_attachment_with_key(
        &conn,
        &storage,
        &note.id,
        &src_file,
        Some(&dek),
    )
    .expect("Encrypted attachment creation should succeed");

    assert_eq!(attachment.file_name, "financial_statement.pdf");
    assert_eq!(attachment.file_size, plaintext_payload.len() as i64);
    assert_eq!(attachment.mime_type, Some("application/pdf".to_string()));

    // 2. Verify SQLite encryption at rest
    let raw_db_filename: String = conn
        .query_row(
            "SELECT file_name FROM attachments WHERE id = ?",
            [&attachment.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        raw_db_filename.starts_with("ENC$v1$"),
        "SQLite file_name column MUST be encrypted with ENC$v1$, but got: {raw_db_filename}"
    );
    assert!(
        !raw_db_filename.contains("financial_statement.pdf"),
        "SQLite file_name column MUST NOT leak plaintext filename!"
    );

    // 3. Verify disk file encryption at rest
    let stored_path = storage
        .resolve_safe_path(&attachment.relative_path)
        .unwrap();
    assert!(stored_path.exists());
    let disk_bytes = fs::read(&stored_path).unwrap();

    assert!(crate::storage::crypto::is_v2_encrypted_file_header(
        &disk_bytes
    ));
    assert_eq!(
        disk_bytes.len() as u64,
        crate::storage::crypto::expected_v2_encrypted_file_size(plaintext_payload.len() as u64)
    );
    assert!(!disk_bytes
        .windows(plaintext_payload.len())
        .any(|w| w == plaintext_payload));
    assert!(AttachmentStorage::is_encrypted_file(&stored_path));

    // 4. Listing attachments
    // With DEK
    let list_unlocked =
        AttachmentService::list_attachments_with_key(&conn, &note.id, Some(&dek)).unwrap();
    assert_eq!(list_unlocked.len(), 1);
    assert_eq!(list_unlocked[0].file_name, "financial_statement.pdf");

    // Without DEK (locked) - must reject with locked error
    let list_locked_err =
        AttachmentService::list_attachments_with_key(&conn, &note.id, None).unwrap_err();
    match list_locked_err {
        AttachmentError::FileOperationFailed(msg) => {
            assert!(
                msg.contains("locked"),
                "Expected locked error message, got: {msg}"
            );
        }
        other => panic!("Expected locked error, got: {other:?}"),
    }

    // 5. Opening attachment when locked vs unlocked
    // Locked
    let locked_res = AttachmentService::get_attachment_for_open_with_key(
        &conn,
        &storage,
        &attachment.id,
        None,
    );
    let locked_err = locked_res.unwrap_err();
    let err_msg = format!("{locked_err:?}");
    assert!(
        err_msg.contains("locked"),
        "Expected locked error message, got: {err_msg}"
    );

    // Unlocked
    let opened_path = AttachmentService::get_attachment_for_open_with_key(
        &conn,
        &storage,
        &attachment.id,
        Some(&dek),
    )
    .expect("Unlocked get_attachment_for_open should succeed");

    assert!(opened_path.exists());
    assert!(opened_path.starts_with(storage.decrypted_attachments_dir()));
    let opened_bytes = fs::read(&opened_path).unwrap();
    assert_eq!(opened_bytes, plaintext_payload);

    // 6. Tamper detection on disk
    let mut tampered_bytes = disk_bytes.clone();
    tampered_bytes[15] ^= 0xFF; // Flip bit in ciphertext
    fs::write(&stored_path, &tampered_bytes).unwrap();

    let tamper_res = AttachmentService::get_attachment_for_open_with_key(
        &conn,
        &storage,
        &attachment.id,
        Some(&dek),
    );
    assert!(
        tamper_res.is_err(),
        "Tampered ciphertext must fail tag validation!"
    );
    // Restore original valid ciphertext
    fs::write(&stored_path, &disk_bytes).unwrap();

    // 7. AAD Splicing Defense (Note context binding)
    let note2 = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Victim Note".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    // Tamper note_id in DB to point to note2
    conn.execute(
        "UPDATE attachments SET note_id = ? WHERE id = ?",
        [&note2.id, &attachment.id],
    )
    .unwrap();

    let splice_res = AttachmentService::get_attachment_for_open_with_key(
        &conn,
        &storage,
        &attachment.id,
        Some(&dek),
    );
    assert!(
        splice_res.is_err(),
        "Splicing attachment to a different note must fail AAD validation!"
    );
    // Restore note_id
    conn.execute(
        "UPDATE attachments SET note_id = ? WHERE id = ?",
        [&note.id, &attachment.id],
    )
    .unwrap();

    // 8. Consistency check tolerates encrypted file size
    let report = AttachmentService::check_consistency(&conn, &storage).unwrap();
    assert!(
        report.is_consistent,
        "Check consistency should pass for encrypted attachments (report: {report:?})"
    );

    // 9. Cleanup temporary decrypted attachments
    assert!(opened_path.exists());
    storage.cleanup_decrypted_attachments().unwrap();
    assert!(
        !opened_path.exists(),
        "Decrypted temp file should be deleted after cleanup"
    );
}
