import type { Notebook } from "../../notebooks/types";
import type { ExportScope, TreeNoteItem } from "../../../services/storage/types";

export const UNFILED_FOLDER_KEY = "__unfiled__";

export type ExportCheckState = "checked" | "indeterminate" | "unchecked";

export type InitialExportScope = ExportScope | { type: "none" } | null;

export interface ExportTreeModel {
  notebookById: Map<string, Notebook>;
  noteById: Map<string, TreeNoteItem>;
  childrenByParent: Map<string | null, string[]>;
  directNoteIdsByFolder: Map<string, string[]>;
  subtreeNoteIdsByFolder: Map<string, string[]>;
  allNoteIds: string[];
}

export interface ExportFolderRow {
  kind: "folder";
  key: string;
  folderKey: string;
  label: string;
  depth: number;
  expanded: boolean;
  totalCount: number;
  isUnfiled: boolean;
}

export interface ExportNoteRow {
  kind: "note";
  key: string;
  note: TreeNoteItem;
  depth: number;
  folderKey: string;
}

export type ExportTreeRow = ExportFolderRow | ExportNoteRow;

function collectAncestors(
  notebookId: string | null,
  notebookById: Map<string, Notebook>,
): string[] {
  if (!notebookId) return [];
  const chain: string[] = [];
  const visited = new Set<string>();
  let curId: string | null = notebookId;
  while (curId && !visited.has(curId)) {
    visited.add(curId);
    const nb = notebookById.get(curId);
    if (!nb) break;
    chain.unshift(nb.id);
    curId = nb.parent_id ?? null;
  }
  return chain;
}

/**
 * Builds an indexed, cycle-safe selection tree from flat notebooks and lightweight `TreeNoteItem[]`.
 * Precomputes recursive subtree note lists for O(1) checkbox state resolution.
 */
export function buildExportTree(
  notebooks: ReadonlyArray<Notebook>,
  notes: ReadonlyArray<TreeNoteItem>,
): ExportTreeModel {
  const notebookById = new Map<string, Notebook>();
  const childrenByParent = new Map<string | null, string[]>();
  const noteById = new Map<string, TreeNoteItem>();
  const directNoteIdsByFolder = new Map<string, string[]>();
  const allNoteIds: string[] = [];

  for (const nb of notebooks) {
    notebookById.set(nb.id, nb);
  }

  for (const nb of notebooks) {
    const rawParent = nb.parent_id ?? null;
    const validParent = rawParent && notebookById.has(rawParent) ? rawParent : null;
    const list = childrenByParent.get(validParent);
    if (list) list.push(nb.id);
    else childrenByParent.set(validParent, [nb.id]);
  }

  for (const list of childrenByParent.values()) {
    list.sort((a, b) => {
      const na = notebookById.get(a)?.name ?? "";
      const nb = notebookById.get(b)?.name ?? "";
      return na.toLowerCase().localeCompare(nb.toLowerCase());
    });
  }

  // Group active (non-deleted) notes under their folder or Unfiled.
  for (const note of notes) {
    if (note.isDeleted) continue;
    noteById.set(note.id, note);
    allNoteIds.push(note.id);
    const key =
      note.notebookId && notebookById.has(note.notebookId)
        ? note.notebookId
        : UNFILED_FOLDER_KEY;
    const list = directNoteIdsByFolder.get(key);
    if (list) list.push(note.id);
    else directNoteIdsByFolder.set(key, [note.id]);
  }

  // Sort notes A–Z within each folder for calm, scannable selection.
  for (const list of directNoteIdsByFolder.values()) {
    list.sort((a, b) => {
      const ta = noteById.get(a)?.title ?? "";
      const tb = noteById.get(b)?.title ?? "";
      return ta.toLowerCase().localeCompare(tb.toLowerCase()) || a.localeCompare(b);
    });
  }

  const subtreeNoteIdsByFolder = new Map<string, string[]>();
  const computeSubtree = (folderKey: string, visiting = new Set<string>()): string[] => {
    const cached = subtreeNoteIdsByFolder.get(folderKey);
    if (cached) return cached;
    if (visiting.has(folderKey)) return [];
    visiting.add(folderKey);

    const collected: string[] = [];
    if (folderKey !== UNFILED_FOLDER_KEY) {
      const childFolders = childrenByParent.get(folderKey) ?? [];
      for (const childId of childFolders) {
        collected.push(...computeSubtree(childId, visiting));
      }
    }
    const direct = directNoteIdsByFolder.get(folderKey) ?? [];
    collected.push(...direct);
    subtreeNoteIdsByFolder.set(folderKey, collected);
    return collected;
  };

  for (const nb of notebooks) {
    computeSubtree(nb.id);
  }
  computeSubtree(UNFILED_FOLDER_KEY);

  return {
    notebookById,
    noteById,
    childrenByParent,
    directNoteIdsByFolder,
    subtreeNoteIdsByFolder,
    allNoteIds,
  };
}

