use super::*;

#[test]
fn test_attachment_model_validation_and_serialization() {
    let att = Attachment {
        id: "att-123".to_string(),
        note_id: "note-456".to_string(),
        file_name: "Project Document.pdf".to_string(),
        relative_path: "note-456/uuid.pdf".to_string(),
        mime_type: Some("application/pdf".to_string()),
        file_size: 1048576,
        created_at: "2026-10-08T12:00:00Z".to_string(),
        modified_at: "2026-10-08T12:00:00Z".to_string(),
    };

    assert!(att.is_valid());

    // Test JSON serialization & deserialization round-trip
    let json = serde_json::to_string(&att).expect("Serialize attachment");
    assert!(json.contains("\"file_name\":\"Project Document.pdf\""));
    assert!(json.contains("\"mime_type\":\"application/pdf\""));
    assert!(json.contains("\"file_size\":1048576"));

    let deserialized: Attachment = serde_json::from_str(&json).expect("Deserialize attachment");
    assert_eq!(att, deserialized);

    // Test nullable MIME type serialization
    let mut att_no_mime = att.clone();
    att_no_mime.mime_type = None;
    let json_no_mime = serde_json::to_string(&att_no_mime).expect("Serialize null mime");
    assert!(json_no_mime.contains("\"mime_type\":null"));
    let deserialized_no_mime: Attachment =
        serde_json::from_str(&json_no_mime).expect("Deserialize null mime");
    assert_eq!(deserialized_no_mime.mime_type, None);

    // Test negative size validation rejection
    let mut invalid_att = att.clone();
    invalid_att.file_size = -1;
    assert!(!invalid_att.is_valid());

    // Test empty id validation rejection
    let mut empty_id_att = att.clone();
    empty_id_att.id = "   ".to_string();
    assert!(!empty_id_att.is_valid());

    // Test AttachmentMetadataDto conversion
    let dto: AttachmentMetadataDto = att.into();
    assert_eq!(dto.id, "att-123");
    assert_eq!(dto.file_name, "Project Document.pdf");
    assert_eq!(dto.file_size, 1048576);
}

#[test]
fn test_note_lifecycle_and_trash_domain_models() {
    let active_note = Note {
        id: "n-1".to_string(),
        title: "Active Note".to_string(),
        description: String::new(),
        content: "Hello world".to_string(),
        format: "txt".to_string(),
        notebook_id: None,
        created_at: "2026-10-08T12:00:00Z".to_string(),
        modified_at: "2026-10-08T12:00:00Z".to_string(),
        is_favorite: false,
        is_pinned: false,
        is_deleted: false,
        deleted_at: None,
        is_hidden: false,
    };

    assert_eq!(active_note.lifecycle(), NoteLifecycle::Active);
    assert!(active_note.lifecycle().is_active());
    assert!(!active_note.lifecycle().is_trashed());

    let trashed_note = Note {
        id: "n-2".to_string(),
        title: "Deleted Note".to_string(),
        description: String::new(),
        content: "Old content".to_string(),
        format: "md".to_string(),
        notebook_id: Some("nb-1".to_string()),
        created_at: "2026-10-08T12:00:00Z".to_string(),
        modified_at: "2026-10-08T12:30:00Z".to_string(),
        is_favorite: true,
        is_pinned: false,
        is_deleted: true,
        deleted_at: Some("2026-10-08T12:30:00Z".to_string()),
        is_hidden: false,
    };

    assert_eq!(trashed_note.lifecycle(), NoteLifecycle::Trashed);
    assert!(trashed_note.lifecycle().is_trashed());
    assert!(!trashed_note.lifecycle().is_active());

    // Test serde serialization of NoteLifecycle
    let json_active = serde_json::to_string(&NoteLifecycle::Active).unwrap();
    assert_eq!(json_active, "\"active\"");
    let json_trashed = serde_json::to_string(&NoteLifecycle::Trashed).unwrap();
    assert_eq!(json_trashed, "\"trashed\"");

    let de_active: NoteLifecycle = serde_json::from_str("\"active\"").unwrap();
    assert_eq!(de_active, NoteLifecycle::Active);
    let de_trashed: NoteLifecycle = serde_json::from_str("\"trashed\"").unwrap();
    assert_eq!(de_trashed, NoteLifecycle::Trashed);

    // Test TrashedNoteItem serialization
    let item = TrashedNoteItem {
        id: "n-2".to_string(),
        title: "Deleted Note".to_string(),
        preview: "Old content".to_string(),
        notebook_id: Some("nb-1".to_string()),
        notebook_name: Some("Work".to_string()),
        created_at: "2026-10-08T12:00:00Z".to_string(),
        modified_at: "2026-10-08T12:30:00Z".to_string(),
        deleted_at: Some("2026-10-08T12:30:00Z".to_string()),
        is_favorite: true,
        is_hidden: false,
        attachment_count: 2,
    };
    let item_json = serde_json::to_string(&item).unwrap();
    assert!(item_json.contains("\"attachmentCount\":2"));
    assert!(item_json.contains("\"deletedAt\":\"2026-10-08T12:30:00Z\""));

    // Test PermanentDeleteResult serialization
    let perm_res = PermanentDeleteResult {
        note_id: "n-2".to_string(),
        success: true,
        attachment_cleanup_failed: false,
        error_message: None,
    };
    let perm_json = serde_json::to_string(&perm_res).unwrap();
    assert!(perm_json.contains("\"attachmentCleanupFailed\":false"));

    // Test EmptyTrashResult serialization
    let empty_res = EmptyTrashResult {
        deleted_count: 5,
        failed_count: 1,
        attachment_cleanup_failures: vec!["file-err-1".to_string()],
        errors: vec!["IO error".to_string()],
    };
    let empty_json = serde_json::to_string(&empty_res).unwrap();
    assert!(empty_json.contains("\"deletedCount\":5"));
    assert!(empty_json.contains("\"failedCount\":1"));
}

