mod common;

use common::TestAppDir;
use personal_notepad_lib::storage::crypto::SecretBytes;
use personal_notepad_lib::storage::models::{
    CreateNoteDto, CreateNotebookDto, ExportScope, TreeNotesQueryOptions, TreeSortOrder,
};
use personal_notepad_lib::storage::repositories::{
    NoteRepository, NotebookRepository, TagRepository,
};
use personal_notepad_lib::storage::services::ImportExportService;
use personal_notepad_lib::storage::{init_connection, run_migrations, MAX_NOTE_TITLE_CHARS};
use rusqlite::{params, Connection};

fn open_test_db() -> (TestAppDir, Connection) {
    let dir = TestAppDir::new();
    let mut conn = init_connection(&dir.paths.database_file).expect("init test db");
    run_migrations(&mut conn).expect("run migrations");
    (dir, conn)
}

fn explain_plan(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .expect("prepare explain");
    stmt.query_map([], |row| row.get::<_, String>(3))
        .expect("query explain")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect explain")
}

#[test]
fn tree_items_support_all_filters_pagination_and_attachment_counts() {
    let (_dir, conn) = open_test_db();
    let nb = NotebookRepository::create(
        &conn,
        CreateNotebookDto {
            name: "Work".to_string(),
            parent_id: None,
        },
    )
    .expect("create notebook");
    let tag = TagRepository::create(&conn, "rust").expect("create tag");

    let n_a = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("zebra".to_string()),
            description: Some("desc".to_string()),
            content: Some("body a".to_string()),
            format: Some("md".to_string()),
            notebook_id: Some(nb.id.clone()),
            is_favorite: Some(true),
            is_pinned: Some(false),
        },
    )
    .unwrap();
    let n_b = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("alpha".to_string()),
            description: None,
            content: Some("body b".to_string()),
            format: Some("txt".to_string()),
            notebook_id: Some(nb.id.clone()),
            is_favorite: Some(false),
            is_pinned: Some(true),
        },
    )
    .unwrap();
    let n_hidden = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("secret".to_string()),
            description: None,
            content: Some("hidden body".to_string()),
            format: Some("txt".to_string()),
            notebook_id: Some(nb.id.clone()),
            is_favorite: Some(true),
            is_pinned: Some(false),
        },
    )
    .unwrap();
    conn.execute(
        "UPDATE notes SET is_hidden = 1 WHERE id = ?1",
        params![n_hidden.id],
    )
    .unwrap();

    let n_unfiled = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("loose".to_string()),
            description: None,
            content: Some("loose body".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: Some(false),
            is_pinned: Some(false),
        },
    )
    .unwrap();
    let n_trash = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("old".to_string()),
            description: None,
            content: Some("old body".to_string()),
            format: Some("txt".to_string()),
            notebook_id: Some(nb.id.clone()),
            is_favorite: Some(false),
            is_pinned: Some(false),
        },
    )
    .unwrap();
    NoteRepository::soft_delete(&conn, &n_trash.id).unwrap();

    TagRepository::add_tag_to_note(&conn, &n_a.id, &tag.id).unwrap();
    TagRepository::add_tag_to_note(&conn, &n_hidden.id, &tag.id).unwrap();

    // Add 2 attachments for n_a
    for i in 0..2 {
        conn.execute(
            "INSERT INTO attachments (id, note_id, file_name, relative_path, mime_type, file_size, created_at, modified_at)
             VALUES (?1, ?2, ?3, ?4, 'text/plain', 10, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            params![format!("att-{i}"), n_a.id, format!("f{i}.txt"), format!("f{i}.txt")],
        )
        .unwrap();
    }

    // Notebook filter (hidden excluded by default, pinned first)
    let nb_items = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            notebook_id: Some(&nb.id),
            ..Default::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(nb_items.len(), 2);
    assert_eq!(nb_items[0].id, n_b.id);
    assert_eq!(nb_items[1].id, n_a.id);
    assert_eq!(nb_items[1].attachment_count, 2);
    assert_eq!(nb_items[0].attachment_count, 0);

    // Include hidden
    let nb_with_hidden = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            notebook_id: Some(&nb.id),
            include_hidden: true,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(nb_with_hidden.len(), 3);

    // Title sort keeps pinned first
    let nb_sorted_title = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            notebook_id: Some(&nb.id),
            include_hidden: true,
            sort: TreeSortOrder::Title,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    let titles: Vec<&str> = nb_sorted_title.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, vec!["alpha", "secret", "zebra"]);

    // Pagination
    let paged = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            notebook_id: Some(&nb.id),
            include_hidden: true,
            sort: TreeSortOrder::Title,
            limit: Some(1),
            offset: Some(1),
            ..Default::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(paged.len(), 1);
    assert_eq!(paged[0].id, n_hidden.id);

    // Unfiled
    let unfiled = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            unfiled_only: true,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(unfiled.len(), 1);
    assert_eq!(unfiled[0].id, n_unfiled.id);

    // Favorites
    let favs = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            favorites_only: true,
            include_hidden: false,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(favs.len(), 1);
    assert_eq!(favs[0].id, n_a.id);

    // Tag filter
    let tagged = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            tag_id: Some(&tag.id),
            include_hidden: false,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(tagged.len(), 1);
    assert_eq!(tagged[0].id, n_a.id);

    // Trash filter
    let trashed = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            trashed_only: true,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(trashed.len(), 1);
    assert_eq!(trashed[0].id, n_trash.id);
    assert!(trashed[0].is_deleted);
}

