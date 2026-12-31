import React, { useEffect, useRef, useState } from "react";
import type { ExplorerRow } from "../utils/buildExplorerRows";

const MAX_VISUAL_INDENT_DEPTH = 6;
const BASE_INDENT_PX = 8;
const INDENT_STEP_PX = 12;
const AUTO_EXPAND_HOVER_MS = 500;

export interface RenameState {
  kind: "note" | "notebook";
  id: string;
  initialName: string;
}

export interface ExplorerRowItemProps {
  row: ExplorerRow;
  isSelected: boolean;
  isFocused: boolean;
  renameState: RenameState | null;
  onClick: (row: ExplorerRow) => void;
  onContextMenu: (event: React.MouseEvent, row: ExplorerRow) => void;
  onCommitRename: (kind: "note" | "notebook", id: string, nextName: string) => void;
  onCancelRename: () => void;
  onDropNote?: (noteId: string, destinationNotebookId: string | null) => void;
  onAutoExpandNotebook?: (notebookId: string) => void;
  onRetryBucket?: (bucketKey: string) => void;
  onLoadMore?: (bucketKey: string) => void;
  onQuickAction?: (action: "new-note" | "new-notebook" | "new-tag" | "more", row: ExplorerRow) => void;
}

const ChevronIcon = ({ expanded }: { expanded: boolean }) => (
  <svg
    width="12"
    height="12"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="2.3"
    strokeLinecap="round"
    strokeLinejoin="round"
    className={`explorer-chevron${expanded ? " is-expanded" : ""}`}
    aria-hidden="true"
  >
    <polyline points="9 18 15 12 9 6" />
  </svg>
);

const FolderIcon = ({ open }: { open: boolean }) => (
  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    {open ? (
      <path d="M5 19a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v1M5 19h14a2 2 0 0 0 2-2l1-6H7l-2 6a2 2 0 0 1-2 2z" />
    ) : (
      <path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" />
    )}
  </svg>
);

const NoteFileIcon = ({ isMarkdown }: { isMarkdown: boolean }) => (
  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
    <polyline points="14 2 14 8 20 8" />
    {isMarkdown ? (
      <path d="M8 15v-4l2 2 2-2v4" />
    ) : (
      <>
        <line x1="8" y1="13" x2="16" y2="13" />
        <line x1="8" y1="17" x2="13" y2="17" />
      </>
    )}
  </svg>
);

const AllNotesIcon = () => (
  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20" />
    <path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z" />
  </svg>
);

const UnfiledIcon = () => (
  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <polyline points="22 12 16 12 14 15 10 15 8 12 2 12" />
    <path d="M5.45 5.11L2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z" />
  </svg>
);

const StarIcon = ({ filled }: { filled?: boolean }) => (
  <svg width="13" height="13" viewBox="0 0 24 24" fill={filled ? "currentColor" : "none"} stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2" />
  </svg>
);

const PinBadgeIcon = () => (
  <svg width="11" height="11" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <line x1="12" y1="17" x2="12" y2="22" />
    <path d="M5 17h14v-1.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a2 2 0 0 0 0-4H8a2 2 0 0 0 0 4h1v4.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24Z" />
  </svg>
);

const HiddenBadgeIcon = () => (
  <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19" />
    <line x1="1" y1="1" x2="23" y2="23" />
  </svg>
);

const ClipIcon = () => (
  <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="m21.44 11.05-9.19 9.19a6 6 0 0 1-8.49-8.49l8.49-8.49a4 4 0 0 1 5.66 5.66l-9.2 9.19a2 2 0 0 1-2.83-2.83l8.49-8.48" />
  </svg>
);

const HashIcon = () => (
  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <line x1="4" y1="9" x2="20" y2="9" />
    <line x1="4" y1="15" x2="20" y2="15" />
    <line x1="10" y1="3" x2="8" y2="21" />
    <line x1="16" y1="3" x2="14" y2="21" />
  </svg>
);

const TrashIcon = () => (
  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <polyline points="3 6 5 6 21 6" />
    <path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" />
  </svg>
);

const PlusSmallIcon = () => (
  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.3" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <line x1="12" y1="5" x2="12" y2="19" />
    <line x1="5" y1="12" x2="19" y2="12" />
  </svg>
);

function getSectionIcon(sectionId: string) {
  switch (sectionId) {
    case "all-notes":
      return <AllNotesIcon />;
    case "unfiled":
      return <UnfiledIcon />;
    case "favorites":
      return <StarIcon />;
    case "notebooks":
      return <FolderIcon open={false} />;
    case "tags":
      return <HashIcon />;
    case "trash":
      return <TrashIcon />;
    default:
      return null;
  }
}

