import React, { useEffect, useMemo, useRef, useState } from "react";
import { EmptyState, ErrorState, FileTypeIcon, LoadingState } from "../../../components/ui";
import { SearchErrorBoundary } from "../../search";
import { highlightText } from "../../search/utils";
import type { NoteListItem, NotesListStatus } from "../../notes/types";
import { computeVirtualWindow } from "../../notes/utils/virtualWindow";
import "./ExplorerSearchPanel.css";

const RESULT_ROW_HEIGHT = 54;
const VIRTUALIZE_THRESHOLD = 80;
const OVERSCAN = 8;

export interface ExplorerSearchPanelProps {
  query: string;
  results: NoteListItem[];
  status: NotesListStatus;
  resultCountLabel?: string;
  errorMessage?: string;
  selectedNoteId?: string | null;
  onSelectNote: (noteId: string) => void;
  onClearSearch: () => void;
  onRetry?: () => void;
  onResultContextMenu?: (event: React.MouseEvent, item: NoteListItem) => void;
}

/**
 * Compact inline search results view rendered inside the resizable Explorer sidebar
 * whenever TopBar search is active. Clearing or pressing Esc restores the exact
 * expanded Explorer tree and scroll offset.
 */
export const ExplorerSearchPanel: React.FC<ExplorerSearchPanelProps> = ({
  query,
  results,
  status,
  resultCountLabel,
  errorMessage = "Unable to search notes.",
  selectedNoteId,
  onSelectNote,
  onClearSearch,
  onRetry,
  onResultContextMenu,
}) => {
  const scrollRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(460);

  useEffect(() => {
    setScrollTop(0);
    if (scrollRef.current) scrollRef.current.scrollTop = 0;
  }, [query]);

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

  const win = useMemo(
    () =>
      computeVirtualWindow({
        count: results.length,
        scrollTop,
        viewportHeight,
        threshold: VIRTUALIZE_THRESHOLD,
        rowHeight: RESULT_ROW_HEIGHT,
        overscan: OVERSCAN,
      }),
    [results.length, scrollTop, viewportHeight],
  );

  const visibleResults = win.shouldVirtualize
    ? results.slice(win.startIndex, win.endIndex)
    : results;

  return (
    <div className="explorer-search-panel" role="region" aria-label="Search results">
      <div className="explorer-search-header">
        <span className="explorer-search-count" aria-live="polite">
          {status === "loading" ? "Searching…" : resultCountLabel ?? `${results.length} results`}
        </span>
        <button
          type="button"
          className="explorer-search-clear-btn"
          onClick={onClearSearch}
          title="Clear search (Esc)"
        >
          Clear
        </button>
      </div>

      <div
        ref={scrollRef}
        className="explorer-search-scroll"
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      >
        {status === "loading" && <LoadingState count={4} message="Searching…" />}

        {status === "error" && (
          <ErrorState title="Search failed" message={errorMessage} onRetry={onRetry} />
        )}

        {(status === "empty" || (status === "idle" && results.length === 0)) && (
          <EmptyState
            title="No notes found"
            description={`No notes match "${query}".`}
          />
        )}

        {status === "idle" && results.length > 0 && (
          <SearchErrorBoundary onReset={onRetry}>
            <div
              className="explorer-search-list"
              style={
                win.shouldVirtualize
                  ? {
                      paddingTop: `${win.topSpacerPx}px`,
                      paddingBottom: `${win.bottomSpacerPx}px`,
                    }
                  : undefined
              }
            >
              {visibleResults.map((item) => {
                const title = item.title?.trim() || "Untitled Note";
                const isSelected = item.id === selectedNoteId;
                return (
                  <button
                    key={item.id}
                    type="button"
                    className={`explorer-search-item${isSelected ? " is-selected" : ""}`}
                    aria-current={isSelected ? "true" : undefined}
                    onClick={() => onSelectNote(item.id)}
                    onContextMenu={(event) => {
                      if (!onResultContextMenu) return;
                      event.preventDefault();
                      event.stopPropagation();
                      onResultContextMenu(event, item);
                    }}
                  >
                    <span className="explorer-search-item-title">
                      <FileTypeIcon format={item.format} name={item.title} size="sm" />
                      <span className="explorer-search-item-title-text">
                        {highlightText(title, query)}
                      </span>
                    </span>
                    {item.notebookPath && (
                      <span className="explorer-search-item-path">{item.notebookPath}</span>
                    )}
                    {item.preview && (
                      <span className="explorer-search-item-snippet">
                        {highlightText(item.preview, query)}
                      </span>
                    )}
                  </button>
                );
              })}
            </div>
          </SearchErrorBoundary>
        )}
      </div>
    </div>
  );
};
