/// Centralized Resource Limits and Reliability Invariants (Phase 13, Task 2)
///
/// Defines practical limits for potentially expensive operations across the backend
/// and provides centralized validation to prevent resource exhaustion, unbounded memory usage,
/// and silent data truncation.
use crate::storage::errors::StorageError;

// --- Note Content & Title Bounds ---
/// Maximum note content size in bytes: 10 MiB (10,485,760 bytes).
/// Realistic notes rarely exceed 100 KiB. 10 MiB supports very large plain text / markdown files
/// while guarding against multi-gigabyte memory exhaustion during AES-GCM encryption / IPC transfer.
pub const MAX_NOTE_CONTENT_BYTES: usize = 10 * 1024 * 1024;

/// Maximum note title length in Unicode characters: 500 characters.
pub const MAX_NOTE_TITLE_CHARS: usize = 500;

/// Maximum note description length in words: 500 words.
pub const MAX_NOTE_DESCRIPTION_WORDS: usize = 500;

/// Maximum note description serialized size in bytes: 64 KiB.
/// Guards against oversized HTML tag payloads bypassing the word limit.
pub const MAX_NOTE_DESCRIPTION_BYTES: usize = 64 * 1024;

/// Maximum tag name length in Unicode characters: 100 characters.
pub const MAX_TAG_NAME_CHARS: usize = 100;

/// Maximum notebook name length in Unicode characters: 200 characters.
pub const MAX_NOTEBOOK_NAME_CHARS: usize = 200;

/// Maximum notebook hierarchy depth: 7 levels.
pub const MAX_NOTEBOOK_NESTING_DEPTH: usize = 7;

// --- Attachment Bounds ---
/// Default maximum attachment file size: 100 MiB (104,857,600 bytes).
pub const MAX_ATTACHMENT_SIZE_BYTES: u64 = 100 * 1024 * 1024;

// --- Import / Export Bounds ---
/// Maximum individual import file size: 10 MiB.
pub const MAX_IMPORT_FILE_SIZE_BYTES: u64 = 10 * 1024 * 1024;

/// Maximum aggregate import batch size: 100 MiB.
pub const MAX_IMPORT_BATCH_SIZE_BYTES: u64 = 100 * 1024 * 1024;

/// Maximum number of files in an import or export batch: 500 items.
pub const MAX_BATCH_FILE_COUNT: usize = 500;

// --- Backup & Restore Bounds ---
/// Maximum total uncompressed backup archive size: 5 GiB.
pub const MAX_BACKUP_UNCOMPRESSED_BYTES: u64 = 5 * 1024 * 1024 * 1024;

/// Maximum number of entries inside a backup archive: 10,000 entries.
pub const MAX_BACKUP_ENTRY_COUNT: usize = 10_000;

/// Maximum number of recovery checkpoints retained before pruning: 10.
pub const MAX_CHECKPOINT_COUNT: usize = 10;

// --- Search Bounds ---
/// Maximum search query length in Unicode characters: 1,000 characters.
pub const MAX_SEARCH_QUERY_LENGTH: usize = 1000;

/// Default search result limit.
pub const DEFAULT_SEARCH_LIMIT: usize = 50;

/// Maximum search result limit.
pub const MAX_SEARCH_LIMIT: usize = 100;

// --- Pagination & Bulk Operations Bounds ---
/// Default pagination page size for list queries: 50.
pub const DEFAULT_PAGE_SIZE: usize = 50;

/// Maximum allowed page size for paginated queries: 200.
pub const MAX_PAGE_SIZE: usize = 200;

/// Default number of Unicode characters returned for note-list previews.
pub const DEFAULT_NOTE_PREVIEW_CHARS: usize = 300;

/// Maximum preview length accepted from IPC callers.
pub const MAX_NOTE_PREVIEW_CHARS: usize = 10_000;

/// Maximum items permitted in a single bulk operation: 500.
pub const MAX_BULK_OPERATION_ITEMS: usize = 500;

/// Maximum concurrent background backup or restore operations: 1.
pub const MAX_CONCURRENT_BACKUP_OPERATIONS: usize = 1;

// --- Validation Functions ---

/// Validates note title length against `MAX_NOTE_TITLE_CHARS`.
/// Never truncates silently; returns an actionable error if violated.
pub fn validate_note_title(title: Option<&str>) -> Result<(), StorageError> {
    if let Some(t) = title {
        let char_count = t.chars().count();
        if char_count > MAX_NOTE_TITLE_CHARS {
            return Err(StorageError::Validation(format!(
                "Note title exceeds the maximum allowed limit of {MAX_NOTE_TITLE_CHARS} characters (received {char_count})."
            )));
        }
    }
    Ok(())
}

