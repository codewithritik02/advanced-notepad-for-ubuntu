import { useState, useRef, useCallback, useEffect, useMemo } from "react";
import { MainLayout } from "../layouts/MainLayout";
import { TopBar } from "../components/TopBar/TopBar";
import { NavItemId } from "../components/Sidebar/Sidebar";
import { NoteListItem, NotesListStatus } from "../features/notes/types";
import { ExplorerSidebar } from "../features/explorer/components/ExplorerSidebar";
import { useExplorerTreeData } from "../features/explorer/hooks/useExplorerTreeData";
import {
  collectAncestorNotebookIds,
  sectionBucketKey,
} from "../features/explorer/utils/explorerCache";
import type { ExplorerMenuActions } from "../features/explorer/utils/buildContextMenuItems";
import type { ExplorerSectionId } from "../features/explorer/types";
import type { TreeNoteItem } from "../services/storage/types";
import { NoteEditor, clearSessionViewCache } from "../features/notes/components/Editor/NoteEditor";
import { SettingsModal } from "../features/settings/components/SettingsModal/SettingsModal";
import { useTheme } from "../hooks/useTheme";
import { useDisplaySettings } from "../hooks/useDisplaySettings";
import { useSidebarPin } from "../hooks/useSidebarPin";
import { useSidebarWidth } from "../hooks/useSidebarWidth";
import { useOpenFiles } from "../hooks/useOpenFiles";
import { attachmentImageCache } from "../features/attachments/services/imageCache";
import "./App.css";
import { useRecentNotes } from "../hooks/useRecentNotes";
import type { OpenFilesReport } from "../services/storage/openFiles";
import { markdownToPlainText, stripFormatMarkup } from "../utils/markdown";
import { useKeyboardShortcuts } from "../hooks/useKeyboardShortcuts";
import {
  storageService,
  Note,
  NoteFormat,
  ResolvedLinkTarget,
  DEFAULT_PAGE_SIZE,
} from "../services/storage";
import { logger } from "../utils/logger";
import {
  useNotebooks,
  useNotebookSelection,
  CreateNotebookDialog,
  CreateNotebookModalState,
  RenameNotebookDialog,
  DeleteNotebookDialog,
  MoveNoteDialog,
  MoveNotebookDialog,
  Notebook,
  computeNotebookPath,
} from "../features/notebooks";
import {
  useTags,
  useNoteTags,
  CreateTagDialog,
  CreateTagModalState,
  RenameTagDialog,
  DeleteTagDialog,
  ManageTagsDialog,
  Tag,
} from "../features/tags";
import {
  useSearch,
  useSearchKeyboardNav,
  searchResultToNoteListItem,
  formatResultCount,
  scopeSearchResults,
} from "../features/search";
import {
  PermanentDeleteDialog,
  PermanentDeleteTarget,
} from "../features/notes/components/PermanentDeleteDialog";
import { EmptyTrashDialog } from "../features/notes/components/EmptyTrashDialog";
import {
  ConfirmNoteActionDialog,
  type NoteConfirmTarget,
} from "../features/notes/components/ConfirmNoteActionDialog";
import { BrokenLinkDialog } from "../features/notes/components/Links";
import { NotePickerModal } from "../features/notes/components/NotePicker";
import { replaceInternalLinkTarget, removeInternalLink } from "../utils/linkParser";
import { useNoteNavigationHistory } from "../hooks/useNoteNavigationHistory";
import { isExternalId } from "../utils/externalDocuments";
import type { ExternalDocument } from "../services/storage/openFiles";
import {
  ExportPage,
  ImportPreviewModal,
  pickImportFiles,
  type InitialExportScope,
} from "../features/importExport";
import {
  CreateBackupModal,
  BackupListModal,
  RestorePreviewModal,
} from "../features/backup";
import { backupStorage } from "../services/storage/backup";
import {
  BackupProgressEvent,
  ImportPreview,
  ImportRequest,
} from "../services/storage/types";
import { UnlockScreen } from "../features/security";
import { useAutoLock } from "../features/security";
import { useBackupAlerts } from "./hooks/useBackupAlerts";
import { useTagActions } from "./hooks/useTagActions";
import { useNotebookActions } from "./hooks/useNotebookActions";

interface NotePageContext {
  navId: NavItemId;
  notebookId: string | null;
  tagId: string | null;
  includeHidden?: boolean;
}

function noteToTreeItem(note: Note): TreeNoteItem {
  return {
    id: note.id,
    title: note.title,
    format: note.format === "md" ? "md" : "txt",
    notebookId: note.notebook_id ?? null,
    isFavorite: !!note.is_favorite,
    isPinned: !!note.is_pinned,
    isHidden: !!note.is_hidden,
    isDeleted: !!note.is_deleted,
    modifiedAt: note.modified_at,
    deletedAt: note.deleted_at ?? null,
    attachmentCount: (note as Note & { attachment_count?: number }).attachment_count ?? 0,
  };
}

function trashedItemToNote(item: Awaited<ReturnType<typeof storageService.notes.listTrashed>>[number]): Note {
  return {
    id: item.id,
    title: item.title,
    content: item.preview,
    format: "txt",
    notebook_id: item.notebookId,
    created_at: item.createdAt,
    modified_at: item.modifiedAt,
    is_favorite: item.isFavorite,
    is_pinned: false,
    is_deleted: true,
    deleted_at: item.deletedAt,
    is_hidden: item.isHidden,
    attachment_count: item.attachmentCount,
  } as Note;
}

async function fetchNotePage(context: NotePageContext, offset: number): Promise<Note[]> {
  const includeHidden = context.includeHidden ?? false;
  if (context.navId === "tags" && context.tagId) {
    return storageService.tags.getNotesForTag(
      context.tagId,
      300,
      DEFAULT_PAGE_SIZE,
      offset,
      includeHidden
    );
  }
  if (context.navId === "trash") {
    const items = await storageService.notes.listTrashed(
      DEFAULT_PAGE_SIZE,
      offset,
      includeHidden
    );
    return items.map(trashedItemToNote);
  }
  if (context.navId === "favorites") {
    return includeHidden
      ? storageService.notes.listFavorites(300, DEFAULT_PAGE_SIZE, offset, true)
      : storageService.notes.listFavorites(300, DEFAULT_PAGE_SIZE, offset);
  }

  return storageService.notes.list({
    includeDeleted: false,
    notebookId: context.navId === "notebook" ? context.notebookId : undefined,
    unfiledOnly: context.navId === "unfiled",
    limit: DEFAULT_PAGE_SIZE,
    offset,
    contentLimit: 300,
    includeHidden,
  });
}