#[test]
fn tree_items_never_decrypt_body_preview_or_description_and_sort_encrypted_titles() {
    let (_dir, conn) = open_test_db();
    let dek = SecretBytes::new(vec![7u8; 32]);

    for (title, pinned) in [("Mango", false), ("Apple", false), ("Zebra", true)] {
        let note = NoteRepository::create_with_key(
            &conn,
            CreateNoteDto {
                title: Some(title.to_string()),
                description: Some("secret desc".to_string()),
                content: Some("large encrypted content".to_string()),
                format: Some("md".to_string()),
                notebook_id: None,
                is_favorite: Some(false),
                is_pinned: Some(pinned),
            },
            Some(&dek),
        )
        .unwrap();

        // Corrupt content, preview, and description with undecryptable ciphertext.
        // Tree query must still succeed cleanly, proving it never reads/decrypts those fields.
        conn.execute(
            "UPDATE notes SET content = 'enc:v1:corrupted', preview = 'enc:v1:corrupted', description = 'enc:v1:corrupted' WHERE id = ?1",
            params![note.id],
        )
        .unwrap();
    }

    let sorted = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            sort: TreeSortOrder::Title,
            limit: Some(10),
            offset: Some(0),
            ..Default::default()
        },
        Some(&dek),
    )
    .expect("tree listing must not touch corrupted body/preview/description");

    let titles: Vec<&str> = sorted.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, vec!["Zebra", "Apple", "Mango"]);

    // Verify pagination after encrypted title sort
    let page = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            sort: TreeSortOrder::Title,
            limit: Some(1),
            offset: Some(1),
            ..Default::default()
        },
        Some(&dek),
    )
    .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].title, "Apple");
}

