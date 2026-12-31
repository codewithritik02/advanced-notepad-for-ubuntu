import React, { useCallback, useMemo, useRef, useState } from "react";
import { ContextMenu, type ContextMenuEntry } from "../../../components/ui";
import { useSidebarState } from "../../../layouts/sidebarState";
import type { Notebook } from "../../notebooks/types";
import type { Tag } from "../../tags/types";
import type { NoteListItem, NotesListStatus } from "../../notes/types";
import type { ExternalDocument } from "../../../services/storage/openFiles";
import type { TreeNoteItem, TreeSortOrder } from "../../../services/storage/types";
import type { ExplorerBucketCache, ExplorerSectionId } from "../types";
import type { ExplorerRow } from "../utils/buildExplorerRows";
import {
  buildBlankMenuItems,
  buildNoteMenuItems,
  buildNotebookMenuItems,
  buildSectionMenuItems,
  buildTagMenuItems,
  type ExplorerMenuActions,
} from "../utils/buildContextMenuItems";
import { ExplorerTree } from "./ExplorerTree";
import { ExplorerSearchPanel } from "./ExplorerSearchPanel";
import type { RenameState } from "./ExplorerRowItem";
import "../../../components/Sidebar/Sidebar.css";
import "./ExplorerSidebar.css";

interface OpenMenuState {
  x: number;
  y: number;
  header?: string;
  items: ContextMenuEntry[];
}

export interface ExplorerSidebarProps {
  notebooks: ReadonlyArray<Notebook>;
  tags: ReadonlyArray<Tag>;
  expandedSections: ReadonlySet<ExplorerSectionId>;
  expandedNotebookIds: ReadonlySet<string>;
  expandedTagIds: ReadonlySet<string>;
  cache: ExplorerBucketCache;
  sort: TreeSortOrder;
  noteCounts?: Record<string, number>;
  tagCounts?: Record<string, number>;
  selectedNoteId?: string | null;
  // External files opened via "Open with"
  externalDocuments?: ExternalDocument[];
  selectedExternalId?: string | null;
  onSelectExternal?: (id: string) => void;
  onCloseExternal?: (id: string) => void;
  onTogglePinExternal?: (id: string) => void;
  // Search view
  isSearchActive: boolean;
  searchQuery: string;
  searchResults: NoteListItem[];
  searchStatus: NotesListStatus;
  searchResultCountLabel?: string;
  searchErrorMessage?: string;
  onClearSearch: () => void;
  onRetrySearch?: () => void;
  onSelectSearchResult: (noteId: string) => void;
  // Tree & action callbacks
  onToggleSort: () => void;
  onToggleSection: (sectionId: ExplorerSectionId) => void;
  onToggleNotebook: (notebookId: string) => void;
  onAutoExpandNotebook?: (notebookId: string) => void;
  onToggleTag: (tagId: string) => void;
  onSelectNote: (noteId: string, isTrash: boolean) => void;
  onLoadMore: (bucketKey: string) => void;
  onRetryBucket: (bucketKey: string) => void;
  onCommitRename: (kind: "note" | "notebook", id: string, nextName: string) => void;
  onDropNote?: (noteId: string, destinationNotebookId: string | null) => void;
  menuActions: ExplorerMenuActions;
}

const PinIcon = () => (
  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <line x1="12" y1="17" x2="12" y2="22" />
    <path d="M5 17h14v-1.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a2 2 0 0 0 0-4H8a2 2 0 0 0 0 4h1v4.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24Z" />
  </svg>
);

const AppLogoIcon = () => (
  <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
    <polyline points="14 2 14 8 20 8" />
    <line x1="16" y1="13" x2="8" y2="13" />
    <line x1="16" y1="17" x2="8" y2="17" />
  </svg>
);

const PlusIcon = () => (
  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <line x1="12" y1="5" x2="12" y2="19" />
    <line x1="5" y1="12" x2="19" y2="12" />
  </svg>
);

const ImportIcon = () => (
  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
    <polyline points="7 10 12 15 17 10" />
    <line x1="12" y1="15" x2="12" y2="3" />
  </svg>
);

const SortIcon = () => (
  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M3 6h12" />
    <path d="M3 12h8" />
    <path d="M3 18h4" />
    <path d="m18 9 3 3-3 3" />
    <path d="M21 12H15" />
  </svg>
);

