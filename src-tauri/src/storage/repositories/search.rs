use crate::storage::{
    crypto::{SecretBytes, ENCRYPTION_METADATA_KEY},
    errors::StorageError,
    models::{SearchIndexDiagnostic, SearchResult},
    repositories::{NoteRepository, SettingsRepository},
};
use rusqlite::{params, Connection};

pub struct SearchRepository;

impl SearchRepository {
    /// Maximum allowed search query length in characters (Task 88, 89)
    pub const MAX_QUERY_LENGTH: usize = 1000;

    /// Default search result count limit
    pub const DEFAULT_LIMIT: usize = 50;

    /// Hard maximum search result count limit (Task 31, 62)
    pub const MAX_LIMIT: usize = 100;

    /// Checks whether encryption is configured and active for the database (Task 11).
    pub fn is_encryption_enabled(conn: &Connection) -> bool {
        SettingsRepository::get(conn, ENCRYPTION_METADATA_KEY)
            .map(|opt| opt.is_some())
            .unwrap_or(false)
    }

    /// Purges unencrypted plaintext FTS virtual tables, shadow tables, and synchronization triggers (Task 11).
    /// Ensures that no plaintext tokens or derived indexes remain on disk when encryption is enabled.
    pub fn purge_plaintext_index(conn: &Connection) -> Result<(), StorageError> {
        let cleanup_sql = r#"
            DROP TABLE IF EXISTS notes_fts;
            DROP TRIGGER IF EXISTS notes_fts_ai;
            DROP TRIGGER IF EXISTS notes_fts_ad;
            DROP TRIGGER IF EXISTS notes_fts_au;
        "#;
        conn.execute_batch(cleanup_sql)?;
        Ok(())
    }

    /// Searches active, non-deleted notes by title and content.
    /// Backward-compatible wrapper delegating to `search_with_key` without DEK.
    pub fn search(
        conn: &Connection,
        query: &str,
        limit: Option<usize>,
    ) -> Result<Vec<SearchResult>, StorageError> {
        Self::search_with_key(conn, query, limit, None)
    }