export function computeCheckState(
  noteIds: ReadonlyArray<string>,
  selectedIds: ReadonlySet<string>,
): ExportCheckState {
  if (noteIds.length === 0) return "unchecked";
  let checked = 0;
  for (const id of noteIds) {
    if (selectedIds.has(id)) checked++;
  }
  if (checked === 0) return "unchecked";
  return checked === noteIds.length ? "checked" : "indeterminate";
}

export function computeFolderCheckState(
  folderKey: string,
  tree: ExportTreeModel,
  selectedIds: ReadonlySet<string>,
): ExportCheckState {
  return computeCheckState(tree.subtreeNoteIdsByFolder.get(folderKey) ?? [], selectedIds);
}

export function toggleNoteSelection(
  noteId: string,
  selectedIds: ReadonlySet<string>,
): Set<string> {
  const next = new Set(selectedIds);
  if (next.has(noteId)) next.delete(noteId);
  else next.add(noteId);
  return next;
}

export function toggleFolderSelection(
  folderKey: string,
  tree: ExportTreeModel,
  selectedIds: ReadonlySet<string>,
): Set<string> {
  const subtree = tree.subtreeNoteIdsByFolder.get(folderKey) ?? [];
  if (subtree.length === 0) return new Set(selectedIds);
  const allChecked = subtree.every((id) => selectedIds.has(id));
  const next = new Set(selectedIds);
  if (allChecked) {
    for (const id of subtree) next.delete(id);
  } else {
    for (const id of subtree) next.add(id);
  }
  return next;
}

/**
 * Resolves initial checked notes and expanded folders when opening the unified ExportPage
 * from either the global Export button or any Explorer right-click entry point.
 */
export function computeInitialSelection(
  scope: InitialExportScope,
  tree: ExportTreeModel,
): { selectedIds: Set<string>; expandedFolderKeys: Set<string> } {
  const selectedIds = new Set<string>();
  const expandedFolderKeys = new Set<string>();

  if (!scope || scope.type === "none") {
    return { selectedIds, expandedFolderKeys };
  }

  if (scope.type === "all_notes") {
    for (const id of tree.allNoteIds) selectedIds.add(id);
    return { selectedIds, expandedFolderKeys };
  }

  if (scope.type === "unfiled") {
    for (const id of tree.directNoteIdsByFolder.get(UNFILED_FOLDER_KEY) ?? []) {
      selectedIds.add(id);
    }
    expandedFolderKeys.add(UNFILED_FOLDER_KEY);
    return { selectedIds, expandedFolderKeys };
  }

  if (scope.type === "notebook") {
    const ids = scope.include_nested
      ? tree.subtreeNoteIdsByFolder.get(scope.notebook_id) ?? []
      : tree.directNoteIdsByFolder.get(scope.notebook_id) ?? [];
    for (const id of ids) selectedIds.add(id);
    for (const ancestorId of collectAncestors(scope.notebook_id, tree.notebookById)) {
      expandedFolderKeys.add(ancestorId);
    }
    return { selectedIds, expandedFolderKeys };
  }

  if (scope.type === "single_note") {
    const note = tree.noteById.get(scope.note_id);
    if (note) {
      selectedIds.add(note.id);
      if (note.notebookId && tree.notebookById.has(note.notebookId)) {
        for (const ancestorId of collectAncestors(note.notebookId, tree.notebookById)) {
          expandedFolderKeys.add(ancestorId);
        }
      } else {
        expandedFolderKeys.add(UNFILED_FOLDER_KEY);
      }
    }
    return { selectedIds, expandedFolderKeys };
  }

  // selected_notes
  for (const id of scope.note_ids) {
    const note = tree.noteById.get(id);
    if (!note) continue;
    selectedIds.add(id);
    if (note.notebookId && tree.notebookById.has(note.notebookId)) {
      for (const ancestorId of collectAncestors(note.notebookId, tree.notebookById)) {
        expandedFolderKeys.add(ancestorId);
      }
    } else {
      expandedFolderKeys.add(UNFILED_FOLDER_KEY);
    }
  }
  return { selectedIds, expandedFolderKeys };
}