#[test]
fn test_internal_link_models_and_serde() {
    // Test LinkTargetLifecycle
    assert!(LinkTargetLifecycle::Active.is_active());
    assert!(!LinkTargetLifecycle::Active.is_trashed());
    assert!(!LinkTargetLifecycle::Active.is_missing());

    assert!(LinkTargetLifecycle::Trashed.is_trashed());
    assert!(!LinkTargetLifecycle::Trashed.is_active());

    assert!(LinkTargetLifecycle::Missing.is_missing());
    assert!(!LinkTargetLifecycle::Missing.is_active());

    assert_eq!(
        serde_json::to_string(&LinkTargetLifecycle::Active).unwrap(),
        "\"active\""
    );
    assert_eq!(
        serde_json::to_string(&LinkTargetLifecycle::Trashed).unwrap(),
        "\"trashed\""
    );
    assert_eq!(
        serde_json::to_string(&LinkTargetLifecycle::Missing).unwrap(),
        "\"missing\""
    );

    // Test ParsedInternalLink camelCase serialization
    let parsed = ParsedInternalLink {
        target_id: "target-uuid-1".to_string(),
        label: "Meeting Plan".to_string(),
        raw: "[Meeting Plan](notepad://note/target-uuid-1)".to_string(),
        start_index: 0,
        end_index: 44,
    };
    let parsed_json = serde_json::to_string(&parsed).unwrap();
    assert!(parsed_json.contains("\"targetId\":\"target-uuid-1\""));
    assert!(parsed_json.contains("\"startIndex\":0"));
    assert!(parsed_json.contains("\"endIndex\":44"));

    // Test ResolvedLinkTarget camelCase serialization
    let resolved = ResolvedLinkTarget {
        target_id: "target-uuid-1".to_string(),
        title: Some("Meeting Plan".to_string()),
        lifecycle: LinkTargetLifecycle::Active,
        notebook_id: Some("nb-1".to_string()),
        notebook_name: Some("Work".to_string()),
    };
    let resolved_json = serde_json::to_string(&resolved).unwrap();
    assert!(resolved_json.contains("\"targetId\":\"target-uuid-1\""));
    assert!(resolved_json.contains("\"notebookName\":\"Work\""));
    assert!(resolved_json.contains("\"lifecycle\":\"active\""));

    // Test LinkableNoteItem camelCase serialization
    let item = LinkableNoteItem {
        id: "target-uuid-1".to_string(),
        title: "Meeting Plan".to_string(),
        preview: "Details about...".to_string(),
        notebook_id: Some("nb-1".to_string()),
        notebook_name: Some("Work".to_string()),
        modified_at: "2026-10-09T10:00:00Z".to_string(),
    };
    let item_json = serde_json::to_string(&item).unwrap();
    assert!(item_json.contains("\"modifiedAt\":\"2026-10-09T10:00:00Z\""));

    // Test BacklinkItem camelCase serialization
    let backlink = BacklinkItem {
        source_note_id: "src-uuid-1".to_string(),
        source_note_title: "Project Overview".to_string(),
        source_notebook_id: None,
        source_notebook_name: None,
        label_snippet: Some("See [Meeting Plan]".to_string()),
        modified_at: "2026-10-09T10:05:00Z".to_string(),
    };
    let backlink_json = serde_json::to_string(&backlink).unwrap();
    assert!(backlink_json.contains("\"sourceNoteId\":\"src-uuid-1\""));
    assert!(backlink_json.contains("\"sourceNoteTitle\":\"Project Overview\""));
    assert!(backlink_json.contains("\"labelSnippet\":\"See [Meeting Plan]\""));
}