export const ExplorerRowItem = React.memo<ExplorerRowItemProps>(({
  row,
  isSelected,
  isFocused,
  renameState,
  onClick,
  onContextMenu,
  onCommitRename,
  onCancelRename,
  onDropNote,
  onAutoExpandNotebook,
  onRetryBucket,
  onLoadMore,
  onQuickAction,
}) => {
  const [isDragOver, setIsDragOver] = useState(false);
  const [draftName, setDraftName] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const expandTimerRef = useRef<number | null>(null);

  const isRenaming =
    (row.kind === "notebook" &&
      renameState?.kind === "notebook" &&
      renameState.id === row.notebook.id) ||
    (row.kind === "note" &&
      renameState?.kind === "note" &&
      renameState.id === row.note.id);

  useEffect(() => {
    if (!isRenaming || !renameState) return;
    setDraftName(renameState.initialName);
    const frame = window.requestAnimationFrame(() => {
      inputRef.current?.focus();
      inputRef.current?.select();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [isRenaming, renameState]);

  useEffect(() => {
    return () => {
      if (expandTimerRef.current !== null) {
        window.clearTimeout(expandTimerRef.current);
      }
    };
  }, []);

  const clearExpandTimer = () => {
    if (expandTimerRef.current !== null) {
      window.clearTimeout(expandTimerRef.current);
      expandTimerRef.current = null;
    }
  };

  const visualDepth = Math.min(row.depth, MAX_VISUAL_INDENT_DEPTH);
  const paddingLeft = BASE_INDENT_PX + visualDepth * INDENT_STEP_PX;

  const canDrop =
    (row.kind === "notebook" || (row.kind === "section" && row.sectionId === "unfiled")) &&
    !!onDropNote;

  const handleDragOver = (event: React.DragEvent) => {
    if (!canDrop || !event.dataTransfer.types.includes("application/x-note-id")) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    if (!isDragOver) {
      setIsDragOver(true);
      if (row.kind === "notebook" && !row.expanded && onAutoExpandNotebook && expandTimerRef.current === null) {
        expandTimerRef.current = window.setTimeout(() => {
          expandTimerRef.current = null;
          onAutoExpandNotebook(row.notebook.id);
        }, AUTO_EXPAND_HOVER_MS);
      }
    }
  };

  const handleDragLeave = (event: React.DragEvent) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
      setIsDragOver(false);
      clearExpandTimer();
    }
  };

  const handleDrop = (event: React.DragEvent) => {
    if (!canDrop) return;
    event.preventDefault();
    event.stopPropagation();
    setIsDragOver(false);
    clearExpandTimer();
    const noteId = event.dataTransfer.getData("application/x-note-id");
    if (!noteId || !onDropNote) return;
    const destinationId = row.kind === "notebook" ? row.notebook.id : null;
    onDropNote(noteId, destinationId);
  };

  const commitInlineRename = () => {
    if (!renameState) return;
    const trimmed = draftName.trim();
    if (trimmed && trimmed !== renameState.initialName) {
      onCommitRename(renameState.kind, renameState.id, trimmed);
    } else {
      onCancelRename();
    }
  };

  if (row.kind === "status") {
    return (
      <div
        className={`explorer-row explorer-row--status is-${row.state}`}
        style={{ paddingLeft: `${paddingLeft + 16}px` }}
        role="treeitem"
        aria-level={row.depth + 1}
        aria-selected={false}
        onClick={() => {
          if (row.state === "error") onRetryBucket?.(row.bucketKey);
        }}
      >
        <span className="explorer-row-label">{row.message}</span>
      </div>
    );
  }

  if (row.kind === "load-more") {
    return (
      <button
        type="button"
        className="explorer-row explorer-row--load-more"
        style={{ paddingLeft: `${paddingLeft + 16}px` }}
        disabled={row.loading}
        onClick={() => onLoadMore?.(row.bucketKey)}
      >
        {row.loading ? "Loading…" : "Load more…"}
      </button>
    );
  }

  const rowClassName = [
    "explorer-row",
    `explorer-row--${row.kind}`,
    isSelected ? "is-selected" : "",
    isFocused ? "is-focused" : "",
    isDragOver ? "is-drag-over" : "",
    row.kind === "note" && row.note.isHidden ? "is-hidden-note" : "",
  ]
    .filter(Boolean)
    .join(" ");

  const labelText =
    row.kind === "section"
      ? row.label
      : row.kind === "notebook"
      ? row.notebook.name
      : row.kind === "tag"
      ? row.tag.name
      : row.note.title.trim() || "Untitled Note";

  const guideDepth = row.depth > 0 ? Math.min(row.depth - 1, 5) : undefined;

  return (
    <div
      className={rowClassName}
      style={{ paddingLeft: `${paddingLeft}px` }}
      role="treeitem"
      aria-level={row.depth + 1}
      aria-selected={isSelected}
      aria-expanded={
        row.kind === "section" || row.kind === "notebook" || row.kind === "tag"
          ? row.expanded
          : undefined
      }
      data-row-key={row.key}
      data-guide-depth={guideDepth}
      draggable={row.kind === "note" && !row.isTrash && !isRenaming}
      onDragStart={(event) => {
        if (row.kind !== "note" || row.isTrash || isRenaming) {
          event.preventDefault();
          return;
        }
        event.dataTransfer.setData("application/x-note-id", row.note.id);
        event.dataTransfer.setData("text/plain", row.note.id);
        event.dataTransfer.effectAllowed = "move";
      }}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      onClick={() => {
        if (!isRenaming) onClick(row);
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        event.stopPropagation();
        onContextMenu(event, row);
      }}
      title={labelText}
    >
      {/* Expand / collapse chevron */}
      {row.kind === "section" || row.kind === "notebook" || row.kind === "tag" ? (
        <span className="explorer-chevron-slot">
          {row.kind === "notebook" && !row.hasChildren ? null : (
            <ChevronIcon expanded={row.expanded} />
          )}
        </span>
      ) : (
        <span className="explorer-chevron-slot" aria-hidden="true" />
      )}

      {/* Icon */}
      <span
        className={`explorer-row-icon${
          row.kind === "note" && row.note.format === "md" ? " is-md" : ""
        }${row.kind === "section" && row.sectionId === "trash" ? " is-trash" : ""}`}
      >
        {row.kind === "section"
          ? getSectionIcon(row.sectionId)
          : row.kind === "notebook"
          ? <FolderIcon open={row.expanded} />
          : row.kind === "tag"
          ? <HashIcon />
          : <NoteFileIcon isMarkdown={row.note.format === "md"} />}
      </span>

      {/* Label or inline rename input */}
      {isRenaming ? (
        <input
          ref={inputRef}
          type="text"
          className="explorer-rename-input"
          value={draftName}
          aria-label={`Rename ${renameState?.kind}`}
          onClick={(e) => e.stopPropagation()}
          onChange={(e) => setDraftName(e.target.value)}
          onBlur={commitInlineRename}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Enter") {
              e.preventDefault();
              commitInlineRename();
            } else if (e.key === "Escape") {
              e.preventDefault();
              onCancelRename();
            }
          }}
        />
      ) : (
        <span className="explorer-row-label">{labelText}</span>
      )}

      {/* Compact right-aligned badges */}
      {!isRenaming && (
        <span className="explorer-row-meta">
          {row.kind === "note" && row.note.isPinned && !row.isTrash && (
            <span className="explorer-badge-icon is-pinned" title="Pinned" aria-label="Pinned">
              <PinBadgeIcon />
            </span>
          )}
          {row.kind === "note" && row.note.isHidden && (
            <span className="explorer-badge-icon is-hidden" title="Hidden" aria-label="Hidden">
              <HiddenBadgeIcon />
            </span>
          )}
          {row.kind === "note" && row.note.isFavorite && (
            <span className="explorer-badge-icon is-favorite" title="Favorite" aria-label="Favorite">
              <StarIcon filled />
            </span>
          )}
          {row.kind === "note" && row.note.attachmentCount > 0 && (
            <span
              className="explorer-badge-icon"
              title={`${row.note.attachmentCount} attachment${row.note.attachmentCount === 1 ? "" : "s"}`}
              aria-label={`${row.note.attachmentCount} attachments`}
            >
              <ClipIcon />
            </span>
          )}
          {(row.kind === "section" || row.kind === "notebook" || row.kind === "tag") &&
            row.count !== undefined &&
            row.count > 0 && (
              <span
                className={`explorer-row-count${
                  row.kind === "section" && row.sectionId === "trash" ? " is-trash" : ""
                }`}
              >
                {row.count}
              </span>
            )}
        </span>
      )}

      {/* Hover-only quick action overlay (zero idle width cost) */}
      {!isRenaming && onQuickAction && (
        <span className="explorer-row-actions" onClick={(e) => e.stopPropagation()}>
          {row.kind === "notebook" && (
            <>
              <button
                type="button"
                className="explorer-action-btn"
                title="New Note in folder"
                aria-label={`New note in ${row.notebook.name}`}
                onClick={() => onQuickAction("new-note", row)}
              >
                <PlusSmallIcon />
              </button>
              <button
                type="button"
                className="explorer-action-btn"
                title="New Sub-notebook"
                aria-label={`New sub-notebook in ${row.notebook.name}`}
                onClick={() => onQuickAction("new-notebook", row)}
              >
                <FolderIcon open={false} />
              </button>
            </>
          )}
          {row.kind === "section" && row.sectionId === "notebooks" && (
            <button
              type="button"
              className="explorer-action-btn"
              title="New Notebook"
              aria-label="New notebook"
              onClick={() => onQuickAction("new-notebook", row)}
            >
              <PlusSmallIcon />
            </button>
          )}
          {row.kind === "section" && row.sectionId === "tags" && (
            <button
              type="button"
              className="explorer-action-btn"
              title="New Tag"
              aria-label="New tag"
              onClick={() => onQuickAction("new-tag", row)}
            >
              <PlusSmallIcon />
            </button>
          )}
        </span>
      )}
    </div>
  );
});

ExplorerRowItem.displayName = "ExplorerRowItem";
