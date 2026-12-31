use super::*;
use crate::storage::database::init_connection;
use crate::storage::migrations::run_migrations;
use crate::storage::paths::StoragePaths;
use std::fs;
use uuid::Uuid;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn parses_plain_paths_uris_and_ignores_flags() {
    let cwd = Path::new("/home/me/work");
    let paths = parse_launch_paths(
        args(&[
            "personal-notepad",
            "--some-flag",
            "/tmp/a.md",
            "notes/b.txt",
            "file:///home/me/My%20Notes/c%C3%A9.md",
            "file://localhost/tmp/d.txt",
            "/tmp/a.md",
            "https://example.com/x.md",
            "trash:///old.txt",
            "",
        ]),
        cwd,
    );
    assert_eq!(
        paths,
        vec![
            PathBuf::from("/tmp/a.md"),
            PathBuf::from("/home/me/work/notes/b.txt"),
            PathBuf::from("/home/me/My Notes/cé.md"),
            PathBuf::from("/tmp/d.txt"),
        ],
        "flags, remote URIs and duplicates are dropped; relative paths use the working dir"
    );
}

#[test]
fn double_dash_makes_everything_after_it_a_path_and_count_is_capped() {
    let cwd = Path::new("/");
    let paths = parse_launch_paths(args(&["np", "--", "-weird-name.txt"]), cwd);
    assert_eq!(paths, vec![PathBuf::from("/-weird-name.txt")]);

    let many: Vec<String> = std::iter::once("np".to_string())
        .chain((0..100).map(|i| format!("/tmp/f{i}.txt")))
        .collect();
    assert_eq!(parse_launch_paths(many, cwd).len(), MAX_LAUNCH_FILES);
    assert!(parse_launch_paths(args(&["np"]), cwd).is_empty());
}

#[test]
fn percent_decoding_keeps_invalid_escapes() {
    assert_eq!(percent_decode("a%20b"), b"a b");
    assert_eq!(percent_decode("100%"), b"100%");
    assert_eq!(percent_decode("%zz%4"), b"%zz%4");
    assert_eq!(percent_decode("%E2%9C%93"), "✓".as_bytes());
}

#[test]
fn pending_queue_dedupes_drains_and_is_bounded() {
    let queue = PendingOpenFiles::new(vec![PathBuf::from("/a")]);
    queue.push_all(vec![PathBuf::from("/a"), PathBuf::from("/b")]);
    assert_eq!(queue.len(), 2);
    assert_eq!(
        queue.take_all(),
        vec![PathBuf::from("/a"), PathBuf::from("/b")]
    );
    assert!(queue.is_empty());
    queue.push_all((0..100).map(|i| PathBuf::from(format!("/f{i}"))).collect());
    assert_eq!(queue.len(), MAX_LAUNCH_FILES);
}

#[test]
fn message_round_trip_and_rejects_unsafe_input() {
    let paths = vec![PathBuf::from("/tmp/a b.md"), PathBuf::from("/tmp/c.txt")];
    assert_eq!(decode_message(&encode_message(&paths)), paths);
    assert_eq!(encode_message(&[]), "FOCUS\n");
    assert!(decode_message("FOCUS\n").is_empty());
    // relative paths, unknown verbs and a path with a newline cannot be smuggled in
    assert!(decode_message("OPEN relative.md\nRUN /bin/sh\n").is_empty());
    assert_eq!(encode_message(&[PathBuf::from("/tmp/x\ny")]), "");
}