#[test]
fn test_import_export_models_serde() {
    // Test ImportFormat, ExportFormat, DuplicatePolicy, ValidationStatus
    assert_eq!(
        serde_json::to_string(&ImportFormat::Txt).unwrap(),
        "\"txt\""
    );
    assert_eq!(serde_json::to_string(&ImportFormat::Md).unwrap(), "\"md\"");
    assert_eq!(
        serde_json::to_string(&ImportFormat::Json).unwrap(),
        "\"json\""
    );

    assert_eq!(
        serde_json::to_string(&ExportFormat::Txt).unwrap(),
        "\"txt\""
    );
    assert_eq!(serde_json::to_string(&ExportFormat::Md).unwrap(), "\"md\"");
    assert_eq!(
        serde_json::to_string(&ExportFormat::Json).unwrap(),
        "\"json\""
    );

    assert_eq!(
        serde_json::to_string(&DuplicatePolicy::ImportAsNew).unwrap(),
        "\"import_as_new\""
    );
    assert_eq!(
        serde_json::to_string(&DuplicatePolicy::SkipExact).unwrap(),
        "\"skip_exact\""
    );
    assert_eq!(
        serde_json::to_string(&DuplicatePolicy::Ask).unwrap(),
        "\"ask\""
    );

    assert_eq!(
        serde_json::to_string(&ValidationStatus::Valid).unwrap(),
        "\"valid\""
    );
    assert_eq!(
        serde_json::to_string(&ValidationStatus::Warning).unwrap(),
        "\"warning\""
    );
    assert_eq!(
        serde_json::to_string(&ValidationStatus::Invalid).unwrap(),
        "\"invalid\""
    );

    // Test ImportCandidate camelCase serialization
    let candidate = ImportCandidate {
        id: "c-1".to_string(),
        file_path: "/tmp/notes/test.md".to_string(),
        file_name: "test.md".to_string(),
        file_size: 1024,
        detected_format: ImportFormat::Md,
        proposed_title: "test".to_string(),
        validation_status: ValidationStatus::Valid,
        warnings: vec![],
        error_message: None,
        is_duplicate: false,
        duplicate_note_id: None,
        duplicate_note_title: None,
        selected: true,
    };
    let c_json = serde_json::to_string(&candidate).unwrap();
    assert!(c_json.contains("\"filePath\":\"/tmp/notes/test.md\""));
    assert!(c_json.contains("\"fileName\":\"test.md\""));
    assert!(c_json.contains("\"detectedFormat\":\"md\""));
    assert!(c_json.contains("\"proposedTitle\":\"test\""));
    assert!(c_json.contains("\"validationStatus\":\"valid\""));

    // Test ImportPreview serialization
    let preview = ImportPreview {
        candidates: vec![candidate],
        total_files: 1,
        valid_files: 1,
        invalid_files: 0,
        duplicate_files: 0,
        total_size_bytes: 1024,
    };
    let p_json = serde_json::to_string(&preview).unwrap();
    assert!(p_json.contains("\"totalFiles\":1"));
    assert!(p_json.contains("\"totalSizeBytes\":1024"));

    // Test ImportSummary & ImportFileResult
    let summary = ImportSummary {
        total_processed: 1,
        imported_count: 1,
        skipped_count: 0,
        failed_count: 0,
        cancelled_count: 0,
        outcome: Some(OperationOutcome::FullSuccess),
        results: vec![ImportFileResult {
            candidate_id: "c-1".to_string(),
            file_name: "test.md".to_string(),
            status: ImportItemStatus::Imported,
            created_note_id: Some("note-new-uuid".to_string()),
            message: None,
        }],
        duration_ms: 45,
    };
    let s_json = serde_json::to_string(&summary).unwrap();
    assert!(s_json.contains("\"importedCount\":1"));
    assert!(s_json.contains("\"status\":\"imported\""));
    assert!(s_json.contains("\"createdNoteId\":\"note-new-uuid\""));

    // Test ExportSummary & ExportFileResult
    let exp_summary = ExportSummary {
        total_notes: 1,
        exported_count: 1,
        skipped_count: 0,
        failed_count: 0,
        cancelled_count: 0,
        outcome: Some(OperationOutcome::FullSuccess),
        results: vec![ExportFileResult {
            note_id: "note-1".to_string(),
            note_title: "Project".to_string(),
            file_path: "/out/Project.md".to_string(),
            status: ExportItemStatus::Exported,
            message: None,
        }],
        duration_ms: 12,
    };
    let es_json = serde_json::to_string(&exp_summary).unwrap();
    assert!(es_json.contains("\"exportedCount\":1"));
    assert!(es_json.contains("\"filePath\":\"/out/Project.md\""));

    // Test InterchangeDocument schema
    let doc = InterchangeDocument {
        schema: Some("https://personal-notepad.local/schemas/interchange-v1.json".to_string()),
        app: "personal-notepad".to_string(),
        format: "personal-notepad-interchange".to_string(),
        version: "1.0".to_string(),
        exported_at: "2026-10-10T10:00:00Z".to_string(),
        note_count: 1,
        internal_link_policy: Some(
            "Package-scoped internal links map export_id to new local IDs.".to_string(),
        ),
        attachment_policy: Some(
            "Attachments omitted from portable JSON interchange.".to_string(),
        ),
        notes: vec![InterchangeNote {
            export_id: "exp-1".to_string(),
            title: "Doc Note".to_string(),
            content: "Content with [Target Note](notepad://note/exp-2)".to_string(),
            format: "md".to_string(),
            notebook_path: Some("Work/Projects".to_string()),
            tags: vec!["tag1".to_string()],
            is_favorite: true,
            is_pinned: false,
            created_at: Some("2026-10-01T10:00:00Z".to_string()),
            modified_at: Some("2026-10-05T10:00:00Z".to_string()),
            attachments_omitted_count: Some(2),
            internal_links: vec![InterchangeInternalLink {
                label: "Target Note".to_string(),
                target_export_id: "exp-2".to_string(),
                is_package_internal: false,
            }],
        }],
    };
    let doc_json = serde_json::to_string(&doc).unwrap();
    assert!(doc_json.contains("\"$schema\":"));
    assert!(doc_json.contains("\"app\":\"personal-notepad\""));
    assert!(doc_json.contains("\"format\":\"personal-notepad-interchange\""));
    assert!(doc_json.contains("\"version\":\"1.0\""));
    assert!(doc_json.contains("\"internal_link_policy\":"));
    assert!(doc_json.contains("\"attachment_policy\":"));
    assert!(doc_json.contains("\"attachments_omitted_count\":2"));
    assert!(doc_json.contains("\"is_package_internal\":false"));
    assert!(doc_json.contains("\"notebook_path\":\"Work/Projects\""));

    // Round-trip parse test
    let parsed_doc: InterchangeDocument = serde_json::from_str(&doc_json).unwrap();
    assert_eq!(parsed_doc.notes.len(), 1);
    assert_eq!(parsed_doc.notes[0].attachments_omitted_count, Some(2));
    assert_eq!(parsed_doc.notes[0].internal_links.len(), 1);
    assert!(!parsed_doc.notes[0].internal_links[0].is_package_internal);
}

