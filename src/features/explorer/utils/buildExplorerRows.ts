import type { Notebook } from "../../notebooks/types";
import type { Tag } from "../../tags/types";
import type { TreeNoteItem } from "../../../services/storage/types";
import type {
  ExplorerBucketCache,
  ExplorerSectionId,
} from "../types";
import {
  notebookBucketKey,
  sectionBucketKey,
  tagBucketKey,
} from "./explorerCache.ts";

export interface ExplorerSectionRow {
  kind: "section";
  key: string;
  sectionId: ExplorerSectionId;
  label: string;
  count?: number;
  depth: 0;
  expanded: boolean;
  isDropTarget?: boolean;
}

export interface ExplorerNotebookRow {
  kind: "notebook";
  key: string;
  notebook: Notebook;
  depth: number;
  expanded: boolean;
  hasChildren: boolean;
  count?: number;
  parentKey: string;
  parentNotebookId: string | null;
}

export interface ExplorerNoteRow {
  kind: "note";
  key: string;
  note: TreeNoteItem;
  depth: number;
  bucketKey: string;
  parentKey: string;
  isTrash: boolean;
}

export interface ExplorerTagRow {
  kind: "tag";
  key: string;
  tag: Tag;
  depth: number;
  expanded: boolean;
  count?: number;
  parentKey: string;
}

export interface ExplorerLoadMoreRow {
  kind: "load-more";
  key: string;
  bucketKey: string;
  depth: number;
  loading: boolean;
  parentKey: string;
}

export interface ExplorerStatusRow {
  kind: "status";
  key: string;
  bucketKey: string;
  depth: number;
  state: "loading" | "error" | "empty";
  message: string;
  parentKey: string;
}

export type ExplorerRow =
  | ExplorerSectionRow
  | ExplorerNotebookRow
  | ExplorerNoteRow
  | ExplorerTagRow
  | ExplorerLoadMoreRow
  | ExplorerStatusRow;

export interface BuildExplorerRowsInput {
  notebooks: ReadonlyArray<Notebook>;
  tags: ReadonlyArray<Tag>;
  expandedSections: ReadonlySet<ExplorerSectionId>;
  expandedNotebookIds: ReadonlySet<string>;
  expandedTagIds: ReadonlySet<string>;
  cache: ExplorerBucketCache;
  noteCounts?: Record<string, number>;
  tagCounts?: Record<string, number>;
}

/**
 * Pure, single-pass flattener converting Explorer sections, hierarchical A–Z notebooks,
 * lazy-loaded note buckets, and tags into a flat row array suitable for O(1) keyboard
 * navigation and fixed-height virtualization (`computeVirtualWindow`).
 */
