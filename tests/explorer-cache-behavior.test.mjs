import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  collectAncestorNotebookIds,
  mergeBucketPage,
  notebookBucketKey,
  removeNoteFromCache,
  sectionBucketKey,
  sortTreeNoteItems,
  tagBucketKey,
  upsertNoteInCache,
} from "../src/features/explorer/utils/explorerCache.ts";

function note(overrides) {
  return {
    id: "n-1",
    title: "Alpha",
    format: "txt",
    notebookId: null,
    isFavorite: false,
    isPinned: false,
    isHidden: false,
    isDeleted: false,
    modifiedAt: "2026-12-31T10:00:00Z",
    deletedAt: null,
    attachmentCount: 0,
    ...overrides,
  };
}

function loaded(items) {
  return { items, hasMore: false, status: "idle", error: null, loaded: true };
}

describe("Explorer lazy bucket cache helpers", () => {
  it("sorts pinned notes first and switches between modified and title order", () => {
    const items = [
      note({ id: "1", title: "Charlie", modifiedAt: "2026-12-31T12:00:00Z" }),
      note({ id: "2", title: "alpha", modifiedAt: "2026-12-31T08:00:00Z" }),
      note({ id: "3", title: "Zulu", isPinned: true, modifiedAt: "2026-12-31T01:00:00Z" }),
    ];

    assert.deepStrictEqual(
      sortTreeNoteItems(items, "modified").map((n) => n.id),
      ["3", "1", "2"],
    );
    assert.deepStrictEqual(
      sortTreeNoteItems(items, "title").map((n) => n.id),
      ["3", "2", "1"],
    );
  });

  it("merges paginated results without duplicating note IDs", () => {
    const page1 = [note({ id: "1", title: "A" }), note({ id: "2", title: "B" })];
    const page2 = [note({ id: "2", title: "B" }), note({ id: "3", title: "C" })];
    const merged = mergeBucketPage(page1, page2, "title");
    assert.deepStrictEqual(merged.map((n) => n.id), ["1", "2", "3"]);
  });

  it("surgically moves, stars, hides, and trashes notes only in loaded buckets", () => {
    const nbA = notebookBucketKey("nb-a");
    const nbB = notebookBucketKey("nb-b");
    const favs = sectionBucketKey("favorites");
    const trash = sectionBucketKey("trash");
    const tagRust = tagBucketKey("rust");
    const unloadedNb = notebookBucketKey("nb-closed");

    const original = note({ id: "1", title: "Spec", notebookId: "nb-a", isFavorite: false });
    const cache = {
      [nbA]: loaded([original]),
      [nbB]: loaded([]),
      [favs]: loaded([]),
      [trash]: loaded([]),
      [tagRust]: loaded([original]),
      [unloadedNb]: { items: [], hasMore: false, status: "idle", error: null, loaded: false },
    };

    // Move to nb-b and star
    const moved = note({ ...original, notebookId: "nb-b", isFavorite: true });
    const c1 = upsertNoteInCache(cache, moved, "modified", false);
    assert.strictEqual(c1[nbA].items.length, 0);
    assert.strictEqual(c1[nbB].items.length, 1);
    assert.strictEqual(c1[favs].items.length, 1);
    assert.strictEqual(c1[tagRust].items[0].isFavorite, true);
    assert.strictEqual(c1[unloadedNb].loaded, false);

    // Hide when includeHidden = false removes from active & tag buckets
    const hidden = note({ ...moved, isHidden: true });
    const c2 = upsertNoteInCache(c1, hidden, "modified", false);
    assert.strictEqual(c2[nbB].items.length, 0);
    assert.strictEqual(c2[favs].items.length, 0);
    assert.strictEqual(c2[tagRust].items.length, 0);

    // Trash moves to trash bucket when visible
    const trashed = note({ ...moved, isDeleted: true, deletedAt: "2026-12-31T15:00:00Z" });
    const c3 = upsertNoteInCache(c1, trashed, "modified", false);
    assert.strictEqual(c3[nbB].items.length, 0);
    assert.strictEqual(c3[trash].items.length, 1);

    // Remove permanently clears everywhere
    const c4 = removeNoteFromCache(c3, "1");
    assert.strictEqual(c4[trash].items.length, 0);
  });

  it("collects ancestor notebook IDs root-first and handles cycles safely", () => {
    const notebooks = [
      { id: "root", parent_id: null },
      { id: "mid", parent_id: "root" },
      { id: "leaf", parent_id: "mid" },
      { id: "cyc-a", parent_id: "cyc-b" },
      { id: "cyc-b", parent_id: "cyc-a" },
    ];
    assert.deepStrictEqual(collectAncestorNotebookIds("leaf", notebooks), ["root", "mid", "leaf"]);
    assert.deepStrictEqual(collectAncestorNotebookIds(null, notebooks), []);
    assert.strictEqual(collectAncestorNotebookIds("cyc-a", notebooks).length, 2);
  });
});
