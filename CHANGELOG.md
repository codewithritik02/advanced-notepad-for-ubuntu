# Changelog

All notable changes to **Personal Notepad** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [Unreleased]

---

## [0.1.15] - 2026-12-31

### Added
- **Unified ZIP-Only Export Page:** Replaced legacy separate export modals with a unified `ExportPage` backed by lightweight tree queries and pure selection tree helpers, with all export entry points consolidated (including the sidebar Export action).
- **Color-Coded File-Type Icons:** Distinct file-type icons across Explorer, External Documents, and Search results.

### Fixed
- **Explorer Cache Refresh After Import:** `handleConfirmImport` now calls `explorer.invalidateAll()` so imported notes appear immediately inside expanded folders.
- **Import Preview Conflict Policy & Error Feedback:** Removed the no-op `"Ask before conflict"` (`value="ask"`) option from `ImportPreviewModal` (keeping `DuplicatePolicy::Ask` in Rust for backwards compatibility) and added an inline `role="alert"` error banner when import fails.
- **Atomic ZIP Export Commit:** Removed unconditional `remove_file` before `rename` on Unix in `notes_zip.rs` (kept under `#[cfg(windows)]`) so a failed rename never deletes an existing `.zip`.
- **Import Preview Notebook Paths & Dark Mode Native Controls:** Target notebook dropdown now shows cycle-safe full hierarchy paths sorted A–Z via `computeNotebookPath`, and `tokens.css` sets `color-scheme: light` / `color-scheme: dark` for native checkboxes and scrollbars.
- **Sidebar Resize Drag Stability:** Attached drag listeners to `window` to prevent dropped pointer capture and deferred editor reflow/minimap redraws during drag.

### Performance
- **Single-Pass Encrypted Import Deduplication (`O(N + M)`):** Introduced SHA-256 `DuplicateLookupIndex` built lazily once per encrypted scan/import batch, including intra-batch deduplication.
- **Single-Pass ZIP Export & Streaming Asset Writes:** Added `resolve_export_targets_lightweight` to eliminate double decryption and N+1 tag/hierarchy queries during ZIP export, and streamed attachments sequentially before the note body so peak RAM stays bounded to one attachment without leaving broken `assets/` links.

---

## [0.1.14] - 2026-12-31

### Added
- **VS Code–Style 2-Pane Explorer Layout:** Replaced the fixed 3-pane middle `NotesList` column with a unified, virtualized, drag-resizable Explorer tree (`ExplorerSidebar` + `ExplorerTree` + `ExplorerRowItem`) displaying collapsible sections (`All Notes`, `Unfiled`, `Favorites`, `Notebooks`, `Tags`, `Trash`), nested A–Z folders, and notes together.
- **Resizable Explorer Sidebar:** Drag-to-resize 6px sash with zero React re-renders (`rAF` CSS variable update), double-click reset (`260px`), keyboard resizing (`ArrowLeft`/`ArrowRight`/`Home`/`End`/`Enter`), clamped `200px`–`min(520px, 45vw)`, persisted in `localStorage` and allowlisted SQLite `settings` (`sidebar_width`).
- **Rich Note Description Mini-Editor:** Upgraded the description field to a compact bordered WYSIWYG editor (`B`, `I`, `U`, `S`, Bullet List, Numbered List, Clear Formatting, live tag-free `X / 500 words` counter, safe paste sanitization, native undo/redo, and 64 KiB byte cap).
- **Lightweight Backend Tree Query:** Added `list_tree_note_items` (reuses covering indexes, **zero `content`/`preview`/`description` decryption**; benchmarked at `1.22ms` lazy folder load / `1.89ms` paginated All Notes across 1,200 encrypted notes).
- **Atomic `duplicate_note` & `ExportScope::Unfiled`:** Right-click note duplication (copies description, content, format, notebook placement, hidden flag, and tags in one transaction) and clean `Unfiled` batch export.
- **Shared `<ContextMenu>` Portal & Full Right-Click Menus:** `All Notes → Export All Notes`, `Unfiled → Export Unfiled Notes`, `Trash → Empty Trash`, `Note → Open / Rename (F2) / Move / Star / Pin / Hide / Duplicate / Copy Internal Link / Export / Move to Trash`.
- **Inline Explorer Search & Editor Breadcrumb:** TopBar search renders inline inside the Explorer sidebar (restoring exact expanded tree and scroll offset on `Esc`/Clear), `Ctrl+Shift+E` reveals the active note, and `NoteEditor` shows a clickable folder breadcrumb above the title.