    /// Searches active, non-deleted notes by title and content with optional DEK (Phase 12, Task 11).
    /// When encryption is enabled:
    /// - If locked (no DEK): Rejects with `StorageError::Crypto` ("Application is locked...").
    /// - If unlocked (with DEK): Performs safe in-memory search over decrypted notes, preventing any
    ///   unencrypted derived index or search snippet from being written to disk.
    ///
    /// When encryption is not enabled:
    /// - Uses SQLite FTS5 / LIKE queries as before.
    pub fn search_with_key(
        conn: &Connection,
        query: &str,
        limit: Option<usize>,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<SearchResult>, StorageError> {
        Self::search_with_key_and_hidden(conn, query, limit, dek, false)
    }

    /// Searches notes with an explicit hidden-note visibility policy.
    pub fn search_with_key_and_hidden(
        conn: &Connection,
        query: &str,
        limit: Option<usize>,
        dek: Option<&SecretBytes>,
        include_hidden: bool,
    ) -> Result<Vec<SearchResult>, StorageError> {
        let trimmed = query.trim();

        // Task 7: Empty or whitespace query returns empty result without expensive DB search
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        // Task 88 & 89: Backend query length validation
        if trimmed.chars().count() > Self::MAX_QUERY_LENGTH {
            return Err(StorageError::Validation(
                "Search query is too long.".to_string(),
            ));
        }

        let bounded_limit = limit
            .unwrap_or(Self::DEFAULT_LIMIT)
            .clamp(1, Self::MAX_LIMIT);

        if Self::is_encryption_enabled(conn) {
            let key = match dek {
                Some(k) => k,
                None => {
                    return Err(StorageError::Crypto(
                        "Application is locked. Please unlock to search notes.".to_string(),
                    ));
                }
            };

            return Self::search_in_memory_encrypted(
                conn,
                trimmed,
                bounded_limit,
                key,
                include_hidden,
            );
        }

        Self::search_unencrypted(conn, trimmed, bounded_limit, include_hidden)
    }

    /// Executes search against unencrypted notes using FTS5 with LIKE fallback.
    fn search_unencrypted(
        conn: &Connection,
        trimmed: &str,
        bounded_limit: usize,
        include_hidden: bool,
    ) -> Result<Vec<SearchResult>, StorageError> {
        #[cfg(debug_assertions)]
        let start = std::time::Instant::now();

        // Check if FTS5 virtual table exists in the database
        let has_fts: bool = conn
            .query_row(
                "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = 'notes_fts'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|c| c > 0)
            .unwrap_or(false);

        let search_res = if has_fts {
            match Self::search_fts5(conn, trimmed, bounded_limit, include_hidden) {
                Ok(results) => Ok(results),
                Err(_) => {
                    let _ = Self::recover_index(conn);
                    if let Ok(recovered) =
                        Self::search_fts5(conn, trimmed, bounded_limit, include_hidden)
                    {
                        Ok(recovered)
                    } else {
                        Self::search_like(conn, trimmed, bounded_limit, include_hidden)
                    }
                }
            }
        } else {
            let _ = Self::recover_index(conn);
            if let Ok(recovered) = Self::search_fts5(conn, trimmed, bounded_limit, include_hidden) {
                Ok(recovered)
            } else {
                Self::search_like(conn, trimmed, bounded_limit, include_hidden)
            }
        };

        #[cfg(debug_assertions)]
        {
            if let Ok(ref items) = search_res {
                eprintln!(
                    "[Search] query executed: count={} duration={}ms query=\"{}\"",
                    items.len(),
                    start.elapsed().as_millis(),
                    trimmed
                );
            }
        }

        search_res
    }

    /// Executes safe in-memory search over decrypted notes when encryption is active (Task 11).
    /// Prevents derived indexes, plaintext tokens, or snippets from ever being written to SQLite.
    fn search_in_memory_encrypted(
        conn: &Connection,
        query: &str,
        limit: usize,
        dek: &SecretBytes,
        include_hidden: bool,
    ) -> Result<Vec<SearchResult>, StorageError> {
        #[cfg(debug_assertions)]
        let start = std::time::Instant::now();

        let notes = NoteRepository::list_filtered_options(
            conn,
            &crate::storage::models::ListNotesQueryOptions {
                include_hidden,
                ..Default::default()
            },
            Some(dek),
        )?;

        let trimmed = query.trim();
        let lower_query = trimmed.to_lowercase();

        // Check if query is an explicit quoted phrase: "phrase" or 'phrase'
        let is_quoted = (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
            || (trimmed.starts_with('“') && trimmed.ends_with('”') && trimmed.len() >= 2);

        let phrase_inner = if is_quoted {
            trimmed[1..trimmed.len() - 1].trim().to_lowercase()
        } else {
            String::new()
        };

        let words: Vec<String> = if is_quoted {
            Vec::new()
        } else {
            trimmed
                .split_whitespace()
                .map(|w| w.to_lowercase())
                .filter(|w| !w.is_empty())
                .collect()
        };

        let mut matches: Vec<(u8, String, String, crate::storage::models::Note)> = Vec::new();

        for note in notes {
            let lower_title = note.title.to_lowercase();
            let lower_content = note.content.to_lowercase();

            let matched = if is_quoted {
                if phrase_inner.is_empty() {
                    false
                } else {
                    lower_title.contains(&phrase_inner) || lower_content.contains(&phrase_inner)
                }
            } else if words.is_empty() {
                false
            } else {
                // Multi-term search requires all terms to be present across title or content (AND logic)
                words
                    .iter()
                    .all(|w| lower_title.contains(w) || lower_content.contains(w))
            };

            if matched {
                // Ranking hierarchy:
                // 0: Exact title match
                // 1: Title prefix match
                // 2: Title contains full query
                // 3: Title contains all words
                // 4: Content match
                let rank: u8 = if lower_title == lower_query {
                    0
                } else if lower_title.starts_with(&lower_query) {
                    1
                } else if lower_title.contains(&lower_query) {
                    2
                } else if !words.is_empty() && words.iter().all(|w| lower_title.contains(w)) {
                    3
                } else {
                    4
                };

                matches.push((rank, note.modified_at.clone(), note.id.clone(), note));
            }
        }

        // Deterministic sorting: rank ASC, modified_at DESC, id ASC
        matches.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.2.cmp(&b.2))
        });

        let clean_query = if is_quoted { &phrase_inner } else { trimmed };

        let results: Vec<SearchResult> = matches
            .into_iter()
            .take(limit)
            .map(|(_, _, _, note)| {
                let snippet = generate_snippet(&note.content, clean_query, 120);
                SearchResult {
                    note_id: note.id,
                    title: note.title,
                    snippet,
                    modified_at: note.modified_at,
                    notebook_id: note.notebook_id,
                    favorite: note.is_favorite,
                }
            })
            .collect();

        #[cfg(debug_assertions)]
        {
            eprintln!(
                "[Search Encrypted] in-memory query executed: count={} duration={}ms query=\"{}\"",
                results.len(),
                start.elapsed().as_millis(),
                trimmed
            );
        }

        Ok(results)
    }