const CollapseAllIcon = () => (
  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <polyline points="17 11 12 6 7 11" />
    <polyline points="17 18 12 13 7 18" />
  </svg>
);

const NewFolderIcon = () => (
  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" />
    <line x1="12" y1="11" x2="12" y2="17" />
    <line x1="9" y1="14" x2="15" y2="14" />
  </svg>
);

const ExternalFileIcon = () => (
  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
    <polyline points="15 3 21 3 21 9" />
    <line x1="10" y1="14" x2="21" y2="3" />
  </svg>
);

const CloseIcon = () => (
  <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <line x1="18" y1="6" x2="6" y2="18" />
    <line x1="6" y1="6" x2="18" y2="18" />
  </svg>
);

function noteListItemToTreeNote(item: NoteListItem): TreeNoteItem {
  return {
    id: item.id,
    title: item.title,
    format: "txt",
    notebookId: item.notebookId ?? null,
    isFavorite: !!item.isFavorite,
    isPinned: !!item.isPinned,
    isHidden: !!item.isHidden,
    isDeleted: !!item.isDeleted,
    modifiedAt: item.updatedAt ?? "",
    deletedAt: item.deletedAt ?? null,
    attachmentCount: item.attachmentCount ?? 0,
  };
}

/**
 * VS Code–style unified Explorer sidebar replacing the legacy middle notes-list column.
 * Hosts brand header, primary actions, Explorer utility bar (sort toggle, collapse all,
 * new notebook), virtualized unified tree, inline search results, and shared context menus.
 */