### Removed
- Deleted obsolete `src/features/notes/components/NotesList/` (`NotesList.tsx`, `NotesList.css`, `NoteCard.tsx`), `.app-notes-list-pane` layout CSS, and `--notes-list-*` tokens (`-2,299` net lines).

### Fixed
- Eliminated phantom `Loading…` rows under parent folders with zero direct notes and imported `Sidebar.css` inside `ExplorerSidebar.tsx` for consistent header/action styling.

---

## [0.1.13] - 2026-12-31

### Added
- Editable **Description** field directly below the note title (auto-growing textarea, up to **500 words**, live subtle counter `X / 500 words`, warning/error styling, autosave/close-time validation).
- Additive SQLite schema migration **v10** (`notes.description TEXT NOT NULL DEFAULT ''`) with AAD-bound encryption support (`notes:{id}:description`) and full crypto-migration roundtrip handling.
- **Note Details Modal** opened from the header Info button (reusing shared `Modal`, displays Description word count when non-empty, closes on `Esc`/backdrop/`×`).

### Changed
- Removed inline `Updated / Created / Format` metadata strip and inline collapsible `NOTE DETAILS` box from the editor body, along with all dead CSS/state/helpers.
- Optimized description-only updates to skip re-encrypting the note body/preview and avoid firing the `notes_fts_au` FTS5 trigger; list preview queries intentionally skip `description`.
- Shared zero-allocation `countWords()` helper across note length stats and description validation.

---

## [0.1.12] - 2026-12-31

### Added
- Notebook tree **Focus / Drill-down mode** via hover action icon or right-click **Focus here**, with a compact breadcrumb bar (`‹`, `…` overflow menu for earlier parent folders, clickable parent crumb, full active folder name) that resets nested children to depth 0.

### Changed
- Reclaimed ~45px of horizontal width on every idle notebook tree row by rendering row actions as a hover/focus overlay and hiding the count badge on hover.
- Tightened notebook tree indentation (`6 + Math.min(depth, 4) * 10px`), compacted chevrons, and added subtle vertical hierarchy guide lines (`data-guide-depth`).

---

## [0.1.11] - 2026-12-31

### Added
- Streaming chunked AES-256-GCM (v2) encryption for attachments with full backward compatibility for legacy v1 files.
- Additive SQLite schema migrations v6–v9 (`external_documents`, stored encrypted-friendly note previews, query-plan indexes, and redundant index cleanup).
- Virtualized notes list rendering for long lists and bounded LRU editor view-state cache.

### Changed
- Dedicated read-only WAL SQLite connection split so reads and searches do not block behind writes.
- Lazy, zeroized in-memory search & backlink cache for encrypted vaults.
- Moved heavy backup, attachment, search, and backlink IPC commands to async `spawn_blocking` tasks with lock-free attachment encryption/decryption.
- Modularized oversized Rust backend files (`commands/storage/`, `services/import_export/`, extracted `*_tests.rs`) and frontend hooks (`useBackupAlerts`, `useTagActions`, `useNotebookActions`, `useFindInNote`, `sessionViewCache`, `virtualWindow`).

### Fixed
- Invalidated encrypted search cache on notebook deletion, added missing lock guards on maintenance/FTS commands, reset `NotesList` DOM `scrollTop` on view changes, added RAII reader reopen guard during restore, and fixed `decrypt_v2_stream` `EINTR` handling.
- Resolved remaining clippy warnings and updated legacy integration tests for streaming v2 envelopes and v8/v9 indexes.

---

## [0.1.10] - 2026-12-05

### Fixed
- The dim formatting tags no longer stay in place while the text scrolls: the editor text box is refitted whenever its width changes (scrollbar appearing, window resize, switching Edit/Preview) and never scrolls inside itself, so the tags always line up with the text.

---

## [0.1.9] - 2026-12-05

