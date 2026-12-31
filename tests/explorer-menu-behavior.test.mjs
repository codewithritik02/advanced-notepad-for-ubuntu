import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  buildBlankMenuItems,
  buildNoteMenuItems,
  buildNotebookMenuItems,
  buildSectionMenuItems,
  buildTagMenuItems,
} from "../src/features/explorer/utils/buildContextMenuItems.ts";

const noop = () => {};
const actions = {
  onNewNote: noop,
  onNewNotebook: noop,
  onImportNotes: noop,
  onExportAllNotes: noop,
  onExportUnfiledNotes: noop,
  onExportNotebook: noop,
  onExportNote: noop,
  onExpandAllNotebooks: noop,
  onCollapseAllNotebooks: noop,
  onToggleSection: noop,
  onRefreshBucket: noop,
  onNewTag: noop,
  onManageTags: noop,
  onRenameTag: noop,
  onDeleteTag: noop,
  onEmptyTrash: noop,
  onMoveNotebook: noop,
  onRenameNotebook: noop,
  onDeleteNotebook: noop,
  onOpenNote: noop,
  onRenameNote: noop,
  onMoveNote: noop,
  onToggleFavorite: noop,
  onTogglePin: noop,
  onToggleHidden: noop,
  onDuplicateNote: noop,
  onCopyInternalLink: noop,
  onTrashNote: noop,
  onRestoreNote: noop,
  onPermanentlyDeleteNote: noop,
};

const ids = (items) => items.filter((i) => i.type !== "separator").map((i) => i.id);

describe("Explorer context menu builders", () => {
  it("builds All Notes, Unfiled, and Trash section menus with proper disabled states", () => {
    const allItems = buildSectionMenuItems("all-notes", false, 5, actions);
    assert.ok(ids(allItems).includes("export-all"));
    assert.ok(ids(allItems).includes("collapse-all"));

    const unfiledEmpty = buildSectionMenuItems("unfiled", false, 0, actions);
    assert.strictEqual(unfiledEmpty.find((i) => i.id === "export-unfiled").disabled, true);

    const trashEmpty = buildSectionMenuItems("trash", false, 0, actions);
    assert.strictEqual(trashEmpty.find((i) => i.id === "empty-trash").disabled, true);
    assert.strictEqual(trashEmpty.find((i) => i.id === "empty-trash").danger, true);

    const trashNonEmpty = buildSectionMenuItems("trash", true, 3, actions);
    assert.strictEqual(trashNonEmpty.find((i) => i.id === "empty-trash").disabled, false);
  });

  it("includes Duplicate and Copy Internal Link for active notes and Restore/Delete for trashed", () => {
    const active = {
      id: "n-1",
      title: "Spec",
      format: "md",
      notebookId: null,
      isFavorite: true,
      isPinned: false,
      isHidden: false,
      isDeleted: false,
      modifiedAt: "2026-12-31T00:00:00Z",
      attachmentCount: 0,
    };
    const menu = buildNoteMenuItems(active, false, actions);
    assert.deepStrictEqual(ids(menu), [
      "open",
      "rename",
      "move",
      "star",
      "pin",
      "hide",
      "duplicate",
      "copy-link",
      "export",
      "trash",
    ]);
    assert.strictEqual(menu.find((i) => i.id === "star").label, "Remove from Favorites");

    const trashed = buildNoteMenuItems({ ...active, isDeleted: true }, true, actions);
    assert.deepStrictEqual(ids(trashed), ["open", "restore", "delete-perm"]);
  });

  it("disables New Sub-notebook at max nesting depth and covers blank/tag menus", () => {
    const nb = { id: "nb-1", name: "Deep", parent_id: null, created_at: "", modified_at: "" };
    const atLimit = buildNotebookMenuItems(nb, 7, actions);
    assert.strictEqual(atLimit.find((i) => i.id === "new-sub").disabled, true);

    const belowLimit = buildNotebookMenuItems(nb, 2, actions);
    assert.strictEqual(belowLimit.find((i) => i.id === "new-sub").disabled, false);

    assert.ok(ids(buildBlankMenuItems(actions)).includes("export-all"));
    assert.deepStrictEqual(ids(buildTagMenuItems({ id: "t-1", name: "x", created_at: "" }, actions)), [
      "rename",
      "delete",
    ]);
  });
});