#[test]
fn tree_queries_use_existing_covering_indexes_without_full_table_scan() {
    let (_dir, conn) = open_test_db();

    let cases = [
        (
            "all_notes",
            "SELECT n.id, n.title FROM notes n WHERE n.is_deleted = 0 AND n.is_hidden = 0 ORDER BY n.is_pinned DESC, n.modified_at DESC, n.id ASC LIMIT 50 OFFSET 0",
            "idx_notes_list_visible_sort_v2",
        ),
        (
            "notebook",
            "SELECT n.id, n.title FROM notes n WHERE n.is_deleted = 0 AND n.is_hidden = 0 AND n.notebook_id = 'nb-1' ORDER BY n.is_pinned DESC, n.modified_at DESC, n.id ASC LIMIT 50 OFFSET 0",
            "idx_notes_notebook_visible_list_v2",
        ),
        (
            "favorites",
            "SELECT n.id, n.title FROM notes n WHERE n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_favorite = 1 ORDER BY n.is_pinned DESC, n.modified_at DESC, n.id ASC LIMIT 50 OFFSET 0",
            "idx_notes_favorite_visible_list_v2",
        ),
        (
            "trash",
            "SELECT n.id, n.title FROM notes n WHERE n.is_deleted = 1 AND n.is_hidden = 0 ORDER BY COALESCE(n.deleted_at, n.modified_at) DESC, n.id ASC LIMIT 50 OFFSET 0",
            "idx_notes_trash_visible_order",
        ),
        (
            "tag",
            "SELECT n.id, n.title FROM notes n INNER JOIN note_tags nt ON nt.note_id = n.id WHERE nt.tag_id = 'tag-1' AND n.is_deleted = 0 AND n.is_hidden = 0 LIMIT 50 OFFSET 0",
            "idx_note_tags_tag_id",
        ),
    ];

    for (name, sql, expected_index) in cases {
        let plan = explain_plan(&conn, sql);
        let joined = plan.join(" | ");
        let uses_expected_or_auto = name == "tag"
            && (joined.contains(expected_index)
                || (joined.contains("SEARCH n USING INDEX")
                    && joined.contains("SEARCH nt USING COVERING INDEX sqlite_autoindex_note_tags_1")));
        assert!(
            joined.contains(expected_index) || uses_expected_or_auto,
            "Expected query '{name}' to use index '{expected_index}', got plan: {joined}"
        );
        assert!(
            !joined.contains("SCAN n"),
            "Unexpected full table scan for '{name}': {joined}"
        );
        assert!(
            !joined.contains("USE TEMP B-TREE FOR ORDER BY"),
            "Unexpected temp B-TREE sort for '{name}': {joined}"
        );
    }
}

