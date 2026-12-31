import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button, FileTypeIcon, Modal } from "../../../../components/ui";
import type { Notebook } from "../../../notebooks/types";
import { cryptoStorage } from "../../../../services/storage/crypto";
import { importExportStorage } from "../../../../services/storage/importExport";
import { MAX_BATCH_FILE_COUNT, MAX_PAGE_SIZE } from "../../../../services/storage/limits";
import { notesStorage } from "../../../../services/storage/notes";
import type {
  ExportBatchRequest,
  ExportProgress,
  ExportScope,
  ExportSummary,
  TreeNoteItem,
} from "../../../../services/storage/types";
import { pickExportDestinationFile } from "../../services/fileDialog";
import { sanitizeExportFilename } from "../../utils/exportFilename";
import {
  UNFILED_FOLDER_KEY,
  buildExportTree,
  computeFolderCheckState,
  computeInitialSelection,
  flattenExportTreeRows,
  resolveExportScopeForBackend,
  toggleFolderSelection,
  toggleNoteSelection,
  type ExportCheckState,
  type InitialExportScope,
} from "../../utils/exportSelection";
import { OperationSummaryModal } from "../OperationSummaryModal/OperationSummaryModal";
import "./ExportPage.css";

export interface ExportPageProps {
  isOpen: boolean;
  onClose: () => void;
  /** Active notebooks already loaded in workspace state. */
  notebooks: Notebook[];
  /** Optional initial scope when opened from a right-click context menu. */
  initialScope?: InitialExportScope;
  /** Whether hidden notes are currently revealed in the Explorer. */
  includeHidden?: boolean;
  /** Flushes any pending unsaved editor changes before writing the ZIP. */
  onFlushSave?: () => Promise<void>;
  /** Called after the user dismisses the completion summary modal. */
  onSuccess?: (summary: ExportSummary) => void;
}

const MAX_LOAD_PAGES = 50; // Safety ceiling: 50 * 200 = 10,000 active notes.

interface TriCheckboxProps {
  state: ExportCheckState;
  onChange: () => void;
  disabled?: boolean;
  ariaLabel: string;
}

const TriCheckbox: React.FC<TriCheckboxProps> = ({
  state,
  onChange,
  disabled,
  ariaLabel,
}) => {
  const ref = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (ref.current) {
      ref.current.indeterminate = state === "indeterminate";
    }
  }, [state]);

  return (
    <input
      ref={ref}
      type="checkbox"
      className="export-page-checkbox"
      checked={state === "checked"}
      onChange={onChange}
      onClick={(e) => e.stopPropagation()}
      disabled={disabled}
      aria-label={ariaLabel}
    />
  );
};

const ChevronIcon: React.FC<{ expanded: boolean }> = ({ expanded }) => (
  <svg
    width="12"
    height="12"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="2.4"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
    style={{
      transform: expanded ? "rotate(90deg)" : "rotate(0deg)",
      transition: "transform 120ms ease",
    }}
  >
    <polyline points="9 18 15 12 9 6" />
  </svg>
);

const FolderIcon: React.FC<{ open?: boolean }> = ({ open }) => (
  <svg
    width="15"
    height="15"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.9"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
    className="export-page-folder-icon"
  >
    {open ? (
      <path d="M5 19a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v1M5 19h14a2 2 0 0 0 2-2l1-6H7l-2 6a2 2 0 0 0 0 2z" />
    ) : (
      <path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" />
    )}
  </svg>
);

const AttachmentClipIcon: React.FC = () => (
  <svg
    width="12"
    height="12"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="2"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d="M21.44 11.05l-9.19 9.19a6 6 0 0 1-8.49-8.49l9.19-9.19a4 4 0 0 1 5.66 5.66l-9.2 9.19a2 2 0 0 1-2.83-2.83l8.49-8.48" />
  </svg>
);

const SearchIcon: React.FC = () => (
  <svg
    width="14"
    height="14"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="2"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <circle cx="11" cy="11" r="8" />
    <line x1="21" y1="21" x2="16.65" y2="16.65" />
  </svg>
);

