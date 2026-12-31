use crate::storage::crypto::SecretBytes;
use crate::storage::errors::InternalLinkError;
use crate::storage::models::{
    BacklinkItem, LinkTargetLifecycle, ParsedInternalLink, ResolvedLinkTarget,
};
use crate::storage::repositories::NoteRepository;
use rusqlite::{params, Connection};

pub const INTERNAL_LINK_PROTOCOL_PREFIX: &str = "notepad://note/";

pub struct LinkParser;

impl LinkParser {
    /// Returns true if the provided URI begins with `notepad://note/` (case-insensitive).
    pub fn is_internal_link_uri(uri: &str) -> bool {
        let trimmed = uri.trim();
        if trimmed.len() < INTERNAL_LINK_PROTOCOL_PREFIX.len() {
            return false;
        }
        trimmed[..INTERNAL_LINK_PROTOCOL_PREFIX.len()]
            .eq_ignore_ascii_case(INTERNAL_LINK_PROTOCOL_PREFIX)
    }

    /// Extracts the target note ID from a `notepad://note/<target-id>` URI.
    pub fn extract_target_id_from_uri(uri: &str) -> Option<&str> {
        let trimmed = uri.trim();
        if Self::is_internal_link_uri(trimmed) {
            let id = trimmed[INTERNAL_LINK_PROTOCOL_PREFIX.len()..].trim();
            if !id.is_empty() {
                return Some(id);
            }
        }
        None
    }

    /// Sanitizes a label for embedding in a markdown link.
    pub fn sanitize_label(label: &str) -> String {
        let cleaned = label
            .replace(['\r', '\n'], " ")
            .replace(']', "\\]")
            .trim()
            .to_string();
        if cleaned.is_empty() {
            "Untitled Note".to_string()
        } else {
            cleaned
        }
    }

    /// Formats a canonical internal link string.
    /// Example: `[Meeting Plan](notepad://note/uuid-123)`
    pub fn format_link(target_id: &str, label: Option<&str>) -> String {
        let safe_label = Self::sanitize_label(label.unwrap_or(""));
        format!(
            "[{}]({}{})",
            safe_label,
            INTERNAL_LINK_PROTOCOL_PREFIX,
            target_id.trim()
        )
    }

    /// Parses all valid internal note links within the provided content.
    ///
    /// Guarantees:
    /// - Linear-time zero-backtracking scanning.
    /// - Ignores markdown images `![alt](notepad://note/...)`.
    /// - Handles arbitrary Unicode labels safely.
    /// - Tolerates malformed or incomplete syntax without panicking.
    pub fn parse_internal_links(content: &str) -> Vec<ParsedInternalLink> {
        let mut results = Vec::new();
        if content.is_empty() {
            return results;
        }

        // Fast zero-allocation pre-filter: skip scanning if protocol substring is absent
        let proto_bytes = INTERNAL_LINK_PROTOCOL_PREFIX.as_bytes();
        let has_proto = content
            .as_bytes()
            .windows(proto_bytes.len())
            .any(|w| w.eq_ignore_ascii_case(proto_bytes));
        if !has_proto {
            return results;
        }

        let bytes = content.as_bytes();
        let len = bytes.len();
        let proto_pattern = b"](notepad://note/";
        let proto_len = proto_pattern.len();

        let mut pos = 0;
        while pos + proto_len <= len {
            // Check if slice matches "](notepad://note/" case-insensitively
            let is_match = bytes[pos..pos + proto_len]
                .iter()
                .zip(proto_pattern.iter())
                .all(|(b, p)| b.to_ascii_lowercase() == *p);

            if !is_match {
                pos += 1;
                continue;
            }

            // pos is index of ']'
            let close_bracket_idx = pos;
            let id_start_idx = pos + proto_len;

            // 1. Scan forward from id_start_idx to find closing ')'
            let mut close_paren_idx = None;
            for (i, &b) in bytes.iter().enumerate().skip(id_start_idx) {
                if b == b')' {
                    close_paren_idx = Some(i);
                    break;
                }
                // Target ID should only contain alphanumeric, hyphen, underscore
                if !(b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                    break;
                }
            }

            let Some(end_paren) = close_paren_idx else {
                pos += 1;
                continue;
            };

            let target_id_str = &content[id_start_idx..end_paren];
            if target_id_str.is_empty() {
                pos += 1;
                continue;
            }

            // 2. Scan backward from close_bracket_idx to find matching '['
            let mut open_bracket_idx = None;
            let mut back_i = close_bracket_idx;
            while back_i > 0 {
                back_i -= 1;
                let b = bytes[back_i];
                if b == b'\n' || b == b'\r' {
                    // Internal links do not span across newlines
                    break;
                }
                if b == b'[' {
                    // Check if escaped: e.g. "\["
                    if back_i > 0 && bytes[back_i - 1] == b'\\' {
                        continue;
                    }
                    // Check if preceded by '!': image syntax like "![image](...)"
                    if back_i > 0 && bytes[back_i - 1] == b'!' {
                        // Skip markdown image
                        break;
                    }
                    open_bracket_idx = Some(back_i);
                    break;
                }
            }

            let Some(start_bracket) = open_bracket_idx else {
                pos = end_paren + 1;
                continue;
            };

            let raw_token = &content[start_bracket..end_paren + 1];
            let raw_label = &content[start_bracket + 1..close_bracket_idx];
            let unescaped_label = raw_label.replace("\\]", "]");

            results.push(ParsedInternalLink {
                target_id: target_id_str.to_string(),
                label: unescaped_label,
                raw: raw_token.to_string(),
                start_index: start_bracket,
                end_index: end_paren + 1,
            });

            pos = end_paren + 1;
        }

        results
    }

