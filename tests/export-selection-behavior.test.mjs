import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  UNFILED_FOLDER_KEY,
  buildExportTree,
  computeFolderCheckState,
  computeInitialSelection,
  flattenExportTreeRows,
  resolveExportScopeForBackend,
  toggleFolderSelection,
  toggleNoteSelection,
} from "../src/features/importExport/utils/exportSelection.ts";
import { sanitizeExportFilename } from "../src/features/importExport/utils.ts";

const makeNb = (id, name, parent_id = null) => ({
  id,
  name,
  parent_id,
  created_at: "",
  modified_at: "",
});

const makeNote = (id, title, notebookId = null, isDeleted = false) => ({
  id,
  title,
  format: "md",
  notebookId,
  isFavorite: false,
  isPinned: false,
  isHidden: false,
  isDeleted,
  modifiedAt: "2026-12-31T00:00:00Z",
  attachmentCount: 0,
});

describe("Unified export selection tree helpers", () => {
  const notebooks = [
    makeNb("work", "Work"),
    makeNb("seo", "SEO", "work"),
    makeNb("personal", "Personal"),
  ];
  const notes = [
    makeNote("n1", "Strategy", "work"),
    makeNote("n2", "Backlinks", "seo"),
    makeNote("n3", "Journal", "personal"),
    makeNote("n4", "Loose Idea", null),
    makeNote("n5", "Trashed Note", "work", true),
  ];

  it("ignores trashed notes and computes indeterminate folder states", () => {
    const tree = buildExportTree(notebooks, notes);
    assert.deepStrictEqual(tree.allNoteIds.sort(), ["n1", "n2", "n3", "n4"]);

    let sel = new Set();
    assert.strictEqual(computeFolderCheckState("work", tree, sel), "unchecked");

    sel = toggleFolderSelection("work", tree, sel);
    assert.deepStrictEqual(Array.from(sel).sort(), ["n1", "n2"]);
    assert.strictEqual(computeFolderCheckState("work", tree, sel), "checked");
    assert.strictEqual(computeFolderCheckState("seo", tree, sel), "checked");

    // Uncheck one nested note -> parent becomes indeterminate
    sel = toggleNoteSelection("n2", sel);
    assert.strictEqual(computeFolderCheckState("work", tree, sel), "indeterminate");
    assert.strictEqual(computeFolderCheckState("seo", tree, sel), "unchecked");

    // Toggle indeterminate folder -> checks everything inside it
    sel = toggleFolderSelection("work", tree, sel);
    assert.strictEqual(computeFolderCheckState("work", tree, sel), "checked");

    // Toggle fully checked folder -> unchecks everything inside it
    sel = toggleFolderSelection("work", tree, sel);
    assert.strictEqual(computeFolderCheckState("work", tree, sel), "unchecked");
  });

  it("pre-selects and expands ancestors accurately for every entry point", () => {
    const tree = buildExportTree(notebooks, notes);

    const none = computeInitialSelection({ type: "none" }, tree);
    assert.strictEqual(none.selectedIds.size, 0);

    const all = computeInitialSelection({ type: "all_notes" }, tree);
    assert.strictEqual(all.selectedIds.size, 4);
    assert.deepStrictEqual(resolveExportScopeForBackend(all.selectedIds, tree), {
      type: "all_notes",
    });

    const unfiled = computeInitialSelection({ type: "unfiled" }, tree);
    assert.deepStrictEqual(Array.from(unfiled.selectedIds), ["n4"]);
    assert.ok(unfiled.expandedFolderKeys.has(UNFILED_FOLDER_KEY));

    const nb = computeInitialSelection({ type: "notebook", notebook_id: "seo", include_nested: true }, tree);
    assert.deepStrictEqual(Array.from(nb.selectedIds), ["n2"]);
    assert.ok(nb.expandedFolderKeys.has("work") && nb.expandedFolderKeys.has("seo"));

    const single = computeInitialSelection({ type: "single_note", note_id: "n2" }, tree);
    assert.deepStrictEqual(Array.from(single.selectedIds), ["n2"]);
    assert.ok(single.expandedFolderKeys.has("work") && single.expandedFolderKeys.has("seo"));
    assert.deepStrictEqual(resolveExportScopeForBackend(single.selectedIds, tree), {
      type: "selected_notes",
      note_ids: ["n2"],
    });
  });

  it("filters tree rows preserving ancestor folders and sanitizes export filenames", () => {
    const tree = buildExportTree(notebooks, notes);
    const filtered = flattenExportTreeRows(tree, new Set(), "backlink");
    assert.deepStrictEqual(
      filtered.map((r) => (r.kind === "folder" ? `dir:${r.label}` : `note:${r.note.title}`)),
      ["dir:Work", "dir:SEO", "note:Backlinks"],
    );
    assert.strictEqual(sanitizeExportFilename('  My/Note:*?"<>|  '), "MyNote");
    assert.strictEqual(sanitizeExportFilename("CON"), "_CON");
  });
});