/// Counts whitespace-delimited words consistently with the frontend helper.
pub fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Returns true if the slice starting immediately after `<` begins a plausible HTML tag or comment.
/// Keeps stray plain-text comparisons like `x < 5` intact instead of dropping text as a tag.
fn is_plausible_tag_start(rest: &[u8]) -> bool {
    match rest.first() {
        Some(b) => b.is_ascii_alphabetic() || *b == b'/' || *b == b'!',
        None => false,
    }
}

/// Checks whether a lowercase tag name separates adjacent words (block/break elements).
fn is_word_breaking_tag(name: &str) -> bool {
    matches!(
        name,
        "br" | "p" | "div" | "li" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            | "blockquote" | "tr" | "hr"
    )
}

/// Checks whether a lowercase tag name is a non-text container whose contents must be ignored.
fn is_ignored_container(name: &str) -> bool {
    matches!(
        name,
        "script" | "style" | "iframe" | "object" | "embed" | "noscript" | "template" | "svg"
            | "math" | "head" | "meta" | "link"
    )
}

/// Counts visible words in a note description, ignoring safe HTML formatting tags,
/// comments, dropped containers, and `&nbsp;` entities. Matches `countDescriptionWords`
/// in `src/features/notes/utils/descriptionHtml.ts`.
pub fn count_description_words(html: &str) -> usize {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut words = 0usize;
    let mut in_word = false;
    let mut ignored_depth = 0usize;
    let mut ignored_tag: Option<String> = None;

    while i < len {
        let b = bytes[i];
        if b == b'<' && is_plausible_tag_start(&bytes[i + 1..]) {
            // HTML comment: <!-- ... -->
            if bytes[i + 1..].starts_with(b"!--") {
                if let Some(rel) = html[i + 4..].find("-->") {
                    i += 4 + rel + 3;
                } else {
                    break;
                }
                continue;
            }

            // Locate closing '>' respecting quoted attribute values
            let mut j = i + 1;
            let mut quote: u8 = 0;
            while j < len {
                let cb = bytes[j];
                if quote != 0 {
                    if cb == quote {
                        quote = 0;
                    }
                } else if cb == b'"' || cb == b'\'' {
                    quote = cb;
                } else if cb == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= len {
                // Unclosed tag at EOF: treat '<' as literal text
                if ignored_depth == 0 && !in_word {
                    in_word = true;
                    words += 1;
                }
                i += 1;
                continue;
            }

            let raw_tag = &html[i + 1..j];
            let trimmed = raw_tag.trim();
            let is_closing = trimmed.starts_with('/');
            let name_src = if is_closing {
                trimmed[1..].trim_start()
            } else {
                trimmed
            };
            let name_end = name_src
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(name_src.len());
            let tag_name = name_src[..name_end].to_ascii_lowercase();
            let is_self_closing = trimmed.ends_with('/') || matches!(tag_name.as_str(), "br" | "hr" | "meta" | "link" | "embed");

            if ignored_depth > 0 {
                if let Some(ref target) = ignored_tag {
                    if tag_name == *target {
                        if is_closing {
                            ignored_depth -= 1;
                            if ignored_depth == 0 {
                                ignored_tag = None;
                            }
                        } else if !is_self_closing {
                            ignored_depth += 1;
                        }
                    }
                }
            } else if !is_closing && is_ignored_container(&tag_name) && !is_self_closing {
                ignored_depth = 1;
                ignored_tag = Some(tag_name);
                in_word = false;
            } else if is_word_breaking_tag(&tag_name) {
                in_word = false;
            }

            i = j + 1;
            continue;
        }

        if ignored_depth > 0 {
            i += 1;
            continue;
        }

        // Treat HTML entity references as a single unit (with &nbsp; as whitespace).
        if b == b'&' {
            if let Some(rel) = html[i + 1..].find(';') {
                if rel > 0 && rel <= 10 {
                    let entity = &html[i + 1..i + 1 + rel];
                    let is_valid_entity = entity.bytes().all(|eb| eb.is_ascii_alphanumeric() || eb == b'#');
                    if is_valid_entity {
                        if entity.eq_ignore_ascii_case("nbsp") || entity == "#160" || entity.eq_ignore_ascii_case("#xa0") {
                            in_word = false;
                        } else if !in_word {
                            in_word = true;
                            words += 1;
                        }
                        i += 1 + rel + 1;
                        continue;
                    }
                }
            }
        }

        // Decode UTF-8 char cleanly for Unicode whitespace handling
        let ch = html[i..].chars().next().unwrap();
        if ch.is_whitespace() || ch == '\u{00a0}' {
            in_word = false;
        } else if !in_word {
            in_word = true;
            words += 1;
        }
        i += ch.len_utf8();
    }

    words
}

/// Validates note description byte size and word count against centralized limits.
/// Strips safe HTML formatting tags before counting words so formatting does not
/// consume the 500-word budget. Never truncates silently.
pub fn validate_note_description(description: Option<&str>) -> Result<(), StorageError> {
    if let Some(d) = description {
        if d.len() > MAX_NOTE_DESCRIPTION_BYTES {
            return Err(StorageError::Validation(format!(
                "Note description exceeds the maximum allowed size of {} KiB (received {} bytes).",
                MAX_NOTE_DESCRIPTION_BYTES / 1024,
                d.len()
            )));
        }
        let word_count = count_description_words(d);
        if word_count > MAX_NOTE_DESCRIPTION_WORDS {
            return Err(StorageError::Validation(format!(
                "Note description exceeds the maximum allowed limit of {MAX_NOTE_DESCRIPTION_WORDS} words (received {word_count})."
            )));
        }
    }
    Ok(())
}

/// Validates note content size in bytes against `MAX_NOTE_CONTENT_BYTES`.
/// Never truncates silently; returns an actionable error if violated.
pub fn validate_note_content(content: Option<&str>) -> Result<(), StorageError> {
    if let Some(c) = content {
        let byte_len = c.len();
        if byte_len > MAX_NOTE_CONTENT_BYTES {
            let max_mb = MAX_NOTE_CONTENT_BYTES / (1024 * 1024);
            let actual_mb = byte_len as f64 / (1024.0 * 1024.0);
            return Err(StorageError::Validation(format!(
                "Note content size ({actual_mb:.2} MB) exceeds the maximum allowed limit of {max_mb} MB."
            )));
        }
    }
    Ok(())
}

/// Validates tag name length against `MAX_TAG_NAME_CHARS`.
pub fn validate_tag_name(name: &str) -> Result<(), StorageError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(StorageError::Validation(
            "Tag name cannot be empty".to_string(),
        ));
    }
    let char_count = trimmed.chars().count();
    if char_count > MAX_TAG_NAME_CHARS {
        return Err(StorageError::Validation(format!(
            "Tag name cannot exceed {MAX_TAG_NAME_CHARS} characters"
        )));
    }
    Ok(())
}