    /// Inserts an internal link token into content at the specified range.
    /// Returns: (updated_content, new_cursor_position, inserted_token)
    pub fn insert_link_into_content(
        content: &str,
        selection_start: Option<usize>,
        selection_end: Option<usize>,
        target_id: &str,
        target_title: Option<&str>,
        custom_label: Option<&str>,
    ) -> (String, usize, String) {
        let len = content.len();
        let mut start = selection_start.unwrap_or(len).min(len);
        let mut end = selection_end.unwrap_or(start).min(len);
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }

        let chosen_label = if let Some(custom) = custom_label {
            if !custom.trim().is_empty() {
                custom.trim().to_string()
            } else if start < end && !content[start..end].trim().is_empty() {
                content[start..end].trim().to_string()
            } else {
                target_title.unwrap_or("Untitled Note").trim().to_string()
            }
        } else if start < end && !content[start..end].trim().is_empty() {
            content[start..end].trim().to_string()
        } else {
            target_title.unwrap_or("Untitled Note").trim().to_string()
        };

        let link_token = Self::format_link(target_id, Some(&chosen_label));
        let mut updated = String::with_capacity(content.len() + link_token.len());
        updated.push_str(&content[..start]);
        updated.push_str(&link_token);
        updated.push_str(&content[end..]);
        let new_cursor = start + link_token.len();

        (updated, new_cursor, link_token)
    }
}

/// Domain service coordinating internal note link resolution and navigation checks (Phase 9)
pub struct InternalLinkService;

impl InternalLinkService {
    /// Resolves an internal link target by its stable UUID / ID (Phase 9, Task 9).
    ///
    /// Resolution rules:
    /// - Strictly identifies targets by stable ID (never title-only matching).
    /// - Validates note ID according to existing identifier rules.
    /// - Uses parameterized SQL (`WHERE n.id = ?1`).
    /// - Distinguishes between:
    ///   - Active target (`status: LinkTargetLifecycle::Active`, `is_available: true`)
    ///   - Trashed target (`status: LinkTargetLifecycle::Trashed`, `is_available: false`)
    ///   - Missing target (`status: LinkTargetLifecycle::Missing`, `is_available: false`)
    /// - Resolves note metadata and parent notebook context name via LEFT JOIN.
    /// - Notes that have been renamed or share duplicate titles resolve unambiguously.
    /// - Returns typed `ResolvedLinkTarget`.
    pub fn resolve_link_target(
        conn: &Connection,
        target_id: &str,
    ) -> Result<ResolvedLinkTarget, InternalLinkError> {
        Self::resolve_link_target_with_key(conn, target_id, None)
    }