    /// Rebuilds the FTS5 search index internally from the authoritative notes content table (Task 65).
    /// If encryption is active, purges plaintext FTS tables and triggers instead of recreating them (Task 11).
    pub fn rebuild_search_index(conn: &Connection) -> Result<(), StorageError> {
        if Self::is_encryption_enabled(conn) {
            // Under application-level encryption, do NOT create unencrypted FTS tables on disk (Task 11).
            // Purge any lingering unencrypted index and return Ok(()).
            return Self::purge_plaintext_index(conn);
        }

        let sql = r#"
            CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
                title,
                content,
                content='notes',
                content_rowid='rowid'
            );

            CREATE TRIGGER IF NOT EXISTS notes_fts_ai AFTER INSERT ON notes BEGIN
              INSERT INTO notes_fts(rowid, title, content) VALUES (new.rowid, new.title, new.content);
            END;

            CREATE TRIGGER IF NOT EXISTS notes_fts_ad AFTER DELETE ON notes BEGIN
              INSERT INTO notes_fts(notes_fts, rowid, title, content) VALUES('delete', old.rowid, old.title, old.content);
            END;

            CREATE TRIGGER IF NOT EXISTS notes_fts_au AFTER UPDATE OF title, content ON notes BEGIN
              INSERT INTO notes_fts(notes_fts, rowid, title, content) VALUES('delete', old.rowid, old.title, old.content);
              INSERT INTO notes_fts(rowid, title, content) VALUES (new.rowid, new.title, new.content);
            END;

            INSERT INTO notes_fts(notes_fts) VALUES('rebuild');
        "#;

