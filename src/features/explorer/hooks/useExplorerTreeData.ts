import { useCallback, useEffect, useRef, useState } from "react";
import { storageService } from "../../../services/storage";
import type { ListTreeNotesOptions, TreeNoteItem, TreeSortOrder } from "../../../services/storage/types";
import {
  DEFAULT_EXPANDED_SECTIONS,
  EXPLORER_PAGE_SIZE,
  type ExplorerBucketCache,
  type ExplorerNotebookRef,
  type ExplorerSectionId,
} from "../types";
import {
  collectAncestorNotebookIds,
  emptyBucket,
  mergeBucketPage,
  notebookBucketKey,
  removeNoteFromCache,
  sectionBucketKey,
  tagBucketKey,
  upsertNoteInCache,
} from "../utils/explorerCache";

const SORT_CACHE_KEY = "personal_notepad_explorer_sort";
const SECTIONS_CACHE_KEY = "personal_notepad_explorer_sections";

function readInitialSort(): TreeSortOrder {
  try {
    const raw = localStorage.getItem(SORT_CACHE_KEY);
    return raw === "title" ? "title" : "modified";
  } catch {
    return "modified";
  }
}

function readInitialExpandedSections(): Set<ExplorerSectionId> {
  try {
    const raw = localStorage.getItem(SECTIONS_CACHE_KEY);
    if (!raw) return new Set(DEFAULT_EXPANDED_SECTIONS);
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed)) {
      const allowed = new Set<ExplorerSectionId>([
        "all-notes",
        "unfiled",
        "favorites",
        "notebooks",
        "tags",
        "trash",
      ]);
      return new Set(parsed.filter((s): s is ExplorerSectionId => allowed.has(s)));
    }
  } catch {
    // Ignore storage read errors
  }
  return new Set(DEFAULT_EXPANDED_SECTIONS);
}

function bucketKeyToQueryOptions(
  bucketKey: string,
  includeHidden: boolean,
  sort: TreeSortOrder,
  limit: number,
  offset: number,
): ListTreeNotesOptions | null {
  if (bucketKey === sectionBucketKey("all-notes")) {
    return { includeHidden, sort, limit, offset };
  }
  if (bucketKey === sectionBucketKey("unfiled")) {
    return { unfiledOnly: true, includeHidden, sort, limit, offset };
  }
  if (bucketKey === sectionBucketKey("favorites")) {
    return { favoritesOnly: true, includeHidden, sort, limit, offset };
  }
  if (bucketKey === sectionBucketKey("trash")) {
    return { trashedOnly: true, includeHidden, sort, limit, offset };
  }
  if (bucketKey.startsWith("notebook:")) {
    return {
      notebookId: bucketKey.slice("notebook:".length),
      includeHidden,
      sort,
      limit,
      offset,
    };
  }
  if (bucketKey.startsWith("tag:")) {
    return {
      tagId: bucketKey.slice("tag:".length),
      includeHidden,
      sort,
      limit,
      offset,
    };
  }
  return null;
}

export interface UseExplorerTreeDataOptions {
  enabled: boolean;
  includeHidden: boolean;
  expandedNotebookIds: Set<string>;
  notebooks: ReadonlyArray<ExplorerNotebookRef>;
  onExpandNotebooks?: (notebookIds: string[]) => void;
}

/**
 * Lazy per-folder / per-section Explorer data store backed exclusively by the
 * zero-decryption `list_tree_note_items` query. Closed folders and sections
 * trigger zero database reads.
 */