function buildDefaultZipStem(
  scope: InitialExportScope | undefined,
  notebooks: Notebook[],
  notesById: Map<string, TreeNoteItem>,
  selectedIds: ReadonlySet<string>,
): string {
  if (selectedIds.size === 1) {
    const onlyId = Array.from(selectedIds)[0];
    const onlyNote = notesById.get(onlyId);
    if (onlyNote?.title.trim()) {
      return sanitizeExportFilename(onlyNote.title);
    }
  }
  if (scope?.type === "notebook") {
    const nb = notebooks.find((n) => n.id === scope.notebook_id);
    if (nb?.name.trim()) return sanitizeExportFilename(nb.name);
  }
  if (scope?.type === "unfiled") return "unfiled-notes";
  if (scope?.type === "all_notes") return "all-notes";
  return "notes-export";
}

export const ExportPage: React.FC<ExportPageProps> = ({
  isOpen,
  onClose,
  notebooks,
  initialScope = { type: "none" },
  includeHidden = false,
  onFlushSave,
  onSuccess,
}) => {
  const [loadedNotes, setLoadedNotes] = useState<TreeNoteItem[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [filterQuery, setFilterQuery] = useState("");
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [expandedFolderKeys, setExpandedFolderKeys] = useState<Set<string>>(() => new Set());
  const [isEncryptionActive, setIsEncryptionActive] = useState(false);

  const [isExporting, setIsExporting] = useState(false);
  const [isCancelling, setIsCancelling] = useState(false);
  const [activeOperationId, setActiveOperationId] = useState<string | null>(null);
  const [exportProgress, setExportProgress] = useState<ExportProgress | null>(null);
  const [summary, setSummary] = useState<ExportSummary | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);

  const notebooksRef = useRef(notebooks);
  const initialScopeRef = useRef(initialScope);
  notebooksRef.current = notebooks;
  initialScopeRef.current = initialScope;

  // Load lightweight note rows (zero decryption) once per open session.
  useEffect(() => {
    if (!isOpen) {
      setLoadedNotes([]);
      setFilterQuery("");
      setSelectedIds(new Set());
      setExpandedFolderKeys(new Set());
      setLoadError(null);
      setExportError(null);
      return;
    }

    let cancelled = false;
    setIsLoading(true);
    setLoadError(null);
    setExportError(null);

    const loadAllTreeItems = async () => {
      const collected: TreeNoteItem[] = [];
      let offset = 0;
      for (let page = 0; page < MAX_LOAD_PAGES; page++) {
        const chunk = await notesStorage.listTreeItems({
          includeHidden,
          trashedOnly: false,
          limit: MAX_PAGE_SIZE,
          offset,
          sort: "title",
        });
        if (cancelled) return;
        collected.push(...chunk);
        if (chunk.length < MAX_PAGE_SIZE) break;
        offset += chunk.length;
      }

      if (cancelled) return;
      const initialTree = buildExportTree(notebooksRef.current, collected);
      const initial = computeInitialSelection(
        initialScopeRef.current ?? { type: "none" },
        initialTree,
      );
      setLoadedNotes(collected);
      setSelectedIds(initial.selectedIds);
      setExpandedFolderKeys(initial.expandedFolderKeys);
      setIsLoading(false);
    };

    loadAllTreeItems().catch((err) => {
      if (cancelled) return;
      setIsLoading(false);
      setLoadError(
        err instanceof Error ? err.message : String(err) || "Failed to load notes for export.",
      );
    });

    cryptoStorage
      .getEncryptionStatus()
      .then((st) => {
        if (!cancelled) setIsEncryptionActive(st.enabled);
      })
      .catch(() => {
        if (!cancelled) setIsEncryptionActive(false);
      });

    return () => {
      cancelled = true;
    };
  }, [isOpen, includeHidden]);

  const tree = useMemo(
    () => buildExportTree(notebooks, loadedNotes),
    [notebooks, loadedNotes],
  );

  const rows = useMemo(
    () => flattenExportTreeRows(tree, expandedFolderKeys, filterQuery),
    [tree, expandedFolderKeys, filterQuery],
  );

  const selectedFolderCount = useMemo(() => {
    if (selectedIds.size === 0) return 0;
    const folders = new Set<string>();
    for (const id of selectedIds) {
      const note = tree.noteById.get(id);
      if (!note) continue;
      folders.add(
        note.notebookId && tree.notebookById.has(note.notebookId)
          ? note.notebookId
          : UNFILED_FOLDER_KEY,
      );
    }
    return folders.size;
  }, [selectedIds, tree]);

  const unfiledIds = useMemo(
    () => tree.directNoteIdsByFolder.get(UNFILED_FOLDER_KEY) ?? [],
    [tree],
  );

  const isOverBatchLimit = selectedIds.size > MAX_BATCH_FILE_COUNT;
  const allFoldersExpanded = useMemo(() => {
    const keys = Array.from(tree.subtreeNoteIdsByFolder.keys()).filter(
      (k) => (tree.subtreeNoteIdsByFolder.get(k)?.length ?? 0) > 0,
    );
    return keys.length > 0 && keys.every((k) => expandedFolderKeys.has(k));
  }, [tree, expandedFolderKeys]);

  const handleToggleExpand = useCallback((folderKey: string) => {
    setExpandedFolderKeys((prev) => {
      const next = new Set(prev);
      if (next.has(folderKey)) next.delete(folderKey);
      else next.add(folderKey);
      return next;
    });
  }, []);

  const handleToggleExpandAll = useCallback(() => {
    if (allFoldersExpanded) {
      setExpandedFolderKeys(new Set());
      return;
    }
    const next = new Set<string>();
    for (const [key, list] of tree.subtreeNoteIdsByFolder.entries()) {
      if (list.length > 0) next.add(key);
    }
    setExpandedFolderKeys(next);
  }, [allFoldersExpanded, tree]);

  const handleToggleFolder = useCallback(
    (folderKey: string) => {
      setSelectedIds((prev) => toggleFolderSelection(folderKey, tree, prev));
    },
    [tree],
  );

  const handleToggleNote = useCallback((noteId: string) => {
    setSelectedIds((prev) => toggleNoteSelection(noteId, prev));
  }, []);

  const handleSelectAll = useCallback(() => {
    setSelectedIds(new Set(tree.allNoteIds));
  }, [tree]);

  const handleSelectUnfiled = useCallback(() => {
    setSelectedIds(new Set(unfiledIds));
    if (unfiledIds.length > 0) {
      setExpandedFolderKeys((prev) => {
        const next = new Set(prev);
        next.add(UNFILED_FOLDER_KEY);
        return next;
      });
    }
  }, [unfiledIds]);

  const handleClear = useCallback(() => {
    setSelectedIds(new Set());
  }, []);

  const handleCancelOperation = useCallback(async () => {
    if (!activeOperationId || isCancelling) return;
    setIsCancelling(true);
    try {
      await importExportStorage.cancelOperation(activeOperationId);
    } catch (err) {
      console.error("Failed to cancel export operation:", err);
    }
  }, [activeOperationId, isCancelling]);

  const handleExport = useCallback(async () => {
    if (selectedIds.size === 0 || isOverBatchLimit || isExporting) return;

    setExportError(null);
    try {
      if (onFlushSave) {
        await onFlushSave();
      }

      const defaultStem = buildDefaultZipStem(
        initialScope,
        notebooks,
        tree.noteById,
        selectedIds,
      );
      const pickerRes = await pickExportDestinationFile(`${defaultStem}.zip`, "zip");
      if (pickerRes.cancelled || !pickerRes.path) {
        return;
      }

      // Never upgrade to { type: "all_notes" } when hidden notes are excluded from view,
      // because backend ExportScope::AllNotes includes hidden notes.
      const resolvedScope: ExportScope = includeHidden
        ? resolveExportScopeForBackend(selectedIds, tree)
        : { type: "selected_notes", note_ids: Array.from(selectedIds) };

      const opId = `export-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
      setActiveOperationId(opId);
      setExportProgress(null);
      setSummary(null);
      setIsCancelling(false);
      setIsExporting(true);

      const unlisten = await importExportStorage.onExportProgress((p) => {
        if (!p.operationId || p.operationId === opId) {
          setExportProgress(p);
        }
      });

      const request: ExportBatchRequest = {
        operationId: opId,
        scope: resolvedScope,
        format: "zip",
        destinationDir: "",
        destinationFile: pickerRes.path,
        includeMetadata: true,
        overwrite: true,
      };

      try {
        const res = await importExportStorage.exportNotesBatch(request);
        setSummary(res);
      } finally {
        setIsExporting(false);
        unlisten();
      }
    } catch (err) {
      setIsExporting(false);
      setExportError(
        err instanceof Error ? err.message : String(err) || "Failed to export notes archive.",
      );
    }
  }, [
    includeHidden,
    initialScope,
    isExporting,
    isOverBatchLimit,
    notebooks,
    onFlushSave,
    selectedIds,
    tree,
  ]);

  if (!isOpen) return null;

  const selectedCount = selectedIds.size;
  const exportLabel =
    selectedCount === 1
      ? "Export 1 Note (ZIP)"
      : `Export ${selectedCount} Notes (ZIP)`;

  return (
    <>
      {!isExporting && !summary && (
        <Modal
          isOpen={isOpen}
          onClose={onClose}
          title="Export Notes"
          variant="page"
          footer={
            <div className="export-page-footer">
              <p className="export-page-footer-note">
                Exports as a single <code>.zip</code> preserving folder structure, original{" "}
                <code>.md</code>/<code>.txt</code> formats, images, and attachments.{" "}
                {isEncryptionActive
                  ? "Database encryption is active — exported files are unencrypted."
                  : "Exported files are unencrypted."}
              </p>
              <div className="export-page-footer-actions">
                <Button variant="secondary" onClick={onClose}>
                  Cancel
                </Button>
                <Button
                  variant="primary"
                  onClick={handleExport}
                  disabled={isLoading || selectedCount === 0 || isOverBatchLimit}
                >
                  {exportLabel}
                </Button>
              </div>
            </div>
          }
        >
          <div className="export-page-shell">
            <div className="export-page-toolbar">
              <div className="export-page-search-wrap">
                <span className="export-page-search-icon">
                  <SearchIcon />
                </span>
                <input
                  type="text"
                  className="export-page-search-input"
                  value={filterQuery}
                  onChange={(e) => setFilterQuery(e.target.value)}
                  placeholder="Filter notes & folders…"
                  aria-label="Filter notes and folders"
                />
                {filterQuery && (
                  <button
                    type="button"
                    className="export-page-search-clear"
                    onClick={() => setFilterQuery("")}
                    aria-label="Clear filter"
                  >
                    ✕
                  </button>
                )}
              </div>

              <div className="export-page-stats-pill" aria-live="polite">
                <strong>{selectedCount}</strong> selected
                {selectedFolderCount > 0 && (
                  <>
                    {" · "}
                    <strong>{selectedFolderCount}</strong>{" "}
                    {selectedFolderCount === 1 ? "folder" : "folders"}
                  </>
                )}
              </div>
            </div>

            <div className="export-page-quick-actions">
              <div className="export-page-quick-group">
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={handleSelectAll}
                  disabled={isLoading || tree.allNoteIds.length === 0}
                >
                  Select All ({tree.allNoteIds.length})
                </Button>
                {unfiledIds.length > 0 && (
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={handleSelectUnfiled}
                    disabled={isLoading}
                  >
                    Select Unfiled ({unfiledIds.length})
                  </Button>
                )}
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={handleClear}
                  disabled={isLoading || selectedCount === 0}
                >
                  Clear
                </Button>
              </div>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleToggleExpandAll}
                disabled={isLoading || tree.allNoteIds.length === 0}
              >
                {allFoldersExpanded ? "Collapse All" : "Expand All"}
              </Button>
            </div>

            {isOverBatchLimit && (
              <div className="export-page-alert is-warning" role="alert">
                You selected <strong>{selectedCount}</strong> notes. A single ZIP export supports up
                to <strong>{MAX_BATCH_FILE_COUNT}</strong> notes at a time — deselect{" "}
                {selectedCount - MAX_BATCH_FILE_COUNT} notes or export in separate batches.
              </div>
            )}

            {(loadError || exportError) && (
              <div className="export-page-alert is-error" role="alert">
                {loadError || exportError}
              </div>
            )}

            <div className="export-page-tree-card" role="tree" aria-label="Notes to export">
              {isLoading ? (
                <div className="export-page-empty">Loading notes…</div>
              ) : tree.allNoteIds.length === 0 ? (
                <div className="export-page-empty">No active notes available to export.</div>
              ) : rows.length === 0 ? (
                <div className="export-page-empty">
                  No notes or folders match “{filterQuery.trim()}”.
                </div>
              ) : (
                rows.map((row) => {
                  if (row.kind === "folder") {
                    const checkState = computeFolderCheckState(
                      row.folderKey,
                      tree,
                      selectedIds,
                    );
                    const subtreeIds = tree.subtreeNoteIdsByFolder.get(row.folderKey) ?? [];
                    const selectedInFolder = subtreeIds.reduce(
                      (acc, id) => acc + (selectedIds.has(id) ? 1 : 0),
                      0,
                    );

                    return (
                      <div
                        key={row.key}
                        className={`export-page-row is-folder${checkState !== "unchecked" ? " is-selected" : ""}`}
                        style={{ paddingLeft: `${12 + row.depth * 20}px` }}
                        role="treeitem"
                        aria-level={row.depth + 1}
                        aria-expanded={row.expanded}
                        onClick={() => handleToggleExpand(row.folderKey)}
                      >
                        <button
                          type="button"
                          className="export-page-chevron-btn"
                          onClick={(e) => {
                            e.stopPropagation();
                            handleToggleExpand(row.folderKey);
                          }}
                          aria-label={row.expanded ? `Collapse ${row.label}` : `Expand ${row.label}`}
                        >
                          <ChevronIcon expanded={row.expanded} />
                        </button>
                        <TriCheckbox
                          state={checkState}
                          onChange={() => handleToggleFolder(row.folderKey)}
                          ariaLabel={`Select folder ${row.label}`}
                        />
                        <FolderIcon open={row.expanded} />
                        <span className="export-page-row-label">{row.label}</span>
                        <span className="export-page-row-count">
                          {selectedInFolder > 0
                            ? `${selectedInFolder}/${row.totalCount}`
                            : row.totalCount}
                        </span>
                      </div>
                    );
                  }

                  const isChecked = selectedIds.has(row.note.id);
                  const displayTitle = row.note.title.trim() || "Untitled Note";

                  return (
                    <div
                      key={row.key}
                      className={`export-page-row is-note${isChecked ? " is-selected" : ""}`}
                      style={{ paddingLeft: `${36 + row.depth * 20}px` }}
                      role="treeitem"
                      aria-level={row.depth + 1}
                      aria-selected={isChecked}
                      onClick={() => handleToggleNote(row.note.id)}
                    >
                      <TriCheckbox
                        state={isChecked ? "checked" : "unchecked"}
                        onChange={() => handleToggleNote(row.note.id)}
                        ariaLabel={`Select note ${displayTitle}`}
                      />
                      <FileTypeIcon
                        format={row.note.format}
                        name={row.note.title}
                        size="sm"
                      />
                      <span className="export-page-row-label">{displayTitle}</span>
                      {row.note.attachmentCount > 0 && (
                        <span
                          className="export-page-attachment-badge"
                          title={`${row.note.attachmentCount} attachment${row.note.attachmentCount === 1 ? "" : "s"}`}
                        >
                          <AttachmentClipIcon />
                          {row.note.attachmentCount}
                        </span>
                      )}
                    </div>
                  );
                })
              )}
            </div>
          </div>
        </Modal>
      )}

      <OperationSummaryModal
        isOpen={Boolean(isExporting || summary)}
        onClose={() => {
          const finalSummary = summary;
          setSummary(null);
          setIsExporting(false);
          onClose();
          if (finalSummary && onSuccess) {
            onSuccess(finalSummary);
          }
        }}
        type="export"
        summary={summary}
        progress={exportProgress}
        isProcessing={isExporting}
        onCancel={handleCancelOperation}
        isCancelling={isCancelling}
      />
    </>
  );
};

export default ExportPage;