struct TestEnv {
    conn: Connection,
    dir: PathBuf,
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn setup() -> TestEnv {
    let dir = std::env::temp_dir().join(format!("pn_open_files_{}", Uuid::new_v4()));
    let paths = StoragePaths::from_root(dir.clone());
    paths.ensure_directories().unwrap();
    let mut conn = init_connection(&paths.database_file).unwrap();
    run_migrations(&mut conn).unwrap();
    TestEnv { conn, dir }
}

#[test]
fn opened_files_become_external_documents_not_notes() {
    let env = setup();
    let md = env.dir.join("Work Report.md");
    let txt = env.dir.join("todo.txt");
    let json = env.dir.join("data.json");
    fs::write(&md, "\u{feff}# Heading\r\n\r\nbody").unwrap();
    fs::write(&txt, "plain text").unwrap();
    fs::write(&json, "{\"notepad_version\": 1, \"notes\": []}").unwrap();

    let report = open_files_as_notes(&env.conn, &[md.clone(), txt, json]);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let formats: Vec<_> = report
        .opened
        .iter()
        .map(|o| (o.title.as_str(), o.format.as_str()))
        .collect();
    assert_eq!(
        formats,
        vec![("Work Report", "md"), ("todo", "txt"), ("data", "txt")]
    );
    assert!(report.opened.iter().all(|o| is_external_id(&o.note_id)));

    let notes: i64 = env
        .conn
        .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(notes, 0, "nothing lands in the main notes list");
    assert_eq!(list_external_documents(&env.conn).unwrap().len(), 3);

    let note = load_external_note(&env.conn, &report.opened[0].note_id)
        .unwrap()
        .unwrap();
    assert_eq!(note.content, "# Heading\n\nbody", "BOM removed, LF endings");
    assert_eq!(note.format, "md");

    // JSON is just text: shown verbatim, never interpreted
    let json_note = load_external_note(&env.conn, &report.opened[2].note_id)
        .unwrap()
        .unwrap();
    assert_eq!(json_note.content, "{\"notepad_version\": 1, \"notes\": []}");
}

#[test]
fn reopening_a_file_keeps_one_entry_and_close_forgets_it_without_touching_the_file() {
    let env = setup();
    let file = env.dir.join("plan.md");
    fs::write(&file, "version one").unwrap();

    let first = open_files_as_notes(&env.conn, std::slice::from_ref(&file));
    let again = open_files_as_notes(&env.conn, std::slice::from_ref(&file));
    assert_eq!(first.opened[0].note_id, again.opened[0].note_id);
    assert_eq!(list_external_documents(&env.conn).unwrap().len(), 1);

    assert!(close_external_document(&env.conn, &first.opened[0].note_id).unwrap());
    assert!(list_external_documents(&env.conn).unwrap().is_empty());
    assert!(!close_external_document(&env.conn, "ext-missing").unwrap());
    assert_eq!(fs::read_to_string(&file).unwrap(), "version one");
}

#[test]
fn pinned_documents_survive_a_restart_and_the_rest_are_cleared() {
    let env = setup();
    let keep = env.dir.join("keep.md");
    let temp = env.dir.join("temp.txt");
    fs::write(&keep, "a").unwrap();
    fs::write(&temp, "b").unwrap();
    let report = open_files_as_notes(&env.conn, &[keep, temp]);
    let keep_id = report.opened[0].note_id.clone();

    assert!(set_external_pinned(&env.conn, &keep_id, true).unwrap());
    let listed = list_external_documents(&env.conn).unwrap();
    assert_eq!(listed[0].id, keep_id, "pinned documents are listed first");
    assert!(listed[0].pinned && !listed[1].pinned);

    prune_unpinned_external(&env.conn);
    let after = list_external_documents(&env.conn).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, keep_id);
    assert!(!set_external_pinned(&env.conn, "ext-nope", true).unwrap());
}

#[test]
fn saving_writes_back_to_the_file_and_keeps_bom_and_crlf() {
    let env = setup();
    let file = env.dir.join("win.txt");
    fs::write(&file, "\u{feff}one\r\ntwo").unwrap();
    let id = open_files_as_notes(&env.conn, std::slice::from_ref(&file)).opened[0]
        .note_id
        .clone();

    let saved = save_external_note(&env.conn, &id, "one\ntwo\nthree").unwrap();
    assert_eq!(saved.content, "one\ntwo\nthree");
    assert_eq!(
        fs::read(&file).unwrap(),
        "\u{feff}one\r\ntwo\r\nthree".as_bytes()
    );

    let unix = env.dir.join("unix.md");
    fs::write(&unix, "a\nb").unwrap();
    let id = open_files_as_notes(&env.conn, std::slice::from_ref(&unix)).opened[0]
        .note_id
        .clone();
    save_external_note(&env.conn, &id, "a\nb\nc").unwrap();
    assert_eq!(fs::read_to_string(&unix).unwrap(), "a\nb\nc");

    fs::remove_file(&unix).unwrap();
    assert!(save_external_note(&env.conn, &id, "x")
        .unwrap_err()
        .contains("moved or deleted"));
    assert!(save_external_note(&env.conn, "ext-nope", "x").is_err());
}

#[test]
fn bad_files_are_reported_without_stopping_the_good_ones() {
    let env = setup();
    let good = env.dir.join("ok.txt");
    let binary = env.dir.join("image.txt");
    fs::write(&good, "fine").unwrap();
    fs::write(&binary, [0u8, 159, 146, 150, 0, 1, 2]).unwrap();
    let folder = env.dir.join("a-folder");
    fs::create_dir_all(&folder).unwrap();

    let report = open_files_as_notes(
        &env.conn,
        &[binary, env.dir.join("missing.md"), folder, good],
    );
    assert_eq!(report.opened.len(), 1);
    assert_eq!(report.opened[0].title, "ok");
    assert_eq!(report.failed.len(), 3);
    assert!(report.failed.iter().any(|f| f.file_name == "image.txt"));
    assert!(report
        .failed
        .iter()
        .any(|f| f.message.contains("does not exist")));

    let binary_message = &report
        .failed
        .iter()
        .find(|f| f.file_name == "image.txt")
        .unwrap()
        .message;
    assert!(
        !binary_message.starts_with("Validation failed"),
        "message reads naturally: {binary_message}"
    );
    assert!(binary_message.contains("Only text files can be opened"));
}