/// Validates notebook name length against `MAX_NOTEBOOK_NAME_CHARS`.
pub fn validate_notebook_name(name: &str) -> Result<(), StorageError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(StorageError::Validation(
            "Notebook name cannot be empty".to_string(),
        ));
    }
    let char_count = trimmed.chars().count();
    if char_count > MAX_NOTEBOOK_NAME_CHARS {
        return Err(StorageError::Validation(format!(
            "Notebook name exceeds the maximum allowed limit of {MAX_NOTEBOOK_NAME_CHARS} characters (received {char_count})."
        )));
    }
    Ok(())
}

/// Validates requested bulk item count.
pub fn validate_bulk_operation_count(count: usize) -> Result<(), StorageError> {
    if count == 0 {
        return Err(StorageError::Validation(
            "No items selected for bulk operation.".to_string(),
        ));
    }
    if count > MAX_BULK_OPERATION_ITEMS {
        return Err(StorageError::Validation(format!(
            "Bulk operation item count ({count}) exceeds maximum allowed limit of {MAX_BULK_OPERATION_ITEMS} items."
        )));
    }
    Ok(())
}

/// Validates and clamps pagination parameters.
pub fn sanitize_pagination_bounds(limit: Option<usize>) -> usize {
    match limit {
        Some(l) if l > 0 => l.min(MAX_PAGE_SIZE),
        _ => DEFAULT_PAGE_SIZE,
    }
}