#[test]
fn duplicate_note_copies_fields_tags_hidden_and_respects_encryption_and_title_limit() {
    let (_dir, mut conn) = open_test_db();
    let dek = SecretBytes::new(vec![9u8; 32]);
    let nb = NotebookRepository::create(
        &conn,
        CreateNotebookDto {
            name: "Specs".to_string(),
            parent_id: None,
        },
    )
    .unwrap();
    let tag = TagRepository::create(&conn, "spec").unwrap();

    let source = NoteRepository::create_with_key(
        &conn,
        CreateNoteDto {
            title: Some("Design Doc".to_string()),
            description: Some("<b>Key</b> summary".to_string()),
            content: Some("Full body content".to_string()),
            format: Some("md".to_string()),
            notebook_id: Some(nb.id.clone()),
            is_favorite: Some(true),
            is_pinned: Some(true),
        },
        Some(&dek),
    )
    .unwrap();
    conn.execute("UPDATE notes SET is_hidden = 1 WHERE id = ?1", params![source.id]).unwrap();
    TagRepository::add_tag_to_note(&conn, &source.id, &tag.id).unwrap();

    let dup = NoteRepository::duplicate_with_key(&mut conn, &source.id, Some(&dek)).unwrap();
    assert_ne!(dup.id, source.id);
    assert_eq!(dup.title, "Design Doc (Copy)");
    assert_eq!(dup.description, "<b>Key</b> summary");
    assert_eq!(dup.content, "Full body content");
    assert_eq!(dup.format, "md");
    assert_eq!(dup.notebook_id.as_deref(), Some(nb.id.as_str()));
    assert!(!dup.is_favorite, "Duplicate should not copy favorite flag");
    assert!(!dup.is_pinned, "Duplicate should not copy pinned flag");
    assert!(dup.is_hidden, "Duplicate must preserve hidden status");

    let dup_tags = TagRepository::get_tags_for_note(&conn, &dup.id).unwrap();
    assert_eq!(dup_tags.len(), 1);
    assert_eq!(dup_tags[0].id, tag.id);

    // Ensure re-reading encrypted duplicate roundtrips cleanly
    let fetched = NoteRepository::get_by_id_with_key(&conn, &dup.id, Some(&dek))
        .unwrap()
        .expect("duplicate exists");
    assert_eq!(fetched.title, "Design Doc (Copy)");
    assert_eq!(fetched.description, "<b>Key</b> summary");
    assert_eq!(fetched.content, "Full body content");

    // Verify 500-char title never overflows validation
    let long_title = "T".repeat(MAX_NOTE_TITLE_CHARS);
    let long_src = NoteRepository::create_with_key(
        &conn,
        CreateNoteDto {
            title: Some(long_title),
            description: None,
            content: Some("x".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: None,
            is_pinned: None,
        },
        None,
    )
    .unwrap();
    let long_dup = NoteRepository::duplicate_with_key(&mut conn, &long_src.id, None).unwrap();
    assert_eq!(long_dup.title.chars().count(), MAX_NOTE_TITLE_CHARS);
    assert!(long_dup.title.ends_with(" (Copy)"));

    // Trashed notes cannot be duplicated
    NoteRepository::soft_delete(&conn, &long_src.id).unwrap();
    assert!(NoteRepository::duplicate_with_key(&mut conn, &long_src.id, None).is_err());
}

#[test]
fn export_scope_unfiled_resolves_only_active_unfiled_notes() {
    let (_dir, conn) = open_test_db();
    let nb = NotebookRepository::create(
        &conn,
        CreateNotebookDto {
            name: "Filed".to_string(),
            parent_id: None,
        },
    )
    .unwrap();

    let n_unfiled = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Loose 1".to_string()),
            description: None,
            content: Some("hello".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: None,
            is_pinned: None,
        },
    )
    .unwrap();
    let n_trashed_unfiled = NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("Trashed Loose".to_string()),
            description: None,
            content: Some("gone".to_string()),
            format: Some("txt".to_string()),
            notebook_id: None,
            is_favorite: None,
            is_pinned: None,
        },
    )
    .unwrap();
    NoteRepository::soft_delete(&conn, &n_trashed_unfiled.id).unwrap();

    NoteRepository::create(
        &conn,
        CreateNoteDto {
            title: Some("In Notebook".to_string()),
            description: None,
            content: Some("filed".to_string()),
            format: Some("txt".to_string()),
            notebook_id: Some(nb.id),
            is_favorite: None,
            is_pinned: None,
        },
    )
    .unwrap();

    let preview = ImportExportService::resolve_export_selection(&conn, &ExportScope::Unfiled).unwrap();
    assert_eq!(preview.total_included, 1);
    assert_eq!(preview.skipped_trashed_count, 1);
    assert_eq!(preview.total_requested, 2);
    assert_eq!(preview.included_notebook_count, 0);
    assert_eq!(preview.notes[0].id, n_unfiled.id);
}

