import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { computeVirtualWindow } from "../../notes/utils/virtualWindow";
import type { Notebook } from "../../notebooks/types";
import type { Tag } from "../../tags/types";
import type { ExplorerBucketCache, ExplorerSectionId } from "../types";
import {
  buildExplorerRows,
  findParentRowIndex,
  getRenameTarget,
  type ExplorerRow,
} from "../utils/buildExplorerRows";
import { ExplorerRowItem, type RenameState } from "./ExplorerRowItem";
import "./ExplorerTree.css";

const ROW_HEIGHT = 28;
const VIRTUALIZE_THRESHOLD = 100;
const OVERSCAN = 10;

export interface ExplorerTreeProps {
  notebooks: ReadonlyArray<Notebook>;
  tags: ReadonlyArray<Tag>;
  expandedSections: ReadonlySet<ExplorerSectionId>;
  expandedNotebookIds: ReadonlySet<string>;
  expandedTagIds: ReadonlySet<string>;
  cache: ExplorerBucketCache;
  noteCounts?: Record<string, number>;
  tagCounts?: Record<string, number>;
  selectedNoteId?: string | null;
  renameState: RenameState | null;
  onToggleSection: (sectionId: ExplorerSectionId) => void;
  onToggleNotebook: (notebookId: string) => void;
  onAutoExpandNotebook?: (notebookId: string) => void;
  onToggleTag: (tagId: string) => void;
  onSelectNote: (noteId: string, isTrash: boolean) => void;
  onLoadMore: (bucketKey: string) => void;
  onRetryBucket: (bucketKey: string) => void;
  onRowContextMenu: (event: React.MouseEvent, row: ExplorerRow) => void;
  onBlankContextMenu: (event: React.MouseEvent) => void;
  onRequestRename: (target: RenameState) => void;
  onCommitRename: (kind: "note" | "notebook", id: string, nextName: string) => void;
  onCancelRename: () => void;
  onRequestDelete?: (row: ExplorerRow) => void;
  onDropNote?: (noteId: string, destinationNotebookId: string | null) => void;
  onQuickAction?: (action: "new-note" | "new-notebook" | "new-tag" | "more", row: ExplorerRow) => void;
  /** Optional scroll offset restore key when returning from inline Search view. */
  initialScrollTop?: number;
  onScrollTopChange?: (scrollTop: number) => void;
}

/**
 * Unified, virtualized VS Code–style Explorer tree displaying collapsible sections,
 * nested A–Z notebooks, lazy-loaded notes, and tags in a single flat DOM list.
 */