export const ExplorerSidebar: React.FC<ExplorerSidebarProps> = ({
  notebooks,
  tags,
  expandedSections,
  expandedNotebookIds,
  expandedTagIds,
  cache,
  sort,
  noteCounts,
  tagCounts,
  selectedNoteId,
  externalDocuments = [],
  selectedExternalId = null,
  onSelectExternal,
  onCloseExternal,
  onTogglePinExternal,
  isSearchActive,
  searchQuery,
  searchResults,
  searchStatus,
  searchResultCountLabel,
  searchErrorMessage,
  onClearSearch,
  onRetrySearch,
  onSelectSearchResult,
  onToggleSort,
  onToggleSection,
  onToggleNotebook,
  onAutoExpandNotebook,
  onToggleTag,
  onSelectNote,
  onLoadMore,
  onRetryBucket,
  onCommitRename,
  onDropNote,
  menuActions,
}) => {
  const { isCompact, isPinned, togglePin } = useSidebarState();
  const [menuState, setMenuState] = useState<OpenMenuState | null>(null);
  const [renameState, setRenameState] = useState<RenameState | null>(null);
  const treeScrollRef = useRef(0);

  const notebookDepthMap = useMemo(() => {
    const byId = new Map<string, Notebook>();
    for (const nb of notebooks) byId.set(nb.id, nb);
    const depths = new Map<string, number>();
    for (const nb of notebooks) {
      let depth = 1;
      let cur: Notebook | undefined = nb;
      const seen = new Set<string>();
      while (cur?.parent_id && !seen.has(cur.id)) {
        seen.add(cur.id);
        cur = byId.get(cur.parent_id);
        if (cur) depth++;
      }
      depths.set(nb.id, depth);
    }
    return depths;
  }, [notebooks]);

  // Wrap rename actions so right-click "Rename" enters inline edit directly inside Explorer.
  const wrappedActions = useMemo<ExplorerMenuActions>(
    () => ({
      ...menuActions,
      onRenameNotebook: (nb) => {
        setRenameState({ kind: "notebook", id: nb.id, initialName: nb.name });
      },
      onRenameNote: (note) => {
        setRenameState({ kind: "note", id: note.id, initialName: note.title });
      },
    }),
    [menuActions],
  );

  const handleRowContextMenu = useCallback(
    (event: React.MouseEvent, row: ExplorerRow) => {
      if (row.kind === "section") {
        setMenuState({
          x: event.clientX,
          y: event.clientY,
          header: row.label,
          items: buildSectionMenuItems(row.sectionId, row.expanded, row.count, wrappedActions),
        });
      } else if (row.kind === "notebook") {
        setMenuState({
          x: event.clientX,
          y: event.clientY,
          header: row.notebook.name,
          items: buildNotebookMenuItems(
            row.notebook,
            notebookDepthMap.get(row.notebook.id) ?? 1,
            wrappedActions,
          ),
        });
      } else if (row.kind === "note") {
        setMenuState({
          x: event.clientX,
          y: event.clientY,
          header: row.note.title.trim() || "Untitled Note",
          items: buildNoteMenuItems(row.note, row.isTrash, wrappedActions),
        });
      } else if (row.kind === "tag") {
        setMenuState({
          x: event.clientX,
          y: event.clientY,
          header: `#${row.tag.name}`,
          items: buildTagMenuItems(row.tag, wrappedActions),
        });
      }
    },
    [wrappedActions, notebookDepthMap],
  );

  const handleBlankContextMenu = useCallback(
    (event: React.MouseEvent) => {
      setMenuState({
        x: event.clientX,
        y: event.clientY,
        items: buildBlankMenuItems(wrappedActions),
      });
    },
    [wrappedActions],
  );

  const handleSearchResultContextMenu = useCallback(
    (event: React.MouseEvent, item: NoteListItem) => {
      const treeNote = noteListItemToTreeNote(item);
      setMenuState({
        x: event.clientX,
        y: event.clientY,
        header: treeNote.title.trim() || "Untitled Note",
        items: buildNoteMenuItems(treeNote, treeNote.isDeleted, wrappedActions),
      });
    },
    [wrappedActions],
  );

  const handleRequestDelete = useCallback(
    (row: ExplorerRow) => {
      if (row.kind === "notebook") {
        wrappedActions.onDeleteNotebook(row.notebook);
      } else if (row.kind === "note") {
        if (row.isTrash) wrappedActions.onPermanentlyDeleteNote(row.note);
        else wrappedActions.onTrashNote(row.note);
      }
    },
    [wrappedActions],
  );

  const handleQuickAction = useCallback(
    (action: "new-note" | "new-notebook" | "new-tag" | "more", row: ExplorerRow) => {
      if (action === "new-note" && row.kind === "notebook") {
        wrappedActions.onNewNote(row.notebook.id);
      } else if (action === "new-notebook") {
        wrappedActions.onNewNotebook(row.kind === "notebook" ? row.notebook.id : null);
      } else if (action === "new-tag") {
        wrappedActions.onNewTag();
      }
    },
    [wrappedActions],
  );

  const handleCommitInlineRename = useCallback(
    (kind: "note" | "notebook", id: string, nextName: string) => {
      setRenameState(null);
      onCommitRename(kind, id, nextName);
    },
    [onCommitRename],
  );

  return (
    <div className={`explorer-sidebar${isCompact ? " is-compact" : ""}`}>
      {/* Brand Header */}
      <div className="sidebar-header">
        <div className="sidebar-brand">
          <div className="sidebar-brand-icon">
            <AppLogoIcon />
          </div>
          <span className="sidebar-brand-name">Personal Notepad</span>
        </div>
        {togglePin && !isCompact && (
          <button
            type="button"
            className={`sidebar-pin-btn ${isPinned ? "is-pinned" : ""}`}
            onClick={togglePin}
            aria-pressed={isPinned}
            aria-label={isPinned ? "Unpin sidebar" : "Pin sidebar open"}
            title={isPinned ? "Unpin sidebar" : "Pin sidebar open"}
          >
            <PinIcon />
          </button>
        )}
      </div>

      {/* Primary Actions */}
      <div className="sidebar-actions">
        <button
          type="button"
          className="btn-new-note"
          onClick={() => wrappedActions.onNewNote(null)}
          aria-label="Create new note"
          title="New Note (Ctrl+N)"
        >
          <PlusIcon />
          <span>New Note</span>
        </button>
        <button
          type="button"
          className="btn-import-notes"
          onClick={wrappedActions.onImportNotes}
          aria-label="Import notes"
          title="Import Notes…"
        >
          <ImportIcon />
          <span>Import</span>
        </button>
      </div>

      {/* Compact icon-rail view hides the dense Explorer tree */}
      {!isCompact && (
        <>
          {/* External open files strip ("Open with") */}
          {externalDocuments.length > 0 && (
            <div className="explorer-external-section">
              <div className="explorer-utility-bar">
                <span className="explorer-utility-title">External</span>
              </div>
              <ul className="sidebar-nav-list sidebar-external-list">
                {externalDocuments.map((doc) => (
                  <li key={doc.id} className="sidebar-external-row">
                    <button
                      type="button"
                      className={`sidebar-nav-item ${selectedExternalId === doc.id ? "is-active" : ""}`}
                      onClick={() => onSelectExternal?.(doc.id)}
                      title={doc.path}
                    >
                      <span className="nav-item-icon"><ExternalFileIcon /></span>
                      <span className="nav-item-label">{doc.fileName}</span>
                    </button>
                    {onTogglePinExternal && (
                      <button
                        type="button"
                        className={`sidebar-external-pin ${doc.pinned ? "is-pinned" : ""}`}
                        onClick={() => onTogglePinExternal(doc.id)}
                        aria-label={doc.pinned ? `Unpin ${doc.fileName}` : `Pin ${doc.fileName}`}
                      >
                        <PinIcon />
                      </button>
                    )}
                    {onCloseExternal && (
                      <button
                        type="button"
                        className="sidebar-external-close"
                        onClick={() => onCloseExternal(doc.id)}
                        aria-label={`Close ${doc.fileName}`}
                      >
                        <CloseIcon />
                      </button>
                    )}
                  </li>
                ))}
              </ul>
            </div>
          )}

          {/* Explorer Utility Bar */}
          {!isSearchActive && (
            <div className="explorer-utility-bar">
              <span className="explorer-utility-title">Explorer</span>
              <div className="explorer-utility-actions">
                <button
                  type="button"
                  className={`explorer-utility-btn${sort === "title" ? " is-active" : ""}`}
                  onClick={onToggleSort}
                  title={
                    sort === "modified"
                      ? "Sort notes: Modified (click for A–Z)"
                      : "Sort notes: A–Z (click for Modified)"
                  }
                  aria-label="Toggle note sort order"
                >
                  <SortIcon />
                </button>
                <button
                  type="button"
                  className="explorer-utility-btn"
                  onClick={() => wrappedActions.onNewNotebook(null)}
                  title="New Notebook"
                  aria-label="New Notebook"
                >
                  <NewFolderIcon />
                </button>
                <button
                  type="button"
                  className="explorer-utility-btn"
                  onClick={wrappedActions.onCollapseAllNotebooks}
                  title="Collapse All Folders"
                  aria-label="Collapse All Folders"
                >
                  <CollapseAllIcon />
                </button>
              </div>
            </div>
          )}

          {/* Search Panel or Unified Explorer Tree */}
          {isSearchActive ? (
            <ExplorerSearchPanel
              query={searchQuery}
              results={searchResults}
              status={searchStatus}
              resultCountLabel={searchResultCountLabel}
              errorMessage={searchErrorMessage}
              selectedNoteId={selectedNoteId}
              onSelectNote={onSelectSearchResult}
              onClearSearch={onClearSearch}
              onRetry={onRetrySearch}
              onResultContextMenu={handleSearchResultContextMenu}
            />
          ) : (
            <ExplorerTree
              notebooks={notebooks}
              tags={tags}
              expandedSections={expandedSections}
              expandedNotebookIds={expandedNotebookIds}
              expandedTagIds={expandedTagIds}
              cache={cache}
              noteCounts={noteCounts}
              tagCounts={tagCounts}
              selectedNoteId={selectedNoteId}
              renameState={renameState}
              onToggleSection={onToggleSection}
              onToggleNotebook={onToggleNotebook}
              onAutoExpandNotebook={onAutoExpandNotebook}
              onToggleTag={onToggleTag}
              onSelectNote={onSelectNote}
              onLoadMore={onLoadMore}
              onRetryBucket={onRetryBucket}
              onRowContextMenu={handleRowContextMenu}
              onBlankContextMenu={handleBlankContextMenu}
              onRequestRename={setRenameState}
              onCommitRename={handleCommitInlineRename}
              onCancelRename={() => setRenameState(null)}
              onRequestDelete={handleRequestDelete}
              onDropNote={onDropNote}
              onQuickAction={handleQuickAction}
              initialScrollTop={treeScrollRef.current}
              onScrollTopChange={(next) => {
                treeScrollRef.current = next;
              }}
            />
          )}
        </>
      )}

      {menuState && (
        <ContextMenu
          x={menuState.x}
          y={menuState.y}
          header={menuState.header}
          items={menuState.items}
          onClose={() => setMenuState(null)}
        />
      )}
    </div>
  );
};