        conn.execute_batch(sql)?;
        Ok(())
    }

    /// Safe recovery strategy for missing or inconsistent/corrupted FTS search index (Task 66).
    /// If encryption is active, purges plaintext FTS tables and triggers instead of recreating them (Task 11).
    pub fn recover_index(conn: &Connection) -> Result<(), StorageError> {
        if Self::is_encryption_enabled(conn) {
            return Self::purge_plaintext_index(conn);
        }

        // Attempt fast rebuild if virtual table is intact
        if Self::rebuild_search_index(conn).is_ok() {
            return Ok(());
        }

        // If rebuild failed (e.g. shadow table corruption), drop virtual table & triggers cleanly and recreate
        let cleanup_sql = r#"
            DROP TABLE IF EXISTS notes_fts;
            DROP TRIGGER IF EXISTS notes_fts_ai;
            DROP TRIGGER IF EXISTS notes_fts_ad;
            DROP TRIGGER IF EXISTS notes_fts_au;
        "#;
        let _ = conn.execute_batch(cleanup_sql);
        Self::rebuild_search_index(conn)
    }

    /// Diagnoses search index health, trigger status, and consistency (Phase 13, Task 10).
    pub fn diagnose_index(conn: &Connection) -> Result<SearchIndexDiagnostic, StorageError> {
        let is_enc = Self::is_encryption_enabled(conn);
        if is_enc {
            let fts_table_exists: bool = conn
                .query_row(
                    "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = 'notes_fts'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map(|c| c > 0)
                .unwrap_or(false);

            let trigger_count: i64 = conn
                .query_row(
                    "SELECT COUNT(1) FROM sqlite_master WHERE type = 'trigger' AND name IN ('notes_fts_ai', 'notes_fts_ad', 'notes_fts_au')",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);

            let active_notes_count: usize = conn
                .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 0", [], |r| {
                    r.get::<_, i64>(0)
                })
                .map(|c| c as usize)
                .unwrap_or(0);

            // In encrypted mode, any plaintext FTS table or trigger is a security violation
            let is_consistent = !fts_table_exists && trigger_count == 0;

            return Ok(SearchIndexDiagnostic {
                is_encrypted: true,
                fts_table_exists,
                triggers_intact: trigger_count == 0,
                integrity_check_passed: true,
                active_notes_count,
                fts_entries_count: 0,
                is_consistent,
            });
        }

        let fts_table_exists: bool = conn
            .query_row(
                "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = 'notes_fts'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|c| c > 0)
            .unwrap_or(false);

        let trigger_count: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM sqlite_master WHERE type = 'trigger' AND name IN ('notes_fts_ai', 'notes_fts_ad', 'notes_fts_au')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let triggers_intact = trigger_count == 3;

        let mut integrity_check_passed = false;
        let mut fts_entries_count: usize = 0;
        if fts_table_exists {
            let check_res = conn.execute(
                "INSERT INTO notes_fts(notes_fts) VALUES('integrity-check')",
                [],
            );
            integrity_check_passed = check_res.is_ok();

            fts_entries_count = conn
                .query_row("SELECT COUNT(1) FROM notes_fts", [], |r| r.get::<_, i64>(0))
                .map(|c| c as usize)
                .unwrap_or(0);
        }

        let active_notes_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notes WHERE is_deleted = 0", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|c| c as usize)
            .unwrap_or(0);

        let total_notes_count: usize = conn
            .query_row("SELECT COUNT(1) FROM notes", [], |r| r.get::<_, i64>(0))
            .map(|c| c as usize)
            .unwrap_or(0);

        let count_matched = fts_entries_count == total_notes_count;
        let is_consistent =
            fts_table_exists && triggers_intact && integrity_check_passed && count_matched;

        Ok(SearchIndexDiagnostic {
            is_encrypted: false,
            fts_table_exists,
            triggers_intact,
            integrity_check_passed,
            active_notes_count,
            fts_entries_count,
            is_consistent,
        })
    }

    /// Executes FTS5 full-text query joined with authoritative notes table
    fn search_fts5(
        conn: &Connection,
        query: &str,
        limit: usize,
        include_hidden: bool,
    ) -> Result<Vec<SearchResult>, StorageError> {
        // Sanitize search tokens for FTS5 syntax safety (Task 73)
        // Wrap each whitespace-delimited word in double-quotes with prefix wildcard
        let fts_query = sanitize_fts5_query(query);
        if fts_query.is_empty() {
            return Self::search_like(conn, query, limit, include_hidden);
        }

        let mut sql = String::from(
            r#"
            SELECT
                n.id,
                n.title,
                snippet(notes_fts, 1, '', '', '...', 12) AS snippet_text,
                n.modified_at,
                n.notebook_id,
                n.is_favorite
            FROM notes_fts
            JOIN notes n ON notes_fts.rowid = n.rowid
            WHERE notes_fts MATCH ?1
              AND n.is_deleted = 0
        "#,
        );
        if !include_hidden {
            sql.push_str(" AND n.is_hidden = 0");
        }
        sql.push_str(
            r#"
            ORDER BY rank, n.modified_at DESC, n.id ASC
            LIMIT ?2
        "#,
        );

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![fts_query, limit as i64], |row| {
            let snippet_str: Option<String> = row.get(2)?;
            let clean_snippet = snippet_str
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            Ok(SearchResult {
                note_id: row.get(0)?,
                title: row.get(1)?,
                snippet: clean_snippet,
                modified_at: row.get(3)?,
                notebook_id: row.get(4)?,
                favorite: row.get::<_, i32>(5)? != 0,
            })
        })?;

        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }

        Ok(results)
    }

    /// Parameterized LIKE search fallback matching title or content case-insensitively.
    ///
    /// Deterministic Ranking Hierarchy (Task 28 & 29):
    /// 1. Exact title match (LOWER(title) = LOWER(query))
    /// 2. Title prefix match (LOWER(title) LIKE LOWER(query%))
    /// 3. Title contains match (LOWER(title) LIKE LOWER(%query%))
    /// 4. Content contains match
    /// 5. Secondary tie-breaker: modified_at DESC (newest edits first)
    /// 6. Final tie-breaker: id ASC (guarantees 100% deterministic result ordering)
    fn search_like(
        conn: &Connection,
        query: &str,
        limit: usize,
        include_hidden: bool,
    ) -> Result<Vec<SearchResult>, StorageError> {
        let exact_title = query.to_string();

        let mut sql = String::from(
            r#"
            SELECT
                id,
                title,
                content,
                modified_at,
                notebook_id,
                is_favorite
            FROM notes
            WHERE is_deleted = 0
        "#,
        );
        if !include_hidden {
            sql.push_str(" AND is_hidden = 0");
        }
        sql.push_str(
            r#"
              AND (title LIKE ?1 ESCAPE '\' OR content LIKE ?1 ESCAPE '\')
            ORDER BY
              CASE
                WHEN LOWER(title) = LOWER(?2) THEN 0
                WHEN LOWER(title) LIKE LOWER(?3) THEN 1
                WHEN LOWER(title) LIKE LOWER(?1) THEN 2
                ELSE 3
              END,
              modified_at DESC,
              id ASC
            LIMIT ?4
        "#,
        );

        // Escape LIKE wildcards inside user query for exact matching safety
        let escaped_pattern = format!("%{}%", escape_like(query));
        let escaped_prefix = format!("{}%", escape_like(query));

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![escaped_pattern, exact_title, escaped_prefix, limit as i64],
            |row| {
                let note_id: String = row.get(0)?;
                let title: String = row.get(1)?;
                let content: String = row.get(2)?;
                let modified_at: String = row.get(3)?;
                let notebook_id: Option<String> = row.get(4)?;
                let is_fav: i32 = row.get(5)?;

                let snippet = generate_snippet(&content, query, 120);

                Ok(SearchResult {
                    note_id,
                    title,
                    snippet,
                    modified_at,
                    notebook_id,
                    favorite: is_fav != 0,
                })
            },
        )?;

        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }

        Ok(results)
    }
}