export function App() {
  const { theme, setTheme, toggleTheme } = useTheme();
  const display = useDisplaySettings();
  const sidebarPin = useSidebarPin();
  const sidebarWidth = useSidebarWidth();
  const recents = useRecentNotes();
  const [visibleRecentNotes, setVisibleRecentNotes] = useState(recents.recent);
  const [activeNavId, setActiveNavId] = useState<NavItemId>("all-notes");
  const editorSaveRef = useRef<(() => Promise<void> | void) | null>(null);

  const handleFlushPendingSave = useCallback(async () => {
    if (editorSaveRef.current) {
      await editorSaveRef.current();
    }
  }, []);

  const {
    query: searchQuery,
    setQuery: setSearchQuery,
    searchState,
    results: searchResults,
    isSearchActive,
    clearSearch,
    searchNow,
    cancelPendingDebounce,
    removeResult,
  } = useSearch({
    debounceMs: 200,
    limit: 50,
    includeHidden: display.showHiddenNotes,
    onBeforeSearch: handleFlushPendingSave,
  });
  const [isSettingsOpen, setIsSettingsOpen] = useState(false);
  const [isCreateBackupOpen, setIsCreateBackupOpen] = useState(false);
  const [isBackupListOpen, setIsBackupListOpen] = useState(false);
  const [restorePreviewCandidate, setRestorePreviewCandidate] = useState<string | null>(null);
  const [isRestoringBackup, setIsRestoringBackup] = useState<boolean>(false);
  const [notes, setNotes] = useState<Note[]>([]);
  const [selectedNoteId, setSelectedNoteId] = useState<string | null>(null);
  // Files opened from outside the notebook ("Open with"); kept apart from the notes list
  const [externalDocs, setExternalDocs] = useState<ExternalDocument[]>([]);
  // The note created a moment ago opens in edit mode; every other note opens as a preview
  const [newNoteId, setNewNoteId] = useState<string | null>(null);
  const selectedExternalId = isExternalId(selectedNoteId) ? selectedNoteId : null;
  const navigationHistory = useNoteNavigationHistory(selectedNoteId);
  const [isStorageReady, setIsStorageReady] = useState(false);
  const [isAppLocked, setIsAppLocked] = useState<boolean>(false);
  const [isEncryptionEnabled, setIsEncryptionEnabled] = useState<boolean>(false);
  const [isInterruptedMigration, setIsInterruptedMigration] = useState<boolean>(false);
  const [status, setStatus] = useState<NotesListStatus>("loading");
  const [errorMessage, setErrorMessage] = useState("Unable to load notes.");
  const [noteCounts, setNoteCounts] = useState<Record<string, number>>({});
  const [tagCounts, setTagCounts] = useState<Record<string, number>>({});
  const [noteTagsMap, setNoteTagsMap] = useState<Record<string, string[]>>({});
  const [isManageTagsOpen, setIsManageTagsOpen] = useState(false);
  const [restoreFeedback, setRestoreFeedback] = useState<{
    type: "success" | "error" | "info" | "warning";
    message: string;
  } | null>(null);
  const {
    backupAlert,
    dismissedBackupCodes,
    dismissBackupAlert,
  } = useBackupAlerts({
    isStorageReady,
    isAppLocked,
  });
  void dismissedBackupCodes;

  useEffect(() => {
    if (!isStorageReady || isAppLocked) {
      setVisibleRecentNotes([]);
      return;
    }
    let cancelled = false;
    if (display.showHiddenNotes) {
      setVisibleRecentNotes(recents.recent);
      return () => {
        cancelled = true;
      };
    }

    setVisibleRecentNotes(recents.recent.filter((entry) => entry.file));
    const internalIds = recents.recent.filter((entry) => !entry.file).map((entry) => entry.id);
    if (internalIds.length === 0) {
      return () => {
        cancelled = true;
      };
    }
    void storageService.notes
      .filterVisibleIds(internalIds, false)
      .then((visibleIds) => {
        if (cancelled) return;
        const allowed = new Set(visibleIds);
        setVisibleRecentNotes(recents.recent.filter((entry) => entry.file || allowed.has(entry.id)));
      })
      .catch(() => {
        if (!cancelled) setVisibleRecentNotes(recents.recent.filter((entry) => entry.file));
      });
    return () => {
      cancelled = true;
    };
  }, [isStorageReady, isAppLocked, display.showHiddenNotes, recents.recent]);
  const [restoreProgress, setRestoreProgress] = useState<BackupProgressEvent | null>(null);
  const [restoreOperationId, setRestoreOperationId] = useState<string | null>(null);
  const [isCancellingRestore, setIsCancellingRestore] = useState<boolean>(false);

  const handleCancelRestore = useCallback(async () => {
    if (restoreOperationId) {
      setIsCancellingRestore(true);
      try {
        await backupStorage.cancelRestore(restoreOperationId);
      } catch (err) {
        logger.error("Failed to cancel restore", err);
      }
    }
  }, [restoreOperationId]);
  const [linkNavigationTarget, setLinkNavigationTarget] = useState<ResolvedLinkTarget | null>(null);
  const [isResolvingLinkTarget, setIsResolvingLinkTarget] = useState<boolean>(false);
  const [repairingBrokenTargetId, setRepairingBrokenTargetId] = useState<string | null>(null);
  const [noteRefreshKey, setNoteRefreshKey] = useState<number>(0);
  const [exportPageState, setExportPageState] = useState<{
    isOpen: boolean;
    initialScope: InitialExportScope;
  } | null>(null);

  const handleLockApp = useCallback(async () => {
    // 1. Flush pending note edits to persistent encrypted store BEFORE purging keys (Task 13)
    try {
      await handleFlushPendingSave();
    } catch (saveErr) {
      logger.warn("Failed to flush pending save before locking:", { error: String(saveErr) });
    }

    // 2. Call backend lock command to purge DEK from memory and remove decrypted staging files
    try {
      await storageService.crypto.lockApplication();
    } catch (err) {
      logger.warn("Failed to lock backend session:", { error: String(err) });
    }

    // 3. Cancel debounced search and wipe active search queries/results
    cancelPendingDebounce();
    clearSearch();

    // 4. Close any open dialogs/modals
    setIsSettingsOpen(false);
    setIsCreateBackupOpen(false);
    setIsBackupListOpen(false);
    setIsManageTagsOpen(false);
    setExportPageState(null);

    // 5. Clear sensitive in-memory note selection, cached notes, metadata, and image blobs
    activeLoadRequestIdRef.current += 1;
    attachmentImageCache.clear();
    clearSessionViewCache();
    navigationHistory.clearHistory();
    setSelectedNoteId(null);
    setNotes([]);
    setExternalDocs([]);
    setNoteCounts({});
    setTagCounts({});
    setNoteTagsMap({});
    setVisibleRecentNotes([]);

    // 6. Transition to dedicated UnlockScreen
    setIsAppLocked(true);
  }, [handleFlushPendingSave, cancelPendingDebounce, clearSearch, navigationHistory]);

  const {
    settings: autoLockSettings,
    updateSettings: handleUpdateAutoLockSettings,
  } = useAutoLock({
    isEncryptionEnabled,
    isAppLocked,
    onLock: handleLockApp,
  });

  const [importModalState, setImportModalState] = useState<{
    isOpen: boolean;
    preview: ImportPreview | null;
    isLoading: boolean;
  }>({
    isOpen: false,
    preview: null,
    isLoading: false,
  });

  const handleOpenExportNotebook = useCallback((notebook: Notebook) => {
    setExportPageState({
      isOpen: true,
      initialScope: {
        type: "notebook",
        notebook_id: notebook.id,
        include_nested: true,
      },
    });
  }, []);

  const handleOpenImport = useCallback(async () => {
    try {
      const pickerResult = await pickImportFiles();
      if (pickerResult.cancelled || pickerResult.paths.length === 0) {
        return;
      }
      setImportModalState({
        isOpen: true,
        preview: null,
        isLoading: true,
      });
      const preview = await storageService.importExport.scanImportFiles(pickerResult.paths);
      setImportModalState({
        isOpen: true,
        preview,
        isLoading: false,
      });
    } catch (err) {
      logger.error("Failed to scan import files:", err);
      setRestoreFeedback({
        type: "error",
        message: "Failed to read selected files for import.",
      });
      setImportModalState({
        isOpen: false,
        preview: null,
        isLoading: false,
      });
    }
  }, []);

  useEffect(() => {
    if (restoreFeedback) {
      const timer = setTimeout(() => {
        setRestoreFeedback(null);
      }, 4000);
      return () => clearTimeout(timer);
    }
  }, [restoreFeedback]);

  // Real SQLite tags managed through dedicated feature hook
  const {
    tags,
    status: _tagsStatus,
    error: _tagsError,
    loadTags,
    createTag,
    renameTag,
    deleteTag,
  } = useTags(isStorageReady && !isAppLocked);

  // Tags associated with the currently selected note (Task 16, 38)
  const {
    noteTags,
    loadNoteTags,
    addTag: addTagToSelectedNote,
    removeTag: removeTagFromSelectedNote,
  } = useNoteTags(selectedExternalId ? null : selectedNoteId);

  // Rename Tag Modal State
  const [renamingTag, setRenamingTag] = useState<Tag | null>(null);

  // Delete Tag Modal State
  const [deletingTag, setDeletingTag] = useState<Tag | null>(null);

  // Create Tag Modal State
  const [createTagModal, setCreateTagModal] = useState<CreateTagModalState>({
    isOpen: false,
  });

  // Real SQLite notebooks managed through dedicated feature hook
  const {
    notebooks,
    loadNotebooks,
    createNotebook,
    moveNotebook,
    renameNotebook,
    deleteNotebook,
  } = useNotebooks(isStorageReady && !isAppLocked);

  // Notebook tree expansion and navigation state (Task 9 & 10)
  const {
    location,
    selectedNotebookId,
    selectedTagId,
    selectNotebook,
    selectAllNotes,
    selectUnfiled,
    selectTrash,
    expandedNotebookIds,
    toggleExpand: toggleExpandNotebook,
    expandNotebook,
    expandMany,
    expandAll,
    collapseAll,
  } = useNotebookSelection();

  const explorer = useExplorerTreeData({
    enabled: isStorageReady && !isAppLocked,
    includeHidden: display.showHiddenNotes,
    expandedNotebookIds,
    notebooks,
    onExpandNotebooks: expandMany,
  });

  // Create Notebook Modal State (Task 13)
  const [createModalState, setCreateModalState] = useState<CreateNotebookModalState>({
    isOpen: false,
    parentId: null,
    parentName: null,
  });

  // Rename Notebook Modal State (Task 14)
  const [renamingNotebook, setRenamingNotebook] = useState<Notebook | null>(null);

  // Delete Notebook Modal State (Task 15)
  const [deletingNotebook, setDeletingNotebook] = useState<Notebook | null>(null);

  // Move Note Modal State (Task 16)
  const [movingNote, setMovingNote] = useState<Note | null>(null);
  const [movingNotebook, setMovingNotebook] = useState<Notebook | null>(null);

  // Permanent Delete Modal State (Phase 8, Task 16)
  const [noteActionConfirm, setNoteActionConfirm] = useState<NoteConfirmTarget | null>(null);
  const [permanentDeleteTarget, setPermanentDeleteTarget] =
    useState<PermanentDeleteTarget | null>(null);

  // Empty Trash Modal State (Phase 8, Task 17)
  const [isEmptyTrashOpen, setIsEmptyTrashOpen] = useState(false);
  const [trashFeedback, setTrashFeedback] = useState<{
    type: "success" | "error" | "warning";
    message: string;
    cleanupNoteIds?: string[];
  } | null>(null);

  useEffect(() => {
    if (trashFeedback && !trashFeedback.cleanupNoteIds?.length) {
      const timer = setTimeout(() => {
        setTrashFeedback(null);
      }, 5000);
      return () => clearTimeout(timer);
    }
  }, [trashFeedback]);

  const deletingNotebookHasChildren = useMemo(() => {
    if (!deletingNotebook) return false;
    return notebooks.some((nb) => nb.parent_id === deletingNotebook.id);
  }, [deletingNotebook, notebooks]);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const activeLoadRequestIdRef = useRef<number>(0);
  const notePageContextRef = useRef<NotePageContext>({
    navId: "all-notes",
    notebookId: null,
    tagId: null,
  });
  const activeLinkNavRequestIdRef = useRef<number>(0);
  const inFlightMutationsRef = useRef<Set<string>>(new Set());

  // Check and verify storage readiness at startup
  const initStorage = useCallback(async () => {
    setStatus("loading");
    try {
      const info = await storageService.getInfo();
      if (info.is_initialized) {
        setIsStorageReady(true);
        try {
          const encStatus = await storageService.crypto.getEncryptionStatus();
          setIsEncryptionEnabled(encStatus.enabled);
          setIsInterruptedMigration(Boolean(encStatus.is_interrupted));
          if ((encStatus.enabled && encStatus.is_locked) || encStatus.is_interrupted) {
            setIsAppLocked(true);
            setNotes([]);
            setSelectedNoteId(null);
          } else {
            setIsAppLocked(false);
          }
        } catch (encErr) {
          logger.warn("Could not retrieve encryption status:", { error: String(encErr) });
          setIsEncryptionEnabled(false);
          setIsInterruptedMigration(false);
          setIsAppLocked(false);
        }
      } else {
        setErrorMessage(
          "Unable to initialize local storage. Please check disk permissions."
        );
        setStatus("error");
      }
    } catch (err) {
      setErrorMessage(
        "Failed to connect to local database: " +
          (err instanceof Error ? err.message : String(err))
      );
      setStatus("error");
    }
  }, []);

  useEffect(() => {
    initStorage();
  }, [initStorage]);

  const notesRef = useRef<Note[]>(notes);
  useEffect(() => {
    notesRef.current = notes;
  }, [notes]);

  const searchResultsRef = useRef(searchResults);
  useEffect(() => {
    searchResultsRef.current = searchResults;
  }, [searchResults]);

  const refreshTagsForNoteIds = useCallback(
    async (noteIds: string[], replace: boolean = false) => {
      if (!isStorageReady || isAppLocked) return;
      const uniqueIds = Array.from(new Set(noteIds.filter(Boolean)));
      if (uniqueIds.length === 0) {
        if (replace) setNoteTagsMap({});
        return;
      }
      try {
        const fetched = await storageService.tags.getTagsForNotes(uniqueIds);
        setNoteTagsMap((prev) => {
          if (replace) return fetched;
          const next = { ...prev };
          for (const id of uniqueIds) {
            if (fetched[id]?.length) next[id] = fetched[id];
            else delete next[id];
          }
          return next;
        });
      } catch {
        // Non-fatal for card tag badges
      }
    },
    [isStorageReady, isAppLocked]
  );

  // Load tags for search result cards only when search returns results
  useEffect(() => {
    if (!isStorageReady || isAppLocked || !isSearchActive || searchResults.length === 0) return;
    void refreshTagsForNoteIds(
      searchResults.map((result) => result.noteId),
      false
    );
  }, [isStorageReady, isAppLocked, isSearchActive, searchResults, refreshTagsForNoteIds]);

  // Load global notebook, section, and tag note counts (tags loaded only for visible notes)
  const refreshNoteCounts = useCallback(async () => {
    if (!isStorageReady || isAppLocked) return;
    try {
      const visibleIds = [
        ...notesRef.current.map((n) => n.id),
        ...searchResultsRef.current.map((r) => r.noteId),
      ];
      const [noteCounts, countsByTag] = await Promise.all([
        display.showHiddenNotes
          ? storageService.notes.getNoteCounts(true)
          : storageService.notes.getNoteCounts(),
        storageService.tags.getTagNoteCounts(display.showHiddenNotes),
      ]);
      const counts: Record<string, number> = {
        "all-notes": noteCounts.total,
        "favorites": noteCounts.favorites,
        "unfiled": noteCounts.unfiled,
        "trash": noteCounts.trash,
        ...noteCounts.byNotebook,
      };

      setNoteCounts(counts);
      setTagCounts(countsByTag);
      await refreshTagsForNoteIds(visibleIds, false);
    } catch {
      // Non-fatal for badge counters
    }
  }, [isStorageReady, isAppLocked, display.showHiddenNotes, refreshTagsForNoteIds]);

  const { handleCreateTag, handleRenameTag, handleDeleteTag } = useTagActions({
    createTag,
    renameTag,
    deleteTag,
    selectedTagId,
    selectedNoteId,
    selectAllNotes,
    setActiveNavId,
    refreshNoteCounts,
    loadNoteTags,
    inFlightMutationsRef,
  });

  // Load persistent notes from SQLite
  const loadNotes = useCallback(
    async (
      overrideNavId?: NavItemId,
      overrideNotebookId?: string | null,
      overrideTagId?: string | null
    ) => {
      if (!isStorageReady || isAppLocked) return;
      const requestId = ++activeLoadRequestIdRef.current;
      setStatus("loading");
      try {
        const effectiveNav = overrideNavId !== undefined ? overrideNavId : activeNavId;
        const effectiveNotebook =
          overrideNotebookId !== undefined ? overrideNotebookId : selectedNotebookId;
        const effectiveTag =
          overrideTagId !== undefined ? overrideTagId : selectedTagId;

        const context: NotePageContext = {
          navId: effectiveNav,
          notebookId: effectiveNotebook,
          tagId: effectiveTag,
          includeHidden: display.showHiddenNotes,
        };
        const fetchedNotes =
          effectiveNav === "tags" && !effectiveTag
            ? []
            : await fetchNotePage(context, 0);

        // Stale response protection (Task 21: Discard response if newer load started or user navigated away)
        if (activeLoadRequestIdRef.current !== requestId) return;

        setNotes(fetchedNotes);
        notePageContextRef.current = context;
        void refreshTagsForNoteIds(
          fetchedNotes.map((n) => n.id),
          true
        );

        // Nothing is opened automatically: only a note the user already had open stays open
        setSelectedNoteId((prev) =>
          prev && (isExternalId(prev) || fetchedNotes.some((n) => n.id === prev)) ? prev : null
        );
        setStatus(fetchedNotes.length === 0 ? "empty" : "idle");
      } catch (err) {
        if (activeLoadRequestIdRef.current !== requestId) return;
        setErrorMessage(
          "Unable to load notes: " +
            (err instanceof Error ? err.message : String(err))
        );
        setStatus("error");
      }
    },
    [activeNavId, selectedNotebookId, selectedTagId, isStorageReady, isAppLocked, display.showHiddenNotes, refreshTagsForNoteIds]
  );

  useEffect(() => {
    if (isStorageReady && !isAppLocked) {
      loadNotes();
      refreshNoteCounts();
    }
  }, [isStorageReady, isAppLocked, loadNotes, refreshNoteCounts]);

  // Active Note Guard: If showHiddenNotes is turned off, gracefully deselect active note if it is hidden
  useEffect(() => {
    if (!display.showHiddenNotes && selectedNoteId && !isExternalId(selectedNoteId)) {
      void storageService.notes
        .get(selectedNoteId)
        .then((note) => {
          if (note?.is_hidden) {
            setSelectedNoteId(null);
          }
        })
        .catch(() => {});
    }
  }, [display.showHiddenNotes, selectedNoteId]);

  const handleConfirmImport = useCallback(
    async (request: ImportRequest) => {
      try {
        const summary = await storageService.importExport.executeImport(request);
        // Immediately refresh note views, notebooks, tags, Explorer tree cache, and counts
        explorer.invalidateAll();
        await loadNotes(activeNavId, selectedNotebookId, selectedTagId);
        await loadNotebooks();
        await loadTags();
        await refreshNoteCounts();

        const successCount = summary.importedCount || 0;
        if (successCount > 0) {
          setRestoreFeedback({
            type: "success",
            message: `Successfully imported ${successCount} note${successCount === 1 ? "" : "s"}.`,
          });
        }
        return summary;
      } catch (err) {
        logger.error("Failed to execute import:", err);
        setRestoreFeedback({
          type: "error",
          message: "An error occurred while importing notes.",
        });
        throw err;
      }
    },
    [
      activeNavId,
      selectedNotebookId,
      selectedTagId,
      loadNotes,
      loadNotebooks,
      loadTags,
      refreshNoteCounts,
      explorer.invalidateAll,
    ]
  );

  const isCreatingRef = useRef(false);

  // Persistent note creation (Task 18: Assign to selected notebook or unfiled; auto-tag if in tag view)
  const handleNewNoteAction = useCallback(async (notebookIdOverride?: unknown) => {
    // Also used directly as a click handler, so only accept a real notebook id string.
    const forcedNotebookId =
      typeof notebookIdOverride === "string" ? notebookIdOverride : undefined;
    if (isCreatingRef.current) return;
    isCreatingRef.current = true;

    try {
      // Flush in-flight/dirty edits from currently selected note before switching to the newly created note
      if (editorSaveRef.current) {
        try {
          await editorSaveRef.current();
        } catch (saveErr) {
          logger.error("AutoFlushOnNewNote", saveErr);
        }
      }

      // If user was viewing trash or has an active search filter, reset to all-notes to reveal the new note
      if (!forcedNotebookId && activeNavId === "trash") {
        setActiveNavId("all-notes");
        selectAllNotes();
      }
      if (!forcedNotebookId && searchQuery) {
        clearSearch();
      }

      const targetNotebookId =
        forcedNotebookId ??
        (activeNavId === "notebook" && selectedNotebookId
          ? selectedNotebookId
          : undefined);

      const created = await storageService.notes.create({
        title: "Untitled Note",
        content: "",
        format: "txt",
        notebook_id: targetNotebookId,
      });

      if (!forcedNotebookId && activeNavId === "tags" && selectedTagId) {
        try {
          await storageService.tags.addToNote(created.id, selectedTagId);
        } catch (e) {
          logger.error("AutoTagNote", e);
        }
      }

      if (!forcedNotebookId && activeNavId === "favorites") {
        try {
          await storageService.notes.setFavorite(created.id, true);
          created.is_favorite = true;
        } catch (e) {
          logger.error("AutoFavoriteNote", e);
        }
      }

      setNotes((prev) => [created, ...prev]);
      explorer.upsertNote(noteToTreeItem(created));
      explorer.revealNote(created.notebook_id ?? null);
      setNewNoteId(created.id);
      setSelectedNoteId(created.id);
      setStatus("idle");
      refreshNoteCounts();
    } catch (err) {
      setErrorMessage(
        "Failed to create note: " +
          (err instanceof Error ? err.message : String(err))
      );
      setStatus("error");
    } finally {
      isCreatingRef.current = false;
    }
  }, [activeNavId, selectedNotebookId, searchQuery]);

  // Persistent note update
  const handleSaveNote = useCallback(
    async (
      id: string,
      title: string,
      content: string,
      format?: NoteFormat,
      description?: string
    ) => {
      // Do not allow ordinary active-note editing controls to silently mutate trashed notes (Task 12, Task 19)
      if (activeNavId === "trash") {
        return;
      }
      try {
        const existing = await storageService.notes.get(id);
        if (existing?.is_deleted) {
          return;
        }
        const updated = await storageService.notes.update(id, {
          title,
          description: description !== undefined ? description : existing?.description,
          content,
          format: format || (existing?.format as NoteFormat) || "txt",
        });
        setNotes((prev) => prev.map((n) => (n.id === id ? updated : n)));
      } catch (err) {
        setErrorMessage(
          "Failed to save note: " +
            (err instanceof Error ? err.message : String(err))
        );
        throw err;
      }
    },
    [activeNavId]
  );

  const handleRestoreNote = useCallback(
    async (noteId: string) => {
      if (inFlightMutationsRef.current.has(noteId)) return;
      inFlightMutationsRef.current.add(noteId);
      try {
        const restoredNote = await storageService.notes.restoreNote(noteId);
        explorer.upsertNote(noteToTreeItem(restoredNote));
        if (selectedNoteId === noteId) {
          setSelectedNoteId(null);
        }
        await loadNotes("trash", null, null);
        await refreshNoteCounts();
        setRestoreFeedback({
          type: "success",
          message: `Restored "${restoredNote.title?.trim() || "Untitled Note"}"`,
        });
      } catch (err) {
        await loadNotes("trash", null, null);
        await refreshNoteCounts();
        const msg =
          "Failed to restore note: " +
          (err instanceof Error ? err.message : String(err));
        setErrorMessage(msg);
        setRestoreFeedback({
          type: "error",
          message: msg,
        });
      } finally {
        inFlightMutationsRef.current.delete(noteId);
      }
    },
    [selectedNoteId, loadNotes, refreshNoteCounts]
  );

  const handlePermanentlyDeleteNote = useCallback(
    (noteId: string) => {
      const note = notes.find((n) => n.id === noteId);
      const title = note?.title || "Untitled Note";
      setPermanentDeleteTarget({ id: noteId, title });
    },
    [notes]
  );

  const handleConfirmPermanentDelete = useCallback(
    async (noteId: string) => {
      if (inFlightMutationsRef.current.has(noteId)) return;
      inFlightMutationsRef.current.add(noteId);
      try {
        // If the selected note is no longer in Trash, reject the operation and refresh the UI
        const currentNote = await storageService.notes.get(noteId);
        if (!currentNote?.is_deleted) {
          await loadNotes("trash", null, null);
          await refreshNoteCounts();
          throw new Error("This note is no longer in the Trash.");
        }

        const result = await storageService.notes.permanentlyDelete(noteId);
        explorer.removeNote(noteId);
        if (selectedNoteId === noteId) {
          setSelectedNoteId(null);
        }
        navigationHistory.removeNoteFromHistory(noteId);
        await loadNotes("trash", null, null);
        await refreshNoteCounts();
        if (result.attachmentCleanupFailed) {
          setTrashFeedback({
            type: "warning",
            message:
              "The note was deleted, but its attachment files could not be removed. You can retry cleanup safely.",
            cleanupNoteIds: [noteId],
          });
          logger.warn(
            "Note permanently deleted but some attachments could not be cleaned up",
            { error: result.errorMessage ?? "Unknown cleanup error" }
          );
        }
      } catch (err) {
        const msg =
          "Failed to permanently delete note: " +
          (err instanceof Error ? err.message : String(err));
        setErrorMessage(msg);
        throw err;
      } finally {
        inFlightMutationsRef.current.delete(noteId);
      }
    },
    [loadNotes, refreshNoteCounts, navigationHistory, selectedNoteId]
  );

  const handleOpenEmptyTrash = useCallback(() => {
    setIsEmptyTrashOpen(true);
  }, []);

  const handleConfirmEmptyTrash = useCallback(async () => {
    if (inFlightMutationsRef.current.has("__empty_trash__")) return;
    inFlightMutationsRef.current.add("__empty_trash__");
    try {
      const result = await storageService.notes.emptyTrash();
      explorer.invalidateBucket(sectionBucketKey("trash"));

      if (activeNavId === "trash") {
        setSelectedNoteId(null);
      }
      navigationHistory.clearHistory();

      await loadNotes("trash", null, null);
      await refreshNoteCounts();

      if (result.failedCount === 0 && result.attachmentCleanupFailures.length === 0) {
        if (result.deletedCount === 0) {
          setTrashFeedback({
            type: "success",
            message: "Trash is already empty.",
          });
        } else {
          setTrashFeedback({
            type: "success",
            message: `Emptied Trash: ${result.deletedCount} ${
              result.deletedCount === 1 ? "note" : "notes"
            } permanently deleted.`,
          });
        }
      } else if (result.failedCount > 0 && result.deletedCount > 0) {
        setTrashFeedback({
          type: "warning",
          message: `${result.deletedCount} notes deleted, but ${result.failedCount} notes could not be deleted.`,
        });
      } else if (result.failedCount > 0 && result.deletedCount === 0) {
        const errorDetail = result.errors.length > 0 ? `: ${result.errors[0]}` : "";
        setTrashFeedback({
          type: "error",
          message: `Failed to empty trash${errorDetail}`,
        });
      } else if (result.attachmentCleanupFailures.length > 0) {
        setTrashFeedback({
          type: "warning",
          message: `${result.deletedCount} notes deleted, but some attachments could not be cleaned up.`,
          cleanupNoteIds: result.attachmentCleanupFailures,
        });
        logger.warn("Empty trash completed with attachment cleanup issues", {
          failures: result.attachmentCleanupFailures,
          errors: result.errors,
        });
      }
    } catch (err) {
      const msg =
        "Failed to empty trash: " +
        (err instanceof Error ? err.message : String(err));
      setErrorMessage(msg);
      setTrashFeedback({
        type: "error",
        message: msg,
      });
      throw err;
    } finally {
      inFlightMutationsRef.current.delete("__empty_trash__");
    }
  }, [activeNavId, loadNotes, refreshNoteCounts]);

  const handleRetryAttachmentCleanup = useCallback(async () => {
    const noteIds = trashFeedback?.cleanupNoteIds;
    if (!noteIds?.length) return;

    let results = await Promise.allSettled(
      noteIds.map((noteId) => storageService.attachments.retryNoteCleanup(noteId))
    );
    let failedIds = noteIds.filter((_, index) => results[index].status === "rejected");
    if (failedIds.length > 0) {
      try {
        await storageService.attachments.cleanupUnreferencedFiles();
      } catch (error) {
        logger.warn("Unreferenced attachment cleanup retry failed", {
          error: String(error),
        });
      }
      results = await Promise.allSettled(
        failedIds.map((noteId) => storageService.attachments.retryNoteCleanup(noteId))
      );
      failedIds = failedIds.filter((_, index) => results[index].status === "rejected");
    }
    if (failedIds.length === 0) {
      setTrashFeedback({
        type: "success",
        message: "Attachment cleanup completed successfully.",
      });
    } else {
      setTrashFeedback({
        type: "warning",
        message: `Cleanup still failed for ${failedIds.length} note${
          failedIds.length === 1 ? "" : "s"
        }. Check file permissions and retry.`,
        cleanupNoteIds: failedIds,
      });
    }
  }, [trashFeedback]);

  const handleDeleteNote = useCallback(
    async (noteId?: string) => {
      // 1. Capture the intended note ID
      const targetId = noteId || selectedNoteId;
      if (!targetId) return;

      // Ensure activeNavId is not trash (Trash uses permanent delete)
      if (activeNavId === "trash") return;

      if (inFlightMutationsRef.current.has(targetId)) return;
      inFlightMutationsRef.current.add(targetId);

      // 2. Ensure pending edits are saved or flushed according to existing autosave contract
      if (editorSaveRef.current && selectedNoteId === targetId) {
        try {
          await editorSaveRef.current();
        } catch {
          // Continue with deletion even if autosave encounters an issue
        }
      }

      if (selectedNoteId === targetId) {
        editorSaveRef.current = null;
      }

      try {
        // 3. Move the note to Trash via the soft-delete service
        const deletedNote = await storageService.notes.softDelete(targetId);
        explorer.upsertNote(noteToTreeItem(deletedNote));

        // 4. Remove it from the active note list
        setNotes((prev) => prev.filter((n) => n.id !== targetId));

        // When search is active, remove it immediately from search results to preserve consistency (Phase 13, Task 10)
        if (isSearchActive) {
          removeResult(targetId);
        }

        // 5. Update navigation and any Trash count
        await refreshNoteCounts();

        // 6. Clear or change the current selection safely
        if (selectedNoteId === targetId) {
          setSelectedNoteId(null);
        }
      } catch (err) {
        // If deletion fails, do not remove note from UI as though it were successfully deleted
        setErrorMessage(
          "Failed to delete note: " +
            (err instanceof Error ? err.message : String(err))
        );
      } finally {
        inFlightMutationsRef.current.delete(targetId);
      }
    },
    [selectedNoteId, activeNavId, refreshNoteCounts, isSearchActive, removeResult]
  );

  const handleFocusSearch = useCallback(async () => {
    if (editorSaveRef.current) {
      await editorSaveRef.current();
    }
    searchInputRef.current?.focus();
    searchInputRef.current?.select();
  }, []);

  const handleOpenSettings = useCallback(() => {
    setIsSettingsOpen((prev) => !prev);
  }, []);

  const handleEscape = useCallback(() => {
    if (isSettingsOpen) {
      setIsSettingsOpen(false);
    } else if (searchQuery || isSearchActive) {
      clearSearch();
      searchInputRef.current?.blur();
    } else {
      searchInputRef.current?.blur();
    }
  }, [isSettingsOpen, searchQuery, isSearchActive, clearSearch]);

  const handleRegisterSave = useCallback(
    (saveFn: (() => Promise<void> | void) | null) => {
      editorSaveRef.current = saveFn;
    },
    []
  );

  // Moving a note to the Trash and restoring it both ask for confirmation first; the actual
  // work stays in handleDeleteNote / handleRestoreNote and only runs after the user confirms.
  const requestDeleteNote = useCallback(
    (noteId?: string) => {
      const targetId = noteId || selectedNoteId;
      if (!targetId || activeNavId === "trash") return;
      if (inFlightMutationsRef.current.has(targetId)) return;
      const title =
        notes.find((n) => n.id === targetId)?.title ??
        searchResults.find((r) => r.noteId === targetId)?.title ??
        "";
      setNoteActionConfirm({ action: "trash", id: targetId, title });
    },
    [selectedNoteId, activeNavId, notes, searchResults]
  );

  const requestRestoreNote = useCallback(
    (noteId: string) => {
      if (inFlightMutationsRef.current.has(noteId)) return;
      const note = notes.find((n) => n.id === noteId);
      setNoteActionConfirm({ action: "restore", id: noteId, title: note?.title ?? "" });
    },
    [notes]
  );

  const closeExternalRef = useRef<((id: string) => Promise<void>) | null>(null);

  const handleConfirmNoteAction = useCallback(
    async (target: NoteConfirmTarget) => {
      if (target.action === "trash") {
        await handleDeleteNote(target.id);
      } else if (target.action === "removeExternal") {
        await closeExternalRef.current?.(target.id);
      } else {
        await handleRestoreNote(target.id);
      }
    },
    [handleDeleteNote, handleRestoreNote]
  );

  useKeyboardShortcuts({
    enabled: !isAppLocked,
    onNewNote: handleNewNoteAction,
    onFocusSearch: handleFocusSearch,
    onOpenSettings: handleOpenSettings,
    onZoomIn: display.zoomIn,
    onZoomOut: display.zoomOut,
    onZoomReset: display.resetZoom,
    onEscape: handleEscape,
    onSaveNote: () => {
      editorSaveRef.current?.();
    },
    onDeleteNote: () => {
      if (selectedNoteId && !isExternalId(selectedNoteId) && activeNavId !== "trash") {
        requestDeleteNote(selectedNoteId);
      }
    },
    onNavigateBack: () => {
      handleNavigateBack();
    },
    onNavigateForward: () => {
      handleNavigateForward();
    },
    onLockApp: () => {
      if (isEncryptionEnabled && !isAppLocked) {
        handleLockApp();
      }
    },
    onRevealInExplorer: () => {
      if (selectedNoteId && !isExternalId(selectedNoteId)) {
        const active = notes.find((n) => n.id === selectedNoteId);
        if (active) {
          explorer.revealNote(active.notebook_id ?? null);
        } else {
          void storageService.notes.get(selectedNoteId).then((n) => {
            if (n) explorer.revealNote(n.notebook_id ?? null);
          });
        }
      }
    },
  });

  /**
   * Task 45 — Search Result Keyboard Navigation
   *
   * Stable callback used by both the JSX onSelectNote handler and the
   * keyboard navigation hook so that clicking a card and pressing ↓/↑
   * produce identical save → select → blur behavior.
   */
  const handleKeyboardSelectNote = useCallback(
    async (noteId: string) => {
      cancelPendingDebounce();
      if (noteId !== selectedNoteId) {
        if (editorSaveRef.current) {
          await editorSaveRef.current();
        }
        setSelectedNoteId(noteId);
      }
      // Blur search input so focus moves to the editor (Task 44 / Task 45)
      if (isSearchActive) {
        searchInputRef.current?.blur();
      }
    },
    [cancelPendingDebounce, selectedNoteId, isSearchActive]
  );

  /**
   * Phase 9, Tasks 10 & 11 — Safe Internal-Link Activation & Unsaved Edits Protection
   *
   * Flushes pending debounced saves before navigating away, blocks navigation if save fails
   * to preserve in-memory user changes, guards against rapid click race conditions with
   * sequence IDs, and resolves target notes by stable UUID.
   */
  const handleActivateInternalLink = useCallback(
    async (targetNoteId: string) => {
      cancelPendingDebounce();
      const navRequestId = ++activeLinkNavRequestIdRef.current;
      const sourceNoteId = selectedNoteId;
      setIsResolvingLinkTarget(true);

      try {
        // 1. Flush pending debounced edits of source note BEFORE navigating away
        if (editorSaveRef.current) {
          try {
            await editorSaveRef.current();
          } catch (saveErr) {
            const msg =
              "Unable to save current note before navigating. Your edits have been kept safe in the editor: " +
              (saveErr instanceof Error ? saveErr.message : String(saveErr));
            setErrorMessage(msg);
            logger.error("Internal link navigation aborted due to save failure", saveErr);
            // Abort navigation to protect in-memory user changes
            return;
          }
        }

        // Stale navigation protection: check if a newer link activation started while saving
        if (activeLinkNavRequestIdRef.current !== navRequestId) return;

        // Check if note changed during asynchronous save
        if (selectedNoteId !== sourceNoteId) return;

        // If already on target note and active, avoid redundant navigation
        if (targetNoteId === selectedNoteId && activeNavId !== "trash") return;

        // 2. Resolve target note by stable ID
        let resolved: ResolvedLinkTarget;
        try {
          resolved = await storageService.links.resolveTarget(
            targetNoteId,
            display.showHiddenNotes
          );
        } catch (resolveErr) {
          logger.error("Failed to resolve internal link target", resolveErr);
          if (activeLinkNavRequestIdRef.current !== navRequestId) return;
          setLinkNavigationTarget({
            targetId: targetNoteId,
            title: null,
            lifecycle: "missing",
            notebookId: null,
            notebookName: null,
          });
          return;
        }

        if (activeLinkNavRequestIdRef.current !== navRequestId) return;

        if (resolved.lifecycle === "active") {
          // If viewing trash, switch to all-notes so the active target is visible
          if (activeNavId === "trash") {
            selectAllNotes();
            setActiveNavId("all-notes");
            await loadNotes("all-notes", null, null);
          }

          if (activeLinkNavRequestIdRef.current !== navRequestId) return;

          // 3. Navigate safely to target note
          setSelectedNoteId(targetNoteId);
          navigationHistory.recordNavigation(targetNoteId, sourceNoteId);

          if (isSearchActive) {
            searchInputRef.current?.blur();
          }
        } else {
          // Trashed or Missing target
          setLinkNavigationTarget(resolved);
        }
      } catch (err) {
        logger.error("Unexpected error during internal link activation", err);
        setErrorMessage("Unable to open linked note. An unexpected error occurred.");
      } finally {
        if (activeLinkNavRequestIdRef.current === navRequestId) {
          setIsResolvingLinkTarget(false);
        }
      }
    },
    [
      cancelPendingDebounce,
      selectedNoteId,
      navigationHistory,
      activeNavId,
      isSearchActive,
      selectAllNotes,
      loadNotes,
      display.showHiddenNotes,
    ]
  );

  // ---- Files opened from the desktop ("Open with Personal Notepad") and the Recent list ----------
  const refreshExternalDocs = useCallback(async () => {
    try {
      setExternalDocs(await storageService.openFiles.listExternal());
    } catch {
      // Locked or not ready: the list is loaded again once the app is usable
    }
  }, []);

  useEffect(() => {
    if (isStorageReady && !isAppLocked) void refreshExternalDocs();
  }, [isStorageReady, isAppLocked, refreshExternalDocs]);

  const handleFilesOpened = useCallback(
    async (report: OpenFilesReport) => {
      let message = "";
      if (report.opened.length > 0) {
        try {
          await handleFlushPendingSave();
        } catch {
          // The editor keeps unsaved text safe; opening the file must not be blocked by it
        }
        await refreshExternalDocs();
        // Trash is read-only: leave it so the file can be edited
        if (activeNavId === "trash") {
          selectAllNotes();
          setActiveNavId("all-notes");
          await loadNotes("all-notes", null, null);
        }

        const last = report.opened[report.opened.length - 1];
        navigationHistory.recordNavigation(last.noteId, selectedNoteId);
        setSelectedNoteId(last.noteId);
        for (const file of report.opened) {
          recents.record({ id: file.path, title: file.title, file: file.path });
        }
        message =
          report.opened.length === 1
            ? `Opened "${last.fileName}" under External.`
            : `Opened ${report.opened.length} files under External.`;
      }
      if (report.failed.length > 0) {
        const first = report.failed[0];
        const more = report.failed.length > 1 ? ` (+${report.failed.length - 1} more)` : "";
        setRestoreFeedback({
          type: "error",
          message: `Could not open "${first.fileName}": ${first.message}${more}`,
        });
      } else if (message) {
        setRestoreFeedback({ type: "success", message });
      }
    },
    [
      handleFlushPendingSave,
      refreshExternalDocs,
      activeNavId,
      selectAllNotes,
      loadNotes,
      navigationHistory,
      selectedNoteId,
      recents,
    ]
  );
  useOpenFiles(isStorageReady && !isAppLocked, handleFilesOpened);

  // Remember the notes the user opens (external files are remembered by their path when opened)
  useEffect(() => {
    if (!selectedNoteId || isExternalId(selectedNoteId) || activeNavId === "trash") return;
    const note = notes.find((n) => n.id === selectedNoteId);
    recents.record({ id: selectedNoteId, title: note?.title });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only when the selection changes
  }, [selectedNoteId]);
  useEffect(() => {
    recents.syncTitles(notes);
  }, [notes, recents]);

  const handleSelectExternal = useCallback(
    async (id: string) => {
      if (id === selectedNoteId) return;
      cancelPendingDebounce();
      if (editorSaveRef.current) {
        try {
          await editorSaveRef.current();
        } catch {
          return; // keep the unsaved edits in the editor
        }
      }
      navigationHistory.recordNavigation(id, selectedNoteId);
      if (activeNavId === "trash") {
        selectAllNotes();
        setActiveNavId("all-notes");
        await loadNotes("all-notes", null, null);
      }
      setSelectedNoteId(id);
      const doc = externalDocs.find((d) => d.id === id);
      if (doc) recents.record({ id: doc.path, title: doc.fileName, file: doc.path });
    },
    [
      selectedNoteId,
      cancelPendingDebounce,
      navigationHistory,
      activeNavId,
      selectAllNotes,
      loadNotes,
      externalDocs,
      recents,
    ]
  );

  /** Closes the open note (the editor goes back to its empty state). */
  const handleCloseNote = useCallback(async () => {
    if (!selectedNoteId) return;
    cancelPendingDebounce();
    if (editorSaveRef.current) {
      try {
        await editorSaveRef.current();
      } catch {
        return; // saving failed: keep the note open so nothing is lost
      }
    }
    const closingId = selectedNoteId;
    setSelectedNoteId(null);
    // A pinned file stays in the sidebar so it can be reopened from there; others are unlisted
    const closingDoc = externalDocs.find((d) => d.id === closingId);
    if (isExternalId(closingId) && !closingDoc?.pinned) {
      try {
        await storageService.openFiles.closeExternal(closingId);
      } catch (err) {
        logger.error("Failed to close external document", err);
      }
      await refreshExternalDocs();
    }
  }, [selectedNoteId, externalDocs, cancelPendingDebounce, refreshExternalDocs]);

  const handleTogglePinExternal = useCallback(
    async (id: string) => {
      const doc = externalDocs.find((d) => d.id === id);
      if (!doc) return;
      try {
        await storageService.openFiles.setExternalPinned(id, !doc.pinned);
      } catch (err) {
        logger.error("Failed to pin external document", err);
      }
      await refreshExternalDocs();
    },
    [externalDocs, refreshExternalDocs]
  );

  /** The x in the sidebar: always removes the file from the list (pinned or not). */
  const handleCloseExternal = useCallback(
    async (id: string) => {
      if (id === selectedNoteId) {
        if (editorSaveRef.current) {
          try {
            await editorSaveRef.current();
          } catch {
            return;
          }
        }
        setSelectedNoteId(null);
      }
      try {
        await storageService.openFiles.closeExternal(id);
      } catch (err) {
        logger.error("Failed to close external document", err);
      }
      await refreshExternalDocs();
    },
    [selectedNoteId, refreshExternalDocs]
  );

  closeExternalRef.current = handleCloseExternal;

  // Ctrl+W closes the open note / file
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        (event.ctrlKey || event.metaKey) &&
        !event.shiftKey &&
        !event.altKey &&
        event.key.toLowerCase() === "w" &&
        selectedNoteId
      ) {
        event.preventDefault();
        void handleCloseNote();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectedNoteId, handleCloseNote]);

  const handleOpenRecent = useCallback(
    async (recentId: string) => {
      const entry = recents.recent.find((item) => item.id === recentId);
      if (entry?.file) {
        // A file opened from outside: open it again (it may have been closed since)
        try {
          const report = await storageService.openFiles.openPath(entry.file);
          if (report.opened.length > 0) {
            await handleFilesOpened(report);
            return;
          }
          recents.remove(recentId);
          setRestoreFeedback({
            type: "error",
            message: report.failed[0]
              ? `Could not open "${report.failed[0].fileName}": ${report.failed[0].message}`
              : "That file could not be opened.",
          });
        } catch (err) {
          setRestoreFeedback({
            type: "error",
            message: err instanceof Error ? err.message : String(err),
          });
        }
        return;
      }
      let note = null;
      try {
        note = await storageService.notes.get(recentId);
      } catch {
        note = null;
      }
      if (!note) {
        recents.remove(recentId);
        setRestoreFeedback({
          type: "error",
          message: "That note no longer exists, so it was removed from the recent list.",
        });
        return;
      }
      if (note.is_hidden && !display.showHiddenNotes) {
        recents.remove(recentId);
        setRestoreFeedback({
          type: "error",
          message: "That note is hidden. Enable Show Hidden Notes to open it.",
        });
        return;
      }
      await handleActivateInternalLink(recentId);
    },
    [recents, handleActivateInternalLink, handleFilesOpened, display.showHiddenNotes]
  );

  const handleConfirmViewInTrash = useCallback(async () => {
    if (!linkNavigationTarget) return;
    const targetId = linkNavigationTarget.targetId;
    setLinkNavigationTarget(null);

    // Flush pending edits of source note
    if (editorSaveRef.current) {
      try {
        await editorSaveRef.current();
      } catch (saveErr) {
        const msg =
          "Unable to save current note before navigating to Trash. Your edits have been kept safe in the editor: " +
          (saveErr instanceof Error ? saveErr.message : String(saveErr));
        setErrorMessage(msg);
        logger.error("Navigation to trash aborted due to save failure", saveErr);
        return;
      }
    }

    // Navigate to Trash view and select the trashed note
    selectTrash();
    setActiveNavId("trash");
    await loadNotes("trash", null, null);
    setSelectedNoteId(targetId);
  }, [linkNavigationTarget, selectTrash, loadNotes]);

  const handleCloseLinkNavigationDialog = useCallback(() => {
    setLinkNavigationTarget(null);
  }, []);

  /**
   * Phase 9, Task 17 — Restore Trashed Link Target and Open
   */
  const handleRestoreAndOpenTargetNote = useCallback(
    async (targetId: string) => {
      setLinkNavigationTarget(null);
      try {
        const restoredNote = await storageService.notes.restoreNote(targetId);
        selectAllNotes();
        setActiveNavId("all-notes");
        await loadNotes("all-notes", null, null);
        await refreshNoteCounts();
        setSelectedNoteId(targetId);
        setRestoreFeedback({
          type: "success",
          message: `Restored and opened "${restoredNote.title?.trim() || "Untitled Note"}"`,
        });
      } catch (err) {
        const msg =
          "Failed to restore note: " +
          (err instanceof Error ? err.message : String(err));
        setErrorMessage(msg);
        setRestoreFeedback({
          type: "error",
          message: msg,
        });
      }
    },
    [selectAllNotes, loadNotes, refreshNoteCounts]
  );

  /**
   * Phase 9, Task 16 — Broken Link Repair and Removal Handlers
   */
  const handleInitiateRepairBrokenLink = useCallback((targetId: string) => {
    setLinkNavigationTarget(null);
    setRepairingBrokenTargetId(targetId);
  }, []);

  const handleRemoveBrokenLink = useCallback(
    async (targetId: string) => {
      setLinkNavigationTarget(null);
      if (!selectedNoteId) return;

      try {
        const currentNote = await storageService.notes.get(selectedNoteId);
        if (currentNote) {
          const updatedContent = removeInternalLink(currentNote.content, targetId);
          await storageService.notes.update(selectedNoteId, { content: updatedContent });
          setNoteRefreshKey((k) => k + 1);
          await loadNotes(activeNavId, selectedNotebookId, selectedTagId);
        }
      } catch (err) {
        console.error("[BrokenLink] Failed to remove broken link:", err);
      }
    },
    [selectedNoteId, activeNavId, selectedNotebookId, selectedTagId, loadNotes]
  );

  const handleConfirmRepairReplacement = useCallback(
    async (replacement: { id: string; title: string; customLabel?: string }) => {
      const oldId = repairingBrokenTargetId;
      setRepairingBrokenTargetId(null);
      if (!selectedNoteId || !oldId) return;

      try {
        const currentNote = await storageService.notes.get(selectedNoteId);
        if (currentNote) {
          const updatedContent = replaceInternalLinkTarget(
            currentNote.content,
            oldId,
            replacement.id,
            replacement.customLabel || replacement.title
          );
          await storageService.notes.update(selectedNoteId, { content: updatedContent });
          setNoteRefreshKey((k) => k + 1);
          await loadNotes(activeNavId, selectedNotebookId, selectedTagId);
        }
      } catch (err) {
        console.error("[BrokenLink] Failed to replace broken link:", err);
      }
    },
    [selectedNoteId, repairingBrokenTargetId, activeNavId, selectedNotebookId, selectedTagId, loadNotes]
  );

  /**
   * Phase 9, Task 12 — Back Navigation History
   */
  const handleNavigateBack = useCallback(async () => {
    if (!navigationHistory.canGoBack) return;

    // 1. Flush pending debounced edits of current note
    if (editorSaveRef.current) {
      try {
        await editorSaveRef.current();
      } catch (saveErr) {
        setErrorMessage(
          "Unable to save current note before navigating: " +
            (saveErr instanceof Error ? saveErr.message : String(saveErr))
        );
        return;
      }
    }

    const previousId = navigationHistory.goBack();
    if (!previousId) return;

    try {
      const resolved = await storageService.links.resolveTarget(
        previousId,
        display.showHiddenNotes
      );
      if (resolved.lifecycle === "active") {
        if (activeNavId === "trash") {
          selectAllNotes();
          setActiveNavId("all-notes");
          await loadNotes("all-notes", null, null);
        }
        setSelectedNoteId(previousId);
      } else {
        // Trashed or missing note
        setLinkNavigationTarget(resolved);
      }
    } catch {
      setLinkNavigationTarget({
        targetId: previousId,
        title: null,
        lifecycle: "missing",
        notebookId: null,
        notebookName: null,
      });
    }
  }, [
    navigationHistory,
    activeNavId,
    selectAllNotes,
    loadNotes,
    display.showHiddenNotes,
  ]);

  /**
   * Phase 9, Task 12 — Forward Navigation History
   */
  const handleNavigateForward = useCallback(async () => {
    if (!navigationHistory.canGoForward) return;

    // 1. Flush pending debounced edits of current note
    if (editorSaveRef.current) {
      try {
        await editorSaveRef.current();
      } catch (saveErr) {
        setErrorMessage(
          "Unable to save current note before navigating: " +
            (saveErr instanceof Error ? saveErr.message : String(saveErr))
        );
        return;
      }
    }

    const nextId = navigationHistory.goForward();
    if (!nextId) return;

    try {
      const resolved = await storageService.links.resolveTarget(
        nextId,
        display.showHiddenNotes
      );
      if (resolved.lifecycle === "active") {
        if (activeNavId === "trash") {
          selectAllNotes();
          setActiveNavId("all-notes");
          await loadNotes("all-notes", null, null);
        }
        setSelectedNoteId(nextId);
      } else {
        // Trashed or missing note
        setLinkNavigationTarget(resolved);
      }
    } catch {
      setLinkNavigationTarget({
        targetId: nextId,
        title: null,
        lifecycle: "missing",
        notebookId: null,
        notebookName: null,
      });
    }
  }, [
    navigationHistory,
    activeNavId,
    selectAllNotes,
    loadNotes,
    display.showHiddenNotes,
  ]);

  // Wire arrow-key navigation over scoped search results (Task 45)
  // resultNoteIds is derived below after scopedSearchResults is computed;
  // we pass a stable ref-based wrapper to avoid dependency ordering issues.

  // Notebook creation/management handlers extracted to useNotebookActions
  const {
    handleOpenCreateNotebook,
    handleCreateNotebook,
    handleRenameNotebook,
    handleMoveNotebook,
    handleDeleteNotebook,
  } = useNotebookActions({
    notebooks,
    activeNavId,
    selectedNotebookId,
    createNotebook,
    renameNotebook,
    moveNotebook,
    deleteNotebook,
    expandNotebook,
    selectNotebook,
    selectUnfiled,
    setActiveNavId,
    setCreateModalState,
    loadNotebooks,
    loadNotes,
    refreshNoteCounts,
    editorSaveRef,
    inFlightMutationsRef,
  });

  const handleMoveNote = useCallback(
    async (noteId: string, targetNotebookId: string | null) => {
      if (inFlightMutationsRef.current.has(noteId)) return;
      inFlightMutationsRef.current.add(noteId);
      try {
        await editorSaveRef.current?.();
        await storageService.notes.moveToNotebook(noteId, targetNotebookId);
        const updated = await storageService.notes.get(noteId);
        if (updated) {
          explorer.upsertNote(noteToTreeItem(updated));
        } else {
          explorer.invalidateAll();
        }
        await loadNotes();
        await loadNotebooks();
        await refreshNoteCounts();
      } finally {
        inFlightMutationsRef.current.delete(noteId);
      }
    },
    [loadNotes, loadNotebooks, refreshNoteCounts]
  );

  // Filter notes based on active sidebar navigation section
  const filteredNotes = useMemo(() => {
    return notes.filter((n) => {
      if (activeNavId === "favorites" && !n.is_favorite) return false;
      if (activeNavId === "trash" && !n.is_deleted) return false;
      if (activeNavId !== "trash" && n.is_deleted) return false;
      if (activeNavId === "unfiled" && n.notebook_id !== null) return false;
      if (activeNavId === "notebook" && selectedNotebookId && n.notebook_id !== selectedNotebookId) return false;
      return true;
    });
  }, [notes, activeNavId, selectedNotebookId]);

  // Precompute notebook path map to avoid repeated O(N) tree traversals per note (Task 9)
  const notebookPathMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const nb of notebooks) {
      const p = computeNotebookPath(nb.id, notebooks);
      if (p && p !== "Unfiled") {
        map.set(nb.id, p);
      }
    }
    return map;
  }, [notebooks]);

  // Convert SQLite domain Notes to UI NoteListItems
  const noteListItems = useMemo<NoteListItem[]>(() => {
    return filteredNotes.map((n) => {
      // For large notes (100KB-1MB), avoid regex replacement over the full body
      const snippet = n.content.length > 400 ? n.content.slice(0, 400) : n.content;
      // Markdown notes show their text, not their markup, in the list ("# Title **bold**" -> "Title bold")
      const readableSnippet =
        n.format === "md"
          ? markdownToPlainText(stripFormatMarkup(snippet, "md"), "\n")
          : stripFormatMarkup(snippet, "txt");
      // Keep the note's own line breaks (the card shows them with `white-space: pre-line`), but
      // squeeze spaces inside a line and cap runs of blank lines so the preview stays compact
      const cleanContent = readableSnippet
        .replace(/\r\n?/g, "\n")
        .replace(/[^\S\n]+/g, " ")
        .replace(/ ?\n ?/g, "\n")
        .replace(/\n{3,}/g, "\n\n")
        .trim();
      const preview =
        cleanContent.length > 0
          ? cleanContent.length > 240
            ? cleanContent.slice(0, 240) + "…"
            : cleanContent
          : "No content";

      let updatedAt = "Just now";
      if (n.modified_at) {
        try {
          const date = new Date(n.modified_at);
          if (!isNaN(date.getTime())) {
            updatedAt = date.toLocaleDateString(undefined, {
              month: "short",
              day: "numeric",
            });
          }
        } catch {
          // Graceful fallback to default
        }
      }

      let deletedAtDisplay: string | undefined = undefined;
      if (n.deleted_at) {
        try {
          const dDate = new Date(n.deleted_at);
          if (!isNaN(dDate.getTime())) {
            deletedAtDisplay = dDate.toLocaleDateString(undefined, {
              month: "short",
              day: "numeric",
              hour: "2-digit",
              minute: "2-digit",
            });
          }
        } catch {
          // Graceful fallback
        }
      }

      const notebookPath = n.notebook_id ? notebookPathMap.get(n.notebook_id) : undefined;

      return {
        id: n.id,
        title: n.title.trim() ? n.title : "Untitled Note",
        preview,
        updatedAt,
        isFavorite: n.is_favorite,
        isPinned: n.is_pinned,
        notebookId: n.notebook_id ?? undefined,
        notebookPath,
        tags: noteTagsMap[n.id] ?? [],
        attachmentCount: (n as any).attachment_count,
        isDeleted: n.is_deleted,
        deletedAt: deletedAtDisplay ?? n.deleted_at ?? undefined,
        isHidden: n.is_hidden,
      };
    });
  }, [filteredNotes, noteTagsMap, notebookPathMap]);

  const notesLookup = useMemo(() => {
    const map = new Map<string, { is_favorite: boolean; notebook_id?: string | null; title?: string; format?: string }>();
    for (const n of notes) {
      map.set(n.id, { is_favorite: n.is_favorite, notebook_id: n.notebook_id, title: n.title, format: n.format });
    }
    return map;
  }, [notes]);

  // Scoped search results (Task 39: Favorites, Task 40: Tags, Task 41: Notebook, Task 42: NoteLocation model)
  const scopedSearchResults = useMemo(() => {
    if (!isSearchActive) return [];
    return scopeSearchResults(searchResults, {
      location,
      tags,
      noteTagsMap,
      notesLookup,
    });
  }, [isSearchActive, searchResults, location, tags, noteTagsMap, notesLookup]);

  // Task 45: Ordered IDs of the current scoped results for keyboard navigation
  const searchResultNoteIds = useMemo(
    () => scopedSearchResults.map((r) => r.noteId),
    [scopedSearchResults]
  );

  // Task 45: Arrow-key navigation through search results
  useSearchKeyboardNav({
    isSearchActive,
    resultNoteIds: searchResultNoteIds,
    selectedNoteId,
    onSelectNote: handleKeyboardSelectNote,
  });

  // Unified items for NotesList: real SQLite search results when searching, standard notes when browsing (Task 14, 39)
  const displayedNoteListItems = useMemo<NoteListItem[]>(() => {
    if (isSearchActive) {
      return scopedSearchResults.map((result) => {
        const liveNote = notesLookup.get(result.noteId);
        const nbPath = result.notebookId ? notebookPathMap.get(result.notebookId) : undefined;
        const item = searchResultToNoteListItem(result, nbPath, noteTagsMap[result.noteId]);
        if (liveNote) {
          if (liveNote.title !== undefined) {
            item.title = liveNote.title;
          }
          item.format = liveNote.format;
          item.isFavorite = liveNote.is_favorite;
        }
        return item;
      });
    }
    return noteListItems;
  }, [isSearchActive, scopedSearchResults, notesLookup, notebookPathMap, noteTagsMap, noteListItems]);

  // Unified status for NotesList (idle | loading | error | empty)
  const displayedStatus = useMemo<NotesListStatus>(() => {
    if (isSearchActive) {
      if (searchState.status === "searching") return "loading";
      if (searchState.status === "error") return "error";
      if (searchState.status === "success") {
        return scopedSearchResults.length === 0 ? "empty" : "idle";
      }
      return "idle";
    }
    return status;
  }, [isSearchActive, searchState, scopedSearchResults.length, status]);

  // Automatically select the first search result on search completion if no valid selection exists
  useEffect(() => {
    if (isSearchActive && searchState.status === "success") {
      if (scopedSearchResults.length > 0) {
        setSelectedNoteId((prev) =>
          prev && scopedSearchResults.some((r) => r.noteId === prev)
            ? prev
            : scopedSearchResults[0].noteId
        );
      } else {
        setSelectedNoteId(null);
      }
    }
  }, [isSearchActive, searchState, scopedSearchResults]);

  /**
   * Task 43 — Search Clear Behavior
   *
   * Chosen behavior: Context-preserving clear.
   *
   * When the user clears the search field (via the × button, Escape key, or
   * navigating away), the UI returns to the note list for the **current
   * navigation context** — the same notebook, tag, or favorites view that was
   * active before searching. The `notes` state always holds the last-loaded
   * batch for that context, so no additional network/IPC round-trip is needed.
   *
   * Example:
   *   Before search:  Work / Projects notebook (5 notes)
   *   Search query:   "deadline"
   *   Clear search:   → Work / Projects notebook (5 notes, same as before)
   *
   * Selection restoration: If the note that was auto-selected during search
   * is no longer visible in the restored context (e.g. it belonged to a
   * different notebook), we fall back to the first note in `filteredNotes`.
   * If the selected note IS visible, it remains selected — the editor stays
   * open and the user loses no work.
   */
  useEffect(() => {
    if (isSearchActive) return; // Only run when search has just been cleared
    if (!selectedNoteId || isExternalId(selectedNoteId)) return;
    const stillVisible = filteredNotes.some((n) => n.id === selectedNoteId);
    if (!stillVisible) {
      setSelectedNoteId(null);
    }
  }, [isSearchActive, filteredNotes, selectedNoteId]);

  const selectedNote = useMemo(() => {
    if (!selectedNoteId) return null;
    const foundInFiltered = filteredNotes.find((n) => n.id === selectedNoteId);
    if (foundInFiltered) return foundInFiltered;
    const foundInNotes = notes.find((n) => n.id === selectedNoteId);
    if (foundInNotes) return foundInNotes;
    const foundInSearch = scopedSearchResults.find((r) => r.noteId === selectedNoteId);
    if (foundInSearch) {
      return {
        id: foundInSearch.noteId,
        title: foundInSearch.title,
        content: foundInSearch.snippet,
        notebook_id: foundInSearch.notebookId ?? null,
        format: "txt" as const,
        is_favorite: foundInSearch.favorite ? 1 : 0,
        is_deleted: 0,
        created_at: "",
        modified_at: foundInSearch.modifiedAt || "",
      };
    }
    return null;
  }, [filteredNotes, notes, selectedNoteId, scopedSearchResults]);

  const selectedNoteNotebookName = useMemo(() => {
    if (!selectedNote || !selectedNote.notebook_id) return "Unfiled";
    const nb = notebooks.find((n) => n.id === selectedNote.notebook_id);
    return nb ? nb.name : "Unfiled";
  }, [selectedNote, notebooks]);

  const selectedNoteNotebookPath = useMemo(() => {
    return computeNotebookPath(selectedNote?.notebook_id, notebooks);
  }, [selectedNote?.notebook_id, notebooks]);

  const editorNotebookBreadcrumb = useMemo(() => {
    const nbId = selectedNote?.notebook_id ?? null;
    if (!nbId) return [];
    const ids = collectAncestorNotebookIds(nbId, notebooks);
    return ids
      .map((id) => {
        const nb = notebooks.find((n) => n.id === id);
        return nb ? { id: nb.id, name: nb.name } : null;
      })
      .filter((item): item is { id: string; name: string } => item !== null);
  }, [selectedNote?.notebook_id, notebooks]);

  const handleExplorerSelectNote = useCallback(
    async (noteId: string, isTrash: boolean) => {
      if (editorSaveRef.current) {
        try {
          await editorSaveRef.current();
        } catch (err) {
          logger.error("AutoFlushOnSelectNote", err);
        }
      }
      setActiveNavId(isTrash ? "trash" : "all-notes");
      if (isTrash) selectTrash();
      setSelectedNoteId(noteId);
    },
    [selectTrash],
  );

  const handleExplorerRenameCommit = useCallback(
    async (kind: "note" | "notebook", id: string, nextName: string) => {
      try {
        if (kind === "notebook") {
          const nb = notebooks.find((n) => n.id === id);
          if (nb) await handleRenameNotebook(nb.id, nextName);
        } else {
          const updated = await storageService.notes.update(id, { title: nextName });
          explorer.upsertNote(noteToTreeItem(updated));
          setNotes((prev) => prev.map((n) => (n.id === id ? updated : n)));
          if (selectedNoteId === id) setNoteRefreshKey((k) => k + 1);
        }
      } catch (err) {
        logger.error("ExplorerInlineRenameFailed", err, { kind, id });
      }
    },
    [notebooks, handleRenameNotebook, explorer, selectedNoteId],
  );

  const handleExplorerDuplicateNote = useCallback(
    async (note: TreeNoteItem) => {
      if (inFlightMutationsRef.current.has(note.id)) return;
      inFlightMutationsRef.current.add(note.id);
      try {
        await editorSaveRef.current?.();
        const dup = await storageService.notes.duplicate(note.id);
        explorer.upsertNote(noteToTreeItem(dup));
        explorer.revealNote(dup.notebook_id ?? null);
        setNotes((prev) => [dup, ...prev]);
        setNewNoteId(dup.id);
        setSelectedNoteId(dup.id);
        await refreshNoteCounts();
      } catch (err) {
        logger.error("DuplicateNoteFailed", err, { noteId: note.id });
      } finally {
        inFlightMutationsRef.current.delete(note.id);
      }
    },
    [explorer, refreshNoteCounts],
  );

  const handleExplorerCopyInternalLink = useCallback(async (note: TreeNoteItem) => {
    const safeLabel = (note.title.trim() || "Untitled Note").replace(/\]/g, "\\]");
    const token = `[${safeLabel}](notepad://note/${note.id})`;
    try {
      await navigator.clipboard.writeText(token);
      setRestoreFeedback({ type: "success", message: "Copied internal note link." });
    } catch {
      setRestoreFeedback({ type: "info", message: token });
    }
  }, []);

  const handleExplorerToggleFavorite = useCallback(
    async (note: TreeNoteItem) => {
      if (inFlightMutationsRef.current.has(note.id)) return;
      inFlightMutationsRef.current.add(note.id);
      try {
        const updated = await storageService.notes.setFavorite(note.id, !note.isFavorite);
        explorer.upsertNote(noteToTreeItem(updated));
        setNotes((prev) => prev.map((n) => (n.id === updated.id ? updated : n)));
        refreshNoteCounts();
      } catch (err) {
        logger.error("ExplorerToggleFavoriteFailed", err, { noteId: note.id });
      } finally {
        inFlightMutationsRef.current.delete(note.id);
      }
    },
    [explorer, refreshNoteCounts],
  );

  const handleExplorerTogglePin = useCallback(
    async (note: TreeNoteItem) => {
      if (inFlightMutationsRef.current.has(note.id)) return;
      inFlightMutationsRef.current.add(note.id);
      try {
        const updated = await storageService.notes.setPinned(note.id, !note.isPinned);
        explorer.upsertNote(noteToTreeItem(updated));
        setNotes((prev) => prev.map((n) => (n.id === updated.id ? updated : n)));
        if (selectedNoteId === updated.id) setNoteRefreshKey((k) => k + 1);
      } catch (err) {
        logger.error("ExplorerTogglePinFailed", err, { noteId: note.id });
      } finally {
        inFlightMutationsRef.current.delete(note.id);
      }
    },
    [explorer, selectedNoteId],
  );

  const handleExplorerToggleHidden = useCallback(
    async (note: TreeNoteItem) => {
      if (inFlightMutationsRef.current.has(note.id)) return;
      inFlightMutationsRef.current.add(note.id);
      try {
        const updated = await storageService.notes.setHidden(note.id, !note.isHidden);
        explorer.upsertNote(noteToTreeItem(updated));
        if (updated.is_hidden && !display.showHiddenNotes) {
          setNotes((prev) => prev.filter((n) => n.id !== updated.id));
          recents.remove(updated.id);
          if (selectedNoteId === updated.id) setSelectedNoteId(null);
        } else {
          setNotes((prev) => prev.map((n) => (n.id === updated.id ? updated : n)));
        }
        refreshNoteCounts();
      } catch (err) {
        logger.error("ExplorerToggleHiddenFailed", err, { noteId: note.id });
      } finally {
        inFlightMutationsRef.current.delete(note.id);
      }
    },
    [explorer, display.showHiddenNotes, recents, selectedNoteId, refreshNoteCounts],
  );

  const explorerMenuActions = useMemo<ExplorerMenuActions>(
    () => ({
      onNewNote: (nbId) => {
        void handleNewNoteAction(nbId ?? undefined);
      },
      onNewNotebook: (parentId) => handleOpenCreateNotebook(parentId),
      onImportNotes: () => void handleOpenImport(),
      onOpenExportPage: () =>
        setExportPageState({ isOpen: true, initialScope: { type: "none" } }),
      onExportAllNotes: () =>
        setExportPageState({ isOpen: true, initialScope: { type: "all_notes" } }),
      onExportUnfiledNotes: () =>
        setExportPageState({ isOpen: true, initialScope: { type: "unfiled" } }),
      onExportNotebook: handleOpenExportNotebook,
      onExportNote: (noteId) =>
        setExportPageState({
          isOpen: true,
          initialScope: { type: "single_note", note_id: noteId },
        }),
      onExpandAllNotebooks: () => expandAll(notebooks.map((n) => n.id)),
      onCollapseAllNotebooks: collapseAll,
      onToggleSection: explorer.toggleSection,
      onRefreshBucket: (sectionId: ExplorerSectionId) => {
        if (sectionId === "all-notes" || sectionId === "unfiled" || sectionId === "favorites" || sectionId === "trash") {
          explorer.invalidateBucket(sectionBucketKey(sectionId));
        }
      },
      onNewTag: () => setCreateTagModal({ isOpen: true }),
      onManageTags: () => setIsManageTagsOpen(true),
      onRenameTag: setRenamingTag,
      onDeleteTag: setDeletingTag,
      onEmptyTrash: handleOpenEmptyTrash,
      onMoveNotebook: setMovingNotebook,
      onRenameNotebook: setRenamingNotebook,
      onDeleteNotebook: setDeletingNotebook,
      onOpenNote: (noteId, isTrash) => void handleExplorerSelectNote(noteId, isTrash),
      onRenameNote: () => {
        // Handled inline inside ExplorerSidebar
      },
      onMoveNote: (note) => {
        void storageService.notes.get(note.id).then((full) => {
          if (full) setMovingNote(full);
        });
      },
      onToggleFavorite: (note) => void handleExplorerToggleFavorite(note),
      onTogglePin: (note) => void handleExplorerTogglePin(note),
      onToggleHidden: (note) => void handleExplorerToggleHidden(note),
      onDuplicateNote: (note) => void handleExplorerDuplicateNote(note),
      onCopyInternalLink: (note) => void handleExplorerCopyInternalLink(note),
      onTrashNote: (note) => requestDeleteNote(note.id),
      onRestoreNote: (note) => requestRestoreNote(note.id),
      onPermanentlyDeleteNote: (note) => handlePermanentlyDeleteNote(note.id),
    }),
    [
      handleNewNoteAction,
      handleOpenCreateNotebook,
      handleOpenImport,
      handleOpenExportNotebook,
      expandAll,
      collapseAll,
      notebooks,
      explorer,
      handleOpenEmptyTrash,
      handleExplorerSelectNote,
      handleExplorerToggleFavorite,
      handleExplorerTogglePin,
      handleExplorerToggleHidden,
      handleExplorerDuplicateNote,
      handleExplorerCopyInternalLink,
      requestDeleteNote,
      requestRestoreNote,
      handlePermanentlyDeleteNote,
    ],
  );

  const handleUnlockSuccess = useCallback(async () => {
    setIsAppLocked(false);
    setIsEncryptionEnabled(true);
    setIsInterruptedMigration(false);
    await loadNotes();
    await refreshNoteCounts();
    await loadNotebooks();
    await loadTags();
  }, [loadNotes, refreshNoteCounts, loadNotebooks, loadTags]);

  const handleRollbackSuccess = useCallback(async () => {
    setIsAppLocked(false);
    setIsEncryptionEnabled(false);
    setIsInterruptedMigration(false);
    await loadNotes();
    await refreshNoteCounts();
    await loadNotebooks();
    await loadTags();
  }, [loadNotes, refreshNoteCounts, loadNotebooks, loadTags]);

  if (isAppLocked) {
    return (
      <div className="app-locked-wrapper" data-theme={theme}>
        {isInterruptedMigration ? (
          <UnlockScreen
            onUnlockSuccess={handleUnlockSuccess}
            isInterrupted={isInterruptedMigration}
            onRollbackSuccess={handleRollbackSuccess}
          />
        ) : (
          <UnlockScreen onUnlockSuccess={handleUnlockSuccess} />
        )}
      </div>
    );
  }

  return (
    <>
      <MainLayout
        isSidebarPinned={sidebarPin.isPinned}
        onToggleSidebarPin={sidebarPin.toggle}
        sidebarWidth={sidebarWidth.width}
        onSidebarWidthChange={sidebarWidth.setWidth}
        onResetSidebarWidth={sidebarWidth.resetWidth}
        topBar={
          <TopBar
            searchInputRef={searchInputRef}
            searchQuery={searchQuery}
            isSearching={searchState.status === "searching"}
            onSearchChange={setSearchQuery}
            onSearchSubmit={() => searchNow()}
            onSearchClear={clearSearch}
            onSearchFocus={handleFlushPendingSave}
            theme={theme}
            onThemeToggle={toggleTheme}
            onNewNoteClick={handleNewNoteAction}
            onSettingsClick={() => setIsSettingsOpen(true)}
            canGoBack={navigationHistory.canGoBack}
            canGoForward={navigationHistory.canGoForward}
            onNavigateBack={handleNavigateBack}
            onNavigateForward={handleNavigateForward}
            isEncryptionEnabled={isEncryptionEnabled}
            onLockClick={handleLockApp}
            recentNotes={visibleRecentNotes}
            onOpenRecent={handleOpenRecent}
            onRemoveRecent={recents.remove}
            onClearRecent={recents.clear}
          />
        }
        sidebar={
          <ExplorerSidebar
            notebooks={notebooks}
            tags={tags}
            expandedSections={explorer.expandedSections}
            expandedNotebookIds={expandedNotebookIds}
            expandedTagIds={explorer.expandedTagIds}
            cache={explorer.cache}
            sort={explorer.sort}
            noteCounts={noteCounts}
            tagCounts={tagCounts}
            selectedNoteId={selectedNoteId}
            externalDocuments={externalDocs}
            selectedExternalId={selectedExternalId}
            onSelectExternal={handleSelectExternal}
            onTogglePinExternal={handleTogglePinExternal}
            onCloseExternal={(id) => {
              const doc = externalDocs.find((d) => d.id === id);
              setNoteActionConfirm({ action: "removeExternal", id, title: doc?.fileName ?? "" });
            }}
            isSearchActive={isSearchActive}
            searchQuery={searchQuery}
            searchResults={displayedNoteListItems}
            searchStatus={displayedStatus}
            searchResultCountLabel={formatResultCount(scopedSearchResults.length)}
            searchErrorMessage={
              searchState.status === "error" ? searchState.message : errorMessage
            }
            onClearSearch={clearSearch}
            onRetrySearch={() => searchNow()}
            onSelectSearchResult={(noteId) => void handleExplorerSelectNote(noteId, false)}
            onToggleSort={explorer.toggleSort}
            onToggleSection={explorer.toggleSection}
            onToggleNotebook={toggleExpandNotebook}
            onAutoExpandNotebook={expandNotebook}
            onToggleTag={explorer.toggleTagExpanded}
            onSelectNote={(noteId, isTrash) => void handleExplorerSelectNote(noteId, isTrash)}
            onLoadMore={explorer.loadMore}
            onRetryBucket={(key) => explorer.ensureBucketLoaded(key, true)}
            onCommitRename={(kind, id, nextName) => void handleExplorerRenameCommit(kind, id, nextName)}
            onDropNote={handleMoveNote}
            menuActions={explorerMenuActions}
          />
        }
        editor={
          <NoteEditor
            key={`${selectedNoteId || "empty"}-${noteRefreshKey}`}
            noteId={selectedNoteId}
            startInEditMode={selectedNoteId !== null && selectedNoteId === newNoteId}
            showMinimap={display.showMinimap}
            showHiddenNotes={display.showHiddenNotes}
            onSaveNote={handleSaveNote}
            onRegisterSave={handleRegisterSave}
            onActivateLink={handleActivateInternalLink}
            isTrash={activeNavId === "trash" && !selectedExternalId}
            onCloseNote={handleCloseNote}
            onPinChanged={() => void loadNotes()}
            externalPinned={externalDocs.find((d) => d.id === selectedExternalId)?.pinned ?? false}
            onTogglePinExternal={
              selectedExternalId ? () => void handleTogglePinExternal(selectedExternalId) : undefined
            }
            externalPath={externalDocs.find((d) => d.id === selectedExternalId)?.path ?? null}
            onDeleteNote={activeNavId === "trash" ? undefined : requestDeleteNote}
            onRestoreNote={requestRestoreNote}
            onPermanentlyDeleteNote={handlePermanentlyDeleteNote}
            onExportNote={(id) =>
              setExportPageState({
                isOpen: true,
                initialScope: { type: "single_note", note_id: id },
              })
            }
            notebookName={selectedNoteNotebookName}
            notebookPath={selectedNoteNotebookPath}
            notebookBreadcrumb={editorNotebookBreadcrumb}
            onBreadcrumbSelect={(nbId) => {
              explorer.revealNote(nbId);
            }}
            onMoveNote={setMovingNote}
            noteTags={noteTags}
            availableTags={tags}
            onAddTag={async (tagId) => {
              await addTagToSelectedNote(tagId);
              refreshNoteCounts();
            }}
            onRemoveTag={async (tagId) => {
              await removeTagFromSelectedNote(tagId);
              refreshNoteCounts();
              if (activeNavId === "tags" && selectedTagId === tagId) {
                loadNotes();
              }
            }}
            onCreateTag={createTag}
            onNoteUpdated={(updated) => {
              if (isExternalId(updated.id)) return;
              explorer.upsertNote(noteToTreeItem(updated));
              setNotes((prev) => {
                const exists = prev.some((n) => n.id === updated.id);
                if (exists) {
                  return prev.map((n) => (n.id === updated.id ? updated : n));
                }
                return [updated, ...prev];
              });
            }}
            onHiddenChanged={(updated) => {
              explorer.upsertNote(noteToTreeItem(updated));
              if (updated.is_hidden && !display.showHiddenNotes) {
                setNotes((prev) => prev.filter((note) => note.id !== updated.id));
                recents.remove(updated.id);
                if (selectedNoteId === updated.id) setSelectedNoteId(null);
              } else {
                void loadNotes();
              }
              void refreshNoteCounts();
            }}
          />
        }
      />

      <SettingsModal
        isOpen={isSettingsOpen}
        onClose={() => setIsSettingsOpen(false)}
        currentTheme={theme}
        onSelectTheme={setTheme}
        zoomPercent={display.zoomPercent}
        onZoomIn={display.zoomIn}
        onZoomOut={display.zoomOut}
        onZoomReset={display.resetZoom}
        editorFontSize={display.editorFontSize}
        onEditorFontSizeChange={display.setEditorFontSize}
        onEditorFontSizeReset={display.resetEditorFontSize}
        showMinimap={display.showMinimap}
        onShowMinimapChange={display.setShowMinimap}
        showHiddenNotes={display.showHiddenNotes}
        onShowHiddenNotesChange={display.setShowHiddenNotes}
        onCreateBackup={() => {
          setIsSettingsOpen(false);
          setIsCreateBackupOpen(true);
        }}
        onViewBackups={() => {
          setIsSettingsOpen(false);
          setIsBackupListOpen(true);
        }}
        onLock={handleLockApp}
        onFlushPendingSave={handleFlushPendingSave}
        onEncryptionStatusChange={setIsEncryptionEnabled}
        autoLockSettings={autoLockSettings}
        onUpdateAutoLockSettings={handleUpdateAutoLockSettings}
      />

      <CreateNotebookDialog
        isOpen={createModalState.isOpen}
        parentId={createModalState.parentId}
        parentName={createModalState.parentName}
        onClose={() =>
          setCreateModalState((prev) => ({ ...prev, isOpen: false }))
        }
        onCreate={handleCreateNotebook}
      />

      <RenameNotebookDialog
        isOpen={renamingNotebook !== null}
        notebook={renamingNotebook}
        onClose={() => setRenamingNotebook(null)}
        onRename={handleRenameNotebook}
      />

      <DeleteNotebookDialog
        isOpen={deletingNotebook !== null}
        notebook={deletingNotebook}
        hasChildren={deletingNotebookHasChildren}
        onClose={() => setDeletingNotebook(null)}
        onDelete={handleDeleteNotebook}
      />

      <MoveNotebookDialog
        isOpen={movingNotebook !== null}
        notebook={movingNotebook}
        notebooks={notebooks}
        onClose={() => setMovingNotebook(null)}
        onMove={handleMoveNotebook}
      />

      <MoveNoteDialog
        isOpen={movingNote !== null}
        note={movingNote}
        notebooks={notebooks}
        onClose={() => setMovingNote(null)}
        onMove={handleMoveNote}
      />

      <CreateTagDialog
        isOpen={createTagModal.isOpen}
        initialName={createTagModal.initialName}
        onClose={() => setCreateTagModal({ isOpen: false })}
        onCreate={handleCreateTag}
      />

      <RenameTagDialog
        isOpen={renamingTag !== null}
        tag={renamingTag}
        onClose={() => setRenamingTag(null)}
        onRename={handleRenameTag}
      />

      <DeleteTagDialog
        isOpen={deletingTag !== null}
        tag={deletingTag}
        onClose={() => setDeletingTag(null)}
        onDelete={handleDeleteTag}
      />

      <ManageTagsDialog
        isOpen={isManageTagsOpen}
        tags={tags}
        tagCounts={tagCounts}
        onClose={() => setIsManageTagsOpen(false)}
        onCreateTag={handleCreateTag}
        onRenameTag={handleRenameTag}
        onDeleteTag={(tag) => {
          setDeletingTag(tag);
        }}
      />

      <ConfirmNoteActionDialog
        target={noteActionConfirm}
        onClose={() => setNoteActionConfirm(null)}
        onConfirm={handleConfirmNoteAction}
      />

      <PermanentDeleteDialog
        isOpen={permanentDeleteTarget !== null}
        note={permanentDeleteTarget}
        onClose={() => setPermanentDeleteTarget(null)}
        onConfirm={handleConfirmPermanentDelete}
      />

      <EmptyTrashDialog
        isOpen={isEmptyTrashOpen}
        noteCount={notes.length}
        onClose={() => setIsEmptyTrashOpen(false)}
        onConfirm={handleConfirmEmptyTrash}
      />

      <BrokenLinkDialog
        target={linkNavigationTarget}
        onClose={handleCloseLinkNavigationDialog}
        onViewInTrash={handleConfirmViewInTrash}
        onRestore={handleRestoreAndOpenTargetNote}
        onRepairLink={handleInitiateRepairBrokenLink}
        onRemoveLink={handleRemoveBrokenLink}
      />

      {repairingBrokenTargetId && (
        <NotePickerModal
          isOpen={true}
          onClose={() => setRepairingBrokenTargetId(null)}
          onSelectNote={handleConfirmRepairReplacement}
          currentNoteId={selectedNoteId}
          includeHidden={display.showHiddenNotes}
        />
      )}

      {isResolvingLinkTarget && (
        <div
          className="link-resolving-indicator"
          role="status"
          aria-live="polite"
          data-testid="link-resolving-indicator"
          style={{
            position: "fixed",
            bottom: "20px",
            left: "50%",
            transform: "translateX(-50%)",
            backgroundColor: "var(--color-bg-surface)",
            color: "var(--color-text-primary)",
            padding: "8px 16px",
            borderRadius: "var(--radius-md)",
            border: "1px solid var(--color-border-subtle)",
            boxShadow: "0 4px 12px rgba(0, 0, 0, 0.15)",
            fontSize: "13px",
            zIndex: 9999,
            display: "flex",
            alignItems: "center",
            gap: "8px",
          }}
        >
          <span className="backlinks-spinner" style={{ width: 12, height: 12 }} />
          <span>Opening linked note...</span>
        </div>
      )}

      {restoreFeedback && (
        <div
          className={`restore-feedback-toast restore-feedback-toast--${restoreFeedback.type}`}
          role="status"
          aria-live="polite"
        >
          <span className="restore-feedback-icon" aria-hidden="true">
            {restoreFeedback.type === "success" ? "✓" : restoreFeedback.type === "info" ? "ℹ" : "⚠"}
          </span>
          <span className="restore-feedback-message">{restoreFeedback.message}</span>
          <button
            type="button"
            className="restore-feedback-close"
            onClick={() => setRestoreFeedback(null)}
            aria-label="Dismiss notification"
          >
            ✕
          </button>
        </div>
      )}

      {trashFeedback && (
        <div
          className={`trash-feedback-toast trash-feedback-toast--${trashFeedback.type}`}
          role="status"
          aria-live="polite"
        >
          <span className="trash-feedback-icon" aria-hidden="true">
            {trashFeedback.type === "success"
              ? "✓"
              : trashFeedback.type === "warning"
              ? "⚠"
              : "✕"}
          </span>
          <span className="trash-feedback-message">{trashFeedback.message}</span>
          {trashFeedback.cleanupNoteIds?.length ? (
            <button
              type="button"
              className="trash-feedback-retry"
              onClick={handleRetryAttachmentCleanup}
            >
              Retry cleanup
            </button>
          ) : null}
          <button
            type="button"
            className="trash-feedback-close"
            onClick={() => setTrashFeedback(null)}
            aria-label="Dismiss notification"
          >
            ✕
          </button>
        </div>
      )}

      {backupAlert && (
        <div
          className={`backup-alert-toast backup-alert-toast--${backupAlert.type}`}
          role="alert"
          aria-live="polite"
          data-testid="backup-alert-toast"
        >
          <span className="backup-alert-icon" aria-hidden="true">
            {backupAlert.type === "error" || backupAlert.type === "critical"
              ? "✕"
              : backupAlert.type === "warning"
              ? "⚠"
              : "ℹ"}
          </span>
          <div className="backup-alert-content">
            {backupAlert.title && <strong className="backup-alert-title">{backupAlert.title}: </strong>}
            <span className="backup-alert-message">{backupAlert.message}</span>
          </div>
          <button
            type="button"
            className="backup-alert-close"
            onClick={dismissBackupAlert}
            aria-label="Dismiss notification"
          >
            ✕
          </button>
        </div>
      )}
      {exportPageState?.isOpen && (
        <ExportPage
          isOpen={exportPageState.isOpen}
          onClose={() => setExportPageState(null)}
          notebooks={notebooks}
          initialScope={exportPageState.initialScope}
          includeHidden={display.showHiddenNotes}
          onFlushSave={handleFlushPendingSave}
          onSuccess={(summary) => {
            setRestoreFeedback({
              type: "success",
              message: `Successfully exported ${summary.exportedCount} note${summary.exportedCount === 1 ? "" : "s"}.`,
            });
          }}
        />
      )}
      {importModalState.isOpen && (
        <ImportPreviewModal
          isOpen={importModalState.isOpen}
          onClose={() =>
            setImportModalState({ isOpen: false, preview: null, isLoading: false })
          }
          preview={importModalState.preview}
          isLoading={importModalState.isLoading}
          onConfirmImport={handleConfirmImport}
          notebooks={notebooks}
          defaultNotebookId={selectedNotebookId}
        />
      )}
      {isCreateBackupOpen && (
        <CreateBackupModal
          isOpen={isCreateBackupOpen}
          onClose={() => setIsCreateBackupOpen(false)}
          onFlushSave={handleFlushPendingSave}
          onSuccess={(backupRes) => {
            setRestoreFeedback({
              type: "success",
              message: `Backup created and verified (${backupRes.noteCount} notes, ${backupRes.attachmentCount} attachments).`,
            });
          }}
        />
      )}
      {isBackupListOpen && (
        <BackupListModal
          isOpen={isBackupListOpen}
          onClose={() => setIsBackupListOpen(false)}
          onCreateNewBackup={() => {
            setIsBackupListOpen(false);
            setIsCreateBackupOpen(true);
          }}
          onSelectForRestore={(backup) => {
            setIsBackupListOpen(false);
            setRestorePreviewCandidate(backup.filePath);
          }}
        />
      )}
      {restorePreviewCandidate && (
        <RestorePreviewModal
          isOpen={Boolean(restorePreviewCandidate)}
          backupFilePath={restorePreviewCandidate}
          onClose={() => !isRestoringBackup && setRestorePreviewCandidate(null)}
          isRestoring={isRestoringBackup}
          restoreProgress={restoreProgress}
          onCancelRestore={handleCancelRestore}
          isCancelling={isCancellingRestore}
          onConfirmRestore={async (preview) => {
            logger.info(`Restore preview confirmed for ${preview.filePath}`);
            const opId =
              typeof crypto !== "undefined" && crypto.randomUUID
                ? crypto.randomUUID()
                : `restore-${Date.now()}`;
            setRestoreOperationId(opId);
            setIsRestoringBackup(true);
            setIsCancellingRestore(false);
            setRestoreProgress({
              stage: "starting",
              message: "Initiating controlled restore...",
              percentage: 5,
              cancellable: true,
              operationId: opId,
            });

            // Task 20: Pre-emptively disable in-flight saves from the old state
            // to ensure pending writes from the pre-restore database cannot overwrite restored data
            editorSaveRef.current = null;

            try {
              const result = await backupStorage.executeRestore(
                { filePath: preview.filePath, operationId: opId },
                (prog) => {
                  setRestoreProgress(prog);
                }
              );
              logger.info(`Restore successful: ${result.noteCount} notes, ${result.attachmentCount} attachments`);
              setRestorePreviewCandidate(null);
              if (result.warningMessage) {
                setRestoreFeedback({
                  type: "warning",
                  message: `Restore completed with warnings: ${result.warningMessage}`,
                });
              } else {
                setRestoreFeedback({
                  type: "success",
                  message: `Successfully restored backup (${result.noteCount} notes, ${result.notebookCount} notebooks). Pre-restore checkpoint preserved.`,
                });
              }

              // Task 20: Full application state reinitialization
              // 1. Clear stale in-memory editor caches by unmounting/remounting NoteEditor and clearing selection
              setNoteRefreshKey((prev) => prev + 1);
              setSelectedNoteId(null);

              // 2. Clear any active search query and cancel pending debounce
              cancelPendingDebounce();
              clearSearch();

              // 3. Reset navigation to all-notes view
              setActiveNavId("all-notes");
              selectAllNotes();

              // Phase 12, Task 19: Resynchronize runtime encryption status after restore
              let isEncryptedAndLocked = false;
              try {
                const encStatus = await storageService.crypto.getEncryptionStatus();
                setIsEncryptionEnabled(encStatus.enabled);
                setIsInterruptedMigration(Boolean(encStatus.is_interrupted));
                if ((encStatus.enabled && encStatus.is_locked) || encStatus.is_interrupted) {
                  setIsAppLocked(true);
                  setNotes([]);
                  setSelectedNoteId(null);
                  isEncryptedAndLocked = true;
                } else {
                  setIsAppLocked(false);
                }
              } catch (encErr) {
                logger.warn("Could not retrieve encryption status after restore:", { error: String(encErr) });
              }

              // 4. Reload domain data if app is not locked
              if (!isEncryptedAndLocked) {
                await Promise.all([
                  loadNotes("all-notes", null, null),
                  loadNotebooks(),
                  loadTags(),
                  refreshNoteCounts(),
                ]);
              }

              // 5. Refresh application settings (e.g. theme) from restored database
              try {
                const sqliteTheme = await storageService.settings.get("theme");
                if (sqliteTheme === "light" || sqliteTheme === "dark" || sqliteTheme === "system") {
                  setTheme(sqliteTheme);
                }
              } catch (e) {
                logger.error("Failed to refresh theme after restore", e);
              }
            } catch (err: unknown) {
              const msg = err instanceof Error ? err.message : String(err);
              logger.error(`Restore failed: ${msg}`);
              setRestorePreviewCandidate(null);

              const isCancelled = msg.toLowerCase().includes("cancel");
              setRestoreFeedback({
                type: isCancelled ? "info" : "error",
                message: isCancelled
                  ? "Restore operation was cancelled before activation. Your live data remains untouched."
                  : `Restore failed: ${msg}. Previous data was safely preserved.`,
              });

              // Reinitialize state against rolled-back pre-restore data
              editorSaveRef.current = null;
              setNoteRefreshKey((prev) => prev + 1);
              setSelectedNoteId(null);
              cancelPendingDebounce();
              clearSearch();
              setActiveNavId("all-notes");
              selectAllNotes();

              let rollbackLocked = false;
              try {
                const encStatus = await storageService.crypto.getEncryptionStatus();
                setIsEncryptionEnabled(encStatus.enabled);
                setIsInterruptedMigration(Boolean(encStatus.is_interrupted));
                if ((encStatus.enabled && encStatus.is_locked) || encStatus.is_interrupted) {
                  setIsAppLocked(true);
                  setNotes([]);
                  setSelectedNoteId(null);
                  rollbackLocked = true;
                } else {
                  setIsAppLocked(false);
                }
              } catch {
                // Ignore
              }

              if (!rollbackLocked) {
                await Promise.all([
                  loadNotes("all-notes", null, null),
                  loadNotebooks(),
                  loadTags(),
                  refreshNoteCounts(),
                ]);
              }
            } finally {
              setIsRestoringBackup(false);
              setIsCancellingRestore(false);
              setRestoreProgress(null);
              setRestoreOperationId(null);
            }
          }}
        />
      )}
    </>
  );
}

export default App;