### Added
- The toolbar shows the styles the selection (or the caret) already has: bold, italic, strike, underline, code, highlight, colour and size buttons light up, and the current colour or size is ringed in its panel.
- "None" in the highlight and text colour panels and "Normal size" in the size panel remove just that style; they also work with the caret inside the styled text and across several lines.
- Plain-text notes: web addresses (`https://...`) are clickable in Preview.
- Edit mode draws formatting tags (`<mark ...>`, `<span style=...>`, `<u>`...) dim, so long tags stop dominating the text (notes up to 150,000 characters).

### Fixed
- Closing the window with a note over the 10 MB limit says why it cannot be saved instead of a generic failure.

---

## [0.1.8] - 2026-12-05

### Added
- Find in note (Ctrl+F): the search icon expands in place with next/previous, match case, and replace; matches are highlighted in both Edit and Preview.
- Link button inserts a web link (`https://`, `mailto:`) with optional link text (Ctrl+K); note-to-note linking stays in the "Linked from" section (Ctrl+Shift+K opens the note picker).
- Rich text formatting toolbar (bold, italic, strike, underline, highlight, colour, size, headings, lists, checklist, quote, code) for Markdown and plain-text notes.

### Changed
- The two list buttons are one: click for bullets, again for numbers, again to remove.
- Markdown headings no longer get an underline; a line appears only for `---`.

### Fixed
- Preview could freeze for up to a minute on notes with many unclosed `*`, `_`, `~~`, `[` or `<u>`; parsing now has a work budget.
- A note over 10 MB now says so when saving instead of a vague "Unable to save".
- Opening or importing a file that is still growing can no longer read past the 10 MiB limit.

---

## [0.1.7] - 2026-11-27

### Changed
- Note previews in the sidebar list keep the note's own line breaks (up to 4 lines) instead of showing one run-on line.

### Fixed
- The instance lock is now taken before any startup cleanup, and uses an OS file lock instead of a PID/`/proc` check, so a second launch can never delete a running instance's temporary data and a stale PID can't block startup.
- Decrypted attachment copies are removed when the window closes; the data folder is private (`0700`) on Linux.
- Saving an externally opened file keeps its permissions, never deletes the existing file on a failed write, and refuses to overwrite changes made to the file by another program.

---

## [0.1.6] - 2026-11-17

### Added
- "Linked from" cards have a **✕** button to remove the link from the other note (the link text stays as plain text), with a confirmation.

### Changed
- "Linked from" previews show `[Name](...)` instead of the full link ID.

---

## [0.1.5] - 2026-11-17

### Changed
- Backup, trash and restore notifications now appear in the top-right corner below the top bar, with a fixed width and word wrap for long messages.

### Added
- MIT `LICENSE`, `CONTRIBUTING.md`, and the reinstall command in the README.

---

## [0.1.4] - 2026-11-17

### Fixed
- Backup, trash and restore notifications are now styled as floating cards in the bottom-right corner. Their stylesheet was never loaded, so they showed as plain text at the bottom of the window.
- The "Loading incoming links..." spinner in "Linked from" now shows.

### Changed
- README rewritten: clear feature list, platform support (Linux available, Windows in progress), install steps, project structure, how to run from source safely, and how to contribute.

---

## [0.1.3] - 2026-11-17

### Added
- "Linked from" section now has a **+** button: pick one or more notes from a searchable list and a link to the current note is added to each of them. Notes that already link here are marked and skipped.

---

## [0.1.2] - 2026-11-17

### Changed
- **Settings, Import and Export are now full pages** instead of floating dialogs. They fill the area below the top bar, the body scrolls, and the action buttons stay visible at the bottom, so the export screen no longer runs off the screen.

## [0.1.1] - 2026-11-16

