import type { TreeNoteItem, TreeSortOrder } from "../../../services/storage/types";
import type {
  ExplorerBucketCache,
  ExplorerBucketState,
  ExplorerNotebookRef,
} from "../types";

export function sectionBucketKey(section: "all-notes" | "unfiled" | "favorites" | "trash"): string {
  return `section:${section}`;
}

export function notebookBucketKey(notebookId: string): string {
  return `notebook:${notebookId}`;
}

export function tagBucketKey(tagId: string): string {
  return `tag:${tagId}`;
}

export function emptyBucket(): ExplorerBucketState {
  return {
    items: [],
    hasMore: false,
    status: "idle",
    error: null,
    loaded: false,
  };
}

/**
 * Deterministic comparator matching `NoteRepository::list_tree_items_with_key`.
 */
export function sortTreeNoteItems(
  items: TreeNoteItem[],
  sort: TreeSortOrder,
  isTrash = false,
): TreeNoteItem[] {
  const next = items.slice();
  next.sort((a, b) => {
    if (!isTrash && a.isPinned !== b.isPinned) {
      return a.isPinned ? -1 : 1;
    }
    if (sort === "title") {
      const cmp = a.title.toLowerCase().localeCompare(b.title.toLowerCase());
      if (cmp !== 0) return cmp;
    } else {
      const aTime = isTrash ? a.deletedAt ?? a.modifiedAt : a.modifiedAt;
      const bTime = isTrash ? b.deletedAt ?? b.modifiedAt : b.modifiedAt;
      if (aTime !== bTime) {
        return aTime > bTime ? -1 : 1;
      }
    }
    return a.id.localeCompare(b.id);
  });
  return next;
}

/**
 * Appends a new page into a bucket while preserving uniqueness by note ID.
 */
export function mergeBucketPage(
  existing: TreeNoteItem[],
  incoming: TreeNoteItem[],
  sort: TreeSortOrder,
  isTrash = false,
): TreeNoteItem[] {
  const seen = new Set<string>();
  const combined: TreeNoteItem[] = [];
  for (const item of existing) {
    if (!seen.has(item.id)) {
      seen.add(item.id);
      combined.push(item);
    }
  }
  for (const item of incoming) {
    if (!seen.has(item.id)) {
      seen.add(item.id);
      combined.push(item);
    }
  }
  return sortTreeNoteItems(combined, sort, isTrash);
}

/**
 * Surgically inserts, updates, or moves a note across already-loaded cache buckets
 * without touching closed/unloaded folders or triggering database re-queries.
 */
export function upsertNoteInCache(
  cache: ExplorerBucketCache,
  note: TreeNoteItem,
  sort: TreeSortOrder,
  includeHidden: boolean,
): ExplorerBucketCache {
  let changed = false;
  const next: ExplorerBucketCache = { ...cache };
  const visible = includeHidden || !note.isHidden;

  for (const [key, bucket] of Object.entries(cache)) {
    if (!bucket.loaded) continue;

    const isTrashBucket = key === sectionBucketKey("trash");
    const isAllNotesBucket = key === sectionBucketKey("all-notes");
    const isUnfiledBucket = key === sectionBucketKey("unfiled");
    const isFavoritesBucket = key === sectionBucketKey("favorites");
    const isNotebookBucket = key.startsWith("notebook:");
    const isTagBucket = key.startsWith("tag:");

    let belongs = false;
    if (isTrashBucket) {
      belongs = note.isDeleted && visible;
    } else if (isAllNotesBucket) {
      belongs = !note.isDeleted && visible;
    } else if (isUnfiledBucket) {
      belongs = !note.isDeleted && visible && note.notebookId === null;
    } else if (isFavoritesBucket) {
      belongs = !note.isDeleted && visible && note.isFavorite;
    } else if (isNotebookBucket) {
      const targetNbId = key.slice("notebook:".length);
      belongs = !note.isDeleted && visible && note.notebookId === targetNbId;
    } else if (isTagBucket) {
      // Tag membership is unknown from TreeNoteItem alone; only update in-place if already present
      // or remove if deleted/hidden.
      const idx = bucket.items.findIndex((i) => i.id === note.id);
      if (idx === -1) continue;
      if (note.isDeleted || !visible) {
        next[key] = { ...bucket, items: bucket.items.filter((i) => i.id !== note.id) };
        changed = true;
      } else {
        const replaced = bucket.items.slice();
        replaced[idx] = note;
        next[key] = { ...bucket, items: sortTreeNoteItems(replaced, sort, false) };
        changed = true;
      }
      continue;
    }

    const existingIdx = bucket.items.findIndex((i) => i.id === note.id);

    if (belongs) {
      const updated = existingIdx === -1
        ? [...bucket.items, note]
        : bucket.items.map((item, idx) => (idx === existingIdx ? note : item));
      next[key] = {
        ...bucket,
        items: sortTreeNoteItems(updated, sort, isTrashBucket),
      };
      changed = true;
    } else if (existingIdx !== -1) {
      next[key] = {
        ...bucket,
        items: bucket.items.filter((i) => i.id !== note.id),
      };
      changed = true;
    }
  }

  return changed ? next : cache;
}

/**
 * Surgically removes a note ID from every loaded cache bucket.
 */
export function removeNoteFromCache(
  cache: ExplorerBucketCache,
  noteId: string,
): ExplorerBucketCache {
  let changed = false;
  const next: ExplorerBucketCache = { ...cache };
  for (const [key, bucket] of Object.entries(cache)) {
    if (!bucket.loaded) continue;
    const filtered = bucket.items.filter((i) => i.id !== noteId);
    if (filtered.length !== bucket.items.length) {
      next[key] = { ...bucket, items: filtered };
      changed = true;
    }
  }
  return changed ? next : cache;
}

/**
 * Returns ancestor notebook IDs from root down to (and including) `notebookId`.
 * Guards safely against malformed cyclic parent links.
 */
export function collectAncestorNotebookIds(
  notebookId: string | null,
  notebooks: ReadonlyArray<ExplorerNotebookRef>,
): string[] {
  if (!notebookId) return [];
  const byId = new Map<string, ExplorerNotebookRef>();
  for (const nb of notebooks) {
    byId.set(nb.id, nb);
  }

  const chain: string[] = [];
  const visited = new Set<string>();
  let currentId: string | null = notebookId;

  while (currentId && !visited.has(currentId)) {
    visited.add(currentId);
    const node = byId.get(currentId);
    if (!node) break;
    chain.unshift(node.id);
    currentId = node.parent_id;
  }

  return chain;
}
