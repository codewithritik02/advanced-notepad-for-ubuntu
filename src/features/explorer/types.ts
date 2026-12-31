import type { TreeNoteItem, TreeSortOrder } from "../../services/storage/types";

export type ExplorerSectionId =
  | "all-notes"
  | "unfiled"
  | "favorites"
  | "notebooks"
  | "tags"
  | "trash";

export type ExplorerBucketStatus = "idle" | "loading" | "error";

export interface ExplorerBucketState {
  items: TreeNoteItem[];
  hasMore: boolean;
  status: ExplorerBucketStatus;
  error: string | null;
  loaded: boolean;
}

export type ExplorerBucketCache = Record<string, ExplorerBucketState>;

export interface ExplorerNotebookRef {
  id: string;
  parent_id: string | null;
}

export type ExplorerTreeSortOrder = TreeSortOrder;

export const DEFAULT_EXPANDED_SECTIONS: ReadonlyArray<ExplorerSectionId> = ["notebooks"];
export const EXPLORER_PAGE_SIZE = 50;