/**
 * Flattens the export selection tree into renderable rows, supporting instant
 * case-insensitive filtering by folder name or note title.
 */
export function flattenExportTreeRows(
  tree: ExportTreeModel,
  expandedFolderKeys: ReadonlySet<string>,
  filterQuery: string,
): ExportTreeRow[] {
  const q = filterQuery.trim().toLowerCase();
  const isFiltering = q.length > 0;
  const rows: ExportTreeRow[] = [];

  const folderMatchesFilter = (folderKey: string, forceShow: boolean): boolean => {
    if (!isFiltering || forceShow) return true;
    const label =
      folderKey === UNFILED_FOLDER_KEY
        ? "unfiled"
        : (tree.notebookById.get(folderKey)?.name ?? "").toLowerCase();
    if (label.includes(q)) return true;

    const direct = tree.directNoteIdsByFolder.get(folderKey) ?? [];
    for (const id of direct) {
      if ((tree.noteById.get(id)?.title ?? "").toLowerCase().includes(q)) {
        return true;
      }
    }
    if (folderKey !== UNFILED_FOLDER_KEY) {
      for (const childId of tree.childrenByParent.get(folderKey) ?? []) {
        if (folderMatchesFilter(childId, false)) return true;
      }
    }
    return false;
  };

  const walkFolder = (
    folderKey: string,
    depth: number,
    forceShow: boolean,
    visited: Set<string>,
  ) => {
    if (visited.has(folderKey)) return;
    visited.add(folderKey);

    const isUnfiled = folderKey === UNFILED_FOLDER_KEY;
    const label = isUnfiled ? "Unfiled" : tree.notebookById.get(folderKey)?.name ?? "Notebook";
    const totalCount = (tree.subtreeNoteIdsByFolder.get(folderKey) ?? []).length;
    if (totalCount === 0 && !isFiltering) return;

    const selfMatches = isFiltering && label.toLowerCase().includes(q);
    if (!folderMatchesFilter(folderKey, forceShow || selfMatches)) return;

    const expanded = isFiltering || expandedFolderKeys.has(folderKey);
    rows.push({
      kind: "folder",
      key: `folder:${folderKey}`,
      folderKey,
      label,
      depth,
      expanded,
      totalCount,
      isUnfiled,
    });

    if (!expanded) return;

    if (!isUnfiled) {
      for (const childId of tree.childrenByParent.get(folderKey) ?? []) {
        walkFolder(childId, depth + 1, forceShow || selfMatches, visited);
      }
    }

    const directNotes = tree.directNoteIdsByFolder.get(folderKey) ?? [];
    for (const noteId of directNotes) {
      const note = tree.noteById.get(noteId);
      if (!note) continue;
      if (isFiltering && !(forceShow || selfMatches) && !note.title.toLowerCase().includes(q)) {
        continue;
      }
      rows.push({
        kind: "note",
        key: `note:${note.id}`,
        note,
        depth: depth + 1,
        folderKey,
      });
    }
  };

  const visited = new Set<string>();
  for (const rootId of tree.childrenByParent.get(null) ?? []) {
    walkFolder(rootId, 0, false, visited);
  }
  if ((tree.directNoteIdsByFolder.get(UNFILED_FOLDER_KEY)?.length ?? 0) > 0) {
    walkFolder(UNFILED_FOLDER_KEY, 0, false, visited);
  }

  return rows;
}

/**
 * Resolves the cleanest backend `ExportScope` for the current selection.
 * Uses `{ type: "all_notes" }` when every active note is selected.
 */
export function resolveExportScopeForBackend(
  selectedIds: ReadonlySet<string>,
  tree: ExportTreeModel,
): ExportScope {
  if (tree.allNoteIds.length > 0 && selectedIds.size === tree.allNoteIds.length) {
    return { type: "all_notes" };
  }
  return {
    type: "selected_notes",
    note_ids: Array.from(selectedIds),
  };
}