export const ExplorerTree: React.FC<ExplorerTreeProps> = ({
  notebooks,
  tags,
  expandedSections,
  expandedNotebookIds,
  expandedTagIds,
  cache,
  noteCounts,
  tagCounts,
  selectedNoteId,
  renameState,
  onToggleSection,
  onToggleNotebook,
  onAutoExpandNotebook,
  onToggleTag,
  onSelectNote,
  onLoadMore,
  onRetryBucket,
  onRowContextMenu,
  onBlankContextMenu,
  onRequestRename,
  onCommitRename,
  onCancelRename,
  onRequestDelete,
  onDropNote,
  onQuickAction,
  initialScrollTop = 0,
  onScrollTopChange,
}) => {
  const scrollRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(initialScrollTop);
  const [viewportHeight, setViewportHeight] = useState(500);
  const [focusedKey, setFocusedKey] = useState<string | null>(null);

  const rows = useMemo(
    () =>
      buildExplorerRows({
        notebooks,
        tags,
        expandedSections,
        expandedNotebookIds,
        expandedTagIds,
        cache,
        noteCounts,
        tagCounts,
      }),
    [notebooks, tags, expandedSections, expandedNotebookIds, expandedTagIds, cache, noteCounts, tagCounts],
  );

  // Restore scroll position cleanly when remounting after closing inline Search view.
  useEffect(() => {
    const el = scrollRef.current;
    if (!el || initialScrollTop <= 0) return;
    el.scrollTop = initialScrollTop;
    setScrollTop(initialScrollTop);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    if (el.clientHeight > 0) setViewportHeight(el.clientHeight);
    const observer = new ResizeObserver((entries) => {
      const h = entries[0]?.contentRect.height;
      if (h && h > 0) setViewportHeight(h);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const virtualWindow = useMemo(
    () =>
      computeVirtualWindow({
        count: rows.length,
        scrollTop,
        viewportHeight,
        threshold: VIRTUALIZE_THRESHOLD,
        rowHeight: ROW_HEIGHT,
        overscan: OVERSCAN,
      }),
    [rows.length, scrollTop, viewportHeight],
  );

  const visibleRows = virtualWindow.shouldVirtualize
    ? rows.slice(virtualWindow.startIndex, virtualWindow.endIndex)
    : rows;

  const ensureRowVisible = useCallback((index: number) => {
    const el = scrollRef.current;
    if (!el || index < 0) return;
    const top = index * ROW_HEIGHT;
    const bottom = top + ROW_HEIGHT;
    if (top < el.scrollTop) {
      el.scrollTop = top;
      setScrollTop(top);
    } else if (bottom > el.scrollTop + el.clientHeight) {
      const next = Math.max(0, bottom - el.clientHeight);
      el.scrollTop = next;
      setScrollTop(next);
    }
  }, []);

  const handleRowClick = useCallback(
    (row: ExplorerRow) => {
      setFocusedKey(row.key);
      if (row.kind === "section") {
        onToggleSection(row.sectionId);
      } else if (row.kind === "notebook") {
        onToggleNotebook(row.notebook.id);
      } else if (row.kind === "tag") {
        onToggleTag(row.tag.id);
      } else if (row.kind === "note") {
        onSelectNote(row.note.id, row.isTrash);
      }
    },
    [onToggleSection, onToggleNotebook, onToggleTag, onSelectNote],
  );

  const handleKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (renameState) return;
    if (rows.length === 0) return;

    const currentIdx = focusedKey ? rows.findIndex((r) => r.key === focusedKey) : -1;
    const activeIdx = currentIdx >= 0 ? currentIdx : 0;
    const activeRow = rows[activeIdx];

    if (event.key === "ArrowDown") {
      event.preventDefault();
      const nextIdx = currentIdx < 0 ? 0 : Math.min(rows.length - 1, currentIdx + 1);
      setFocusedKey(rows[nextIdx].key);
      ensureRowVisible(nextIdx);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      const nextIdx = currentIdx < 0 ? rows.length - 1 : Math.max(0, currentIdx - 1);
      setFocusedKey(rows[nextIdx].key);
      ensureRowVisible(nextIdx);
    } else if (event.key === "Home") {
      event.preventDefault();
      setFocusedKey(rows[0].key);
      ensureRowVisible(0);
    } else if (event.key === "End") {
      event.preventDefault();
      const lastIdx = rows.length - 1;
      setFocusedKey(rows[lastIdx].key);
      ensureRowVisible(lastIdx);
    } else if (event.key === "ArrowRight") {
      event.preventDefault();
      if (activeRow.kind === "section" && !activeRow.expanded) {
        onToggleSection(activeRow.sectionId);
      } else if (activeRow.kind === "notebook" && !activeRow.expanded) {
        onToggleNotebook(activeRow.notebook.id);
      } else if (activeRow.kind === "tag" && !activeRow.expanded) {
        onToggleTag(activeRow.tag.id);
      } else if (
        activeIdx + 1 < rows.length &&
        "parentKey" in rows[activeIdx + 1] &&
        (rows[activeIdx + 1] as { parentKey: string }).parentKey === activeRow.key
      ) {
        setFocusedKey(rows[activeIdx + 1].key);
        ensureRowVisible(activeIdx + 1);
      }
    } else if (event.key === "ArrowLeft") {
      event.preventDefault();
      if (activeRow.kind === "section" && activeRow.expanded) {
        onToggleSection(activeRow.sectionId);
      } else if (activeRow.kind === "notebook" && activeRow.expanded) {
        onToggleNotebook(activeRow.notebook.id);
      } else if (activeRow.kind === "tag" && activeRow.expanded) {
        onToggleTag(activeRow.tag.id);
      } else {
        const parentIdx = findParentRowIndex(rows, activeIdx);
        if (parentIdx >= 0) {
          setFocusedKey(rows[parentIdx].key);
          ensureRowVisible(parentIdx);
        }
      }
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      handleRowClick(activeRow);
    } else if (event.key === "F2") {
      const target = getRenameTarget(activeRow);
      if (target) {
        event.preventDefault();
        onRequestRename({
          kind: target.kind,
          id: target.id,
          initialName: target.currentName,
        });
      }
    } else if (event.key === "Delete") {
      if (onRequestDelete && (activeRow.kind === "note" || activeRow.kind === "notebook")) {
        event.preventDefault();
        onRequestDelete(activeRow);
      }
    }
  };

  const handleScroll = (event: React.UIEvent<HTMLDivElement>) => {
    const next = event.currentTarget.scrollTop;
    setScrollTop(next);
    onScrollTopChange?.(next);
  };

  return (
    <div
      ref={scrollRef}
      className="explorer-tree"
      role="tree"
      aria-label="Explorer"
      tabIndex={0}
      onScroll={handleScroll}
      onKeyDown={handleKeyDown}
      onContextMenu={(event) => {
        if (event.target === event.currentTarget || (event.target as HTMLElement).classList.contains("explorer-tree-inner")) {
          event.preventDefault();
          onBlankContextMenu(event);
        }
      }}
    >
      <div
        className="explorer-tree-inner"
        style={
          virtualWindow.shouldVirtualize
            ? {
                paddingTop: `${virtualWindow.topSpacerPx}px`,
                paddingBottom: `${virtualWindow.bottomSpacerPx}px`,
              }
            : undefined
        }
      >
        {visibleRows.map((row) => {
          const isSelected =
            row.kind === "note" && !!selectedNoteId && row.note.id === selectedNoteId;
          const isFocused = row.key === focusedKey;
          return (
            <ExplorerRowItem
              key={row.key}
              row={row}
              isSelected={isSelected}
              isFocused={isFocused}
              renameState={renameState}
              onClick={handleRowClick}
              onContextMenu={onRowContextMenu}
              onCommitRename={onCommitRename}
              onCancelRename={onCancelRename}
              onDropNote={onDropNote}
              onAutoExpandNotebook={onAutoExpandNotebook}
              onRetryBucket={onRetryBucket}
              onLoadMore={onLoadMore}
              onQuickAction={onQuickAction}
            />
          );
        })}
      </div>
    </div>
  );
};
