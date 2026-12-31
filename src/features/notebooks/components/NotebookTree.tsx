import React, { useEffect, useMemo, useRef, useState } from "react";
import { NotebookTreeItem } from "./NotebookTreeItem";
import { NotebookContextMenu } from "./NotebookContextMenu";
import { MAX_NOTEBOOK_NESTING_DEPTH } from "../../../services/storage/limits";
import { buildNotebookTree } from "../utils/notebookTree";
import type { Notebook, NotebooksStatus, NotebookTreeNode } from "../types";
import "./NotebookTree.css";

function findNotebookPath(
  nodes: NotebookTreeNode[],
  targetId: string
): NotebookTreeNode[] | null {
  for (const node of nodes) {
    if (node.id === targetId) return [node];
    if (node.children.length > 0) {
      const childPath = findNotebookPath(node.children, targetId);
      if (childPath) return [node, ...childPath];
    }
  }
  return null;
}

const BackChevronIcon = () => (
  <svg
    width="12"
    height="12"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="2.4"
    strokeLinecap="round"
    strokeLinejoin="round"
  >
    <polyline points="15 18 9 12 15 6" />
  </svg>
);

export interface NotebookTreeProps {
  notebooks: Notebook[];
  status?: NotebooksStatus;
  error?: string | null;
  selectedNotebookId?: string | null;
  expandedNotebookIds: Set<string>;
  onToggleExpand: (notebookId: string) => void;
  onSelectNotebook: (notebookId: string) => void;
  onContextMenu?: (e: React.MouseEvent, notebook: Notebook) => void;
  onCreateNotebook?: (parentId?: string | null) => void;
  onRenameNotebook?: (notebook: Notebook) => void;
  onDeleteNotebook?: (notebook: Notebook) => void;
  onExportNotebook?: (notebook: Notebook) => void;
  onCreateNote?: (notebookId: string) => void;
  onMoveNotebook?: (notebook: Notebook) => void;
  onDropNote?: (noteId: string, destinationNotebookId: string | null) => void;
  onRetry?: () => void;
  noteCounts?: Record<string, number>;
}