#[test]
fn socket_path_falls_back_when_the_runtime_dir_is_too_long() {
    let long = PathBuf::from(format!("/{}", "a".repeat(150)));
    let short_dir = PathBuf::from("/run/user/1000");
    // Fits: first candidate wins
    assert_eq!(
        socket_path_in(&[Some(short_dir.clone()), Some(long.clone())], "abc"),
        short_dir.join("personal-notepad-abc.sock")
    );
    // Too long: next candidate is used
    assert_eq!(
        socket_path_in(&[Some(long.clone()), Some(short_dir.clone())], "abc"),
        short_dir.join("personal-notepad-abc.sock")
    );
    // Everything too long or missing: /tmp, and always within the socket limit
    let result = socket_path_in(&[Some(long), None], "0123456789ab");
    assert_eq!(
        result,
        PathBuf::from("/tmp/personal-notepad-0123456789ab.sock")
    );
    assert!(result.as_os_str().len() <= MAX_SOCKET_PATH_BYTES);
}

#[cfg(unix)]
#[test]
fn a_second_launch_delivers_its_files_to_the_running_instance() {
    use std::sync::mpsc;
    use std::time::Duration;
    let dir = std::env::temp_dir().join(format!("pn_sock_{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();

    // Nobody is listening yet
    assert!(!ipc::forward_to_running_instance(
        &dir,
        &[PathBuf::from("/tmp/x.md")]
    ));

    let (tx, rx) = mpsc::channel();
    ipc::start_listener(&dir, move |paths| {
        let _ = tx.send(paths);
    })
    .unwrap();
    let mode = fs::metadata(socket_path(&dir)).unwrap();
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        mode.permissions().mode() & 0o777,
        0o600,
        "only the owner may connect"
    );

    assert!(ipc::forward_to_running_instance(
        &dir,
        &[PathBuf::from("/tmp/a b.md"), PathBuf::from("/tmp/c.txt")]
    ));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        vec![PathBuf::from("/tmp/a b.md"), PathBuf::from("/tmp/c.txt")]
    );
    assert!(ipc::forward_to_running_instance(&dir, &[]));
    assert!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap().is_empty(),
        "focus request has no paths"
    );

    // The socket path stays short and distinct per data directory, even for very long ones
    let long_dir = dir.join("a".repeat(120));
    assert!(socket_path(&long_dir).to_string_lossy().len() < 100);
    assert_ne!(socket_path(&dir), socket_path(&long_dir));

    // A stale socket from a crashed instance does not block a new listener
    let (tx2, _rx2) = mpsc::channel();
    assert!(ipc::start_listener(&dir, move |p| {
        let _ = tx2.send(p);
    })
    .is_ok());
    let _ = fs::remove_file(socket_path(&dir));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn app_identifier_matches_tauri_config() {
    let config = include_str!("../tauri.conf.json");
    assert!(
        config.contains(&format!("\"identifier\": \"{APP_IDENTIFIER}\"")),
        "APP_IDENTIFIER must equal the identifier in tauri.conf.json"
    );
}

#[test]
fn save_refuses_to_overwrite_external_changes() {
    let dir =
        std::env::temp_dir().join(format!("personal-notepad-test-ext-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.md");
    fs::write(&file, "one").unwrap();

    let conn = rusqlite::Connection::open_in_memory().unwrap();
    ensure_external_table(&conn).unwrap();
    let canonical = fs::canonicalize(&file).unwrap();
    let doc = register_external(&conn, &canonical).unwrap();
    load_external_note(&conn, &doc.id).unwrap().unwrap();

    // Another program edits the file with identical byte length (even within the same tick!)
    fs::write(&file, "two").unwrap();
    assert!(save_external_note(&conn, &doc.id, "mine").is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "two");

    // After reloading, saving works again
    load_external_note(&conn, &doc.id).unwrap().unwrap();
    save_external_note(&conn, &doc.id, "mine").unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn line_ending_detection_uses_majority() {
    assert!(!detect_crlf_majority(b"a\nb\nc\r\nd\n"));
    assert!(detect_crlf_majority(b"a\r\nb\r\nc\nd\r\n"));
    assert!(!detect_crlf_majority(b"single line"));
}

#[cfg(unix)]
#[test]
fn save_keeps_file_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir =
        std::env::temp_dir().join(format!("personal-notepad-test-perm-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("private.md");
    fs::write(&file, "secret").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();

    ImportExportService::write_file_atomically(&file, b"new").unwrap();
    let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let _ = fs::remove_dir_all(&dir);
}