### Added
- **Notebook nesting up to 7 levels** (was 3), enforced in create, move and import, and in the UI (the "New Sub-notebook" option is disabled at the maximum depth).
- **Move notebook.** Right-click a notebook → "Move to..." opens a tree dialog (with a "Top level" option); invalid targets (itself, its own sub-notebooks, or a place that would exceed 7 levels) are disabled. New `move_notebook` command.
- **Quick "New Note"** in the notebook right-click menu creates a note directly inside that notebook.
- **Breadcrumb** (`Work › Projects › Desktop App`) above the note list for nested notebooks; each ancestor is clickable.
- **Expanded folders are remembered** across restarts.
- **ZIP export keeps the notebook folder structure.** Notes are placed under their notebook folders (`Work/Projects/Note/Note.md` with `assets/` beside it); unfiled notes stay at the root. A note named like a notebook gets a `(2)` suffix instead of merging into the notebook folder.

### Note
- ZIP files cannot be imported back yet, and JSON files are imported as plain text, so importing does not recreate notebook folders.

### Fixed
- The Settings "About" version label now matches the package version.
- **Large files froze the app.** Opening a plain-text/JSON file with tens of thousands of lines kept the interface busy for minutes. The minimap measured every word of the preview through the browser, which is quadratic on one huge text node. Large previews are now drawn as a single soft block (`MAX_PER_WORD_PREVIEW_CHARS`).
- **Single-instance socket path.** A very long `XDG_RUNTIME_DIR`/`TMPDIR` no longer breaks forwarding of "open with" files to the running window; it falls back to a shorter directory.
- **Test race.** Backup/restore tests that share process-wide flags now serialize consistently.

### Security
- Updated dev-tooling dependencies (`vite`, `source-map-js`) to clear two high-severity `npm audit` advisories. The shipped app was not affected (`npm audit --omit=dev`: 0).
- The generic `get_setting`/`set_setting` commands only accept an allowlist of interface keys (`auto_lock_settings`) and cap value size, so the webview can no longer read or overwrite `encryption_metadata` or `backup_settings`.

### Changed
- Test builds optimize only the crypto/SQLite dependencies, cutting the Rust test suite from ~5.5 minutes to ~1 minute. Production Argon2 parameters and release builds are unchanged.
- CI now runs `cargo audit`, `npm audit` (high severity), the editor browser regression test and a new test-safety guard (`npm run test:safety`) that fails if test code references the installed app's data location.

---

## [0.1.0] - 2026-10-17

### Added
- **Production Ubuntu Packaging**:
  - Pinned Debian deliverable `personal-notepad_0.1.0_amd64.deb` targeted for Ubuntu 24.04 LTS and 26.04 LTS (`amd64`).
  - FreeDesktop desktop launcher (`Personal Notepad.desktop`) with `Utility;TextEditor;` categories and MIME associations for `text/plain` and `text/markdown`.
  - Complete FreeDesktop icon hierarchy (`32x32`, `64x64`, `128x128`, `256x256`, `512x512`).
  - Strict filesystem separation: Binaries and desktop assets install to `/usr/bin/` and `/usr/share/`, while user notes, database, attachments, and backups strictly reside in `$XDG_DATA_HOME/com.personalnotepad.app/`.
- **Local-First Core Storage**:
  - Embedded SQLite database engine (`rusqlite`) with WAL (Write-Ahead Logging) journal mode.
  - Automated schema migration runner (`_migrations` table).
  - High-performance SQLite FTS5 full-text search index with automated trigger synchronization.
- **Privacy & Security Boundaries**:
  - 100% offline runtime operation with zero telemetry, zero cloud accounts, and zero remote network requests.
  - Phase 12 optional zero-knowledge master password encryption using Argon2id key derivation and AES-256-GCM authenticated ciphertext envelopes.
  - Automatic memory zeroization on app lock and ephemeral decrypted attachment cache cleanup.
  - Comprehensive executable blocking policy (`BLOCKED_EXECUTABLE_EXTENSIONS`) and canonical path traversal defense for attachment handling.
- **Native Desktop Integrations**:
  - Native file pickers via `tauri-plugin-dialog` for attachments, backup archive export/import, and notes import.
  - System default viewer dispatch via `tauri-plugin-opener` (`xdg-open`).
  - Safe failure recovery: Interrupted installations, schema upgrade errors, or disk space exhaustion never purge or corrupt user notes.

### Known Issues & Limitations
- Packaged `.deb` deliverable is currently compiled exclusively for `x86_64` (`amd64`). ARM64 (`aarch64`) packaging is planned for a future release.
- Windows distribution is planned under Phase 16.