    /// Resolves an internal link target by its stable note ID with optional DEK (Phase 9, Task 9; Phase 12, Task 12).
    /// Decrypts note title if encrypted and DEK is provided.
    pub fn resolve_link_target_with_key(
        conn: &Connection,
        target_id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<ResolvedLinkTarget, InternalLinkError> {
        Self::resolve_link_target_with_options_and_key(conn, target_id, false, dek)
    }

    pub fn resolve_link_target_with_options_and_key(
        conn: &Connection,
        target_id: &str,
        include_hidden: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<ResolvedLinkTarget, InternalLinkError> {
        let trimmed_id = target_id.trim();
        if trimmed_id.is_empty()
            || trimmed_id.contains('/')
            || trimmed_id.contains('\\')
            || trimmed_id.contains("..")
        {
            return Ok(ResolvedLinkTarget {
                target_id: target_id.to_string(),
                title: None,
                lifecycle: LinkTargetLifecycle::Missing,
                notebook_id: None,
                notebook_name: None,
            });
        }

        let mut sql = String::from(
            "SELECT n.id, n.title, n.notebook_id, nb.name, n.is_deleted
             FROM notes n
             LEFT JOIN notebooks nb ON n.notebook_id = nb.id
             WHERE n.id = ?1",
        );
        if !include_hidden {
            sql.push_str(" AND n.is_hidden = 0");
        }
        let mut stmt = conn.prepare(&sql)?;

        let mut rows = stmt.query(params![trimmed_id])?;
        if let Some(row) = rows.next()? {
            let note_id: String = row.get(0)?;
            let raw_title: String = row.get(1)?;
            let title =
                NoteRepository::decrypt_field_if_encrypted(&raw_title, &note_id, "title", dek)
                    .map_err(|e| InternalLinkError::Crypto(e.to_string()))?;
            let notebook_id: Option<String> = row.get(2)?;
            let notebook_name: Option<String> = row.get(3)?;
            let is_deleted: i64 = row.get(4)?;

            if is_deleted != 0 {
                Ok(ResolvedLinkTarget {
                    target_id: note_id,
                    title: Some(title),
                    lifecycle: LinkTargetLifecycle::Trashed,
                    notebook_id,
                    notebook_name,
                })
            } else {
                Ok(ResolvedLinkTarget {
                    target_id: note_id,
                    title: Some(title),
                    lifecycle: LinkTargetLifecycle::Active,
                    notebook_id,
                    notebook_name,
                })
            }
        } else {
            Ok(ResolvedLinkTarget {
                target_id: trimmed_id.to_string(),
                title: None,
                lifecycle: LinkTargetLifecycle::Missing,
                notebook_id: None,
                notebook_name: None,
            })
        }
    }

    /// Finds all incoming links / backlinks pointing to the target note ID (Phase 9, Task 14).
    ///
    /// Rules:
    /// - Only includes active source notes (`is_deleted = 0`).
    /// - Excludes self-referencing links (`n.id != ?1`).
    /// - Uses candidate filter with parameterized SQL for efficiency (`n.content LIKE ?2`).
    /// - Accurately verifies link existence with `LinkParser::parse_internal_links`.
    /// - Extracts display label and contextual snippet.
    /// - Orders backlinks by source note modified_at DESC.
    pub fn get_backlinks(
        conn: &Connection,
        target_note_id: &str,
    ) -> Result<Vec<BacklinkItem>, InternalLinkError> {
        Self::get_backlinks_with_key(conn, target_note_id, None)
    }

    /// Finds all incoming links / backlinks pointing to target note ID with optional DEK (Phase 12, Task 12).
    /// If DEK is provided, decrypts titles and contents in memory to find backlinks and extract previews.
    pub fn get_backlinks_with_key(
        conn: &Connection,
        target_note_id: &str,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<BacklinkItem>, InternalLinkError> {
        Self::get_backlinks_with_options_and_key(conn, target_note_id, false, dek)
    }

    pub fn get_backlinks_with_options_and_key(
        conn: &Connection,
        target_note_id: &str,
        include_hidden: bool,
        dek: Option<&SecretBytes>,
    ) -> Result<Vec<BacklinkItem>, InternalLinkError> {
        let trimmed_id = target_note_id.trim();
        if trimmed_id.is_empty()
            || trimmed_id.contains('/')
            || trimmed_id.contains('\\')
            || trimmed_id.contains("..")
        {
            return Ok(Vec::new());
        }

        let mut backlinks = Vec::new();

        if let Some(key) = dek {
            let mut sql = String::from(
                "SELECT n.id, n.title, n.content, n.notebook_id, nb.name, n.modified_at
                 FROM notes n
                 LEFT JOIN notebooks nb ON n.notebook_id = nb.id
                 WHERE n.is_deleted = 0
                   AND n.id != ?1",
            );
            if !include_hidden {
                sql.push_str(" AND n.is_hidden = 0");
            }
            sql.push_str(" ORDER BY n.modified_at DESC");
            let mut stmt = conn.prepare(&sql)?;

            let mut rows = stmt.query(params![trimmed_id])?;
            while let Some(row) = rows.next()? {
                let source_id: String = row.get(0)?;
                let raw_title: String = row.get(1)?;
                let raw_content: String = row.get(2)?;
                let notebook_id: Option<String> = row.get(3)?;
                let notebook_name: Option<String> = row.get(4)?;
                let modified_at: String = row.get(5)?;

                let title = NoteRepository::decrypt_field_if_encrypted(
                    &raw_title,
                    &source_id,
                    "title",
                    Some(key),
                )
                .map_err(|e| InternalLinkError::Crypto(e.to_string()))?;
                let content = NoteRepository::decrypt_field_if_encrypted(
                    &raw_content,
                    &source_id,
                    "content",
                    Some(key),
                )
                .map_err(|e| InternalLinkError::Crypto(e.to_string()))?;

                let parsed_links = LinkParser::parse_internal_links(&content);
                if let Some(matching_link) =
                    parsed_links.into_iter().find(|l| l.target_id == trimmed_id)
                {
                    let snippet = Self::extract_snippet(
                        &content,
                        matching_link.start_index,
                        matching_link.end_index,
                    );
                    backlinks.push(BacklinkItem {
                        source_note_id: source_id,
                        source_note_title: if title.trim().is_empty() {
                            "Untitled Note".to_string()
                        } else {
                            title
                        },
                        source_notebook_id: notebook_id,
                        source_notebook_name: notebook_name,
                        label_snippet: Some(snippet),
                        modified_at,
                    });
                }
            }
        } else {
            let like_pattern = format!("%notepad://note/{}%", trimmed_id);

            let mut sql = String::from(
                "SELECT n.id, n.title, n.content, n.notebook_id, nb.name, n.modified_at
                 FROM notes n
                 LEFT JOIN notebooks nb ON n.notebook_id = nb.id
                 WHERE n.is_deleted = 0
                   AND n.id != ?1
                   AND n.content LIKE ?2",
            );
            if !include_hidden {
                sql.push_str(" AND n.is_hidden = 0");
            }
            sql.push_str(" ORDER BY n.modified_at DESC");
            let mut stmt = conn.prepare(&sql)?;

            let mut rows = stmt.query(params![trimmed_id, like_pattern])?;

            while let Some(row) = rows.next()? {
                let source_id: String = row.get(0)?;
                let source_title: String = row.get(1)?;
                let content: String = row.get(2)?;
                let notebook_id: Option<String> = row.get(3)?;
                let notebook_name: Option<String> = row.get(4)?;
                let modified_at: String = row.get(5)?;

                // Verify with canonical LinkParser
                let parsed_links = LinkParser::parse_internal_links(&content);
                if let Some(matching_link) =
                    parsed_links.into_iter().find(|l| l.target_id == trimmed_id)
                {
                    let snippet = Self::extract_snippet(
                        &content,
                        matching_link.start_index,
                        matching_link.end_index,
                    );
                    backlinks.push(BacklinkItem {
                        source_note_id: source_id,
                        source_note_title: if source_title.trim().is_empty() {
                            "Untitled Note".to_string()
                        } else {
                            source_title
                        },
                        source_notebook_id: notebook_id,
                        source_notebook_name: notebook_name,
                        label_snippet: Some(snippet),
                        modified_at,
                    });
                }
            }
        }

        Ok(backlinks)
    }

    /// Public wrapper around `extract_snippet` for reuse by the encrypted search cache.
    pub fn extract_snippet_pub(content: &str, start_idx: usize, end_idx: usize) -> String {
        Self::extract_snippet(content, start_idx, end_idx)
    }

    /// Extracts a safe snippet of text around a link for backlink preview without allocating
    /// a `Vec` over the entire note content.
    fn extract_snippet(content: &str, start_idx: usize, end_idx: usize) -> String {
        const SNIPPET_RADIUS: usize = 40;
        if content.is_empty() {
            return String::new();
        }
        let safe_start = content.floor_char_boundary(start_idx.min(content.len()));
        let safe_end = content.ceil_char_boundary(end_idx.min(content.len())).max(safe_start);

        let mut prefix_start = safe_start;
        for (count, (idx, _)) in content[..safe_start].char_indices().rev().enumerate() {
            prefix_start = idx;
            if count + 1 >= SNIPPET_RADIUS {
                break;
            }
        }
        let mut suffix_end = safe_end;
        for (count, (rel_idx, ch)) in content[safe_end..].char_indices().enumerate() {
            suffix_end = safe_end + rel_idx + ch.len_utf8();
            if count + 1 >= SNIPPET_RADIUS {
                break;
            }
        }

        let mut snippet = String::new();
        if prefix_start > 0 {
            snippet.push_str("… ");
        }
        snippet.push_str(content[prefix_start..safe_start].trim_start());
        snippet.push_str(&content[safe_start..safe_end]);
        snippet.push_str(content[safe_end..suffix_end].trim_end());
        if suffix_end < content.len() {
            snippet.push_str(" …");
        }

        snippet.replace(['\r', '\n'], " ")
    }
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