export function buildExplorerRows(input: BuildExplorerRowsInput): ExplorerRow[] {
  const {
    notebooks,
    tags,
    expandedSections,
    expandedNotebookIds,
    expandedTagIds,
    cache,
    noteCounts,
    tagCounts,
  } = input;

  const rows: ExplorerRow[] = [];

  const appendBucketRows = (
    bucketKey: string,
    depth: number,
    parentKey: string,
    emptyMessage: string,
    isTrash = false,
  ) => {
    const bucket = cache[bucketKey];
    if (!bucket || (!bucket.loaded && bucket.status === "loading")) {
      rows.push({
        kind: "status",
        key: `status:${bucketKey}`,
        bucketKey,
        depth,
        state: "loading",
        message: "Loading…",
        parentKey,
      });
      return;
    }

    if (bucket.status === "error" && bucket.items.length === 0) {
      rows.push({
        kind: "status",
        key: `status:${bucketKey}`,
        bucketKey,
        depth,
        state: "error",
        message: "Failed to load. Click to retry.",
        parentKey,
      });
      return;
    }

    if (bucket.items.length === 0) {
      if (emptyMessage) {
        rows.push({
          kind: "status",
          key: `status:${bucketKey}`,
          bucketKey,
          depth,
          state: "empty",
          message: emptyMessage,
          parentKey,
        });
      }
      return;
    }

    for (const note of bucket.items) {
      rows.push({
        kind: "note",
        key: `note:${bucketKey}:${note.id}`,
        note,
        depth,
        bucketKey,
        parentKey,
        isTrash,
      });
    }

    if (bucket.hasMore) {
      rows.push({
        kind: "load-more",
        key: `more:${bucketKey}`,
        bucketKey,
        depth,
        loading: bucket.status === "loading",
        parentKey,
      });
    }
  };

  const pushSection = (
    sectionId: ExplorerSectionId,
    label: string,
    count: number | undefined,
    isDropTarget = false,
  ) => {
    const expanded = expandedSections.has(sectionId);
    const key = `section:${sectionId}`;
    rows.push({
      kind: "section",
      key,
      sectionId,
      label,
      count,
      depth: 0,
      expanded,
      isDropTarget,
    });
    return { key, expanded };
  };

  // 1. All Notes (default collapsed; right-click offers Export All Notes)
  const allNotesSec = pushSection("all-notes", "All Notes", noteCounts?.["all-notes"]);
  if (allNotesSec.expanded) {
    appendBucketRows(sectionBucketKey("all-notes"), 1, allNotesSec.key, "No notes yet");
  }

  // 2. Unfiled (default collapsed; also accepts dragged notes)
  const unfiledSec = pushSection("unfiled", "Unfiled", noteCounts?.["unfiled"], true);
  if (unfiledSec.expanded) {
    appendBucketRows(sectionBucketKey("unfiled"), 1, unfiledSec.key, "No unfiled notes");
  }

  // 3. Favorites (default collapsed)
  const favSec = pushSection("favorites", "Favorites", noteCounts?.["favorites"]);
  if (favSec.expanded) {
    appendBucketRows(sectionBucketKey("favorites"), 1, favSec.key, "No favorites yet");
  }

  // 4. Notebooks (default open — nested A–Z folders + notes inside expanded folders)
  const nbSec = pushSection("notebooks", "Notebooks", undefined);
  if (nbSec.expanded) {
    // Group notebooks by parent_id and sort siblings A–Z (case-insensitive).
    const childrenByParent = new Map<string | null, Notebook[]>();
    for (const nb of notebooks) {
      const pid = nb.parent_id ?? null;
      const list = childrenByParent.get(pid);
      if (list) list.push(nb);
      else childrenByParent.set(pid, [nb]);
    }
    for (const list of childrenByParent.values()) {
      list.sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
    }

    // Aggregate recursive note counts for each notebook folder badge.
    const totalCountCache = new Map<string, number>();
    const computeTotalCount = (nbId: string, visiting = new Set<string>()): number => {
      const cached = totalCountCache.get(nbId);
      if (cached !== undefined) return cached;
      if (visiting.has(nbId)) return 0;
      visiting.add(nbId);
      let total = noteCounts?.[nbId] ?? 0;
      const kids = childrenByParent.get(nbId);
      if (kids) {
        for (const kid of kids) {
          total += computeTotalCount(kid.id, visiting);
        }
      }
      totalCountCache.set(nbId, total);
      return total;
    };

    const walkNotebooks = (
      parentId: string | null,
      depth: number,
      parentKey: string,
      visited: Set<string>,
    ) => {
      const siblings = childrenByParent.get(parentId);
      if (!siblings) return;
      for (const nb of siblings) {
        if (visited.has(nb.id)) continue;
        visited.add(nb.id);

        const subNotebooks = childrenByParent.get(nb.id) ?? [];
        const directCount = noteCounts?.[nb.id] ?? 0;
        const totalCount = computeTotalCount(nb.id);
        const expanded = expandedNotebookIds.has(nb.id);
        const nbKey = `notebook:${nb.id}`;
        const hasChildren = subNotebooks.length > 0 || directCount > 0;

        rows.push({
          kind: "notebook",
          key: nbKey,
          notebook: nb,
          depth,
          expanded,
          hasChildren,
          count: totalCount > 0 ? totalCount : undefined,
          parentKey,
          parentNotebookId: parentId,
        });

        if (expanded) {
          // VS Code order: subfolders first (A–Z), then notes directly inside this folder.
          walkNotebooks(nb.id, depth + 1, nbKey, visited);
          const bKey = notebookBucketKey(nb.id);
          const bucket = cache[bKey];
          const hasLoadedNotes = (bucket?.items.length ?? 0) > 0;
          if (subNotebooks.length === 0 || directCount > 0 || hasLoadedNotes || bucket?.status === "error") {
            const emptyMsg = subNotebooks.length === 0 ? "Empty folder" : "";
            appendBucketRows(bKey, depth + 1, nbKey, emptyMsg);
          }
        }
      }
    };

    const rootNotebooks = childrenByParent.get(null);
    if (!rootNotebooks || rootNotebooks.length === 0) {
      rows.push({
        kind: "status",
        key: "status:notebooks:empty",
        bucketKey: "notebooks",
        depth: 1,
        state: "empty",
        message: "No notebooks yet",
        parentKey: nbSec.key,
      });
    } else {
      walkNotebooks(null, 1, nbSec.key, new Set<string>());
    }
  }

  // 5. Tags (default collapsed)
  const tagSec = pushSection("tags", "Tags", tags.length > 0 ? tags.length : undefined);
  if (tagSec.expanded) {
    if (tags.length === 0) {
      rows.push({
        kind: "status",
        key: "status:tags:empty",
        bucketKey: "tags",
        depth: 1,
        state: "empty",
        message: "No tags yet",
        parentKey: tagSec.key,
      });
    } else {
      const sortedTags = tags
        .slice()
        .sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
      for (const tag of sortedTags) {
        const expanded = expandedTagIds.has(tag.id);
        const key = `tag:${tag.id}`;
        rows.push({
          kind: "tag",
          key,
          tag,
          depth: 1,
          expanded,
          count: tagCounts?.[tag.id],
          parentKey: tagSec.key,
        });
        if (expanded) {
          appendBucketRows(tagBucketKey(tag.id), 2, key, "No notes with this tag");
        }
      }
    }
  }

  // 6. Trash (default collapsed; right-click offers Empty Trash)
  const trashSec = pushSection("trash", "Trash", noteCounts?.["trash"]);
  if (trashSec.expanded) {
    appendBucketRows(sectionBucketKey("trash"), 1, trashSec.key, "Trash is empty", true);
  }

  return rows;
}

/**
 * Returns the row index of the parent of `rows[rowIndex]`, or -1 for top-level sections.
 */
export function findParentRowIndex(rows: ReadonlyArray<ExplorerRow>, rowIndex: number): number {
  const row = rows[rowIndex];
  if (!row || row.kind === "section") return -1;
  const targetKey = row.parentKey;
  for (let i = rowIndex - 1; i >= 0; i--) {
    if (rows[i].key === targetKey) return i;
  }
  return -1;
}

/**
 * Returns true if the given row can be expanded/collapsed.
 */
export function isExpandableRow(row: ExplorerRow): boolean {
  return row.kind === "section" || row.kind === "notebook" || row.kind === "tag";
}

/**
 * Returns the target row entity ID when inline-renaming a note or notebook.
 */
export function getRenameTarget(
  row: ExplorerRow,
): { kind: "note" | "notebook"; id: string; currentName: string } | null {
  if (row.kind === "notebook") {
    return { kind: "notebook", id: row.notebook.id, currentName: row.notebook.name };
  }
  if (row.kind === "note" && !row.isTrash) {
    return { kind: "note", id: row.note.id, currentName: row.note.title };
  }
  return null;
}