/// Escapes SQL LIKE wildcards (% and _)
fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if c == '%' || c == '_' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Transforms user search string into safe FTS5 query tokens (Task 71 & 73).
///
/// Rules:
/// 1. Explicit Quoted Phrases: e.g. `"project plan"` or `'project plan'`
///    Enforces contiguous phrase matching in SQLite FTS5 (`"project plan"`).
///    It strictly matches adjacent tokens in that exact order and NEVER evaluates as `project OR plan`.
/// 2. Standard Multi-Word Search: e.g. `project plan`
///    Terms are separated by whitespace, which SQLite FTS5 evaluates as an implicit AND operator.
///    Both terms must be present in the document. It NEVER evaluates as `project OR plan`.
/// 3. Special Characters: Punctuation and control characters are stripped to prevent syntax errors.
fn sanitize_fts5_query(query: &str) -> String {
    let trimmed = query.trim();

    // Check if the query is an explicitly quoted phrase: e.g. "project plan"
    let is_quoted_phrase =
        (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
            || (trimmed.starts_with('“') && trimmed.ends_with('”') && trimmed.len() >= 2);

    if is_quoted_phrase {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut tokens = Vec::new();

        for w in inner.split_whitespace() {
            let mut current_token = String::new();
            for c in w.chars() {
                if c.is_ascii() {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        current_token.push(c);
                    }
                } else if !c.is_control()
                    && !c.is_whitespace()
                    && !is_unicode_punctuation_or_quote(c)
                {
                    current_token.push(c);
                }
            }
            if !current_token.is_empty() {
                tokens.push(current_token);
            }
        }

        if !tokens.is_empty() {
            // In FTS5, "token1 token2" enforces exact contiguous phrase matching in that order
            return format!("\"{}\"", tokens.join(" "));
        }
    }

    let mut word_phrases = Vec::new();

    for w in trimmed.split_whitespace() {
        let mut sub_tokens = Vec::new();
        let mut current_token = String::new();

        for c in w.chars() {
            if c.is_ascii() {
                if c.is_ascii_alphanumeric() || c == '_' {
                    current_token.push(c);
                } else if !current_token.is_empty() {
                    sub_tokens.push(current_token.clone());
                    current_token.clear();
                }
            } else if !c.is_control() && !c.is_whitespace() && !is_unicode_punctuation_or_quote(c) {
                current_token.push(c);
            } else if !current_token.is_empty() {
                sub_tokens.push(current_token.clone());
                current_token.clear();
            }
        }
        if !current_token.is_empty() {
            sub_tokens.push(current_token);
        }

        if !sub_tokens.is_empty() {
            let phrase = sub_tokens.join(" ");
            word_phrases.push(format!("\"{}\"*", phrase));
        }
    }

    word_phrases.join(" ")
}

