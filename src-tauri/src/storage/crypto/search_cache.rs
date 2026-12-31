use std::collections::HashMap;
use std::sync::Mutex;

use rusqlite::Connection;
use zeroize::Zeroizing;

use crate::storage::crypto::SecretBytes;
use crate::storage::errors::{InternalLinkError, StorageError};
use crate::storage::models::{BacklinkItem, ListNotesQueryOptions, Note, SearchResult};
use crate::storage::repositories::search::generate_snippet;
use crate::storage::repositories::{NoteRepository, SearchRepository};
use crate::storage::services::links::LinkParser;

/// Decrypted note fields kept in RAM only while the encrypted session is unlocked.
/// All sensitive strings use `Zeroizing<String>` so locking explicitly overwrites their buffers.
struct CachedNoteEntry {
    title: Zeroizing<String>,
    lower_title: Zeroizing<String>,
    content: Zeroizing<String>,
    lower_content: Zeroizing<String>,
    modified_at: String,
    notebook_id: Option<String>,
    is_favorite: bool,
    is_hidden: bool,
    link_targets: Vec<String>,
}

impl CachedNoteEntry {
    fn from_note(note: &Note) -> Self {
        let lower_title = note.title.to_lowercase();
        let lower_content = note.content.to_lowercase();
        let link_targets = LinkParser::parse_internal_links(&note.content)
            .into_iter()
            .map(|link| link.target_id)
            .collect();
        Self {
            title: Zeroizing::new(note.title.clone()),
            lower_title: Zeroizing::new(lower_title),
            content: Zeroizing::new(note.content.clone()),
            lower_content: Zeroizing::new(lower_content),
            modified_at: note.modified_at.clone(),
            notebook_id: note.notebook_id.clone(),
            is_favorite: note.is_favorite,
            is_hidden: note.is_hidden,
            link_targets,
        }
    }
}

/// Lazy, in-memory, zeroized search & backlink index for encrypted vaults.
///
/// Security guarantees:
/// - Never writes plaintext tokens, indexes, or snippets to disk.
/// - Populated lazily only when an unlocked encrypted session performs search or backlink lookup.
/// - Completely dropped and zeroized on lock, disable-encryption, restore, or rollback.
#[derive(Default)]
pub struct EncryptedSearchCache {
    index: Mutex<Option<HashMap<String, CachedNoteEntry>>>,
}

impl EncryptedSearchCache {
    pub fn new() -> Self {
        Self {
            index: Mutex::new(None),
        }
    }

    /// Explicitly drops and zeroizes all cached decrypted note entries.
    pub fn clear(&self) {
        if let Ok(mut guard) = self.index.lock() {
            *guard = None;
        }
    }

    /// Returns whether the in-memory index is currently populated.
    pub fn is_populated(&self) -> bool {
        self.index
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }

    /// Incrementally updates a note inside the cache if it is already populated.
    /// Does nothing if the cache is cold (lazy build remains intact).
    pub fn upsert_note(&self, note: &Note) {
        if let Ok(mut guard) = self.index.lock() {
            if let Some(map) = guard.as_mut() {
                if note.is_deleted {
                    map.remove(&note.id);
                } else {
                    map.insert(note.id.clone(), CachedNoteEntry::from_note(note));
                }
            }
        }
    }

    /// Removes a note from the cache if it is already populated.
    pub fn remove_note(&self, note_id: &str) {
        if let Ok(mut guard) = self.index.lock() {
            if let Some(map) = guard.as_mut() {
                map.remove(note_id);
            }
        }
    }

    fn ensure_loaded(
        conn: &Connection,
        dek: &SecretBytes,
        slot: &mut Option<HashMap<String, CachedNoteEntry>>,
    ) -> Result<(), StorageError> {
        if slot.is_some() {
            return Ok(());
        }
        let notes = NoteRepository::list_filtered_options(
            conn,
            &ListNotesQueryOptions {
                include_hidden: true,
                ..Default::default()
            },
            Some(dek),
        )?;
        let mut map = HashMap::with_capacity(notes.len());
        for note in &notes {
            map.insert(note.id.clone(), CachedNoteEntry::from_note(note));
        }
        *slot = Some(map);
        Ok(())
    }

