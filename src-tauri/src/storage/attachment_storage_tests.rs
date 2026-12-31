use super::*;

fn setup_test_storage() -> (AttachmentStorage, PathBuf) {
    let temp_dir = std::env::temp_dir().join(format!("pn_att_store_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(temp_dir.clone());
    paths.ensure_directories().expect("Ensure directories");
    let storage = AttachmentStorage::new(paths);
    (storage, temp_dir)
}

#[test]
fn test_extension_sanitization_and_mime_detection() {
    assert_eq!(sanitize_extension("document.pdf"), Some("pdf".to_string()));
    assert_eq!(sanitize_extension("image.PNG"), Some("png".to_string()));
    assert_eq!(sanitize_extension("archive.tar.gz"), Some("gz".to_string()));
    assert_eq!(sanitize_extension("no_extension"), None);
    assert_eq!(sanitize_extension("trailing_dot."), None);
    assert_eq!(sanitize_extension("invalid_symbols.p@f"), None);
    assert_eq!(sanitize_extension("too_long.verylongextension123"), None);
    assert_eq!(sanitize_extension("space in.e xt"), None);

    assert_eq!(
        detect_mime_type("report.pdf"),
        Some("application/pdf".to_string())
    );
    assert_eq!(
        detect_mime_type("photo.jpg"),
        Some("image/jpeg".to_string())
    );
    assert_eq!(
        detect_mime_type("notes.md"),
        Some("text/markdown".to_string())
    );
    assert_eq!(
        detect_mime_type("binary.xyz123"),
        Some("application/octet-stream".to_string())
    );
    assert_eq!(detect_mime_type("unknown"), None);
}

#[test]
fn test_store_file_atomic_copy_and_verification() {
    let (storage, temp_dir) = setup_test_storage();
    let note_id = Uuid::new_v4().to_string();

    // Create a dummy source file
    let src_path = temp_dir.join("sample_contract.pdf");
    let sample_data = b"Personal Notepad Attachment Test Content \xf0\x9f\x9a\x80";
    fs::write(&src_path, sample_data).expect("Write source file");

    // Store file
    let stored = storage
        .store_file(&note_id, &src_path)
        .expect("Store file should succeed");

    assert_eq!(stored.file_size, sample_data.len() as u64);
    assert_eq!(stored.original_name, "sample_contract.pdf");
    assert_eq!(stored.mime_type, Some("application/pdf".to_string()));
    assert!(stored.stored_name.ends_with(".pdf"));
    assert!(stored.relative_path.starts_with(&note_id));

    // Verify stored file exists in managed storage
    assert!(storage.file_exists(&stored.relative_path));

    let meta = storage
        .get_metadata(&stored.relative_path)
        .expect("Get metadata");
    assert_eq!(meta.len(), sample_data.len() as u64);

    // Verify stored content matches byte-for-byte
    let resolved = storage
        .resolve_safe_path(&stored.relative_path)
        .expect("Resolve safe path");
    let read_back = fs::read(resolved).expect("Read stored file");
    assert_eq!(read_back, sample_data);

    // Clean up stored file
    storage
        .remove_file(&stored.relative_path)
        .expect("Remove file should succeed");
    assert!(!storage.file_exists(&stored.relative_path));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_duplicate_original_filename_isolation() {
    let (storage, temp_dir) = setup_test_storage();
    let note_id = Uuid::new_v4().to_string();

    let src_path = temp_dir.join("duplicate.txt");
    fs::write(&src_path, b"Version 1").expect("Write src");

    let stored1 = storage.store_file(&note_id, &src_path).expect("Store 1");

    // Write different content to same source path and store again
    fs::write(&src_path, b"Version 2 - Completely Different").expect("Write src 2");
    let stored2 = storage.store_file(&note_id, &src_path).expect("Store 2");

    // Storage names must be collision-resistant and distinct
    assert_ne!(stored1.stored_name, stored2.stored_name);
    assert_ne!(stored1.relative_path, stored2.relative_path);

    // Both files must co-exist peacefully in managed storage
    assert!(storage.file_exists(&stored1.relative_path));
    assert!(storage.file_exists(&stored2.relative_path));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_oversized_file_rejection() {
    let (temp_storage, temp_dir) = setup_test_storage();
    // Storage with 1 KiB max limit
    let storage = AttachmentStorage::with_max_size(temp_storage.paths, 1024);
    let note_id = Uuid::new_v4().to_string();

    let src_path = temp_dir.join("large_data.bin");
    let large_bytes = vec![0u8; 2048]; // 2 KiB
    fs::write(&src_path, &large_bytes).expect("Write large src");

    let res = storage.store_file(&note_id, &src_path);
    match res {
        Err(AttachmentError::FileTooLarge {
            size_bytes,
            max_bytes,
        }) => {
            assert_eq!(size_bytes, 2048);
            assert_eq!(max_bytes, 1024);
        }
        other => panic!("Expected FileTooLarge, got: {:?}", other),
    }

    // Verify no leftover partial files in note directory
    let note_dir = storage.get_note_dir(&note_id).expect("Get note dir");
    let count = fs::read_dir(note_dir).map(|r| r.count()).unwrap_or(0);
    assert_eq!(count, 0, "No partial or temporary files should remain");

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_path_traversal_rejection() {
    let (storage, temp_dir) = setup_test_storage();

    // Note ID traversal
    assert!(storage.get_note_dir("../../etc").is_err());
    assert!(storage.get_note_dir("").is_err());
    assert!(storage.get_note_dir("folder/sub").is_err());

    // Relative path traversal
    assert!(storage.resolve_safe_path("../../../etc/passwd").is_err());
    assert!(storage.resolve_safe_path("/absolute/path").is_err());
    assert!(storage.resolve_safe_path("").is_err());

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_task_6_validate_source_file_checks() {
    let (storage, temp_dir) = setup_test_storage();

    // 1. Non-existent file rejection
    let non_existent = temp_dir.join("does_not_exist.txt");
    assert!(storage.validate_source_file(&non_existent).is_err());

    // 2. Directory rejection
    let test_sub_dir = temp_dir.join("some_folder");
    fs::create_dir_all(&test_sub_dir).expect("Create dir");
    match storage.validate_source_file(&test_sub_dir) {
        Err(AttachmentError::SourceUnavailable(msg)) => {
            assert!(msg.contains("not a regular file"));
        }
        other => panic!("Expected regular file rejection, got: {:?}", other),
    }

    // 3. Valid regular file
    let valid_file = temp_dir.join("valid_note.txt");
    fs::write(&valid_file, b"Simple text attachment").expect("Write valid");
    let validated = storage
        .validate_source_file(&valid_file)
        .expect("Validate file");
    assert_eq!(validated.original_name, "valid_note.txt");
    assert_eq!(validated.file_size, 22);
    assert_eq!(validated.mime_type, Some("text/plain".to_string()));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_task_6_sanitize_original_filename_unicode_and_controls() {
    // Unicode with Hindi and Emoji preserved
    let unicode_name = "नोट्स और दस्तावेज़ 🚀.pdf";
    assert_eq!(sanitize_original_filename(unicode_name), unicode_name);

    // Control characters stripped
    let control_chars = "evil\0file\r\nname.txt";
    assert_eq!(
        sanitize_original_filename(control_chars),
        "evilfilename.txt"
    );

    // Path stripping
    let path_name = "/some/nested/path/to/my_file.png";
    assert_eq!(sanitize_original_filename(path_name), "my_file.png");

    // Blank/spaces fallback
    assert_eq!(sanitize_original_filename("   "), "attachment");
}

#[test]
fn test_task_6_detect_mime_type_with_magic_bytes() {
    // PDF magic header
    let pdf_header = b"%PDF-1.7\r\n...";
    assert_eq!(
        detect_mime_type_with_magic("unknown_extension", pdf_header),
        Some("application/pdf".to_string())
    );

    // PNG magic header
    let png_header = b"\x89PNG\r\n\x1a\n\x00\x00";
    assert_eq!(
        detect_mime_type_with_magic("file_without_ext", png_header),
        Some("image/png".to_string())
    );

    // JPEG magic header
    let jpeg_header = b"\xFF\xD8\xFF\xE0\x00\x10JFIF";
    assert_eq!(
        detect_mime_type_with_magic("file", jpeg_header),
        Some("image/jpeg".to_string())
    );

    // Extension fallback when magic header is plain
    let plain_bytes = b"Just plain text file";
    assert_eq!(
        detect_mime_type_with_magic("notes.md", plain_bytes),
        Some("text/markdown".to_string())
    );

    // Unknown extension with non-matching header returns None (nullable)
    assert_eq!(
        detect_mime_type_with_magic("custom_binary", plain_bytes),
        None
    );
}

#[test]
fn test_task_22_storage_comprehensive_tests() {
    let (storage, temp_dir) = setup_test_storage();
    let note_id = Uuid::new_v4().to_string();

    // 1. Copy binary content without modification (null bytes, high bytes, exact match)
    let binary_payload: Vec<u8> = (0..=255).cycle().take(4096).collect();
    let bin_src = temp_dir.join("binary_test.dat");
    fs::write(&bin_src, &binary_payload).expect("Write binary test file");

    let stored_bin = storage
        .store_file(&note_id, &bin_src)
        .expect("Store binary file");
    assert_eq!(stored_bin.file_size, binary_payload.len() as u64);

    let read_back_bin = fs::read(
        storage
            .resolve_safe_path(&stored_bin.relative_path)
            .unwrap(),
    )
    .expect("Read stored binary");
    assert_eq!(read_back_bin, binary_payload);

    // 2. Unicode and spaces: original filename with spaces & Hindi & emojis
    let complex_unicode_name = "वार्षिक रिपोर्ट & Strategy 🚀 2026.pdf";
    let unicode_src = temp_dir.join(complex_unicode_name);
    fs::write(&unicode_src, b"%PDF-1.4 sample unicode content").expect("Write unicode src");

    let stored_u1 = storage
        .store_file(&note_id, &unicode_src)
        .expect("Store unicode file 1");
    assert_eq!(stored_u1.original_name, complex_unicode_name);
    assert!(stored_u1.stored_name.ends_with(".pdf"));

    // Store duplicate original name again: must produce distinct storage names
    let stored_u2 = storage
        .store_file(&note_id, &unicode_src)
        .expect("Store unicode file 2");
    assert_eq!(stored_u2.original_name, complex_unicode_name);
    assert_ne!(stored_u1.stored_name, stored_u2.stored_name);
    assert_ne!(stored_u1.relative_path, stored_u2.relative_path);
    assert!(storage.file_exists(&stored_u1.relative_path));
    assert!(storage.file_exists(&stored_u2.relative_path));

    // 3. Unreadable source file permission handling (Unix test)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let unreadable_src = temp_dir.join("unreadable.txt");
        fs::write(&unreadable_src, b"classified").unwrap();
        let mut perms = fs::metadata(&unreadable_src).unwrap().permissions();
        perms.set_mode(0o000);
        let _ = fs::set_permissions(&unreadable_src, perms);

        let res = storage.store_file(&note_id, &unreadable_src);
        // Restore permissions so cleanup works
        let mut restore_perms = fs::metadata(&unreadable_src).unwrap().permissions();
        restore_perms.set_mode(0o644);
        let _ = fs::set_permissions(&unreadable_src, restore_perms);

        match res {
            Err(AttachmentError::PermissionDenied(_)) => {}
            other => panic!("Expected PermissionDenied, got: {other:?}"),
        }
    }

    // 4. Missing source file handling
    let missing_src = temp_dir.join("non_existent_file.png");
    let res_missing = storage.store_file(&note_id, &missing_src);
    match res_missing {
        Err(AttachmentError::SourceUnavailable(_)) => {}
        other => panic!("Expected SourceUnavailable, got: {other:?}"),
    }

    // 5. Clean up partial copies when operation fails
    let small_storage = AttachmentStorage::with_max_size(storage.paths.clone(), 500);
    let oversized_src = temp_dir.join("oversized.bin");
    fs::write(&oversized_src, vec![0u8; 1000]).unwrap();
    let res_over = small_storage.store_file(&note_id, &oversized_src);
    assert!(res_over.is_err());

    // Verify zero temp files remaining in note directory
    let note_dir = storage.get_note_dir(&note_id).unwrap();
    let entries = fs::read_dir(&note_dir).unwrap();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        assert!(
            !name.contains(".tmp."),
            "Temporary file was not cleaned up: {name}"
        );
    }

    // 6. Refuse paths that attempt to escape managed directory
    assert!(storage.resolve_safe_path("../secret.txt").is_err());
    assert!(storage.resolve_safe_path("note/../../etc/shadow").is_err());
    assert!(storage.resolve_safe_path("/absolute/path").is_err());
    assert!(storage.get_note_dir("..").is_err());
    assert!(storage.get_note_dir("../note").is_err());
    assert!(storage.get_note_dir("folder/sub").is_err());

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_task_10_store_file_with_key_and_cleanup() {
    use crate::storage::crypto::SecretBytes;

    let (storage, temp_dir) = setup_test_storage();
    let note_id = Uuid::new_v4().to_string();

    let src_path = temp_dir.join("secret_attachment.txt");
    let secret_data = b"TOP_SECRET_ATTACHMENT_CONTENT_2026";
    fs::write(&src_path, secret_data).unwrap();

    let dek = SecretBytes::new(vec![0x55; 32]);

    // 1. Store encrypted file
    let stored = storage
        .store_file_with_key(&note_id, &src_path, Some(&dek))
        .expect("store_file_with_key should succeed");

    assert_eq!(stored.file_size, secret_data.len() as u64);
    assert_eq!(stored.original_name, "secret_attachment.txt");

    let stored_abs = storage.resolve_safe_path(&stored.relative_path).unwrap();
    assert!(stored_abs.exists());

    // 2. Inspect raw file envelope
    let disk_bytes = fs::read(&stored_abs).unwrap();
    assert!(crate::storage::crypto::is_v2_encrypted_file_header(
        &disk_bytes
    ));
    assert_eq!(
        disk_bytes.len() as u64,
        crate::storage::crypto::expected_v2_encrypted_file_size(secret_data.len() as u64)
    );

    // Verify plaintext is not leaked anywhere in the file
    let contains_plaintext = disk_bytes
        .windows(secret_data.len())
        .any(|w| w == secret_data);
    assert!(
        !contains_plaintext,
        "Raw stored file must NOT contain plaintext bytes!"
    );

    // 3. is_encrypted_file
    assert!(AttachmentStorage::is_encrypted_file(&stored_abs));

    // 4. Decrypt manually with matching AAD and verify contents
    let aad = format!("attachments:{}:{}", note_id, stored.stored_name);
    let decrypted =
        crate::storage::crypto::cipher::decrypt_file_to_vec(&stored_abs, &dek, aad.as_bytes())
            .unwrap();
    assert_eq!(decrypted, secret_data);

    // Decrypt with tampered AAD must fail
    let bad_aad = format!("attachments:wrong_note:{}", stored.stored_name);
    assert!(crate::storage::crypto::cipher::decrypt_file_to_vec(
        &stored_abs,
        &dek,
        bad_aad.as_bytes()
    )
    .is_err());

    // 5. Store unencrypted file and verify is_encrypted_file returns false
    let unenc_src = temp_dir.join("public.txt");
    fs::write(&unenc_src, b"public data").unwrap();
    let unenc_stored = storage
        .store_file_with_key(&note_id, &unenc_src, None)
        .expect("unencrypted store should succeed");
    let unenc_abs = storage
        .resolve_safe_path(&unenc_stored.relative_path)
        .unwrap();
    assert!(!AttachmentStorage::is_encrypted_file(&unenc_abs));

    // 6. Test cleanup_decrypted_attachments
    let dec_dir = storage.decrypted_attachments_dir();
    fs::create_dir_all(&dec_dir).unwrap();
    let dummy_dec = dec_dir.join("temp_decrypted_file.txt");
    fs::write(&dummy_dec, b"decrypted content").unwrap();
    assert!(dummy_dec.exists());

    storage.cleanup_decrypted_attachments().unwrap();
    assert!(
        !dummy_dec.exists(),
        "Decrypted temp file should be removed by cleanup_decrypted_attachments"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}