/// Applies a safe default and upper bound to list-preview content lengths.
pub fn sanitize_preview_limit(limit: Option<usize>) -> usize {
    match limit {
        Some(value) if value > 0 => value.min(MAX_NOTE_PREVIEW_CHARS),
        _ => DEFAULT_NOTE_PREVIEW_CHARS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_note_title_within_and_exceeding_limit() {
        assert!(validate_note_title(Some("Short title")).is_ok());
        assert!(validate_note_title(None).is_ok());

        let exactly_500 = "a".repeat(500);
        assert!(validate_note_title(Some(&exactly_500)).is_ok());

        let exceed_501 = "a".repeat(501);
        let res = validate_note_title(Some(&exceed_501));
        assert!(res.is_err());
        assert!(res
            .unwrap_err()
            .to_string()
            .contains("exceeds the maximum allowed limit of 500 characters"));
    }

    #[test]
    fn test_validate_note_content_size() {
        assert!(validate_note_content(Some("Hello world")).is_ok());
        assert!(validate_note_content(None).is_ok());

        let max_content = vec![b'x'; 1024]; // 1 KB
        let content_str = String::from_utf8(max_content).unwrap();
        assert!(validate_note_content(Some(&content_str)).is_ok());

        // Note content exceeding 10 MiB
        let oversized = "x".repeat(MAX_NOTE_CONTENT_BYTES + 1);
        let res = validate_note_content(Some(&oversized));
        assert!(res.is_err());
        assert!(res
            .unwrap_err()
            .to_string()
            .contains("exceeds the maximum allowed limit of 10 MB"));
    }

    #[test]
    fn test_validate_tag_name() {
        assert!(validate_tag_name("rust").is_ok());
        assert!(validate_tag_name("").is_err());
        assert!(validate_tag_name("   ").is_err());

        let exactly_100 = "t".repeat(100);
        assert!(validate_tag_name(&exactly_100).is_ok());

        let exceed_101 = "t".repeat(101);
        assert!(validate_tag_name(&exceed_101).is_err());
    }

    #[test]
    fn test_validate_notebook_name() {
        assert!(validate_notebook_name("Personal").is_ok());
        assert!(validate_notebook_name("").is_err());

        let exactly_200 = "n".repeat(200);
        assert!(validate_notebook_name(&exactly_200).is_ok());

        let exceed_201 = "n".repeat(201);
        assert!(validate_notebook_name(&exceed_201).is_err());
    }

    #[test]
    fn test_validate_bulk_operation_count() {
        assert!(validate_bulk_operation_count(1).is_ok());
        assert!(validate_bulk_operation_count(500).is_ok());
        assert!(validate_bulk_operation_count(0).is_err());
        assert!(validate_bulk_operation_count(501).is_err());
    }

    #[test]
    fn test_sanitize_pagination_bounds() {
        assert_eq!(sanitize_pagination_bounds(None), DEFAULT_PAGE_SIZE);
        assert_eq!(sanitize_pagination_bounds(Some(0)), DEFAULT_PAGE_SIZE);
        assert_eq!(sanitize_pagination_bounds(Some(25)), 25);
        assert_eq!(sanitize_pagination_bounds(Some(200)), 200);
        assert_eq!(sanitize_pagination_bounds(Some(500)), MAX_PAGE_SIZE);
    }

    #[test]
    fn test_count_description_words_ignores_html_tags_and_entities() {
        assert_eq!(count_description_words(""), 0);
        assert_eq!(count_description_words("<br><div><br></div><p>&nbsp;</p>"), 0);
        assert_eq!(count_description_words("<b>hello</b> <u>world</u>"), 2);
        assert_eq!(count_description_words("<ul><li>one</li><li>two</li><li>three</li></ul>"), 3);
        assert_eq!(count_description_words("<div>one</div><div>two</div>"), 2);
        assert_eq!(count_description_words("one<br>two"), 2);
        assert_eq!(count_description_words("x < 5 and y > 2"), 7);
        assert_eq!(count_description_words("<script>alert(1)</script>safe"), 1);
        assert_eq!(count_description_words("<!-- comment -->visible"), 1);
        assert_eq!(count_description_words("foo&nbsp;bar"), 2);
        assert_eq!(count_description_words("<b>foo</b>bar"), 1);
        assert_eq!(count_description_words("a&amp;b"), 1);
    }

    #[test]
    fn test_validate_note_description_byte_and_word_limits() {
        let tag_flood = "<b></b>".repeat(10_000);
        let res = validate_note_description(Some(&tag_flood));
        assert!(res.is_err());
        assert!(res.unwrap_err().to_string().contains("64 KiB"));

        let html_500 = (0..500)
            .map(|i| format!("<li><b>w{i}</b></li>"))
            .collect::<Vec<_>>()
            .join("");
        let wrapped = format!("<ul>{html_500}</ul>");
        assert!(validate_note_description(Some(&wrapped)).is_ok());

        let wrapped_501 = format!("<ul>{html_500}<li><u>extra</u></li></ul>");
        assert!(validate_note_description(Some(&wrapped_501)).is_err());
    }

    #[test]
    fn test_sanitize_preview_limit() {
        assert_eq!(sanitize_preview_limit(None), DEFAULT_NOTE_PREVIEW_CHARS);
        assert_eq!(sanitize_preview_limit(Some(0)), DEFAULT_NOTE_PREVIEW_CHARS);
        assert_eq!(sanitize_preview_limit(Some(500)), 500);
        assert_eq!(
            sanitize_preview_limit(Some(MAX_NOTE_PREVIEW_CHARS + 1)),
            MAX_NOTE_PREVIEW_CHARS
        );
    }
}