    /// Searches active decrypted notes using the cached in-memory index, building it lazily
    /// on the first call after unlock.
    pub fn search(
        &self,
        conn: &Connection,
        dek: &SecretBytes,
        query: &str,
        limit: Option<usize>,
        include_hidden: bool,
    ) -> Result<Vec<SearchResult>, StorageError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if trimmed.chars().count() > SearchRepository::MAX_QUERY_LENGTH {
            return Err(StorageError::Validation(
                "Search query is too long.".to_string(),
            ));
        }
        let bounded_limit = limit
            .unwrap_or(SearchRepository::DEFAULT_LIMIT)
            .clamp(1, SearchRepository::MAX_LIMIT);

        let mut guard = self
            .index
            .lock()
            .map_err(|_| StorageError::InitializationFailed("Search cache unavailable".into()))?;
        Self::ensure_loaded(conn, dek, &mut guard)?;
        let map = guard.as_ref().expect("index populated");

        let lower_query = trimmed.to_lowercase();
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

        let mut matches: Vec<(u8, &str, &str, &CachedNoteEntry)> = Vec::new();
        for (id, entry) in map {
            if !include_hidden && entry.is_hidden {
                continue;
            }
            let lt = entry.lower_title.as_str();
            let lc = entry.lower_content.as_str();

            let matched = if is_quoted {
                !phrase_inner.is_empty() && (lt.contains(&phrase_inner) || lc.contains(&phrase_inner))
            } else if words.is_empty() {
                false
            } else {
                words.iter().all(|w| lt.contains(w) || lc.contains(w))
            };

            if matched {
                let rank: u8 = if lt == lower_query {
                    0
                } else if lt.starts_with(&lower_query) {
                    1
                } else if lt.contains(&lower_query) {
                    2
                } else if !words.is_empty() && words.iter().all(|w| lt.contains(w)) {
                    3
                } else {
                    4
                };
                matches.push((rank, entry.modified_at.as_str(), id.as_str(), entry));
            }
        }

        matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(a.1)).then_with(|| a.2.cmp(b.2)));
        let clean_query = if is_quoted { &phrase_inner } else { trimmed };

        Ok(matches
            .into_iter()
            .take(bounded_limit)
            .map(|(_, _, id, entry)| SearchResult {
                note_id: id.to_string(),
                title: (*entry.title).clone(),
                snippet: generate_snippet(entry.content.as_str(), clean_query, 120),
                modified_at: entry.modified_at.clone(),
                notebook_id: entry.notebook_id.clone(),
                favorite: entry.is_favorite,
            })
            .collect())
    }

    /// Finds incoming backlinks pointing to `target_note_id` using the cached in-memory index.
    pub fn get_backlinks(
        &self,
        conn: &Connection,
        dek: &SecretBytes,
        target_note_id: &str,
        include_hidden: bool,
    ) -> Result<Vec<BacklinkItem>, InternalLinkError> {
        let trimmed_id = target_note_id.trim();
        if trimmed_id.is_empty()
            || trimmed_id.contains('/')
            || trimmed_id.contains('\\')
            || trimmed_id.contains("..")
        {
            return Ok(Vec::new());
        }

        let mut guard = self
            .index
            .lock()
            .map_err(|_| InternalLinkError::Crypto("Search cache unavailable".into()))?;
        Self::ensure_loaded(conn, dek, &mut guard)
            .map_err(|e| InternalLinkError::Crypto(e.to_string()))?;
        let map = guard.as_ref().expect("index populated");

        // Load notebook names in one lightweight query for backlink context labels.
        let nb_names: HashMap<String, String> =
            crate::storage::repositories::NotebookRepository::list(conn)
                .map(|list| list.into_iter().map(|nb| (nb.id, nb.name)).collect())
                .unwrap_or_default();

        let mut backlinks = Vec::new();
        for (source_id, entry) in map {
            if source_id == trimmed_id || (!include_hidden && entry.is_hidden) {
                continue;
            }
            if !entry.link_targets.iter().any(|t| t == trimmed_id) {
                continue;
            }
            let snippet = LinkParser::parse_internal_links(entry.content.as_str())
                .into_iter()
                .find(|l| l.target_id == trimmed_id)
                .map(|l| {
                    crate::storage::services::links::InternalLinkService::extract_snippet_pub(
                        entry.content.as_str(),
                        l.start_index,
                        l.end_index,
                    )
                });
            let notebook_name = entry
                .notebook_id
                .as_ref()
                .and_then(|id| nb_names.get(id).cloned());
            let title = if entry.title.trim().is_empty() {
                "Untitled Note".to_string()
            } else {
                (*entry.title).clone()
            };
            backlinks.push(BacklinkItem {
                source_note_id: source_id.clone(),
                source_note_title: title,
                source_notebook_id: entry.notebook_id.clone(),
                source_notebook_name: notebook_name,
                label_snippet: snippet,
                modified_at: entry.modified_at.clone(),
            });
        }

        backlinks.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
        Ok(backlinks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::crypto::generate_dek;
    use crate::storage::database::init_connection;
    use crate::storage::migrations::run_migrations;
    use crate::storage::models::CreateNoteDto;

    #[test]
    fn encrypted_search_cache_builds_lazily_updates_and_clears() {
        let temp_dir =
            std::env::temp_dir().join(format!("pn_test_enc_cache_{}", uuid::Uuid::new_v4()));
        let db_path = temp_dir.join("database.sqlite");
        let mut conn = init_connection(&db_path).unwrap();
        run_migrations(&mut conn).unwrap();
        let dek = generate_dek();

        let target = NoteRepository::create_with_key(
            &conn,
            CreateNoteDto {
                title: Some("Alpha Plan".to_string()),
                content: Some("Secret quantum launch schedule".to_string()),
                ..Default::default()
            },
            Some(&dek),
        )
        .unwrap();

        let cache = EncryptedSearchCache::new();
        assert!(!cache.is_populated(), "cache must start cold/lazy");

        let hits = cache.search(&conn, &dek, "quantum", None, false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].note_id, target.id);
        assert!(cache.is_populated());

        // Incremental upsert for new hidden note referencing target
        let hidden_source = NoteRepository::create_with_key(
            &conn,
            CreateNoteDto {
                title: Some("Hidden Source".to_string()),
                content: Some(format!("Links to [Alpha](notepad://note/{})", target.id)),
                ..Default::default()
            },
            Some(&dek),
        )
        .unwrap();
        let mut hidden_copy = hidden_source.clone();
        hidden_copy.is_hidden = true;
        cache.upsert_note(&hidden_copy);

        assert!(cache
            .get_backlinks(&conn, &dek, &target.id, false)
            .unwrap()
            .is_empty());
        assert_eq!(
            cache
                .get_backlinks(&conn, &dek, &target.id, true)
                .unwrap()
                .len(),
            1
        );

        // Remove & clear
        cache.remove_note(&target.id);
        assert!(cache
            .search(&conn, &dek, "quantum", None, true)
            .unwrap()
            .is_empty());
        cache.clear();
        assert!(!cache.is_populated());

        drop(conn);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn preview_column_avoids_full_content_and_supports_legacy_null_preview() {
        let temp_dir =
            std::env::temp_dir().join(format!("pn_test_preview_col_{}", uuid::Uuid::new_v4()));
        let db_path = temp_dir.join("database.sqlite");
        let mut conn = init_connection(&db_path).unwrap();
        run_migrations(&mut conn).unwrap();
        let dek = generate_dek();

        let long_body = "X".repeat(600);
        let note = NoteRepository::create_with_key(
            &conn,
            CreateNoteDto {
                title: Some("Preview Note".to_string()),
                content: Some(long_body.clone()),
                ..Default::default()
            },
            Some(&dek),
        )
        .unwrap();

        let listed = NoteRepository::list_filtered_options(
            &conn,
            &ListNotesQueryOptions {
                content_limit: Some(300),
                ..Default::default()
            },
            Some(&dek),
        )
        .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].content.chars().count(), 300);

        // Simulate legacy note where `preview` is NULL
        conn.execute("UPDATE notes SET preview = NULL WHERE id = ?1", [&note.id])
            .unwrap();
        let legacy_listed = NoteRepository::list_filtered_options(
            &conn,
            &ListNotesQueryOptions {
                content_limit: Some(300),
                ..Default::default()
            },
            Some(&dek),
        )
        .unwrap();
        assert_eq!(legacy_listed[0].content.chars().count(), 300);

        // Full read still returns entire 600 chars
        let full = NoteRepository::get_by_id_with_key(&conn, &note.id, Some(&dek))
            .unwrap()
            .unwrap();
        assert_eq!(full.content, long_body);

        drop(conn);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