#[test]
fn test_backup_domain_models_and_dtos() {
    // 1. Test BackupType serialization
    assert_eq!(
        serde_json::to_string(&BackupType::Manual).unwrap(),
        "\"manual\""
    );
    assert_eq!(
        serde_json::to_string(&BackupType::Automatic).unwrap(),
        "\"automatic\""
    );
    assert_eq!(
        serde_json::to_string(&BackupType::Checkpoint).unwrap(),
        "\"checkpoint\""
    );

    // 2. Test BackupManifest round-trip
    let mut checksums = std::collections::HashMap::new();
    checksums.insert("database.sqlite".to_string(), "abc123sha256".to_string());
    checksums.insert(
        "attachments/note-1/doc.pdf".to_string(),
        "def456sha256".to_string(),
    );

    let manifest = BackupManifest {
        format_identifier: BACKUP_FORMAT_IDENTIFIER.to_string(),
        format_version: CURRENT_BACKUP_FORMAT_VERSION,
        app_version: "0.1.0".to_string(),
        created_at: "2026-10-13T12:00:00Z".to_string(),
        backup_type: BackupType::Manual,
        database: BackupDatabaseInfo {
            entry_path: "database.sqlite".to_string(),
            file_size: 1048576,
            sha256: "abc123sha256".to_string(),
            schema_version: 4,
            note_count: 42,
            notebook_count: 5,
            tag_count: 10,
            trash_count: 3,
        },
        attachments_summary: BackupAttachmentsSummary {
            total_files: 1,
            total_bytes: 524288,
        },
        attachments: vec![BackupAttachmentItem {
            id: "att-1".to_string(),
            note_id: "note-1".to_string(),
            file_name: "doc.pdf".to_string(),
            relative_path: "attachments/note-1/doc.pdf".to_string(),
            file_size: 524288,
            mime_type: Some("application/pdf".to_string()),
            sha256: "def456sha256".to_string(),
        }],
        scope: BackupScopeDeclaration {
            includes_settings: true,
            includes_trash: true,
            includes_attachments: true,
        },
        checksums,
        is_encrypted: false,
        encryption_algorithm: None,
    };

    let manifest_json = serde_json::to_string(&manifest).expect("Serialize manifest");
    assert!(manifest_json.contains("\"format_identifier\":\"personal-notepad-backup\""));
    assert!(manifest_json.contains("\"format_version\":1"));
    assert!(manifest_json.contains("\"schema_version\":4"));
    assert!(manifest_json.contains("\"note_count\":42"));
    assert!(manifest_json.contains("\"trash_count\":3"));

    let deserialized_manifest: BackupManifest =
        serde_json::from_str(&manifest_json).expect("Deserialize manifest");
    assert_eq!(manifest, deserialized_manifest);

    // 3. Test BackupCreateResult camelCase serialization
    let create_res = BackupCreateResult {
        success: true,
        file_path: "/home/user/backups/backup.pnbackup".to_string(),
        file_name: "backup.pnbackup".to_string(),
        file_size: 1572864,
        created_at: "2026-10-13T12:00:00Z".to_string(),
        backup_type: BackupType::Manual,
        verified: true,
        note_count: 42,
        attachment_count: 1,
        warning_message: None,
        is_encrypted: false,
    };
    let create_json = serde_json::to_string(&create_res).unwrap();
    assert!(create_json.contains("\"filePath\":"));
    assert!(create_json.contains("\"fileName\":"));
    assert!(create_json.contains("\"fileSize\":"));
    assert!(create_json.contains("\"noteCount\":42"));
    assert!(create_json.contains("\"backupType\":\"manual\""));

    // 4. Test BackupListItem camelCase serialization
    let list_item = BackupListItem {
        file_path: "/home/user/backups/auto.pnbackup".to_string(),
        file_name: "auto.pnbackup".to_string(),
        file_size: 1048576,
        created_at: "2026-10-13T11:00:00Z".to_string(),
        backup_type: BackupType::Automatic,
        format_version: Some(1),
        schema_version: Some(4),
        note_count: Some(15),
        notebook_count: Some(2),
        attachment_count: Some(0),
        is_verified: true,
        is_valid: true,
        issue_summary: None,
        is_encrypted: false,
    };
    let list_json = serde_json::to_string(&list_item).unwrap();
    assert!(list_json.contains("\"isVerified\":true"));
    assert!(list_json.contains("\"isValid\":true"));
    assert!(list_json.contains("\"schemaVersion\":4"));

    // 5. Test BackupValidationResult and Compatibility status
    let val_res = BackupValidationResult {
        is_valid: true,
        compatibility: BackupCompatibilityStatus::Compatible,
        manifest: Some(manifest.clone()),
        issues: vec![BackupValidationIssue {
            severity: BackupValidationIssueSeverity::Warning,
            code: "ATTACHMENT_OPTIONAL_NOTICE".to_string(),
            message: "No issues found".to_string(),
        }],
    };
    let val_json = serde_json::to_string(&val_res).unwrap();
    assert!(val_json.contains("\"isValid\":true"));
    assert!(val_json.contains("\"compatibility\":\"compatible\""));
    assert!(val_json.contains("\"severity\":\"warning\""));

    // 6. Test BackupSettings default values and serialization
    let default_settings = BackupSettings::default();
    assert!(default_settings.auto_backup_enabled);
    assert_eq!(default_settings.interval_minutes, 1440);
    assert_eq!(default_settings.retention_count, 5);
    assert!(default_settings.backup_on_startup);
    let settings_json = serde_json::to_string(&default_settings).unwrap();
    assert!(settings_json.contains("\"autoBackupEnabled\":true"));
    assert!(settings_json.contains("\"retentionCount\":5"));

    // 7. Test BackupProgressEvent serialization
    let prog = BackupProgressEvent {
        stage: BackupProgressStage::WritingArchive,
        message: "Writing backup entries...".to_string(),
        current_item: Some(3),
        total_items: Some(10),
        percentage: Some(30.0),
        cancellable: true,
        operation_id: Some("op-test-123".to_string()),
    };
    let prog_json = serde_json::to_string(&prog).unwrap();
    assert!(prog_json.contains("\"stage\":\"writingArchive\""));
    assert!(prog_json.contains("\"percentage\":30.0"));
    assert!(prog_json.contains("\"cancellable\":true"));
    assert!(prog_json.contains("\"operationId\":\"op-test-123\""));

    let stage_cancelled = BackupProgressStage::Cancelled;
    let stage_cancelled_json = serde_json::to_string(&stage_cancelled).unwrap();
    assert_eq!(stage_cancelled_json, "\"cancelled\"");

    let stage_prep_act = BackupProgressStage::PreparingActivation;
    let stage_prep_act_json = serde_json::to_string(&stage_prep_act).unwrap();
    assert_eq!(stage_prep_act_json, "\"preparingActivation\"");

    // 8. Test RecoveryCheckpoint serialization & round-trip (Phase 11, Task 16)
    let checkpoint = RecoveryCheckpoint {
        checkpoint_id: "chk-uuid-1".to_string(),
        file_path:
            "/data/backups/checkpoints/personal-notepad-checkpoint-20261013-120000.pnbackup"
                .to_string(),
        file_name: "personal-notepad-checkpoint-20261013-120000.pnbackup".to_string(),
        file_size: 409600,
        created_at: "2026-10-13T12:00:00Z".to_string(),
        note_count: 10,
        trash_count: 2,
        notebook_count: 3,
        tag_count: 5,
        attachment_count: 4,
        attachment_total_bytes: 1048576,
        schema_version: 4,
        is_verified: true,
        is_encrypted: false,
    };
    let chk_json = serde_json::to_string(&checkpoint).unwrap();
    assert!(chk_json.contains("\"checkpointId\":\"chk-uuid-1\""));
    assert!(chk_json.contains("\"attachmentTotalBytes\":1048576"));
    assert!(chk_json.contains("\"isVerified\":true"));
    let de_chk: RecoveryCheckpoint = serde_json::from_str(&chk_json).unwrap();
    assert_eq!(checkpoint, de_chk);

    // 9. Test StagedRestoreSummary serialization (Phase 11, Task 17)
    let staged_summary = StagedRestoreSummary {
        staging_id: "stg-123".to_string(),
        staging_dir: "/data/backups/.restore_staging_stg-123".to_string(),
        database_path: "/data/backups/.restore_staging_stg-123/database.sqlite".to_string(),
        manifest_present: true,
        total_extracted_files: 5,
        total_extracted_bytes: 2048000,
        note_count: 12,
        notebook_count: 2,
        tag_count: 4,
        trash_count: 1,
        attachment_count: 2,
        initial_schema_version: 3,
        is_valid: true,
    };
    let summary_json = serde_json::to_string(&staged_summary).unwrap();
    assert!(summary_json.contains("\"stagingId\":\"stg-123\""));
    assert!(summary_json.contains("\"totalExtractedBytes\":2048000"));
    assert!(summary_json.contains("\"initialSchemaVersion\":3"));
    let de_summary: StagedRestoreSummary = serde_json::from_str(&summary_json).unwrap();
    assert_eq!(staged_summary, de_summary);

    // 10. Test StagedMigrationResult serialization (Phase 11, Task 18)
    let migration_res = StagedMigrationResult {
        staging_id: "stg-123".to_string(),
        staging_dir: "/data/backups/.restore_staging_stg-123".to_string(),
        previous_schema_version: 3,
        migrated_schema_version: 4,
        migrations_applied: 1,
        note_count: 12,
        trash_count: 1,
        notebook_count: 2,
        tag_count: 4,
        attachment_count: 2,
        is_verified: true,
    };
    let mig_json = serde_json::to_string(&migration_res).unwrap();
    assert!(mig_json.contains("\"previousSchemaVersion\":3"));
    assert!(mig_json.contains("\"migratedSchemaVersion\":4"));
    assert!(mig_json.contains("\"migrationsApplied\":1"));
    let de_mig: StagedMigrationResult = serde_json::from_str(&mig_json).unwrap();
    assert_eq!(migration_res, de_mig);

    // 11. Test RestoreActivationMarker & RestoreActivationPhase serialization (Phase 11, Task 19)
    let marker = RestoreActivationMarker {
        operation_id: "op-uuid-1".to_string(),
        started_at: "2026-10-14T10:00:00Z".to_string(),
        candidate_archive_path: "/data/backups/backup.pnbackup".to_string(),
        staging_dir: "/data/backups/.restore_staging_op-uuid-1".to_string(),
        checkpoint_path: "/data/backups/checkpoints/chk-1.pnbackup".to_string(),
        live_db_backup_path: "/data/.db_pre_restore_op-uuid-1.sqlite".to_string(),
        live_attachments_backup_path: "/data/.att_pre_restore_op-uuid-1".to_string(),
        phase: RestoreActivationPhase::FilesSwapped,
    };
    let marker_json = serde_json::to_string(&marker).unwrap();
    assert!(marker_json.contains("\"operationId\":\"op-uuid-1\""));
    assert!(marker_json.contains("\"phase\":\"filesSwapped\""));
    let de_marker: RestoreActivationMarker = serde_json::from_str(&marker_json).unwrap();
    assert_eq!(marker, de_marker);

    // 12. Test PostRestoreValidationReport serialization (Phase 11, Task 20)
    let report = PostRestoreValidationReport {
        is_valid: true,
        integrity_check_passed: true,
        foreign_key_check_passed: true,
        schema_version: 4,
        note_count: 25,
        notebook_count: 4,
        tag_count: 6,
        trash_count: 2,
        attachment_count: 3,
        attachments_verified_on_disk: true,
        fts_rebuilt_and_queryable: true,
        internal_links_verified: true,
        settings_verified: true,
    };
    let report_json = serde_json::to_string(&report).unwrap();
    assert!(report_json.contains("\"isValid\":true"));
    assert!(report_json.contains("\"integrityCheckPassed\":true"));
    assert!(report_json.contains("\"ftsRebuiltAndQueryable\":true"));
    assert!(report_json.contains("\"attachmentsVerifiedOnDisk\":true"));
    let de_report: PostRestoreValidationReport = serde_json::from_str(&report_json).unwrap();
    assert_eq!(report, de_report);
}
