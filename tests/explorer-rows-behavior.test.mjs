import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  buildExplorerRows,
  findParentRowIndex,
  getRenameTarget,
  isExpandableRow,
} from "../src/features/explorer/utils/buildExplorerRows.ts";
import {
  notebookBucketKey,
  sectionBucketKey,
} from "../src/features/explorer/utils/explorerCache.ts";

const makeNb = (id, name, parent_id = null) => ({
  id,
  name,
  parent_id,
  created_at: "2026-01-01T00:00:00Z",
  modified_at: "2026-01-01T00:00:00Z",
});

const makeNote = (id, title, notebookId) => ({
  id,
  title,
  format: "md",
  notebookId,
  isFavorite: false,
  isPinned: false,
  isHidden: false,
  isDeleted: false,
  modifiedAt: "2026-12-31T10:00:00Z",
  deletedAt: null,
  attachmentCount: 0,
});

describe("Explorer flat row builder & keyboard helpers", () => {
  it("emits only top-level sections when everything is collapsed", () => {
    const rows = buildExplorerRows({
      notebooks: [makeNb("nb-1", "Work")],
      tags: [{ id: "t-1", name: "rust", created_at: "2026-01-01T00:00:00Z" }],
      expandedSections: new Set(),
      expandedNotebookIds: new Set(),
      expandedTagIds: new Set(),
      cache: {},
      noteCounts: { "all-notes": 5, unfiled: 1, favorites: 2, trash: 1, "nb-1": 4 },
      tagCounts: { "t-1": 2 },
    });
    assert.deepStrictEqual(
      rows.map((r) => r.sectionId),
      ["all-notes", "unfiled", "favorites", "notebooks", "tags", "trash"],
    );
  });

  it("sorts sibling notebooks A-Z, places subfolders before notes, and aggregates counts", () => {
    const rows = buildExplorerRows({
      notebooks: [
        makeNb("nb-z", "Zeta"),
        makeNb("nb-a", "Alpha"),
        makeNb("nb-child", "Child", "nb-a"),
      ],
      tags: [],
      expandedSections: new Set(["notebooks"]),
      expandedNotebookIds: new Set(["nb-a"]),
      expandedTagIds: new Set(),
      cache: {
        [notebookBucketKey("nb-a")]: {
          items: [makeNote("n-1", "Readme", "nb-a")],
          hasMore: true,
          status: "idle",
          error: null,
          loaded: true,
        },
      },
      noteCounts: { "nb-a": 1, "nb-child": 3, "nb-z": 0 },
    });

    const nbSectionRows = rows.filter((r) => r.depth >= 1);
    assert.deepStrictEqual(
      nbSectionRows.map((r) =>
        r.kind === "notebook" ? `dir:${r.notebook.name}:${r.count ?? 0}` :
        r.kind === "note" ? `note:${r.note.title}` :
        r.kind
      ),
      ["dir:Alpha:4", "dir:Child:3", "note:Readme", "load-more", "dir:Zeta:0"],
    );

    const noteIdx = rows.findIndex((r) => r.kind === "note");
    const parentIdx = findParentRowIndex(rows, noteIdx);
    assert.strictEqual(rows[parentIdx].kind, "notebook");
    assert.strictEqual(rows[parentIdx].notebook.id, "nb-a");
  });

  it("emits loading/error/empty status rows and identifies expandable & renameable rows", () => {
    const rows = buildExplorerRows({
      notebooks: [],
      tags: [],
      expandedSections: new Set(["unfiled", "favorites"]),
      expandedNotebookIds: new Set(),
      expandedTagIds: new Set(),
      cache: {
        [sectionBucketKey("unfiled")]: {
          items: [],
          hasMore: false,
          status: "error",
          error: "boom",
          loaded: false,
        },
      },
    });
    const unfiledStatus = rows.find((r) => r.kind === "status" && r.bucketKey === sectionBucketKey("unfiled"));
    const favStatus = rows.find((r) => r.kind === "status" && r.bucketKey === sectionBucketKey("favorites"));
    assert.strictEqual(unfiledStatus?.state, "error");
    assert.strictEqual(favStatus?.state, "loading");
    assert.strictEqual(isExpandableRow(rows[0]), true);
    assert.strictEqual(getRenameTarget(rows[0]), null);
  });
});
