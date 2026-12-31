    use super::*;
    use rusqlite::Connection;
    use std::fs::File;
    use std::io::Write;

    fn setup_test_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE notes (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                content TEXT NOT NULL,
                format TEXT NOT NULL DEFAULT 'txt',
                notebook_id TEXT,
                created_at TEXT NOT NULL,
                modified_at TEXT NOT NULL,
                is_favorite INTEGER NOT NULL DEFAULT 0,
                is_pinned INTEGER NOT NULL DEFAULT 0,
                is_deleted INTEGER NOT NULL DEFAULT 0,
                deleted_at TEXT
            );",
        )
        .unwrap();
        conn
    }

    #[test]
    fn test_strip_utf8_bom() {
        let with_bom = [0xEF, 0xBB, 0xBF, b'H', b'e', b'l', b'l', b'o'];
        assert_eq!(ImportExportService::strip_utf8_bom(&with_bom), b"Hello");

        let without_bom = b"Hello";
        assert_eq!(ImportExportService::strip_utf8_bom(without_bom), b"Hello");
    }

    #[test]
    fn test_normalize_line_endings_crlf_and_lf() {
        let crlf = "Line 1\r\nLine 2\r\n\r\nLine 3\r\n";
        let normalized = ImportExportService::normalize_line_endings(crlf);
        assert_eq!(normalized, "Line 1\nLine 2\n\nLine 3\n");
        assert!(!normalized.contains('\r'));

        let lf = "Line 1\nLine 2\n";
        assert_eq!(ImportExportService::normalize_line_endings(lf), lf);
    }

    #[test]
    fn test_read_and_validate_empty_and_very_short_files() {
        let dir = std::env::temp_dir().join(format!("test_ie_edge_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Empty file (0 bytes)
        let empty_path = dir.join("empty.txt");
        File::create(&empty_path).unwrap();
        let res_empty =
            ImportExportService::read_and_validate_file(&empty_path, ImportFormat::Txt).unwrap();
        assert!(res_empty.is_empty);
        assert_eq!(res_empty.text, "");

        // 2. Very short file (1 byte)
        let short_path = dir.join("short.md");
        let mut f_short = File::create(&short_path).unwrap();
        f_short.write_all(b"#").unwrap();
        let res_short =
            ImportExportService::read_and_validate_file(&short_path, ImportFormat::Md).unwrap();
        assert!(!res_short.is_empty);
        assert_eq!(res_short.text, "#");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_read_and_validate_unicode_emojis_and_long_lines() {
        let dir = std::env::temp_dir().join(format!("test_ie_uni_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Unicode + Emojis in body and title
        let uni_path = dir.join("✨ Unicode Notes 🚀.md");
        let mut f_uni = File::create(&uni_path).unwrap();
        let uni_text =
            "# नमस्ते Duniya!\n\nThis note has emojis 🦀 🚀 ✨ and Japanese: こんにちは世界。\n";
        f_uni.write_all(uni_text.as_bytes()).unwrap();

        let res_uni =
            ImportExportService::read_and_validate_file(&uni_path, ImportFormat::Md).unwrap();
        assert_eq!(res_uni.text, uni_text);

        // Long single line (100,000 characters)
        let long_path = dir.join("long_line.txt");
        let mut f_long = File::create(&long_path).unwrap();
        let long_line: String = "A".repeat(100_000);
        f_long.write_all(long_line.as_bytes()).unwrap();

        let res_long =
            ImportExportService::read_and_validate_file(&long_path, ImportFormat::Txt).unwrap();
        assert_eq!(res_long.text.len(), 100_000);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_read_and_validate_utf8_bom() {
        let dir = std::env::temp_dir().join(format!("test_ie_bom_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let bom_path = dir.join("with_bom.txt");
        let mut f_bom = File::create(&bom_path).unwrap();
        let mut content = vec![0xEF, 0xBB, 0xBF];
        content.extend_from_slice(b"BOM content without pollution");
        f_bom.write_all(&content).unwrap();

        let res =
            ImportExportService::read_and_validate_file(&bom_path, ImportFormat::Txt).unwrap();
        assert_eq!(res.text, "BOM content without pollution");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_read_and_validate_invalid_utf8_rejected() {
        let dir = std::env::temp_dir().join(format!("test_ie_badutf_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let bad_path = dir.join("bad_utf8.txt");
        let mut f = File::create(&bad_path).unwrap();
        // Invalid UTF-8 sequence [0xFF, 0xFE]
        f.write_all(&[0xFF, 0xFE, 0x41, 0x42]).unwrap();

        let err =
            ImportExportService::read_and_validate_file(&bad_path, ImportFormat::Txt).unwrap_err();
        match err {
            ImportExportError::InvalidEncoding(msg) => {
                assert!(msg.contains("invalid UTF-8"));
            }
            _ => panic!("Expected InvalidEncoding error, got: {err:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_read_and_validate_interchange_json() {
        let dir = std::env::temp_dir().join(format!("test_ie_json_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Valid interchange JSON
        let valid_json_path = dir.join("valid.json");
        let mut f_v = File::create(&valid_json_path).unwrap();
        let doc = InterchangeDocument {
            schema: None,
            app: "personal-notepad".to_string(),
            format: "personal-notepad-interchange".to_string(),
            version: "1.0".to_string(),
            exported_at: "2026-10-10T10:00:00Z".to_string(),
            note_count: 1,
            internal_link_policy: None,
            attachment_policy: None,
            notes: vec![InterchangeNote {
                export_id: "id-1".to_string(),
                title: "Test".to_string(),
                content: "Content".to_string(),
                format: "txt".to_string(),
                notebook_path: None,
                tags: vec![],
                is_favorite: false,
                is_pinned: false,
                created_at: None,
                modified_at: None,
                attachments_omitted_count: None,
                internal_links: vec![],
            }],
        };
        f_v.write_all(serde_json::to_string(&doc).unwrap().as_bytes())
            .unwrap();

        let res = ImportExportService::read_and_validate_file(&valid_json_path, ImportFormat::Json)
            .unwrap();
        assert!(res.interchange_doc.is_some());
        assert_eq!(res.interchange_doc.unwrap().notes.len(), 1);

        // 2. Malformed JSON
        let malformed_path = dir.join("malformed.json");
        let mut f_m = File::create(&malformed_path).unwrap();
        f_m.write_all(b"{ not valid json ...").unwrap();

        let err_m =
            ImportExportService::read_and_validate_file(&malformed_path, ImportFormat::Json)
                .unwrap_err();
        match err_m {
            ImportExportError::Validation(msg) => {
                assert!(msg.contains("Malformed interchange JSON"));
            }
            _ => panic!("Expected Validation error, got: {err_m:?}"),
        }

        // 3. Wrong app
        let wrong_app_path = dir.join("wrong_app.json");
        let mut f_w = File::create(&wrong_app_path).unwrap();
        let mut wrong_doc = doc.clone();
        wrong_doc.app = "other-app".to_string();
        f_w.write_all(serde_json::to_string(&wrong_doc).unwrap().as_bytes())
            .unwrap();

        let err_w =
            ImportExportService::read_and_validate_file(&wrong_app_path, ImportFormat::Json)
                .unwrap_err();
        match err_w {
            ImportExportError::Validation(msg) => {
                assert!(msg.contains("expected app 'personal-notepad'"));
            }
            _ => panic!("Expected Validation error, got: {err_w:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_task_8_title_derivation_suite() {
        // Standard extensions
        assert_eq!(
            ImportExportService::derive_proposed_title("Sprint Plan.md"),
            "Sprint Plan"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("Notes.txt"),
            "Notes"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("export.markdown"),
            "export"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("archive.json"),
            "archive"
        );

        // Multiple dots in filename
        assert_eq!(
            ImportExportService::derive_proposed_title("Report.2026.Q3.final.md"),
            "Report.2026.Q3.final"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("my.notes.txt"),
            "my.notes"
        );

        // Unicode and emoji preservation
        assert_eq!(
            ImportExportService::derive_proposed_title("✨ Rocket Notes 🚀.md"),
            "✨ Rocket Notes 🚀"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("दस्तावेज़.txt"),
            "दस्तावेज़"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("日本語ノート.markdown"),
            "日本語ノート"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("Plan d'action & résumé.txt"),
            "Plan d'action & résumé"
        );

        // Whitespace and control character stripping
        assert_eq!(
            ImportExportService::derive_proposed_title("   Leading and Trailing   .md"),
            "Leading and Trailing"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("\t\nNote with controls\r\n.txt"),
            "Note with controls"
        );

        // Degenerate, empty, or dotfile names fallback to "Untitled Note"
        assert_eq!(
            ImportExportService::derive_proposed_title(""),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("     "),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title(".txt"),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title(".md"),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title(".json"),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("."),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::derive_proposed_title("\x00\x01\x02.txt"),
            "Untitled Note"
        );

        // sanitize_title direct checks
        assert_eq!(
            ImportExportService::sanitize_title("Clean Title"),
            "Clean Title"
        );
        assert_eq!(
            ImportExportService::sanitize_title("  \t\n  "),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::sanitize_title("🚀 Custom Emoji Title 🎉"),
            "🚀 Custom Emoji Title 🎉"
        );
        assert_eq!(
            ImportExportService::sanitize_title("\x07\x08Title with controls\x1F"),
            "Title with controls"
        );

        // Structured JSON single note title derivation in scan_candidates
        let mut conn = Connection::open_in_memory().unwrap();
        crate::storage::migrations::run_migrations(&mut conn).unwrap();
        let dir = std::env::temp_dir().join(format!("test_t8_title_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let single_note_doc = serde_json::json!({
            "app": "personal-notepad",
            "version": "1.0",
            "exported_at": "2026-10-10T10:00:00Z",
            "note_count": 1,
            "notes": [
                {
                    "export_id": "exp-1",
                    "title": "Document Title From Structured Interchange",
                    "content": "Hello",
                    "format": "markdown",
                    "notebook_path": null,
                    "tags": [],
                    "is_favorite": false,
                    "is_pinned": false,
                    "created_at": "2026-10-10T10:00:00Z",
                    "modified_at": "2026-10-10T10:00:00Z"
                }
            ]
        });
        let json_path = dir.join("random_filename.json");
        std::fs::write(&json_path, serde_json::to_string(&single_note_doc).unwrap()).unwrap();

        let preview =
            ImportExportService::scan_candidates(&conn, &[json_path.to_string_lossy().to_string()])
                .unwrap();
        assert_eq!(preview.candidates.len(), 1);
        // JSON is a plain document: the title comes from the file name, never from its content
        assert_eq!(preview.candidates[0].proposed_title, "random_filename");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_task_9_duplicate_detection_and_conflict_policies_suite() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::storage::migrations::run_migrations(&mut conn).unwrap();

        // 1. Seed active notes in database
        conn.execute(
            "INSERT INTO notes (id, title, content, format, created_at, modified_at, is_deleted)
             VALUES ('note-1', 'Roadmap 2026', 'Quarterly roadmap details and milestones.', 'md', '2026-10-10T10:00:00Z', '2026-10-10T10:00:00Z', 0)",
            [],
        ).unwrap();

        conn.execute(
            "INSERT INTO notes (id, title, content, format, created_at, modified_at, is_deleted)
             VALUES ('note-2', 'Archived Spec', 'Legacy content that was deleted.', 'txt', '2026-10-10T10:00:00Z', '2026-10-10T10:00:00Z', 1)",
            [],
        ).unwrap();

        // 2. Test check_duplicate classifications
        // Exact match (both title and content match active note)
        let dup1 = ImportExportService::check_duplicate(
            &conn,
            "Roadmap 2026",
            "Quarterly roadmap details and milestones.",
        )
        .unwrap();
        assert_eq!(
            dup1,
            DuplicateMatch::ExactMatch {
                existing_id: "note-1".to_string(),
                existing_title: "Roadmap 2026".to_string(),
            }
        );

        // Content match (different title, exact content)
        let dup2 = ImportExportService::check_duplicate(
            &conn,
            "New Filename For Same Roadmap",
            "Quarterly roadmap details and milestones.",
        )
        .unwrap();
        assert_eq!(
            dup2,
            DuplicateMatch::ContentMatch {
                existing_id: "note-1".to_string(),
                existing_title: "Roadmap 2026".to_string(),
            }
        );

        // Title collision only (matching title, DIFFERENT content)
        // Invariant: Title equality alone MUST NOT be treated as exact duplicate
        let dup3 = ImportExportService::check_duplicate(
            &conn,
            "Roadmap 2026",
            "Entirely different quarterly objectives and budgets.",
        )
        .unwrap();
        assert_eq!(
            dup3,
            DuplicateMatch::TitleCollisionOnly {
                existing_id: "note-1".to_string(),
                existing_title: "Roadmap 2026".to_string(),
            }
        );

        // Soft-deleted note must NOT trigger duplicate detection
        let dup_trashed = ImportExportService::check_duplicate(
            &conn,
            "Archived Spec",
            "Legacy content that was deleted.",
        )
        .unwrap();
        assert_eq!(dup_trashed, DuplicateMatch::None);

        // Entirely unique note
        let dup_unique = ImportExportService::check_duplicate(
            &conn,
            "Completely New Note",
            "Fresh unique note content.",
        )
        .unwrap();
        assert_eq!(dup_unique, DuplicateMatch::None);

        // 3. Test should_skip_candidate under all 3 duplicate policies
        // A. ImportAsNew: creates new notes regardless of possible content matches
        let (skip_new_exact, _) =
            ImportExportService::should_skip_candidate(DuplicatePolicy::ImportAsNew, &dup1, true);
        assert!(
            !skip_new_exact,
            "ImportAsNew must not skip exact duplicates"
        );

        let (skip_new_col, _) =
            ImportExportService::should_skip_candidate(DuplicatePolicy::ImportAsNew, &dup3, true);
        assert!(!skip_new_col, "ImportAsNew must not skip title collisions");

        // B. SkipExact: skips exact matches and content matches, but DOES NOT skip title collision only
        let (skip_exact_exact, msg_exact) =
            ImportExportService::should_skip_candidate(DuplicatePolicy::SkipExact, &dup1, true);
        assert!(skip_exact_exact, "SkipExact must skip exact duplicate");
        assert!(msg_exact.unwrap().contains("Skipped exact duplicate note"));

        let (skip_exact_content, msg_content) =
            ImportExportService::should_skip_candidate(DuplicatePolicy::SkipExact, &dup2, true);
        assert!(skip_exact_content, "SkipExact must skip content duplicate");
        assert!(msg_content.unwrap().contains("Skipped duplicate content"));

        // Critical Invariant: Title collision with different content MUST NOT be skipped!
        let (skip_exact_col, _) =
            ImportExportService::should_skip_candidate(DuplicatePolicy::SkipExact, &dup3, true);
        assert!(
            !skip_exact_col,
            "SkipExact must NOT skip title collisions with different content"
        );

        // Unique note must not be skipped
        let (skip_exact_unique, _) = ImportExportService::should_skip_candidate(
            DuplicatePolicy::SkipExact,
            &dup_unique,
            true,
        );
        assert!(!skip_exact_unique, "SkipExact must not skip unique note");

        // C. Ask: respects user selection; if selected, does not skip
        let (skip_ask_selected, _) =
            ImportExportService::should_skip_candidate(DuplicatePolicy::Ask, &dup1, true);
        assert!(!skip_ask_selected, "Ask must not skip selected note");

        // User deselection always skips
        let (skip_deselected, msg_desel) =
            ImportExportService::should_skip_candidate(DuplicatePolicy::ImportAsNew, &dup1, false);
        assert!(skip_deselected, "Deselected candidate must be skipped");
        assert_eq!(msg_desel.unwrap(), "Deselected by user.");

        // 4. Test scan_candidates integration for exact duplicate vs title collision
        let dir = std::env::temp_dir().join(format!("test_t9_dup_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Exact duplicate file
        let exact_file = dir.join("Roadmap 2026.md");
        std::fs::write(&exact_file, "Quarterly roadmap details and milestones.").unwrap();

        // Title collision file (same title, different content)
        // Using proposed title override test via file named Roadmap 2026 but in subdir or another file:
        let collision_dir = dir.join("sub");
        std::fs::create_dir_all(&collision_dir).unwrap();
        let collision_file2 = collision_dir.join("Roadmap 2026.md");
        std::fs::write(&collision_file2, "Different quarterly objectives.").unwrap();

        let preview = ImportExportService::scan_candidates(
            &conn,
            &[
                exact_file.to_string_lossy().to_string(),
                collision_file2.to_string_lossy().to_string(),
            ],
        )
        .unwrap();

        assert_eq!(preview.candidates.len(), 2);
        // Candidate 0: Exact duplicate
        assert!(preview.candidates[0].is_duplicate);
        assert_eq!(
            preview.candidates[0].duplicate_note_id,
            Some("note-1".to_string())
        );
        assert_eq!(
            preview.candidates[0].duplicate_note_title,
            Some("Roadmap 2026".to_string())
        );
        assert!(preview.candidates[0]
            .warnings
            .iter()
            .any(|w| w.contains("Exact duplicate note detected")));

        // Candidate 1: Title collision with different content (NOT flagged as exact duplicate to skip)
        assert!(!preview.candidates[1].is_duplicate);
        assert_eq!(
            preview.candidates[1].duplicate_note_id,
            Some("note-1".to_string())
        );
        assert_eq!(
            preview.candidates[1].duplicate_note_title,
            Some("Roadmap 2026".to_string())
        );
        assert!(preview.candidates[1]
            .warnings
            .iter()
            .any(|w| w.contains("Title collision")));

        assert_eq!(preview.duplicate_files, 1);
        assert_eq!(preview.valid_files, 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_task_10_safe_note_creation_and_import_transactions_suite() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::storage::migrations::run_migrations(&mut conn).unwrap();

        // 1. Setup temporary directory with test files
        let dir = std::env::temp_dir().join(format!("test_t10_create_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Target notebook creation
        let nb = NotebookRepository::create(
            &conn,
            crate::storage::models::CreateNotebookDto {
                name: "Work Projects".to_string(),
                parent_id: None,
            },
        )
        .unwrap();

        // Create a Markdown note file
        let md_file = dir.join("Architecture Notes.md");
        let md_content = "# Architecture\n\n- Offline-first SQLite\n- Local Tauri v2";
        std::fs::write(&md_file, md_content).unwrap();

        // Create a TXT note file
        let txt_file = dir.join("Todo List.txt");
        let txt_content = "1. Finish Task 10\n2. Run full regression test";
        std::fs::write(&txt_file, txt_content).unwrap();

        // Create a structured JSON package with tags
        let json_file = dir.join("Structured Package.json");
        let json_doc = serde_json::json!({
            "app": "personal-notepad",
            "version": "1.0",
            "exported_at": "2026-10-10T10:00:00Z",
            "note_count": 1,
            "notes": [
                {
                    "export_id": "external-export-uuid-999",
                    "title": "Tagged Note From JSON",
                    "content": "Content inside structured interchange package.",
                    "format": "md",
                    "notebook_path": null,
                    "tags": ["rust", "tauri", "sqlite"],
                    "is_favorite": true,
                    "is_pinned": false,
                    "created_at": "2026-10-10T10:00:00Z",
                    "modified_at": "2026-10-10T10:00:00Z"
                }
            ]
        });
        std::fs::write(&json_file, serde_json::to_string(&json_doc).unwrap()).unwrap();

        // Non-existent file for partial failure testing
        let missing_file = dir.join("missing.txt");

        // 2. Execute import with notebook assignment and partial failure
        let request = ImportRequest {
            operation_id: None,
            candidates: vec![
                ImportCandidateOverride {
                    id: "cand-1".to_string(),
                    file_path: md_file.to_string_lossy().to_string(),
                    selected: true,
                    custom_title: Some("Custom Architecture Title".to_string()),
                },
                ImportCandidateOverride {
                    id: "cand-2".to_string(),
                    file_path: txt_file.to_string_lossy().to_string(),
                    selected: false, // Deselected: should be skipped
                    custom_title: None,
                },
                ImportCandidateOverride {
                    id: "cand-3".to_string(),
                    file_path: missing_file.to_string_lossy().to_string(),
                    selected: true, // Missing file: should fail cleanly
                    custom_title: None,
                },
                ImportCandidateOverride {
                    id: "cand-4".to_string(),
                    file_path: json_file.to_string_lossy().to_string(),
                    selected: true, // JSON package with tags: should succeed
                    custom_title: None,
                },
            ],
            options: ImportOptions {
                target_notebook_id: Some(nb.id.clone()),
                duplicate_policy: DuplicatePolicy::ImportAsNew,
            },
        };

        let summary = ImportExportService::execute_import(&mut conn, request).unwrap();

        // 3. Verify granular summary report
        assert_eq!(summary.total_processed, 4);
        assert_eq!(summary.imported_count, 2); // md_file and json_file
        assert_eq!(summary.skipped_count, 1); // txt_file deselected
        assert_eq!(summary.failed_count, 1); // missing_file

        assert_eq!(summary.results[0].status, ImportItemStatus::Imported);
        assert_eq!(summary.results[0].file_name, "Architecture Notes.md");
        let created_md_id = summary.results[0].created_note_id.as_ref().unwrap();

        assert_eq!(summary.results[1].status, ImportItemStatus::Skipped);
        assert_eq!(
            summary.results[1].message.as_deref(),
            Some("Deselected by user.")
        );

        assert_eq!(summary.results[2].status, ImportItemStatus::Failed);
        assert!(summary.results[2]
            .message
            .as_ref()
            .unwrap()
            .contains("does not exist"));

        assert_eq!(summary.results[3].status, ImportItemStatus::Imported);
        let created_json_id = summary.results[3].created_note_id.as_ref().unwrap();

        // 4. Verify database persistence and invariants
        let md_note = NoteRepository::get_by_id(&conn, created_md_id)
            .unwrap()
            .unwrap();
        assert_eq!(md_note.title, "Custom Architecture Title");
        assert_eq!(md_note.content, md_content);
        assert_eq!(md_note.format, "md");
        assert_eq!(md_note.notebook_id, Some(nb.id.clone()));
        assert!(!md_note.is_deleted);

        let json_note = NoteRepository::get_by_id(&conn, created_json_id)
            .unwrap()
            .unwrap();
        // A .json file is only a plain text document: its text is kept verbatim and none of its
        // fields (title, tags, favorite flag) are interpreted
        assert_eq!(json_note.title, "Structured Package");
        assert!(json_note.content.contains("Tagged Note From JSON"));
        assert_eq!(json_note.format, "txt");
        assert!(!json_note.is_favorite);
        assert_eq!(json_note.notebook_id, Some(nb.id.clone()));
        let note_tags =
            crate::storage::repositories::TagRepository::get_tags_for_note(&conn, created_json_id)
                .unwrap();
        assert!(note_tags.is_empty());

        // 5. Verify target notebook validation error
        let invalid_nb_request = ImportRequest {
            operation_id: None,
            candidates: vec![ImportCandidateOverride {
                id: "cand-x".to_string(),
                file_path: md_file.to_string_lossy().to_string(),
                selected: true,
                custom_title: None,
            }],
            options: ImportOptions {
                target_notebook_id: Some("non-existent-notebook-uuid".to_string()),
                duplicate_policy: DuplicatePolicy::ImportAsNew,
            },
        };

        let err = ImportExportService::execute_import(&mut conn, invalid_nb_request).unwrap_err();
        match err {
            StorageError::Validation(msg) => {
                assert!(msg.contains("Target notebook 'non-existent-notebook-uuid' does not exist"));
            }
            _ => panic!("Expected StorageError::Validation, got: {err:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_task_11_markdown_import_without_unnecessary_conversion_suite() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::storage::migrations::run_migrations(&mut conn).unwrap();
        let dir = std::env::temp_dir().join(format!("test_t11_md_import_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Rich markdown content with headings, code blocks, tables, blockquotes, lists, links, line breaks, and raw HTML
        let rich_markdown_content = "# Technical Architecture & Specification

## 1. Introduction
This is a comprehensive overview of the offline-first personal notepad.

### Features
* Offline SQLite database
* High-speed full-text search
* Zero unnecessary syntax conversion

> **Note:** Markdown source is preserved *verbatim*.

| Component | Responsibility | Tech Stack |
| :--- | :--- | :--- |
| Core UI | React + Vite | React 19, TypeScript |
| Storage | SQLite local | rusqlite, FTS5 |

```rust
pub fn calculate_checksum(bytes: &[u8]) -> u32 {
    bytes.iter().map(|&b| b as u32).sum()
}
```

Check out our related note: [System Design](note:550e8400-e29b-41d4-a716-446655440000).

<div class=\"custom-note-badge\">
    <p>Raw HTML must not be executed or stripped</p>
    <script>alert(\"Untrusted script must stay plain text\");</script>
</div>
";

        let md_file = dir.join("Architecture_Spec.md");
        std::fs::write(&md_file, rich_markdown_content).unwrap();

        // 2. Scan candidate - verify format detection as Md
        let preview =
            ImportExportService::scan_candidates(&conn, &[md_file.to_string_lossy().to_string()])
                .unwrap();
        assert_eq!(preview.candidates.len(), 1);
        assert_eq!(preview.candidates[0].detected_format, ImportFormat::Md);
        assert_eq!(preview.candidates[0].proposed_title, "Architecture_Spec");

        // 3. Execute import
        let request = ImportRequest {
            operation_id: None,
            candidates: vec![ImportCandidateOverride {
                id: preview.candidates[0].id.clone(),
                file_path: md_file.to_string_lossy().to_string(),
                selected: true,
                custom_title: Some("Preserved Architecture Spec".to_string()),
            }],
            options: ImportOptions {
                target_notebook_id: None,
                duplicate_policy: DuplicatePolicy::ImportAsNew,
            },
        };

        let summary = ImportExportService::execute_import(&mut conn, request).unwrap();
        assert_eq!(summary.imported_count, 1);
        let created_note_id = summary.results[0].created_note_id.as_ref().unwrap();

        // 4. Verify database record
        let imported_note = NoteRepository::get_by_id(&conn, created_note_id)
            .unwrap()
            .unwrap();
        assert_eq!(imported_note.title, "Preserved Architecture Spec");
        // Verify format is explicitly set to "md"
        assert_eq!(imported_note.format, "md");
        // Verify raw Markdown source syntax is completely intact without HTML conversion or construct stripping
        assert_eq!(imported_note.content, rich_markdown_content);
        assert!(imported_note
            .content
            .contains("# Technical Architecture & Specification"));
        assert!(imported_note.content.contains("```rust"));
        assert!(imported_note
            .content
            .contains("| Component | Responsibility | Tech Stack |"));
        assert!(imported_note
            .content
            .contains("<script>alert(\"Untrusted script must stay plain text\");</script>"));

        // 5. Verify editing and updating note preserves "md" format and does not silently convert to "txt"
        let updated_note = NoteRepository::update(
            &conn,
            created_note_id,
            crate::storage::models::UpdateNoteDto {
                title: Some("Preserved Architecture Spec (Edited)".to_string()),
                content: Some(format!(
                    "{}

## 2. Updated Appendix",
                    rich_markdown_content
                )),
                format: None, // format is omitted, must preserve existing "md" format
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(updated_note.format, "md");
        assert_eq!(updated_note.title, "Preserved Architecture Spec (Edited)");
        assert!(updated_note.content.contains("## 2. Updated Appendix"));

        // 6. A .json file is imported as a plain text document, never parsed as a structured package
        let json_file = dir.join("Structured_Markdown.json");
        let sample_json_content = r#"# Headings & Fences

```json
{"test": true}
```"#;
        let json_doc = serde_json::json!({
            "app": "personal-notepad",
            "version": "1.0",
            "exported_at": "2026-10-10T10:00:00Z",
            "note_count": 1,
            "notes": [
                {
                    "export_id": "exp-md-99",
                    "title": "Structured Markdown Note",
                    "content": sample_json_content,
                    "format": "markdown",
                    "notebook_path": null,
                    "tags": ["docs"],
                    "is_favorite": false,
                    "is_pinned": false,
                    "created_at": "2026-10-10T10:00:00Z",
                    "modified_at": "2026-10-10T10:00:00Z"
                }
            ]
        });
        std::fs::write(&json_file, serde_json::to_string(&json_doc).unwrap()).unwrap();

        let json_request = ImportRequest {
            operation_id: None,
            candidates: vec![ImportCandidateOverride {
                id: "cand-struct-md".to_string(),
                file_path: json_file.to_string_lossy().to_string(),
                selected: true,
                custom_title: None,
            }],
            options: ImportOptions {
                target_notebook_id: None,
                duplicate_policy: DuplicatePolicy::ImportAsNew,
            },
        };

        let json_summary = ImportExportService::execute_import(&mut conn, json_request).unwrap();
        assert_eq!(json_summary.imported_count, 1);
        let struct_note_id = json_summary.results[0].created_note_id.as_ref().unwrap();
        let struct_note = NoteRepository::get_by_id(&conn, struct_note_id)
            .unwrap()
            .unwrap();
        assert_eq!(struct_note.format, "txt");
        assert!(struct_note.content.contains("Structured Markdown Note"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_task_12_plain_text_import_and_encoding_behavior_suite() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::storage::migrations::run_migrations(&mut conn).unwrap();
        let dir =
            std::env::temp_dir().join(format!("test_t12_txt_import_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Plain text with meaningful whitespace, blank lines, tabs, and Windows CRLF
        let raw_txt_with_crlf = "First Line\r\n\r\n    Indented line with 4 spaces\r\n\tTabbed line\r\nTrailing line with trailing space   \r\n\r\n";
        let txt_file = dir.join("Daily_Notes.txt");
        std::fs::write(&txt_file, raw_txt_with_crlf).unwrap();

        // 2. Multilingual Unicode note with emojis, accents, and symbols
        let unicode_txt = "🌟 Multilingual Document 🚀\n\n日本語: こんにちは世界\nहिन्दी: नमस्ते दुनिया\nالعربية: مرحباً بالعالم\nFrançais: Café & Crème Brûlée\nDeutsch: Übergrößenträger\nMath: ∀x ∈ ℝ, x² ≥ 0 ∑ π";
        let unicode_file = dir.join("Unicode_Doc.txt");
        std::fs::write(&unicode_file, unicode_txt).unwrap();

        // 3. Completely empty text file (0 bytes)
        let empty_file = dir.join("Empty_Doc.txt");
        std::fs::write(&empty_file, "").unwrap();

        // 4. Invalid UTF-8 binary file masquerading as .txt
        let invalid_utf8_file = dir.join("Corrupt_Encoding.txt");
        std::fs::write(&invalid_utf8_file, [0xFF, 0xFE, 0xFD, 0x01]).unwrap();

        // 5. Binary file containing null bytes masquerading as .txt
        let binary_file = dir.join("Binary_Doc.txt");
        std::fs::write(&binary_file, b"Hello\x00World\x00NullBytes").unwrap();

        // Scan all candidates
        let preview = ImportExportService::scan_candidates(
            &conn,
            &[
                txt_file.to_string_lossy().to_string(),
                unicode_file.to_string_lossy().to_string(),
                empty_file.to_string_lossy().to_string(),
                invalid_utf8_file.to_string_lossy().to_string(),
                binary_file.to_string_lossy().to_string(),
            ],
        )
        .unwrap();

        assert_eq!(preview.candidates.len(), 5);
        // Candidate 0: Daily_Notes.txt (Valid)
        assert_eq!(preview.candidates[0].detected_format, ImportFormat::Txt);
        assert_eq!(
            preview.candidates[0].validation_status,
            ValidationStatus::Valid
        );

        // Candidate 1: Unicode_Doc.txt (Valid)
        assert_eq!(preview.candidates[1].detected_format, ImportFormat::Txt);
        assert_eq!(
            preview.candidates[1].validation_status,
            ValidationStatus::Valid
        );

        // Candidate 2: Empty_Doc.txt (Valid with warning)
        assert_eq!(preview.candidates[2].detected_format, ImportFormat::Txt);
        assert_eq!(
            preview.candidates[2].validation_status,
            ValidationStatus::Warning
        );
        assert!(preview.candidates[2]
            .warnings
            .iter()
            .any(|w| w.contains("File is empty (0 bytes)")));

        // Candidate 3: Corrupt_Encoding.txt (Invalid)
        assert_eq!(
            preview.candidates[3].validation_status,
            ValidationStatus::Invalid
        );
        assert!(preview.candidates[3]
            .error_message
            .as_ref()
            .unwrap()
            .contains("invalid UTF-8 encoding"));

        // Candidate 4: Binary_Doc.txt (Invalid)
        assert_eq!(
            preview.candidates[4].validation_status,
            ValidationStatus::Invalid
        );
        assert!(preview.candidates[4]
            .error_message
            .as_ref()
            .unwrap()
            .contains("Binary file content detected"));

        // Execute import on the candidates
        let request = ImportRequest {
            operation_id: None,
            candidates: vec![
                ImportCandidateOverride {
                    id: preview.candidates[0].id.clone(),
                    file_path: txt_file.to_string_lossy().to_string(),
                    selected: true,
                    custom_title: None,
                },
                ImportCandidateOverride {
                    id: preview.candidates[1].id.clone(),
                    file_path: unicode_file.to_string_lossy().to_string(),
                    selected: true,
                    custom_title: None,
                },
                ImportCandidateOverride {
                    id: preview.candidates[2].id.clone(),
                    file_path: empty_file.to_string_lossy().to_string(),
                    selected: true,
                    custom_title: None,
                },
                ImportCandidateOverride {
                    id: preview.candidates[3].id.clone(),
                    file_path: invalid_utf8_file.to_string_lossy().to_string(),
                    selected: true, // Should fail safely at execution
                    custom_title: None,
                },
            ],
            options: ImportOptions {
                target_notebook_id: None,
                duplicate_policy: DuplicatePolicy::ImportAsNew,
            },
        };

        let summary = ImportExportService::execute_import(&mut conn, request).unwrap();
        assert_eq!(summary.imported_count, 3);
        assert_eq!(summary.failed_count, 1);

        // Verify Daily_Notes.txt: CRLF was normalized to LF, but all blank lines, indentation, tabs, and spaces are preserved
        let id_0 = summary.results[0].created_note_id.as_ref().unwrap();
        let note_0 = NoteRepository::get_by_id(&conn, id_0).unwrap().unwrap();
        assert_eq!(note_0.format, "txt");
        let expected_normalized_crlf = "First Line\n\n    Indented line with 4 spaces\n\tTabbed line\nTrailing line with trailing space   \n\n";
        assert_eq!(note_0.content, expected_normalized_crlf);
        assert_eq!(note_0.title, "Daily_Notes");

        // Verify Unicode_Doc.txt: multi-script Unicode, emojis, math symbols match exactly without lossy replacement
        let id_1 = summary.results[1].created_note_id.as_ref().unwrap();
        let note_1 = NoteRepository::get_by_id(&conn, id_1).unwrap().unwrap();
        assert_eq!(note_1.format, "txt");
        assert_eq!(note_1.content, unicode_txt);
        assert!(
            !note_1.content.contains('\u{FFFD}'),
            "Must never contain replacement character"
        );

        // Verify Empty_Doc.txt: note created successfully with empty content
        let id_2 = summary.results[2].created_note_id.as_ref().unwrap();
        let note_2 = NoteRepository::get_by_id(&conn, id_2).unwrap().unwrap();
        assert_eq!(note_2.format, "txt");
        assert_eq!(note_2.content, "");
        assert_eq!(note_2.title, "Empty_Doc");

        // Verify Corrupt_Encoding.txt: rejected with clean failure and no note created
        assert_eq!(summary.results[3].status, ImportItemStatus::Rejected);
        assert!(summary.results[3].created_note_id.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_task_13_json_files_import_as_plain_documents_suite() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::storage::migrations::run_migrations(&mut conn).unwrap();
        let dir =
            std::env::temp_dir().join(format!("test_t13_json_plain_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // A file that merely looks like an interchange package (even an unsupported version) is
        // never parsed: it is valid plain text and creates no notebooks, tags or links
        let package_file = dir.join("Full_Interchange_Package.json");
        let package_text = serde_json::to_string(&serde_json::json!({
            "app": "personal-notepad",
            "version": "2.0",
            "notes": [{
                "export_id": "ext-arch-100",
                "title": "Architecture Overview",
                "content": "Refer to [Storage](notepad://note/ext-store-200)",
                "format": "md",
                "notebook_path": "Engineering/Backend/Storage",
                "tags": ["rust"],
                "is_favorite": true
            }]
        }))
        .unwrap();
        std::fs::write(&package_file, &package_text).unwrap();
        let broken_file = dir.join("broken.json");
        std::fs::write(&broken_file, "{ not even json").unwrap();

        let preview = ImportExportService::scan_candidates(
            &conn,
            &[
                package_file.to_string_lossy().to_string(),
                broken_file.to_string_lossy().to_string(),
            ],
        )
        .unwrap();
        assert_eq!(preview.candidates.len(), 2);
        for candidate in &preview.candidates {
            assert_eq!(candidate.validation_status, ValidationStatus::Valid);
            assert!(candidate.error_message.is_none());
            assert!(candidate.warnings.is_empty(), "{:?}", candidate.warnings);
        }

        let request = ImportRequest {
            operation_id: None,
            candidates: preview
                .candidates
                .iter()
                .map(|c| ImportCandidateOverride {
                    id: c.id.clone(),
                    file_path: c.file_path.clone(),
                    selected: true,
                    custom_title: None,
                })
                .collect(),
            options: ImportOptions {
                target_notebook_id: None,
                duplicate_policy: DuplicatePolicy::ImportAsNew,
            },
        };
        let summary = ImportExportService::execute_import(&mut conn, request).unwrap();
        assert_eq!(summary.imported_count, 2);

        let note =
            NoteRepository::get_by_id(&conn, summary.results[0].created_note_id.as_ref().unwrap())
                .unwrap()
                .unwrap();
        assert_eq!(note.title, "Full_Interchange_Package");
        assert_eq!(note.format, "txt");
        assert_eq!(note.content, package_text, "text kept exactly as written");
        assert!(!note.is_favorite);
        assert!(note.notebook_id.is_none());
        assert!(
            crate::storage::repositories::NotebookRepository::list(&conn)
                .unwrap()
                .is_empty()
        );
        assert!(crate::storage::repositories::TagRepository::list(&conn)
            .unwrap()
            .is_empty());

        // Folder import picks .json files up too, as plain text documents
        std::fs::write(dir.join("keep.md"), "# hi").unwrap();
        let expanded =
            ImportExportService::expand_and_validate_paths(&[dir.to_string_lossy().to_string()]);
        assert_eq!(expanded.len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_task_14_individual_note_export_suite() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::storage::migrations::run_migrations(&mut conn).unwrap();
        let dir = std::env::temp_dir().join(format!("test_t14_export_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Filename sanitization tests
        assert_eq!(
            ImportExportService::sanitize_filename(
                "Project / Plan : 2026 * Final ? <v1> | \"Draft\""
            ),
            "Project  Plan  2026  Final  v1  Draft"
        );
        assert_eq!(
            ImportExportService::sanitize_filename("   ...   "),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::sanitize_filename("Valid Note Name"),
            "Valid Note Name"
        );

        // 2. Create sample notes: 1 Markdown note, 1 Plain text note
        let md_content = "# Project Architecture\n\n- Local-first SQLite\n- Rich Markdown syntax\n\n```rust\nfn main() {}\n```";
        let md_note = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Project Architecture".to_string()),
                content: Some(md_content.to_string()),
                format: Some("md".to_string()),
                notebook_id: None,
                is_favorite: Some(true),
                is_pinned: Some(false),
                description: None,
            },
        )
        .unwrap();

        // Add a tag to md_note
        let tag = TagRepository::create(&conn, "architecture").unwrap();
        conn.execute(
            "INSERT INTO note_tags (note_id, tag_id) VALUES (?1, ?2)",
            params![md_note.id, tag.id],
        )
        .unwrap();

        let txt_content = "1. Plain text line\n2. Another text line with spaces   \n";
        let txt_note = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Todo List".to_string()),
                content: Some(txt_content.to_string()),
                format: Some("txt".to_string()),
                notebook_id: None,
                is_favorite: Some(false),
                is_pinned: Some(false),
                description: None,
            },
        )
        .unwrap();

        // 3. Export md_note as Markdown (.md)
        let md_dest = dir.join("exported_notes/architecture.md");
        let md_export_res = ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: md_note.id.clone(),
                format: ExportFormat::Md,
                destination_path: md_dest.to_string_lossy().to_string(),
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(md_export_res.status, ExportItemStatus::Exported);
        assert_eq!(md_export_res.note_id, md_note.id);
        let read_md_file = std::fs::read_to_string(&md_dest).unwrap();
        assert_eq!(read_md_file, md_content);

        // 4. Export md_note as Plain Text (.txt) - must export source text containing markdown syntax verbatim without rendering
        let txt_dest_for_md = dir.join("exported_notes/architecture_as_txt.txt");
        let txt_md_res = ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: md_note.id.clone(),
                format: ExportFormat::Txt,
                destination_path: txt_dest_for_md.to_string_lossy().to_string(),
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(txt_md_res.status, ExportItemStatus::Exported);
        let read_txt_md_file = std::fs::read_to_string(&txt_dest_for_md).unwrap();
        assert_eq!(read_txt_md_file, md_content);
        assert!(read_txt_md_file.contains("```rust"));

        // 5. Export txt_note as Plain Text (.txt)
        let txt_dest = dir.join("exported_notes/todo.txt");
        let txt_export_res = ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: txt_note.id.clone(),
                format: ExportFormat::Txt,
                destination_path: txt_dest.to_string_lossy().to_string(),
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(txt_export_res.status, ExportItemStatus::Exported);
        let read_txt_file = std::fs::read_to_string(&txt_dest).unwrap();
        assert_eq!(read_txt_file, txt_content);

        // 6. Export md_note as Structured JSON (.json)
        let json_dest = dir.join("exported_notes/architecture.json");
        let json_export_res = ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: md_note.id.clone(),
                format: ExportFormat::Json,
                destination_path: json_dest.to_string_lossy().to_string(),
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(json_export_res.status, ExportItemStatus::Exported);
        let read_json_file = std::fs::read_to_string(&json_dest).unwrap();
        let parsed_doc: InterchangeDocument = serde_json::from_str(&read_json_file).unwrap();
        assert_eq!(parsed_doc.app, "personal-notepad");
        assert_eq!(parsed_doc.version, "1.0");
        assert_eq!(parsed_doc.notes.len(), 1);
        assert_eq!(parsed_doc.notes[0].title, "Project Architecture");
        assert_eq!(parsed_doc.notes[0].tags, vec!["architecture".to_string()]);
        assert!(parsed_doc.notes[0].is_favorite);

        // 7. Verify source note in SQLite remained untouched
        let note_in_db = NoteRepository::get_by_id(&conn, &md_note.id)
            .unwrap()
            .unwrap();
        assert_eq!(note_in_db.title, md_note.title);
        assert_eq!(note_in_db.content, md_note.content);
        assert_eq!(note_in_db.format, md_note.format);
        assert_eq!(note_in_db.created_at, md_note.created_at);
        assert_eq!(note_in_db.modified_at, md_note.modified_at);

        // 8. Non-existent note returns NotFound
        let not_found_res = ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: "non-existent-note-id".to_string(),
                format: ExportFormat::Txt,
                destination_path: dir.join("error.txt").to_string_lossy().to_string(),
                overwrite: false,
            },
        );
        assert!(matches!(not_found_res, Err(StorageError::NotFound(_))));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_task_15_multiple_note_and_notebook_export_selection_suite() {
        use crate::storage::database::init_connection;
        use crate::storage::migrations::run_migrations;
        use crate::storage::models::{CreateNoteDto, CreateNotebookDto};
        use crate::storage::repositories::TagRepository;

        let mut conn = init_connection(std::path::Path::new(":memory:")).unwrap();
        run_migrations(&mut conn).unwrap();

        // 1. Create notebook hierarchy: Engineering -> Backend -> Storage
        let root_nb = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Engineering".to_string(),
                parent_id: None,
            },
        )
        .unwrap();

        let child_nb = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Backend".to_string(),
                parent_id: Some(root_nb.id.clone()),
            },
        )
        .unwrap();

        let grandchild_nb = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Storage".to_string(),
                parent_id: Some(child_nb.id.clone()),
            },
        )
        .unwrap();

        let unassigned_nb = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Marketing".to_string(),
                parent_id: None,
            },
        )
        .unwrap();

        // 2. Create notes across notebooks
        let note_root = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Engineering Overview".to_string()),
                content: Some("# Overview\nEngineering guidelines.".to_string()),
                notebook_id: Some(root_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let note_child = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Backend Architecture".to_string()),
                content: Some("REST and gRPC specs.".to_string()),
                notebook_id: Some(child_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let _note_grandchild = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Storage Engine".to_string()),
                content: Some("SQLite implementation details.".to_string()),
                notebook_id: Some(grandchild_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let _note_marketing = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Campaign 2026".to_string()),
                content: Some("Launch timeline.".to_string()),
                notebook_id: Some(unassigned_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let note_trashed = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Deprecated Backend Plan".to_string()),
                content: Some("Old notes.".to_string()),
                notebook_id: Some(child_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        // Soft-delete the note into trash
        NoteRepository::soft_delete(&conn, &note_trashed.id).unwrap();

        // Assign tags
        let tag_eng = TagRepository::create(&conn, "engineering").unwrap();
        conn.execute(
            "INSERT INTO note_tags (note_id, tag_id) VALUES (?1, ?2)",
            params![note_root.id, tag_eng.id],
        )
        .unwrap();

        // 3. Test Preview: Single Note Scope
        let preview_single = ImportExportService::resolve_export_selection(
            &conn,
            &ExportScope::SingleNote {
                note_id: note_root.id.clone(),
            },
        )
        .unwrap();
        assert_eq!(preview_single.total_requested, 1);
        assert_eq!(preview_single.total_included, 1);
        assert_eq!(preview_single.skipped_trashed_count, 0);
        assert_eq!(preview_single.skipped_missing_count, 0);
        assert_eq!(preview_single.notes.len(), 1);
        assert_eq!(preview_single.notes[0].title, "Engineering Overview");
        assert_eq!(preview_single.notes[0].tag_count, 1);
        assert_eq!(
            preview_single.notes[0].notebook_path.as_deref(),
            Some("Engineering")
        );

        // Single note trashed -> reported as skipped_trashed
        let preview_single_trashed = ImportExportService::resolve_export_selection(
            &conn,
            &ExportScope::SingleNote {
                note_id: note_trashed.id.clone(),
            },
        )
        .unwrap();
        assert_eq!(preview_single_trashed.total_requested, 1);
        assert_eq!(preview_single_trashed.total_included, 0);
        assert_eq!(preview_single_trashed.skipped_trashed_count, 1);

        // 4. Test Preview: Selected Notes Scope with valid, missing, and trashed notes
        let preview_selected = ImportExportService::resolve_export_selection(
            &conn,
            &ExportScope::SelectedNotes {
                note_ids: vec![
                    note_root.id.clone(),
                    note_child.id.clone(),
                    note_trashed.id.clone(),
                    "missing-random-uuid".to_string(),
                ],
            },
        )
        .unwrap();
        assert_eq!(preview_selected.total_requested, 4);
        assert_eq!(preview_selected.total_included, 2);
        assert_eq!(preview_selected.skipped_trashed_count, 1);
        assert_eq!(preview_selected.skipped_missing_count, 1);
        assert_eq!(preview_selected.notes.len(), 2);

        // 5. Test Preview: Notebook Scope (Shallow: include_nested = false)
        let preview_nb_shallow = ImportExportService::resolve_export_selection(
            &conn,
            &ExportScope::Notebook {
                notebook_id: root_nb.id.clone(),
                include_nested: false,
            },
        )
        .unwrap();
        assert_eq!(preview_nb_shallow.total_included, 1); // Only root note
        assert_eq!(preview_nb_shallow.notes[0].id, note_root.id);
        assert_eq!(preview_nb_shallow.included_notebook_count, 1);

        // 6. Test Preview: Notebook Scope (Hierarchical: include_nested = true)
        let preview_nb_nested = ImportExportService::resolve_export_selection(
            &conn,
            &ExportScope::Notebook {
                notebook_id: root_nb.id.clone(),
                include_nested: true,
            },
        )
        .unwrap();
        // Root + Child + Grandchild = 3 active notes (trashed note excluded!)
        assert_eq!(preview_nb_nested.total_included, 3);
        assert_eq!(preview_nb_nested.skipped_trashed_count, 1); // 1 trashed note in child_nb
        assert_eq!(preview_nb_nested.included_notebook_count, 3); // 3 descendant notebooks

        // Verify hierarchy paths are present without misrepresenting structure
        let paths: Vec<Option<String>> = preview_nb_nested
            .notes
            .iter()
            .map(|n| n.notebook_path.clone())
            .collect();
        assert!(paths.contains(&Some("Engineering".to_string())));
        assert!(paths.contains(&Some("Engineering / Backend".to_string())));
        assert!(paths.contains(&Some("Engineering / Backend / Storage".to_string())));

        // 7. Test Batch Export: Structured JSON
        let temp_dir =
            std::env::temp_dir().join(format!("test_task15_export_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let json_dest_file = temp_dir.join("engineering_notes.json");

        let batch_json_res = ImportExportService::export_notes_batch(
            &conn,
            ExportBatchRequest {
                operation_id: None,
                scope: Some(ExportScope::Notebook {
                    notebook_id: root_nb.id.clone(),
                    include_nested: true,
                }),
                note_ids: vec![],
                format: ExportFormat::Json,
                destination_dir: temp_dir.to_string_lossy().to_string(),
                destination_file: Some(json_dest_file.to_string_lossy().to_string()),
                include_metadata: true,
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(batch_json_res.exported_count, 3);
        assert_eq!(batch_json_res.skipped_count, 1); // 1 trashed skipped
        assert!(json_dest_file.exists());

        let read_json = std::fs::read_to_string(&json_dest_file).unwrap();
        let parsed: InterchangeDocument = serde_json::from_str(&read_json).unwrap();
        assert_eq!(parsed.app, "personal-notepad");
        assert_eq!(parsed.version, "1.0");
        assert_eq!(parsed.note_count, 3);
        assert_eq!(parsed.notes.len(), 3);

        // 8. Test Batch Export: Plain text files to folder with collision handling
        // Create duplicate note with same title
        let _note_duplicate = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Engineering Overview".to_string()),
                content: Some("Duplicate title content.".to_string()),
                notebook_id: Some(root_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let txt_dest_dir = temp_dir.join("txt_exports");
        let batch_txt_res = ImportExportService::export_notes_batch(
            &conn,
            ExportBatchRequest {
                operation_id: None,
                scope: Some(ExportScope::Notebook {
                    notebook_id: root_nb.id.clone(),
                    include_nested: false,
                }),
                note_ids: vec![],
                format: ExportFormat::Txt,
                destination_dir: txt_dest_dir.to_string_lossy().to_string(),
                destination_file: None,
                include_metadata: true,
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(batch_txt_res.exported_count, 2);
        // Verify collision was handled predictably with (1) suffix
        assert!(txt_dest_dir.join("Engineering Overview.txt").exists());
        assert!(txt_dest_dir.join("Engineering Overview (1).txt").exists());

        // 9. Zero Side Effects: verify database notes are intact and not modified
        let orig_root_note = NoteRepository::get_by_id(&conn, &note_root.id)
            .unwrap()
            .unwrap();
        assert_eq!(orig_root_note.title, note_root.title);
        assert_eq!(orig_root_note.content, note_root.content);
        assert!(!orig_root_note.is_deleted);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_task_16_structured_multi_note_export_suite() {
        use crate::storage::database::init_connection;
        use crate::storage::migrations::run_migrations;

        let mut conn = init_connection(std::path::Path::new(":memory:")).unwrap();
        run_migrations(&mut conn).unwrap();

        let temp_dir =
            std::env::temp_dir().join(format!("notepad_task_16_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();

        // 1. Setup Notebooks and Tags
        let arch_nb = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Architecture".to_string(),
                parent_id: None,
            },
        )
        .unwrap();

        let design_nb = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "Design".to_string(),
                parent_id: Some(arch_nb.id.clone()),
            },
        )
        .unwrap();

        let tag_specs = TagRepository::create(&conn, "specs").unwrap();
        let tag_api = TagRepository::create(&conn, "api").unwrap();

        // 2. Setup Note 2 (Database Engine)
        let note_db = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Database Engine".to_string()),
                content: Some("Database engine implementation using SQLite rusqlite.".to_string()),
                notebook_id: Some(design_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        TagRepository::add_tag_to_note(&conn, &note_db.id, &tag_specs.id).unwrap();

        // 3. Setup Note 1 (System Design)
        // Links to Note 2 (included in batch) and an unexported note (external ID)
        let external_uuid = uuid::Uuid::new_v4().to_string();
        let note_sys = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("System Design".to_string()),
                content: Some(format!(
                    "System overview linking to [DB](notepad://note/{}) and unexported [Archive](notepad://note/{})",
                    note_db.id, external_uuid
                )),
                notebook_id: Some(design_nb.id.clone()),
                ..Default::default()
            },
        ).unwrap();
        TagRepository::add_tag_to_note(&conn, &note_sys.id, &tag_specs.id).unwrap();
        TagRepository::add_tag_to_note(&conn, &note_sys.id, &tag_api.id).unwrap();

        // 4. Attachments for Note 1
        AttachmentRepository::create(
            &conn,
            CreateAttachmentDto {
                note_id: note_sys.id.clone(),
                file_name: "architecture_diagram.png".to_string(),
                relative_path: "sys/architecture_diagram.png".to_string(),
                mime_type: Some("image/png".to_string()),
                file_size: 2048,
            },
        )
        .unwrap();
        AttachmentRepository::create(
            &conn,
            CreateAttachmentDto {
                note_id: note_sys.id.clone(),
                file_name: "spec_sheet.pdf".to_string(),
                relative_path: "sys/spec_sheet.pdf".to_string(),
                mime_type: Some("application/pdf".to_string()),
                file_size: 8192,
            },
        )
        .unwrap();

        // 5. Test Batch Export: Structured JSON
        let json_dest_file = temp_dir.join("structured_export.json");
        let batch_res = ImportExportService::export_notes_batch(
            &conn,
            ExportBatchRequest {
                operation_id: None,
                scope: Some(ExportScope::SelectedNotes {
                    note_ids: vec![note_sys.id.clone(), note_db.id.clone()],
                }),
                note_ids: vec![],
                format: ExportFormat::Json,
                destination_dir: temp_dir.to_string_lossy().to_string(),
                destination_file: Some(json_dest_file.to_string_lossy().to_string()),
                include_metadata: true,
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(batch_res.exported_count, 2);
        assert_eq!(batch_res.failed_count, 0);
        assert!(json_dest_file.exists());

        // 6. Verify Document Structure & Schema Invariants
        let json_bytes = std::fs::read(&json_dest_file).unwrap();
        let doc: InterchangeDocument = serde_json::from_slice(&json_bytes).unwrap();

        assert_eq!(doc.app, "personal-notepad");
        assert_eq!(doc.format, "personal-notepad-interchange");
        assert_eq!(doc.version, "1.0");
        assert_eq!(doc.note_count, 2);
        assert!(doc
            .internal_link_policy
            .as_ref()
            .unwrap()
            .contains("Package-scoped internal links"));
        assert!(doc
            .attachment_policy
            .as_ref()
            .unwrap()
            .contains("attachments are omitted"));

        // Locate Note 1 and Note 2 in exported JSON
        let exp_note_sys = doc
            .notes
            .iter()
            .find(|n| n.export_id == note_sys.id)
            .unwrap();
        let exp_note_db = doc
            .notes
            .iter()
            .find(|n| n.export_id == note_db.id)
            .unwrap();

        // 7. Verify Deterministic Sorting of Tags
        assert_eq!(
            exp_note_sys.tags,
            vec!["api".to_string(), "specs".to_string()]
        );
        assert_eq!(exp_note_db.tags, vec!["specs".to_string()]);

        // 8. Verify Omitted Attachments Accounting
        assert_eq!(exp_note_sys.attachments_omitted_count, Some(2));
        assert_eq!(exp_note_db.attachments_omitted_count, None);

        // 9. Verify Internal Links Analysis
        // Note 1 has 2 links: one to Note 2 (in package), one to external_uuid (outside package)
        assert_eq!(exp_note_sys.internal_links.len(), 2);
        let link_to_db = exp_note_sys
            .internal_links
            .iter()
            .find(|l| l.target_export_id == note_db.id)
            .unwrap();
        assert!(
            link_to_db.is_package_internal,
            "Link to note in package must be marked package-internal"
        );

        let link_to_ext = exp_note_sys
            .internal_links
            .iter()
            .find(|l| l.target_export_id == external_uuid)
            .unwrap();
        assert!(
            !link_to_ext.is_package_internal,
            "Link to note outside package must be marked external (not portable)"
        );

        // 10. Verify Single Note Export Internal Link Isolation
        // When Note 1 is exported individually, its link to Note 2 MUST NOT be marked package-internal
        let single_dest = temp_dir.join("single_sys.json");
        ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: note_sys.id.clone(),
                format: ExportFormat::Json,
                destination_path: single_dest.to_string_lossy().to_string(),
                overwrite: false,
            },
        )
        .unwrap();

        let single_bytes = std::fs::read(&single_dest).unwrap();
        let single_doc: InterchangeDocument = serde_json::from_slice(&single_bytes).unwrap();
        let single_note = &single_doc.notes[0];
        let link_db_in_single = single_note
            .internal_links
            .iter()
            .find(|l| l.target_export_id == note_db.id)
            .unwrap();
        assert!(
            !link_db_in_single.is_package_internal,
            "In single-note export, link to another note must not be marked internal"
        );

        // 11. Verify Roundtrip Validation & Import into Fresh Database
        let mut fresh_conn = init_connection(std::path::Path::new(":memory:")).unwrap();
        run_migrations(&mut fresh_conn).unwrap();
        let validated =
            ImportExportService::read_and_validate_file(&json_dest_file, ImportFormat::Json)
                .unwrap();
        assert!(validated.interchange_doc.is_some());

        // Importing the exported .json again no longer rebuilds notes from it: it is plain text
        let raw_paths = vec![json_dest_file.to_string_lossy().to_string()];
        let preview = ImportExportService::scan_candidates(&fresh_conn, &raw_paths).unwrap();
        assert_eq!(preview.candidates.len(), 1);
        assert!(preview.candidates[0].warnings.is_empty());

        let import_summary = ImportExportService::execute_import(
            &mut fresh_conn,
            ImportRequest {
                operation_id: None,
                candidates: vec![ImportCandidateOverride {
                    id: preview.candidates[0].id.clone(),
                    file_path: preview.candidates[0].file_path.clone(),
                    selected: true,
                    custom_title: None,
                }],
                options: ImportOptions {
                    target_notebook_id: None,
                    duplicate_policy: DuplicatePolicy::ImportAsNew,
                },
            },
        )
        .unwrap();
        assert_eq!(import_summary.imported_count, 1);
        let imported_notes = NoteRepository::list(&fresh_conn, false).unwrap();
        assert_eq!(imported_notes.len(), 1);
        assert_eq!(imported_notes[0].format, "txt");
        assert!(imported_notes[0].content.contains("System Design"));

        // 12. Verify Nesting Depth Enforcement (Max 7 levels)
        let deep_json = temp_dir.join("deep_nesting.json");
        let invalid_deep_doc = InterchangeDocument {
            schema: None,
            app: "personal-notepad".to_string(),
            format: "personal-notepad-interchange".to_string(),
            version: "1.0".to_string(),
            exported_at: chrono::Utc::now().to_rfc3339(),
            note_count: 1,
            internal_link_policy: None,
            attachment_policy: None,
            notes: vec![InterchangeNote {
                export_id: "deep-1".to_string(),
                title: "Deep Note".to_string(),
                content: "Content".to_string(),
                format: "txt".to_string(),
                notebook_path: Some("L1/L2/L3/L4/L5/L6/L7/L8".to_string()),
                tags: vec![],
                is_favorite: false,
                is_pinned: false,
                created_at: None,
                modified_at: None,
                attachments_omitted_count: None,
                internal_links: vec![],
            }],
        };
        std::fs::write(
            &deep_json,
            serde_json::to_vec_pretty(&invalid_deep_doc).unwrap(),
        )
        .unwrap();

        let deep_err = ImportExportService::read_and_validate_file(&deep_json, ImportFormat::Json)
            .unwrap_err();
        assert!(deep_err
            .to_string()
            .contains("exceeding maximum nesting depth of 7 levels"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_task_17_safe_filenames_and_collision_handling_suite() {
        use crate::storage::database::init_connection;
        use crate::storage::migrations::run_migrations;
        use crate::storage::models::{CreateNoteDto, CreateNotebookDto};

        let mut conn = init_connection(std::path::Path::new(":memory:")).unwrap();
        run_migrations(&mut conn).unwrap();

        let temp_dir =
            std::env::temp_dir().join(format!("notepad_task_17_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();

        // 1. Sanitization: Illegal Characters & Control Characters
        let dirty_title =
            "Report\u{0000}\u{001F} <2026> : \"Confidential\" / *Draft* | Status? \\ Final";
        let sanitized_dirty = ImportExportService::sanitize_filename(dirty_title);
        assert_eq!(
            sanitized_dirty,
            "Report 2026  Confidential  Draft  Status  Final"
        );

        // 2. Sanitization: Leading & Trailing Dots and Spaces
        assert_eq!(
            ImportExportService::sanitize_filename(".hidden_note"),
            "hidden_note"
        );
        assert_eq!(
            ImportExportService::sanitize_filename("...triple_dot"),
            "triple_dot"
        );
        assert_eq!(
            ImportExportService::sanitize_filename("note_trailing_dot."),
            "note_trailing_dot"
        );
        assert_eq!(
            ImportExportService::sanitize_filename("note_trailing_dots...   "),
            "note_trailing_dots"
        );
        assert_eq!(ImportExportService::sanitize_filename("."), "Untitled Note");
        assert_eq!(
            ImportExportService::sanitize_filename(".."),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::sanitize_filename("..."),
            "Untitled Note"
        );
        assert_eq!(
            ImportExportService::sanitize_filename("   "),
            "Untitled Note"
        );
        assert_eq!(ImportExportService::sanitize_filename(""), "Untitled Note");

        // 3. Sanitization: Windows Reserved Device Names
        assert_eq!(ImportExportService::sanitize_filename("CON"), "_CON");
        assert_eq!(ImportExportService::sanitize_filename("con"), "_con");
        assert_eq!(ImportExportService::sanitize_filename("PRN"), "_PRN");
        assert_eq!(ImportExportService::sanitize_filename("aux"), "_aux");
        assert_eq!(ImportExportService::sanitize_filename("NUL"), "_NUL");
        assert_eq!(ImportExportService::sanitize_filename("COM1"), "_COM1");
        assert_eq!(ImportExportService::sanitize_filename("com9"), "_com9");
        assert_eq!(ImportExportService::sanitize_filename("lpt1"), "_lpt1");
        assert_eq!(ImportExportService::sanitize_filename("LPT9"), "_LPT9");
        // Non-reserved names that happen to start or end with reserved substrings must not be altered
        assert_eq!(
            ImportExportService::sanitize_filename("Conference Notes"),
            "Conference Notes"
        );
        assert_eq!(ImportExportService::sanitize_filename("Pronto"), "Pronto");
        assert_eq!(
            ImportExportService::sanitize_filename("Auxiliary Motor"),
            "Auxiliary Motor"
        );
        assert_eq!(ImportExportService::sanitize_filename("Nullify"), "Nullify");

        // 4. Sanitization: Unicode Preservation
        let unicode_title = "Notes 🚀 2026 日本語 हिन्दी Русский";
        assert_eq!(
            ImportExportService::sanitize_filename(unicode_title),
            unicode_title
        );

        // 5. Sanitization: Length Limit Truncation (180 chars)
        let long_title = "a".repeat(250);
        let sanitized_long = ImportExportService::sanitize_filename(&long_title);
        assert_eq!(sanitized_long.chars().count(), 180);

        // 6. Path Validation: Traversal & Empty & Internal Database
        assert!(matches!(
            ImportExportService::validate_destination_path(Path::new("")),
            Err(StorageError::Validation(_))
        ));
        assert!(matches!(
            ImportExportService::validate_destination_path(Path::new("   ")),
            Err(StorageError::Validation(_))
        ));
        assert!(matches!(
            ImportExportService::validate_destination_path(Path::new("folder/../escape.txt")),
            Err(StorageError::Validation(_))
        ));
        assert!(matches!(
            ImportExportService::validate_destination_path(Path::new("../escape.txt")),
            Err(StorageError::Validation(_))
        ));
        assert!(matches!(
            ImportExportService::validate_destination_path(Path::new("folder\\..\\escape.txt")),
            Err(StorageError::Validation(_))
        ));
        assert!(matches!(
            ImportExportService::validate_destination_path(Path::new("..\\escape.txt")),
            Err(StorageError::Validation(_))
        ));
        assert!(matches!(
            ImportExportService::validate_destination_path(Path::new("database.sqlite")),
            Err(StorageError::Validation(_))
        ));
        assert!(matches!(
            ImportExportService::validate_destination_path(Path::new("/some/path/database.sqlite")),
            Err(StorageError::Validation(_))
        ));
        assert!(matches!(
            ImportExportService::validate_destination_path(Path::new(
                "/some/path/database.sqlite-wal"
            )),
            Err(StorageError::Validation(_))
        ));
        assert!(
            ImportExportService::validate_destination_path(Path::new("/valid/path/note.txt"))
                .is_ok()
        );

        // 7. Single Note Export: Destination Collision Handling
        let sample_note = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Collision Note".to_string()),
                content: Some("First version content.".to_string()),
                format: Some("txt".to_string()),
                notebook_id: None,
                is_favorite: Some(false),
                is_pinned: Some(false),
                description: None,
            },
        )
        .unwrap();

        let single_file_path = temp_dir.join("single_collision.txt");
        std::fs::write(&single_file_path, "Pre-existing content on disk").unwrap();

        // 7a. Overwrite = false returns Conflict error
        let conflict_err = ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: sample_note.id.clone(),
                format: ExportFormat::Txt,
                destination_path: single_file_path.to_string_lossy().to_string(),
                overwrite: false,
            },
        )
        .unwrap_err();
        assert!(matches!(conflict_err, StorageError::Conflict(_)));
        assert_eq!(
            std::fs::read_to_string(&single_file_path).unwrap(),
            "Pre-existing content on disk"
        );

        // 7b. Overwrite = true succeeds and replaces existing file
        let overwrite_res = ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: sample_note.id.clone(),
                format: ExportFormat::Txt,
                destination_path: single_file_path.to_string_lossy().to_string(),
                overwrite: true,
            },
        )
        .unwrap();
        assert_eq!(overwrite_res.status, ExportItemStatus::Exported);
        assert_eq!(
            std::fs::read_to_string(&single_file_path).unwrap(),
            "First version content."
        );

        // 7c. Export to directory path returns Validation error
        let dir_err = ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: sample_note.id.clone(),
                format: ExportFormat::Txt,
                destination_path: temp_dir.to_string_lossy().to_string(),
                overwrite: true,
            },
        )
        .unwrap_err();
        assert!(matches!(dir_err, StorageError::Validation(_)));

        // 8. Batch Export TXT/MD: In-Batch and On-Disk Collision Avoidance
        let batch_nb = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: "BatchNB".to_string(),
                parent_id: None,
            },
        )
        .unwrap();

        let b_note_1 = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Team Meeting".to_string()),
                content: Some("First team meeting".to_string()),
                format: Some("txt".to_string()),
                notebook_id: Some(batch_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let b_note_2 = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Team Meeting".to_string()),
                content: Some("Second team meeting with same title".to_string()),
                format: Some("txt".to_string()),
                notebook_id: Some(batch_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let b_note_traversal = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("../../escape_plan".to_string()),
                content: Some("Traversal attempt content".to_string()),
                format: Some("txt".to_string()),
                notebook_id: Some(batch_nb.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let txt_batch_dir = temp_dir.join("batch_collision_txt");
        std::fs::create_dir_all(&txt_batch_dir).unwrap();
        // Create pre-existing file on disk for Team Meeting
        std::fs::write(
            txt_batch_dir.join("Team Meeting.txt"),
            "Pre-existing on disk",
        )
        .unwrap();

        let batch_txt_summary = ImportExportService::export_notes_batch(
            &conn,
            ExportBatchRequest {
                operation_id: None,
                scope: Some(ExportScope::SelectedNotes {
                    note_ids: vec![
                        b_note_1.id.clone(),
                        b_note_2.id.clone(),
                        b_note_traversal.id.clone(),
                    ],
                }),
                note_ids: vec![],
                format: ExportFormat::Txt,
                destination_dir: txt_batch_dir.to_string_lossy().to_string(),
                destination_file: None,
                include_metadata: false,
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(batch_txt_summary.exported_count, 3);
        // Pre-existing file on disk remains intact:
        assert_eq!(
            std::fs::read_to_string(txt_batch_dir.join("Team Meeting.txt")).unwrap(),
            "Pre-existing on disk"
        );
        // Note 1 gets (1) suffix because disk file exists
        assert!(txt_batch_dir.join("Team Meeting (1).txt").exists());
        assert_eq!(
            std::fs::read_to_string(txt_batch_dir.join("Team Meeting (1).txt")).unwrap(),
            "First team meeting"
        );
        // Note 2 gets (2) suffix because Note 1 took (1)
        assert!(txt_batch_dir.join("Team Meeting (2).txt").exists());
        assert_eq!(
            std::fs::read_to_string(txt_batch_dir.join("Team Meeting (2).txt")).unwrap(),
            "Second team meeting with same title"
        );
        // Traversal attempt is sanitized to escape_plan.txt inside dest_dir
        assert!(txt_batch_dir.join("escape_plan.txt").exists());
        assert!(
            !temp_dir.join("escape_plan.txt").exists(),
            "Must not have escaped destination directory"
        );

        // 9. Batch Export JSON: File Collision Handling
        let json_target_file = temp_dir.join("batch_export.json");
        std::fs::write(&json_target_file, "Pre-existing JSON").unwrap();

        // 9a. Explicit destination_file already exists and overwrite = false -> Conflict
        let json_conflict_err = ImportExportService::export_notes_batch(
            &conn,
            ExportBatchRequest {
                operation_id: None,
                scope: Some(ExportScope::SelectedNotes {
                    note_ids: vec![sample_note.id.clone()],
                }),
                note_ids: vec![],
                format: ExportFormat::Json,
                destination_dir: temp_dir.to_string_lossy().to_string(),
                destination_file: Some(json_target_file.to_string_lossy().to_string()),
                include_metadata: true,
                overwrite: false,
            },
        )
        .unwrap_err();
        assert!(matches!(json_conflict_err, StorageError::Conflict(_)));
        assert_eq!(
            std::fs::read_to_string(&json_target_file).unwrap(),
            "Pre-existing JSON"
        );

        // 9b. Explicit destination_file already exists and overwrite = true -> Replaced
        let json_overwrite_res = ImportExportService::export_notes_batch(
            &conn,
            ExportBatchRequest {
                operation_id: None,
                scope: Some(ExportScope::SelectedNotes {
                    note_ids: vec![sample_note.id.clone()],
                }),
                note_ids: vec![],
                format: ExportFormat::Json,
                destination_dir: temp_dir.to_string_lossy().to_string(),
                destination_file: Some(json_target_file.to_string_lossy().to_string()),
                include_metadata: true,
                overwrite: true,
            },
        )
        .unwrap();
        assert_eq!(json_overwrite_res.exported_count, 1);
        let overwritten_json = std::fs::read_to_string(&json_target_file).unwrap();
        assert!(overwritten_json.contains("Collision Note"));

        // 9c. Default export.json in directory already exists -> Automatically increments to export (1).json
        let auto_json_dir = temp_dir.join("auto_json_dir");
        std::fs::create_dir_all(&auto_json_dir).unwrap();
        std::fs::write(
            auto_json_dir.join("export.json"),
            "Pre-existing default export",
        )
        .unwrap();

        let auto_json_res = ImportExportService::export_notes_batch(
            &conn,
            ExportBatchRequest {
                operation_id: None,
                scope: Some(ExportScope::SelectedNotes {
                    note_ids: vec![sample_note.id.clone()],
                }),
                note_ids: vec![],
                format: ExportFormat::Json,
                destination_dir: auto_json_dir.to_string_lossy().to_string(),
                destination_file: None,
                include_metadata: true,
                overwrite: false,
            },
        )
        .unwrap();
        assert_eq!(auto_json_res.exported_count, 1);
        assert_eq!(
            std::fs::read_to_string(auto_json_dir.join("export.json")).unwrap(),
            "Pre-existing default export"
        );
        assert!(auto_json_dir.join("export (1).json").exists());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_task_18_safe_and_reliable_file_writing_suite() {
        use crate::storage::database::init_connection;
        use crate::storage::migrations::run_migrations;
        use crate::storage::models::CreateNoteDto;

        let mut conn = init_connection(std::path::Path::new(":memory:")).unwrap();
        run_migrations(&mut conn).unwrap();

        let temp_dir =
            std::env::temp_dir().join(format!("notepad_task_18_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();

        // 1. Direct write_file_atomically: creates file and parent directories
        let nested_dest = temp_dir.join("nested/folder/atomic_note.txt");
        let initial_payload = b"Atomic export content version 1";
        ImportExportService::write_file_atomically(&nested_dest, initial_payload).unwrap();
        assert_eq!(std::fs::read(&nested_dest).unwrap(), initial_payload);

        // Verify no .tmp_* or *.part files remain
        let parent_dir = nested_dest.parent().unwrap();
        let entries: Vec<_> = std::fs::read_dir(parent_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0], "atomic_note.txt");
        assert!(!entries.iter().any(|name| name.starts_with(".tmp_")));

        // 2. Atomic replacement: overwrites existing file safely
        let updated_payload = b"Atomic export content version 2 (updated)";
        ImportExportService::write_file_atomically(&nested_dest, updated_payload).unwrap();
        assert_eq!(std::fs::read(&nested_dest).unwrap(), updated_payload);

        // 3. Error safety: existing file is preserved if write fails
        let protected_file = temp_dir.join("protected_note.txt");
        let safe_original_content = "Critical original document content.";
        std::fs::write(&protected_file, safe_original_content).unwrap();

        // Attempting to treat a file as a directory should fail
        let invalid_dest = protected_file.join("sub_invalid.txt");
        let err =
            ImportExportService::write_file_atomically(&invalid_dest, b"Should fail").unwrap_err();
        assert!(matches!(
            err,
            StorageError::Io(_) | StorageError::Validation(_)
        ));
        // Original file must remain completely intact
        assert_eq!(
            std::fs::read_to_string(&protected_file).unwrap(),
            safe_original_content
        );

        // 4. Reject directory destinations
        let dir_dest_err =
            ImportExportService::write_file_atomically(&temp_dir, b"Data").unwrap_err();
        assert!(matches!(dir_dest_err, StorageError::Validation(_)));

        // 5. Single Note Export via Service: verifies end-to-end atomic write
        let note = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Reliable Note".to_string()),
                content: Some("# Reliable Note\n\nVerbatim export content.".to_string()),
                format: Some("md".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        let single_dest = temp_dir.join("reliable_note.md");
        let export_res = ImportExportService::export_single_note(
            &conn,
            ExportSingleNoteRequest {
                note_id: note.id.clone(),
                format: ExportFormat::Md,
                destination_path: single_dest.to_string_lossy().to_string(),
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(export_res.status, ExportItemStatus::Exported);
        assert_eq!(
            std::fs::read_to_string(&single_dest).unwrap(),
            "# Reliable Note\n\nVerbatim export content."
        );

        // 6. Database Immutability Invariant:
        // Verifies the database is NEVER mutated merely because an export file was written
        let note_in_db = NoteRepository::get_by_id(&conn, &note.id).unwrap().unwrap();
        assert_eq!(note_in_db.title, note.title);
        assert_eq!(note_in_db.content, note.content);
        assert_eq!(note_in_db.modified_at, note.modified_at);
        assert_eq!(note_in_db.created_at, note.created_at);

        // 7. Multi-Note Batch Export: Independent commitment
        let note_2 = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Second Reliable Note".to_string()),
                content: Some("Second note content.".to_string()),
                format: Some("txt".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        let batch_dest_dir = temp_dir.join("batch_reliable_txt");
        let batch_res = ImportExportService::export_notes_batch(
            &conn,
            ExportBatchRequest {
                operation_id: None,
                scope: Some(ExportScope::SelectedNotes {
                    note_ids: vec![note.id.clone(), note_2.id.clone()],
                }),
                note_ids: vec![],
                format: ExportFormat::Txt,
                destination_dir: batch_dest_dir.to_string_lossy().to_string(),
                destination_file: None,
                include_metadata: false,
                overwrite: false,
            },
        )
        .unwrap();

        assert_eq!(batch_res.exported_count, 2);
        assert_eq!(batch_res.failed_count, 0);
        assert!(batch_dest_dir.join("Reliable Note.txt").exists());
        assert!(batch_dest_dir.join("Second Reliable Note.txt").exists());

        // Verify no leftover .tmp_* files
        let batch_entries: Vec<_> = std::fs::read_dir(&batch_dest_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(batch_entries.len(), 2);
        assert!(!batch_entries.iter().any(|name| name.starts_with(".tmp_")));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_task_19_progress_cancellation_and_summaries_suite() {
        use crate::storage::database::init_connection;
        use crate::storage::migrations::run_migrations;
        use crate::storage::models::{
            CreateNoteDto, DuplicatePolicy, ExportBatchRequest, ExportFormat, ExportItemStatus,
            ExportScope, ImportCandidateOverride, ImportItemStatus, ImportOptions, ImportRequest,
            ImportSummary, OperationOutcome,
        };

        // 1. Cancellation registry functions test
        let op_id = "op-cancel-test-123";
        assert!(!ImportExportService::is_operation_cancelled(Some(op_id)));
        assert!(ImportExportService::cancel_operation(op_id));
        assert!(ImportExportService::is_operation_cancelled(Some(op_id)));
        ImportExportService::clear_operation(Some(op_id));
        assert!(!ImportExportService::is_operation_cancelled(Some(op_id)));

        // 2. OperationOutcome calculation categorization tests
        // Full Success
        let s_full = ImportSummary {
            total_processed: 2,
            imported_count: 2,
            skipped_count: 0,
            failed_count: 0,
            cancelled_count: 0,
            outcome: None,
            results: vec![],
            duration_ms: 10,
        };
        assert_eq!(s_full.calculate_outcome(), OperationOutcome::FullSuccess);

        // Success with warnings
        let s_warn = ImportSummary {
            total_processed: 2,
            imported_count: 1,
            skipped_count: 1,
            failed_count: 0,
            cancelled_count: 0,
            outcome: None,
            results: vec![],
            duration_ms: 10,
        };
        assert_eq!(
            s_warn.calculate_outcome(),
            OperationOutcome::SuccessWithWarnings
        );

        // Partial Success
        let s_partial = ImportSummary {
            total_processed: 2,
            imported_count: 1,
            skipped_count: 0,
            failed_count: 1,
            cancelled_count: 0,
            outcome: None,
            results: vec![],
            duration_ms: 10,
        };
        assert_eq!(
            s_partial.calculate_outcome(),
            OperationOutcome::PartialSuccess
        );

        // Total Failure
        let s_fail = ImportSummary {
            total_processed: 2,
            imported_count: 0,
            skipped_count: 0,
            failed_count: 2,
            cancelled_count: 0,
            outcome: None,
            results: vec![],
            duration_ms: 10,
        };
        assert_eq!(s_fail.calculate_outcome(), OperationOutcome::TotalFailure);

        // Cancelled
        let s_cancel = ImportSummary {
            total_processed: 2,
            imported_count: 1,
            skipped_count: 0,
            failed_count: 0,
            cancelled_count: 1,
            outcome: None,
            results: vec![],
            duration_ms: 10,
        };
        assert_eq!(s_cancel.calculate_outcome(), OperationOutcome::Cancelled);

        // 3. Import cancellation and progress tracking test
        let mut conn = init_connection(std::path::Path::new(":memory:")).unwrap();
        run_migrations(&mut conn).unwrap();

        let temp_dir =
            std::env::temp_dir().join(format!("notepad_task_19_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();

        let file_1 = temp_dir.join("file_1.txt");
        let file_2 = temp_dir.join("file_2.txt");
        let file_3 = temp_dir.join("file_3.txt");
        std::fs::write(&file_1, "Note 1 content").unwrap();
        std::fs::write(&file_2, "Note 2 content").unwrap();
        std::fs::write(&file_3, "Note 3 content").unwrap();

        let import_op_id = format!("import-op-{}", uuid::Uuid::new_v4());
        let mut import_progress_events = Vec::new();

        let import_req = ImportRequest {
            operation_id: Some(import_op_id.clone()),
            candidates: vec![
                ImportCandidateOverride {
                    id: "cand-1".to_string(),
                    file_path: file_1.to_string_lossy().to_string(),
                    selected: true,
                    custom_title: Some("Imported First".to_string()),
                },
                ImportCandidateOverride {
                    id: "cand-2".to_string(),
                    file_path: file_2.to_string_lossy().to_string(),
                    selected: true,
                    custom_title: Some("Imported Second".to_string()),
                },
                ImportCandidateOverride {
                    id: "cand-3".to_string(),
                    file_path: file_3.to_string_lossy().to_string(),
                    selected: true,
                    custom_title: Some("Imported Third".to_string()),
                },
            ],
            options: ImportOptions {
                target_notebook_id: None,
                duplicate_policy: DuplicatePolicy::ImportAsNew,
            },
        };

        let op_clone = import_op_id.clone();
        let import_summary =
            ImportExportService::execute_import_with_progress(&mut conn, import_req, |prog| {
                import_progress_events.push(prog.clone());
                // Trigger cancellation after first file is processed
                if prog.current_index == 1 && prog.imported_count == 1 {
                    ImportExportService::cancel_operation(&op_clone);
                }
            })
            .unwrap();

        assert_eq!(import_summary.imported_count, 1);
        assert_eq!(import_summary.cancelled_count, 2);
        assert_eq!(import_summary.failed_count, 0);
        assert_eq!(import_summary.outcome, Some(OperationOutcome::Cancelled));
        assert_eq!(import_summary.results.len(), 3);
        assert_eq!(import_summary.results[0].status, ImportItemStatus::Imported);
        assert_eq!(
            import_summary.results[1].status,
            ImportItemStatus::Cancelled
        );
        assert_eq!(
            import_summary.results[2].status,
            ImportItemStatus::Cancelled
        );
        assert!(!import_progress_events.is_empty());

        // Safe boundary verification: Note 1 must remain intact and committed in database
        let imported_note = NoteRepository::get_by_id(
            &conn,
            import_summary.results[0].created_note_id.as_ref().unwrap(),
        )
        .unwrap();
        assert!(imported_note.is_some());
        assert_eq!(imported_note.unwrap().title, "Imported First");

        // Notes 2 and 3 must not exist in DB
        let all_notes = NoteRepository::list(&conn, false).unwrap();
        assert_eq!(all_notes.len(), 1);

        // 4. Batch export cancellation and progress tracking test
        let note_a = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Note Alpha".to_string()),
                content: Some("Alpha content".to_string()),
                format: Some("txt".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        let note_b = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Note Beta".to_string()),
                content: Some("Beta content".to_string()),
                format: Some("txt".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        let note_c = NoteRepository::create(
            &conn,
            CreateNoteDto {
                title: Some("Note Gamma".to_string()),
                content: Some("Gamma content".to_string()),
                format: Some("txt".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        let export_dest_dir = temp_dir.join("export_cancel_dir");
        let export_op_id = format!("export-op-{}", uuid::Uuid::new_v4());
        let mut export_progress_events = Vec::new();

        let op_clone_exp = export_op_id.clone();
        let export_summary = ImportExportService::export_notes_batch_with_progress(
            &conn,
            ExportBatchRequest {
                operation_id: Some(export_op_id),
                scope: Some(ExportScope::SelectedNotes {
                    note_ids: vec![note_a.id.clone(), note_b.id.clone(), note_c.id.clone()],
                }),
                note_ids: vec![],
                format: ExportFormat::Txt,
                destination_dir: export_dest_dir.to_string_lossy().to_string(),
                destination_file: None,
                include_metadata: false,
                overwrite: false,
            },
            |prog| {
                export_progress_events.push(prog.clone());
                // Trigger cancellation after first note is exported
                if prog.current_index == 1 && prog.exported_count == 1 {
                    ImportExportService::cancel_operation(&op_clone_exp);
                }
            },
        )
        .unwrap();

        assert_eq!(export_summary.exported_count, 1);
        assert_eq!(export_summary.cancelled_count, 2);
        assert_eq!(export_summary.outcome, Some(OperationOutcome::Cancelled));
        assert_eq!(export_summary.results[0].status, ExportItemStatus::Exported);
        assert_eq!(
            export_summary.results[1].status,
            ExportItemStatus::Cancelled
        );
        assert_eq!(
            export_summary.results[2].status,
            ExportItemStatus::Cancelled
        );

        // Safe boundary verification: Note Alpha file remains intact on disk
        assert!(export_dest_dir.join("Note Alpha.txt").exists());
        assert_eq!(
            std::fs::read_to_string(export_dest_dir.join("Note Alpha.txt")).unwrap(),
            "Alpha content"
        );

        // Cancelled notes must NOT exist on disk
        assert!(!export_dest_dir.join("Note Beta.txt").exists());
        assert!(!export_dest_dir.join("Note Gamma.txt").exists());

        // Database remains unmutated
        assert!(NoteRepository::get_by_id(&conn, &note_b.id)
            .unwrap()
            .is_some());
        assert!(NoteRepository::get_by_id(&conn, &note_c.id)
            .unwrap()
            .is_some());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_task_12_failure_safe_unit_invariants() {
        let mut conn = setup_test_db();

        let temp_dir =
            std::env::temp_dir().join(format!("test_task12_unit_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();

        // 1. Non-regular file rejection (directories, FIFOs, special devices)
        let sub_dir = temp_dir.join("a_directory");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let read_res = ImportExportService::read_and_validate_file(&sub_dir, ImportFormat::Txt);
        assert!(read_res.is_err());
        assert!(read_res
            .unwrap_err()
            .to_string()
            .contains("not a regular file"));

        // 2. Batch limit check in execute_import (> 500 candidates)
        let oversized_candidates: Vec<ImportCandidateOverride> = (0..501)
            .map(|i| ImportCandidateOverride {
                id: format!("cand-{i}"),
                file_path: format!("/tmp/fake_{i}.txt"),
                selected: true,
                custom_title: Some(format!("Fake {i}")),
            })
            .collect();

        let req = ImportRequest {
            candidates: oversized_candidates,
            options: ImportOptions::default(),
            operation_id: None,
        };
        let err = ImportExportService::execute_import(&mut conn, req).unwrap_err();
        assert!(matches!(err, StorageError::Validation(_)));
        assert!(err
            .to_string()
            .contains("exceeds maximum allowed limit of 500 files"));

        // 3. Destination atomic write to directory error
        let dir_dest = temp_dir.join("dir_target");
        std::fs::create_dir_all(&dir_dest).unwrap();
        let atomic_err =
            ImportExportService::write_file_atomically(&dir_dest, b"test content").unwrap_err();
        assert!(matches!(atomic_err, StorageError::Validation(_)));
        assert!(atomic_err
            .to_string()
            .contains("is a directory, not a file"));

        // 4. Validate destination path traversal across separators
        assert!(
            ImportExportService::validate_destination_path(Path::new("normal/dest/note.txt"))
                .is_ok()
        );
        assert!(
            ImportExportService::validate_destination_path(Path::new("..\\outside.txt")).is_err()
        );
        assert!(
            ImportExportService::validate_destination_path(Path::new("../outside.txt")).is_err()
        );
        assert!(
            ImportExportService::validate_destination_path(Path::new("sub\\..\\outside.txt"))
                .is_err()
        );
        assert!(
            ImportExportService::validate_destination_path(Path::new("sub/../outside.txt"))
                .is_err()
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_encrypted_duplicate_index_and_intra_batch_dedup() {
        use crate::storage::crypto::{
            generate_dek, generate_salt, EncryptionMetadata, KdfConfig, WrappedKey,
            ENCRYPTION_METADATA_KEY,
        };
        use crate::storage::repositories::SettingsRepository;

        let mut conn = Connection::open_in_memory().unwrap();
        crate::storage::migrations::run_migrations(&mut conn).unwrap();
        let dek = generate_dek();

        // Mark DB as encrypted using valid metadata
        let meta = EncryptionMetadata::new(
            KdfConfig::default_profile(generate_salt()),
            WrappedKey::new(&[0u8; 12], &[0u8; 32], &[0u8; 16]),
        );
        SettingsRepository::set(&conn, ENCRYPTION_METADATA_KEY, &meta.to_json().unwrap()).unwrap();

        // Seed encrypted active notes + one trashed note
        let existing = NoteRepository::create_with_key(
            &conn,
            CreateNoteDto {
                title: Some("Alpha".to_string()),
                description: None,
                content: Some("Secret body alpha".to_string()),
                format: Some("txt".to_string()),
                notebook_id: None,
                is_favorite: Some(false),
                is_pinned: Some(false),
            },
            Some(&dek),
        )
        .unwrap();
        let trashed = NoteRepository::create_with_key(
            &conn,
            CreateNoteDto {
                title: Some("Trashed".to_string()),
                description: None,
                content: Some("Old deleted secret".to_string()),
                format: Some("txt".to_string()),
                notebook_id: None,
                is_favorite: Some(false),
                is_pinned: Some(false),
            },
            Some(&dek),
        )
        .unwrap();
        NoteRepository::soft_delete_with_key(&conn, &trashed.id, Some(&dek)).unwrap();

        let _blank = NoteRepository::create_with_key(
            &conn,
            CreateNoteDto {
                title: Some("EmptyOne".to_string()),
                description: None,
                content: Some("   ".to_string()),
                format: Some("txt".to_string()),
                notebook_id: None,
                is_favorite: Some(false),
                is_pinned: Some(false),
            },
            Some(&dek),
        )
        .unwrap();

        // Locked check rejects missing key
        assert!(matches!(
            ImportExportService::check_duplicate_with_key(
                &conn,
                "Alpha",
                "Secret body alpha",
                None
            ),
            Err(StorageError::Crypto(_))
        ));

        // ExactMatch, ContentMatch, TitleCollisionOnly, whitespace non-content match, trashed ignored
        assert_eq!(
            ImportExportService::check_duplicate_with_key(
                &conn,
                "Alpha",
                "Secret body alpha",
                Some(&dek)
            )
            .unwrap(),
            DuplicateMatch::ExactMatch {
                existing_id: existing.id.clone(),
                existing_title: "Alpha".to_string(),
            }
        );
        assert_eq!(
            ImportExportService::check_duplicate_with_key(
                &conn,
                "Renamed Alpha",
                "Secret body alpha",
                Some(&dek)
            )
            .unwrap(),
            DuplicateMatch::ContentMatch {
                existing_id: existing.id.clone(),
                existing_title: "Alpha".to_string(),
            }
        );
        assert_eq!(
            ImportExportService::check_duplicate_with_key(
                &conn,
                "Alpha",
                "Different body",
                Some(&dek)
            )
            .unwrap(),
            DuplicateMatch::TitleCollisionOnly {
                existing_id: existing.id.clone(),
                existing_title: "Alpha".to_string(),
            }
        );
        assert_eq!(
            ImportExportService::check_duplicate_with_key(&conn, "OtherEmpty", "   ", Some(&dek))
                .unwrap(),
            DuplicateMatch::None
        );
        assert_eq!(
            ImportExportService::check_duplicate_with_key(
                &conn,
                "Trashed",
                "Old deleted secret",
                Some(&dek)
            )
            .unwrap(),
            DuplicateMatch::None
        );

        // Scan and execute batch including intra-batch duplicate files
        let temp_dir =
            std::env::temp_dir().join(format!("test_enc_dup_idx_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();

        let f_exact = temp_dir.join("Alpha.txt");
        std::fs::write(&f_exact, "Secret body alpha").unwrap();
        let f_content = temp_dir.join("CopyOfAlpha.txt");
        std::fs::write(&f_content, "Secret body alpha").unwrap();
        let f_title_only = temp_dir.join("Alpha_other.txt");
        std::fs::write(&f_title_only, "Unique alpha content").unwrap();
        let f_batch_1 = temp_dir.join("BatchNote1.txt");
        std::fs::write(&f_batch_1, "Fresh batch body").unwrap();
        let f_batch_2 = temp_dir.join("BatchNote2.txt");
        std::fs::write(&f_batch_2, "Fresh batch body").unwrap();

        let preview = ImportExportService::scan_candidates_with_key(
            &conn,
            &[
                f_exact.to_string_lossy().into_owned(),
                f_content.to_string_lossy().into_owned(),
                f_title_only.to_string_lossy().into_owned(),
                f_batch_1.to_string_lossy().into_owned(),
                f_batch_2.to_string_lossy().into_owned(),
            ],
            Some(&dek),
        )
        .unwrap();
        assert_eq!(preview.duplicate_files, 2); // f_exact + f_content

        let req = ImportRequest {
            candidates: vec![
                ImportCandidateOverride {
                    id: "c1".to_string(),
                    file_path: f_exact.to_string_lossy().into_owned(),
                    selected: true,
                    custom_title: Some("Alpha".to_string()),
                },
                ImportCandidateOverride {
                    id: "c2".to_string(),
                    file_path: f_content.to_string_lossy().into_owned(),
                    selected: true,
                    custom_title: Some("CopyOfAlpha".to_string()),
                },
                ImportCandidateOverride {
                    id: "c3".to_string(),
                    file_path: f_title_only.to_string_lossy().into_owned(),
                    selected: true,
                    custom_title: Some("Alpha".to_string()), // Title collision only -> must import
                },
                ImportCandidateOverride {
                    id: "c4".to_string(),
                    file_path: f_batch_1.to_string_lossy().into_owned(),
                    selected: true,
                    custom_title: Some("Batch First".to_string()),
                },
                ImportCandidateOverride {
                    id: "c5".to_string(),
                    file_path: f_batch_2.to_string_lossy().into_owned(),
                    selected: true,
                    custom_title: Some("Batch Second".to_string()), // Same body as c4 -> must skip
                },
            ],
            options: ImportOptions {
                target_notebook_id: None,
                duplicate_policy: DuplicatePolicy::SkipExact,
            },
            operation_id: None,
        };

        let summary = ImportExportService::execute_import_with_key(&mut conn, req, Some(&dek))
            .unwrap();
        assert_eq!(summary.imported_count, 2); // c3 + c4
        assert_eq!(summary.skipped_count, 3); // c1 + c2 + c5
        assert_eq!(summary.failed_count, 0);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