export function useExplorerTreeData({
  enabled,
  includeHidden,
  expandedNotebookIds,
  notebooks,
  onExpandNotebooks,
}: UseExplorerTreeDataOptions) {
  const [sort, setSortState] = useState<TreeSortOrder>(readInitialSort);
  const [expandedSections, setExpandedSections] = useState<Set<ExplorerSectionId>>(
    readInitialExpandedSections,
  );
  const [expandedTagIds, setExpandedTagIds] = useState<Set<string>>(() => new Set());
  const [cache, setCache] = useState<ExplorerBucketCache>({});
  const generationRef = useRef(0);
  const cacheRef = useRef(cache);
  cacheRef.current = cache;

  // Reset cache cleanly when lock state, hidden-notes visibility, or sort order changes.
  useEffect(() => {
    generationRef.current += 1;
    setCache({});
  }, [enabled, includeHidden, sort]);

  const fetchBucket = useCallback(
    async (bucketKey: string, mode: "replace" | "append") => {
      if (!enabled) return;
      const current = cacheRef.current[bucketKey] ?? emptyBucket();
      const offset = mode === "append" ? current.items.length : 0;
      const queryOptions = bucketKeyToQueryOptions(
        bucketKey,
        includeHidden,
        sort,
        EXPLORER_PAGE_SIZE,
        offset,
      );
      if (!queryOptions) return;

      const gen = generationRef.current;
      const isTrash = bucketKey === sectionBucketKey("trash");

      setCache((prev) => ({
        ...prev,
        [bucketKey]: {
          ...(prev[bucketKey] ?? emptyBucket()),
          status: "loading",
          error: null,
        },
      }));

      try {
        const fetched = await storageService.notes.listTreeItems(queryOptions);
        if (generationRef.current !== gen) return;
        setCache((prev) => {
          const existing = prev[bucketKey] ?? emptyBucket();
          const items =
            mode === "append"
              ? mergeBucketPage(existing.items, fetched, sort, isTrash)
              : fetched;
          return {
            ...prev,
            [bucketKey]: {
              items,
              hasMore: fetched.length >= EXPLORER_PAGE_SIZE,
              status: "idle",
              error: null,
              loaded: true,
            },
          };
        });
      } catch (err) {
        if (generationRef.current !== gen) return;
        const message = err instanceof Error ? err.message : "Unable to load notes.";
        setCache((prev) => ({
          ...prev,
          [bucketKey]: {
            ...(prev[bucketKey] ?? emptyBucket()),
            status: "error",
            error: message,
          },
        }));
      }
    },
    [enabled, includeHidden, sort],
  );

  const ensureBucketLoaded = useCallback(
    (bucketKey: string, force = false) => {
      if (!enabled) return;
      const existing = cacheRef.current[bucketKey];
      if (!force && existing && (existing.loaded || existing.status === "loading")) {
        return;
      }
      void fetchBucket(bucketKey, "replace");
    },
    [enabled, fetchBucket],
  );

  const loadMore = useCallback(
    (bucketKey: string) => {
      const existing = cacheRef.current[bucketKey];
      if (!existing || !existing.hasMore || existing.status === "loading") return;
      void fetchBucket(bucketKey, "append");
    },
    [fetchBucket],
  );

  // Lazily fetch only currently expanded sections, folders, and tags.
  useEffect(() => {
    if (!enabled) return;
    for (const section of expandedSections) {
      if (section === "all-notes" || section === "unfiled" || section === "favorites" || section === "trash") {
        ensureBucketLoaded(sectionBucketKey(section));
      }
    }
  }, [enabled, expandedSections, sort, includeHidden, ensureBucketLoaded]);

  useEffect(() => {
    if (!enabled) return;
    for (const nbId of expandedNotebookIds) {
      ensureBucketLoaded(notebookBucketKey(nbId));
    }
  }, [enabled, expandedNotebookIds, sort, includeHidden, ensureBucketLoaded]);

  useEffect(() => {
    if (!enabled) return;
    for (const tagId of expandedTagIds) {
      ensureBucketLoaded(tagBucketKey(tagId));
    }
  }, [enabled, expandedTagIds, sort, includeHidden, ensureBucketLoaded]);

  const setSort = useCallback((nextSort: TreeSortOrder) => {
    setSortState(nextSort);
    try {
      localStorage.setItem(SORT_CACHE_KEY, nextSort);
    } catch {
      // Ignore cache write errors
    }
  }, []);

  const toggleSort = useCallback(() => {
    setSort(sort === "modified" ? "title" : "modified");
  }, [sort, setSort]);

  const toggleSection = useCallback((section: ExplorerSectionId) => {
    setExpandedSections((prev) => {
      const next = new Set(prev);
      if (next.has(section)) next.delete(section);
      else next.add(section);
      try {
        localStorage.setItem(SECTIONS_CACHE_KEY, JSON.stringify(Array.from(next)));
      } catch {
        // Ignore cache write errors
      }
      return next;
    });
  }, []);

  const ensureSectionExpanded = useCallback((section: ExplorerSectionId) => {
    setExpandedSections((prev) => {
      if (prev.has(section)) return prev;
      const next = new Set(prev);
      next.add(section);
      try {
        localStorage.setItem(SECTIONS_CACHE_KEY, JSON.stringify(Array.from(next)));
      } catch {
        // Ignore cache write errors
      }
      return next;
    });
  }, []);

  const toggleTagExpanded = useCallback((tagId: string) => {
    setExpandedTagIds((prev) => {
      const next = new Set(prev);
      if (next.has(tagId)) next.delete(tagId);
      else next.add(tagId);
      return next;
    });
  }, []);

  const upsertNote = useCallback(
    (note: TreeNoteItem) => {
      setCache((prev) => upsertNoteInCache(prev, note, sort, includeHidden));
    },
    [sort, includeHidden],
  );

  const removeNote = useCallback((noteId: string) => {
    setCache((prev) => removeNoteFromCache(prev, noteId));
  }, []);

  const invalidateBucket = useCallback(
    (bucketKey: string, reloadIfLoaded = true) => {
      const wasLoaded = cacheRef.current[bucketKey]?.loaded ?? false;
      setCache((prev) => {
        if (!(bucketKey in prev)) return prev;
        const next = { ...prev };
        delete next[bucketKey];
        return next;
      });
      if (reloadIfLoaded && wasLoaded && enabled) {
        void fetchBucket(bucketKey, "replace");
      }
    },
    [enabled, fetchBucket],
  );

  const invalidateAll = useCallback(() => {
    generationRef.current += 1;
    setCache({});
  }, []);

  const revealNote = useCallback(
    (notebookId: string | null) => {
      if (notebookId) {
        ensureSectionExpanded("notebooks");
        const ancestors = collectAncestorNotebookIds(notebookId, notebooks);
        if (ancestors.length > 0) {
          onExpandNotebooks?.(ancestors);
        }
        ensureBucketLoaded(notebookBucketKey(notebookId));
      } else {
        ensureSectionExpanded("unfiled");
        ensureBucketLoaded(sectionBucketKey("unfiled"));
      }
    },
    [notebooks, onExpandNotebooks, ensureSectionExpanded, ensureBucketLoaded],
  );

  return {
    sort,
    setSort,
    toggleSort,
    expandedSections,
    toggleSection,
    ensureSectionExpanded,
    expandedTagIds,
    toggleTagExpanded,
    cache,
    ensureBucketLoaded,
    loadMore,
    upsertNote,
    removeNote,
    invalidateBucket,
    invalidateAll,
    revealNote,
  };
}