fn is_unicode_punctuation_or_quote(c: char) -> bool {
    matches!(
        c,
        '“' | '”' | '‘' | '’' | '«' | '»' | '「' | '」' | '『' | '』' | '—' | '–' | '…'
    )
}

/// Generates a safe plain-text preview snippet centered around the matching query term.
/// Avoids allocating a full `Vec<char>` of the entire note and locates matches case-insensitively
/// on the original string's char boundaries to prevent Unicode case-folding offset drift.
pub fn generate_snippet(content: &str, query: &str, max_len: usize) -> Option<String> {
    if content.trim().is_empty() || query.trim().is_empty() {
        return None;
    }

    let query_lower = query.to_lowercase();
    let query_chars = query.chars().count();
    let half_window = (max_len.saturating_sub(query_chars)) / 2;

    // Locate matching byte range directly on original `content` by checking lowercased chars
    let match_range: Option<(usize, usize)> = if content.is_ascii() && query.is_ascii() {
        content
            .to_ascii_lowercase()
            .find(&query_lower)
            .map(|pos| (pos, pos + query.len()))
    } else {
        let mut found = None;
        let query_lower_chars: Vec<char> = query_lower.chars().collect();
        if !query_lower_chars.is_empty() {
            for (byte_idx, ch) in content.char_indices() {
                let mut matched_len = 0;
                // Expand this char's lowercase mapping and compare against query
                if ch.to_lowercase().next() == Some(query_lower_chars[0]) {
                    let rest = &content[byte_idx..];
                    let mut end_byte = byte_idx;
                    let mut ok = true;
                    for (rel_idx, rch) in rest.char_indices() {
                        for lch in rch.to_lowercase() {
                            if matched_len >= query_lower_chars.len() {
                                break;
                            }
                            if lch != query_lower_chars[matched_len] {
                                ok = false;
                                break;
                            }
                            matched_len += 1;
                        }
                        end_byte = byte_idx + rel_idx + rch.len_utf8();
                        if !ok || matched_len >= query_lower_chars.len() {
                            break;
                        }
                    }
                    if ok && matched_len == query_lower_chars.len() {
                        found = Some((byte_idx, end_byte));
                        break;
                    }
                }
            }
        }
        found
    };

    if let Some((match_start, match_end)) = match_range {
        // Walk backward up to `half_window` chars from `match_start`
        let mut start = match_start;
        for (count, (idx, _)) in content[..match_start].char_indices().rev().enumerate() {
            start = idx;
            if count + 1 >= half_window {
                break;
            }
        }
        // Walk forward up to `half_window` chars from `match_end`
        let mut end = match_end;
        for (count, (rel_idx, ch)) in content[match_end..].char_indices().enumerate() {
            end = match_end + rel_idx + ch.len_utf8();
            if count + 1 >= half_window {
                break;
            }
        }

        let mut snippet = String::new();
        if start > 0 {
            snippet.push_str("...");
        }
        let clean_slice = content[start..end]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        snippet.push_str(&clean_slice);
        if end < content.len() {
            snippet.push_str("...");
        }

        Some(snippet)
    } else {
        // Fallback: start of content if query matched title rather than body
        let mut end = content.len();
        let mut truncated = false;
        if let Some((idx, _)) = content.char_indices().nth(max_len) {
            end = idx;
            truncated = true;
        }
        let clean_slice = content[..end]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if clean_slice.is_empty() {
            None
        } else if truncated {
            Some(format!("{}...", clean_slice))
        } else {
            Some(clean_slice)
        }
    }
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