export const NotebookTree: React.FC<NotebookTreeProps> = ({
  notebooks,
  status = "idle",
  error,
  selectedNotebookId,
  expandedNotebookIds,
  onToggleExpand,
  onSelectNotebook,
  onContextMenu,
  onCreateNotebook,
  onRenameNotebook,
  onDeleteNotebook,
  onExportNotebook,
  onCreateNote,
  onMoveNotebook,
  onDropNote,
  onRetry,
  noteCounts,
}) => {
  const [contextMenu, setContextMenu] = useState<{
    x: number;
    y: number;
    notebook: Notebook;
  } | null>(null);
  const [focusedRootId, setFocusedRootId] = useState<string | null>(null);
  const [isOverflowMenuOpen, setIsOverflowMenuOpen] = useState(false);
  const overflowWrapRef = useRef<HTMLDivElement>(null);

  const tree = useMemo(() => {
    return buildNotebookTree(notebooks, noteCounts);
  }, [notebooks, noteCounts]);

  const focusedPath = useMemo(() => {
    if (!focusedRootId) return null;
    return findNotebookPath(tree, focusedRootId);
  }, [tree, focusedRootId]);

  const focusedNode = focusedPath ? focusedPath[focusedPath.length - 1] : null;
  const focusedAncestors = focusedPath ? focusedPath.slice(0, -1) : [];
  const hasOverflowAncestors = focusedAncestors.length > 1;
  const hiddenAncestors = hasOverflowAncestors ? focusedAncestors.slice(0, -1) : [];
  const visibleParent = focusedAncestors.length > 0 ? focusedAncestors[focusedAncestors.length - 1] : null;
  const displayedNodes = focusedNode ? focusedNode.children : tree;

  // Close the `…` breadcrumb menu on outside click or Escape
  useEffect(() => {
    if (!isOverflowMenuOpen) return;
    const handlePointerDown = (e: MouseEvent) => {
      if (overflowWrapRef.current && !overflowWrapRef.current.contains(e.target as Node)) {
        setIsOverflowMenuOpen(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setIsOverflowMenuOpen(false);
    };
    window.addEventListener("mousedown", handlePointerDown, true);
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("mousedown", handlePointerDown, true);
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [isOverflowMenuOpen]);

  // Clear focus mode if the focused notebook was deleted
  useEffect(() => {
    if (focusedRootId && !focusedPath) {
      setFocusedRootId(null);
      setIsOverflowMenuOpen(false);
    }
  }, [focusedRootId, focusedPath]);

  const handleFocusNotebook = (notebookId: string | null) => {
    setIsOverflowMenuOpen(false);
    setFocusedRootId(notebookId);
    if (notebookId) {
      onSelectNotebook(notebookId);
    }
  };

  // Depth (1-based) of every notebook, used to stop offering sub-notebooks at the limit.
  const { depthById, hasChildrenById } = useMemo(() => {
    const depths = new Map<string, number>();
    const hasKids = new Map<string, boolean>();
    const walk = (nodes: typeof tree) => {
      for (const n of nodes) {
        depths.set(n.id, n.depth + 1);
        hasKids.set(n.id, n.children.length > 0);
        walk(n.children);
      }
    };
    walk(tree);
    return { depthById: depths, hasChildrenById: hasKids };
  }, [tree]);

  const handleContextMenu = (e: React.MouseEvent, notebook: Notebook) => {
    e.preventDefault();
    e.stopPropagation();
    onContextMenu?.(e, notebook);
    setContextMenu({
      x: e.clientX,
      y: e.clientY,
      notebook,
    });
  };

  // Loading state (Task 22)
  if (status === "loading" && notebooks.length === 0) {
    return (
      <div className="notebook-tree-state notebook-tree-loading" aria-live="polite">
        <span className="notebook-tree-spinner" />
        <span>Loading...</span>
      </div>
    );
  }

  // Error state (Task 23)
  if (status === "error" && notebooks.length === 0) {
    return (
      <div className="notebook-tree-state notebook-tree-error" role="alert">
        <span className="notebook-tree-error-msg" title={error || undefined}>
          Could not load notebooks.
        </span>
        {onRetry && (
          <button type="button" className="notebook-tree-retry-btn" onClick={onRetry}>
            Retry
          </button>
        )}
      </div>
    );
  }

  // Empty state (Task 21)
  if (notebooks.length === 0) {
    return (
      <div className="notebook-tree-empty">
        <p className="notebook-tree-empty-text">No notebooks yet.</p>
        {onCreateNotebook && (
          <button
            type="button"
            className="notebook-tree-create-btn"
            onClick={() => onCreateNotebook(null)}
          >
            + New Notebook
          </button>
        )}
      </div>
    );
  }

  return (
    <>
      {focusedNode && (
        <nav
          className="notebook-tree-focus-bar"
          aria-label="Focused notebook path"
          ref={overflowWrapRef}
        >
          <button
            type="button"
            className="notebook-tree-focus-back"
            onClick={() => handleFocusNotebook(null)}
            title="Show all notebooks"
            aria-label="Back to all notebooks"
          >
            <BackChevronIcon />
          </button>

          {!visibleParent && (
            <button
              type="button"
              className="notebook-tree-focus-crumb"
              onClick={() => handleFocusNotebook(null)}
              title="Show all notebooks"
            >
              All
            </button>
          )}

          {hasOverflowAncestors && (
            <>
              <span className="notebook-tree-focus-sep" aria-hidden="true">›</span>
              <button
                type="button"
                className="notebook-tree-focus-overflow-btn"
                aria-haspopup="menu"
                aria-expanded={isOverflowMenuOpen}
                aria-label="Show previous parent folders"
                title={`Previous folders: ${hiddenAncestors.map((a) => a.name).join(" › ")}`}
                onClick={() => setIsOverflowMenuOpen((open) => !open)}
              >
                …
              </button>
              {isOverflowMenuOpen && (
                <div className="notebook-tree-focus-menu" role="menu">
                  <button
                    type="button"
                    className="notebook-tree-focus-menu-item"
                    role="menuitem"
                    onClick={() => handleFocusNotebook(null)}
                  >
                    <span className="notebook-tree-focus-menu-item-label">All notebooks</span>
                  </button>
                  {hiddenAncestors.map((ancestor) => (
                    <button
                      key={ancestor.id}
                      type="button"
                      className="notebook-tree-focus-menu-item"
                      role="menuitem"
                      title={ancestor.name}
                      onClick={() => handleFocusNotebook(ancestor.id)}
                    >
                      <span className="notebook-tree-focus-menu-item-label">{ancestor.name}</span>
                    </button>
                  ))}
                </div>
              )}
            </>
          )}

          {visibleParent && (
            <>
              <span className="notebook-tree-focus-sep" aria-hidden="true">›</span>
              <button
                type="button"
                className="notebook-tree-focus-crumb"
                title={`Jump to ${visibleParent.name}`}
                onClick={() => handleFocusNotebook(visibleParent.id)}
              >
                {visibleParent.name}
              </button>
            </>
          )}

          <span className="notebook-tree-focus-sep" aria-hidden="true">›</span>
          <button
            type="button"
            className="notebook-tree-focus-current"
            aria-current="location"
            title={focusedNode.name}
            onClick={() => onSelectNotebook(focusedNode.id)}
          >
            {focusedNode.name}
          </button>
        </nav>
      )}

      {displayedNodes.length > 0 ? (
        <ul className="notebook-tree-root" role="tree" aria-label="Notebooks">
          {displayedNodes.map((rootNode) => (
            <NotebookTreeItem
              key={rootNode.id}
              node={rootNode}
              displayDepth={0}
              selectedNotebookId={selectedNotebookId}
              expandedNotebookIds={expandedNotebookIds}
              onToggleExpand={onToggleExpand}
              onSelectNotebook={onSelectNotebook}
              onFocusNotebook={handleFocusNotebook}
              onContextMenu={handleContextMenu}
              onCreateChild={(parentId) => onCreateNotebook?.(parentId)}
              onRename={onRenameNotebook}
              onDelete={onDeleteNotebook}
              onDropNote={onDropNote}
            />
          ))}
        </ul>
      ) : (
        <div className="notebook-tree-focus-empty">
          <span>No sub-notebooks yet.</span>
          <div className="notebook-tree-focus-empty-actions">
            {onCreateNotebook && focusedNode && (depthById.get(focusedNode.id) ?? 1) < MAX_NOTEBOOK_NESTING_DEPTH && (
              <button
                type="button"
                className="notebook-tree-create-btn"
                onClick={() => onCreateNotebook(focusedNode.id)}
              >
                + New Sub-notebook
              </button>
            )}
            <button
              type="button"
              className="notebook-tree-create-btn"
              onClick={() => handleFocusNotebook(visibleParent ? visibleParent.id : null)}
            >
              Back
            </button>
          </div>
        </div>
      )}

      {contextMenu && (
        <NotebookContextMenu
          x={contextMenu.x}
          y={contextMenu.y}
          notebook={contextMenu.notebook}
          canCreateChild={(depthById.get(contextMenu.notebook.id) ?? 1) < MAX_NOTEBOOK_NESTING_DEPTH}
          onClose={() => setContextMenu(null)}
          onFocus={
            hasChildrenById.get(contextMenu.notebook.id)
              ? (nb) => handleFocusNotebook(nb.id)
              : undefined
          }
          onNewNote={onCreateNote ? (nb) => onCreateNote(nb.id) : undefined}
          onNewChild={(nb) => onCreateNotebook?.(nb.id)}
          onMove={onMoveNotebook}
          onRename={(nb) => onRenameNotebook?.(nb)}
          onDelete={(nb) => onDeleteNotebook?.(nb)}
          onExport={onExportNotebook}
        />
      )}
    </>
  );
};