#[test]
fn large_vault_tree_queries_stay_fast_and_indexed() {
    use std::time::Instant;

    let (_dir, conn) = open_test_db();
    let dek = SecretBytes::new(vec![42u8; 32]);

    // Build 50 notebooks spanning up to 7 nesting levels
    let mut nb_ids: Vec<String> = Vec::with_capacity(50);
    for i in 0..50 {
        let parent_id = if i == 0 || i % 7 == 0 {
            None
        } else {
            Some(nb_ids[i - 1].clone())
        };
        let nb = NotebookRepository::create(
            &conn,
            CreateNotebookDto {
                name: format!("Folder-{i:02}"),
                parent_id,
            },
        )
        .unwrap();
        nb_ids.push(nb.id);
    }

    // Seed 1,200 encrypted notes with large bodies (fast bulk insert in one transaction)
    let large_body = "Lorem ipsum dolor sit amet ".repeat(400); // ~10.8 KiB per note
    conn.execute_batch("BEGIN").unwrap();
    for i in 0..1200 {
        let id = format!("bench-{i:04}");
        let nb_id = if i % 10 == 0 {
            None
        } else {
            Some(nb_ids[i % nb_ids.len()].as_str())
        };
        let title = format!("Note {i:04}");
        let enc_title =
            NoteRepository::encrypt_field_if_needed(&title, &id, "title", Some(&dek)).unwrap();
        let enc_content =
            NoteRepository::encrypt_field_if_needed(&large_body, &id, "content", Some(&dek))
                .unwrap();
        let enc_preview = NoteRepository::encrypt_field_if_needed(
            &large_body[..300],
            &id,
            "preview",
            Some(&dek),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO notes (
                id, title, description, content, preview, content_chars, format, notebook_id,
                created_at, modified_at, is_favorite, is_pinned, is_deleted, deleted_at, is_hidden
            ) VALUES (?1, ?2, '', ?3, ?4, ?5, 'md', ?6, '2026-01-01T00:00:00Z', ?7, ?8, ?9, 0, NULL, 0)",
            params![
                id,
                enc_title,
                enc_content,
                enc_preview,
                large_body.len() as i64,
                nb_id,
                format!("2026-12-31T{:02}:{:02}:00Z", (i / 60) % 24, i % 60),
                if i % 15 == 0 { 1 } else { 0 },
                if i % 50 == 0 { 1 } else { 0 },
            ],
        )
        .unwrap();
    }
    conn.execute_batch("COMMIT").unwrap();

    // Benchmark lazy single-folder load (50 items page, encrypted titles, ZERO body/preview decryption)
    let t0 = Instant::now();
    let folder_page = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            notebook_id: Some(&nb_ids[1]),
            limit: Some(50),
            offset: Some(0),
            sort: TreeSortOrder::Modified,
            ..Default::default()
        },
        Some(&dek),
    )
    .unwrap();
    let folder_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(!folder_page.is_empty());
    assert!(
        folder_ms < 50.0,
        "Expected lazy folder query under 50ms, took {folder_ms:.2}ms"
    );

    // Benchmark All Notes page (50 items out of 1,200)
    let t1 = Instant::now();
    let all_page = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            limit: Some(50),
            offset: Some(0),
            sort: TreeSortOrder::Modified,
            ..Default::default()
        },
        Some(&dek),
    )
    .unwrap();
    let all_ms = t1.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(all_page.len(), 50);
    assert!(
        all_ms < 50.0,
        "Expected paginated All Notes query under 50ms, took {all_ms:.2}ms"
    );

    // Benchmark encrypted A–Z title sort on All Notes (1,200 encrypted short titles)
    let t2 = Instant::now();
    let title_page = NoteRepository::list_tree_items_with_key(
        &conn,
        &TreeNotesQueryOptions {
            limit: Some(50),
            offset: Some(0),
            sort: TreeSortOrder::Title,
            ..Default::default()
        },
        Some(&dek),
    )
    .unwrap();
    let title_ms = t2.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(title_page.len(), 50);
    assert!(title_page[0].is_pinned);
    assert!(
        title_ms < 250.0,
        "Expected encrypted 1,200-note title sort under 250ms, took {title_ms:.2}ms"
    );

    eprintln!(
        "BENCHMARK (1,200 encrypted notes, 10.8 KiB bodies, 50 nested folders): folder={folder_ms:.2}ms, all_notes_page={all_ms:.2}ms, encrypted_title_sort={title_ms:.2}ms"
    );
}
